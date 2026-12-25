//! Concrete regressions, one per negative control. Each passes on the production kernel and
//! fails on the matching mutation; the control runner checks both directions.
use crate::kernel::own::{Facts, Fate, Gift, Given, Origin, fate, gift};
use crate::kernel::cook::*;
use crate::kernel::edits::Entry;
use crate::kernel::{authz::*, edits::*, fuse::*, identity::*, journal::*, live::*, merge::*, rank::*, share::*, slice::*};

fn node(id: u32, family: u8) -> NodeRow {
    NodeRow { id, family, input_family: family, max_inputs: 2, outputs: 1 }
}

#[test]
fn double_writer_is_rejected() {
    let w = WireRow { src: 1, src_out: 0, dst: 2, slot: 0 };
    assert_eq!(validate_slice(&[node(1, 0), node(2, 0)], &[w, w]), Err(SliceError::SlotOrder(1)));
}

#[test]
fn family_mismatch_is_rejected_both_ways() {
    let w = [WireRow { src: 1, src_out: 0, dst: 2, slot: 0 }];
    for (a, b) in [(0, 1), (1, 0)] {
        assert_eq!(validate_slice(&[node(1, a), node(2, b)], &w), Err(SliceError::FamilyMismatch(0)));
    }
}

fn row(value: u64) -> Vec<Entry> {
    vec![Entry { key: 1, value }]
}

#[test]
fn decreasing_values_are_edited() {
    assert_eq!(diff_entries(&row(3), &row(2)), vec![Edit { key: 1, before: 3, after: 2 }]);
}

#[test]
fn equal_values_are_not_edited() {
    assert!(diff_entries(&row(3), &row(3)).is_empty());
}

#[test]
fn stale_old_value_is_refused() {
    assert!(apply_entries(&row(3), &vec![Edit { key: 1, before: 2, after: 4 }]).is_none());
}

fn field(base: u64, author: u64, live: u64) -> FieldFacts {
    FieldFacts { author_base: base, base, author, live, has_override: false, pinned: false, writable: true }
}

#[test]
fn divergent_edits_conflict() {
    assert_eq!(resolve_field(&field(72, 81, 60)), Resolution::Divergent);
}

#[test]
fn live_only_edit_survives() {
    assert_eq!(resolve_field(&field(1, 1, 2)), Resolution::Value(2));
}

#[test]
fn protected_field_reports_the_author_change() {
    assert_eq!(resolve_field(&FieldFacts { writable: false, ..field(1, 2, 1) }), Resolution::Protected);
}

fn request() -> RequestFacts {
    RequestFacts {
        session_expected: 1,
        session_live: 1,
        project_expected: 2,
        project_live: 2,
        root_expected: 3,
        root_live: 3,
        build_expected: 4,
        build_live: 4,
        base_revision: 5,
        live_revision: 5,
        plan_hash: 6,
        approved_hash: 6,
        cap_conditional_write: true,
        cap_object_identity: true,
        cap_status: true,
        projection_complete: true,
        policy_allows: true,
        mutation_enabled: true,
    }
}

fn target() -> TargetFacts {
    TargetFacts {
        handle_expected: 7,
        handle_live: 7,
        class_expected: 8,
        class_live: 8,
        owner_expected: 9,
        owner_live: 9,
        owner_confirmed: true,
        value_before: 10,
        value_live: 10,
        in_scope: true,
    }
}

fn denied(f: RequestFacts, t: TargetFacts) -> Deny {
    match decide(Prior::None, 6, &f, &vec![t]) {
        Outcome::Denied(d) => d,
        o => panic!("{o:?}"),
    }
}

#[test]
fn justified_request_is_fresh() {
    assert_eq!(decide(Prior::None, 6, &request(), &vec![target()]), Outcome::Fresh);
}

#[test]
fn stale_session_is_denied() {
    assert_eq!(denied(RequestFacts { session_live: 99, ..request() }, target()), Deny::StaleSession);
}

#[test]
fn stale_revision_is_denied() {
    assert_eq!(denied(RequestFacts { live_revision: 99, ..request() }, target()), Deny::StaleRevision);
}

#[test]
fn missing_identity_capability_is_denied() {
    assert_eq!(denied(RequestFacts { cap_object_identity: false, ..request() }, target()), Deny::MissingCapability);
}

#[test]
fn substituted_handle_is_denied() {
    assert_eq!(denied(request(), TargetFacts { handle_live: 99, ..target() }), Deny::IdentityUnconfirmed);
}

#[test]
fn unconfirmed_owner_is_denied() {
    assert_eq!(denied(request(), TargetFacts { owner_confirmed: false, ..target() }), Deny::OwnerUnconfirmed);
}

#[test]
fn reused_id_with_other_content_is_rejected() {
    assert_eq!(decide(Prior::Acknowledged { hash: 5 }, 6, &request(), &vec![target()]), Outcome::ReusedId);
}

fn run(events: &[Event]) -> Option<crate::kernel::journal::Entry> {
    events.iter().try_fold(start(), |e, ev| step(e, *ev))
}

#[test]
fn partial_acknowledgement_never_confirms() {
    let back = Event::ReadBack { matches: true, observable: true };
    assert!(run(&[Event::Send, Event::AckPartial, back]).is_none());
}

#[test]
fn mismatching_read_back_keeps_the_base() {
    let back = Event::ReadBack { matches: false, observable: true };
    let e = run(&[Event::Send, Event::AckAll, back]).unwrap();
    assert!(e.phase == Phase::Partial && !e.base_advanced);
}

#[test]
fn restart_after_send_does_not_allow_resend() {
    assert_eq!(run(&[Event::Send, Event::Restart]).unwrap().phase, Phase::Unknown);
    assert!(run(&[Event::Send, Event::Restart, Event::Send]).is_none());
}

fn dep(from: usize, to: usize, delayed: bool) -> Dep {
    Dep { from, to, delayed }
}

#[test]
fn f13_other_delayed_edge_does_not_help() {
    let deps = [dep(0, 1, false), dep(1, 0, false), dep(1, 2, false), dep(2, 0, true)];
    assert!(accept_temporal(3, &deps).is_none());
}

#[test]
fn self_loop_is_rejected_and_delayed_self_loop_is_not() {
    assert!(accept_temporal(2, &[dep(1, 1, false)]).is_none());
    assert!(accept_temporal(2, &[dep(1, 1, true)]).is_some());
}

#[test]
fn certificate_must_be_strict_on_every_edge() {
    assert!(!check_ranks(2, &vec![(0, 1)], &vec![1, 1]));
    assert!(!check_ranks(3, &vec![(1, 0), (1, 2)], &vec![0, 0, 1]));
    assert!(check_ranks(3, &vec![(1, 0), (1, 2)], &vec![1, 0, 1]));
}

#[test]
fn adding_positive_zero_is_not_neutral() {
    assert!(!neutral_right(Arith::Add, 0.0) && neutral_right(Arith::Add, -0.0));
    assert!((-0.0f32 + 0.0).to_bits() != (-0.0f32).to_bits());
}

#[test]
fn subtracting_negative_zero_is_not_neutral() {
    assert!(!neutral_right(Arith::Sub, -0.0) && neutral_right(Arith::Sub, 0.0));
}

#[test]
fn a_tighter_outer_clamp_is_not_covered() {
    assert!(!clamp_covers((0.0, 1.0), (0.2, 1.0)) && !clamp_covers((0.0, 1.0), (0.0, 0.5)));
    assert!(clamp_covers((0.2, 0.5), (0.0, 1.0)));
}

#[test]
fn one_over_x_is_not_x() {
    assert!(!neutral_left(Arith::Div, 1.0) && !neutral_left_int(Arith::Sub, 0));
}

#[test]
fn everything_behind_a_root_is_live() {
    // 0 <- 1 <- 2 (root), 3 is dead.
    let edges = vec![(0, 1), (1, 2), (0, 3)];
    assert_eq!(live_set(4, &edges, &vec![false, false, true, false]), Some(vec![true, true, true, false]));
    assert!(!check_live(4, &edges, &vec![false, false, true, false], &vec![false, true, true, false]));
    assert!(!check_live(4, &edges, &vec![true, false, false, true], &vec![true, false, false, false]));
}

#[test]
fn renumbering_is_dense_and_ordered() {
    assert_eq!(renumber(&[true, false, true, true]).1, vec![0, 2, 3]);
    assert_eq!(renumber(&[false, true, false, true]).0[3], 1);
}

const fn steps(sign: bool, fold: Fold, linear: u8) -> Steps {
    Steps { sign, fold, linear }
}

#[test]
fn two_linear_steps_are_not_one() {
    let one = steps(false, Fold::None, 1);
    assert!(!fuse(one, one, true) && fuse(steps(true, Fold::None, 0), one, true));
    // 2.2 * x + 1.1 with one rounding and with two.
    let x = 0.3f32;
    let differs = (1..1000).any(|i| {
        let x = x * i as f32;
        ((x as f64 * 2.2f32 as f64 + 1.1f32 as f64) as f32) != x * 2.2 + 1.1
    });
    assert!(differs);
}

#[test]
fn an_unmeasured_rounding_is_refused() {
    let sum = steps(false, Fold::Rounding, 0);
    assert!(!fuse(sum, steps(false, Fold::None, 1), false) && fuse(sum, steps(false, Fold::None, 1), true));
}

#[test]
fn a_later_sign_is_refused() {
    assert!(!fuse(steps(false, Fold::Rounding, 0), steps(true, Fold::None, 1), true));
}

fn candidate(key: u64, stays: bool, rank: u64) -> Candidate {
    Candidate { key, stays, rank }
}

#[test]
fn whoever_must_stay_represents_the_group() {
    let c = vec![candidate(7, false, 0), candidate(7, true, 5), candidate(7, true, 3), candidate(8, false, 1)];
    assert_eq!(share(&c), vec![2, 1, 2, 3]);
}

#[test]
fn values_without_a_key_are_not_shared() {
    assert_eq!(share(&vec![candidate(0, false, 0), candidate(0, false, 1)]), vec![0, 1]);
}

#[test]
fn a_restored_shared_field_is_not_ambiguous() {
    assert!(ambiguous_edit(2, 2, 3) && ambiguous_edit(2, 4, 3) && !ambiguous_edit(2, 3, 3) && !ambiguous_edit(2, 3, 2));
}

#[test]
fn one_linear_step_does_not_depend_on_the_precision() {
    let same = |a: f32, b: f32| a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan();
    let mut z = 1u64;
    for _ in 0..1_000_000 {
        z = z.wrapping_mul(0x5851f42d4c957f2d).wrapping_add(0x14057b7ef767814f);
        let (a, b) = (f32::from_bits((z >> 32) as u32), f32::from_bits((z >> 7) as u32));
        assert!(same((a as f64 * b as f64) as f32, a * b), "{a} * {b}");
        assert!(same((a as f64 + b as f64) as f32, a + b), "{a} + {b}");
    }
    // Pairs that make NaN, which the Kani harnesses leave out.
    let inf = f32::INFINITY;
    assert!((inf - inf).is_nan() && (-inf + inf).is_nan() && (-inf - -inf).is_nan() && (inf + -inf).is_nan());
}

fn line_up(asks: Tri, tells: Tri) -> Vec<Link> {
    vec![Link { from: 0, to: 1, asks, tells }, Link { from: 1, to: 2, asks, tells }]
}

fn point(wanted: Tri, pending: Tri) -> Point {
    Point { wanted, runs: Tri::Yes, emits: Tri::Yes, pending, through: false }
}

#[test]
fn nothing_cooks_without_a_request() {
    let r = pass(&line_up(Tri::Yes, Tri::Yes), &vec![point(Tri::No, Tri::Yes), point(Tri::No, Tri::Yes), point(Tri::No, Tri::Yes)]);
    assert_eq!(r.cook, vec![Tri::No; 3]);
}

#[test]
fn an_open_cook_leaves_an_open_reason() {
    assert_eq!(left(&point(Tri::Maybe, Tri::Yes), Tri::Yes, Tri::Maybe), Tri::Maybe);
}

#[test]
fn open_facts_never_become_certain() {
    assert_eq!((both(Tri::Maybe, Tri::Yes), both(Tri::Maybe, Tri::Maybe), both(Tri::Maybe, Tri::No)), (Tri::Maybe, Tri::Maybe, Tri::No));
}

#[test]
fn a_pending_reason_is_kept() {
    let r = pass(&line_up(Tri::Yes, Tri::Yes), &vec![point(Tri::Yes, Tri::No), point(Tri::Yes, Tri::Yes), point(Tri::Yes, Tri::No)]);
    assert_eq!(r.cook, vec![Tri::No, Tri::Yes, Tri::Yes]);
}

#[test]
fn requests_reach_the_first_operator() {
    assert_eq!(demand(3, &line_up(Tri::Yes, Tri::No), &vec![Tri::No, Tri::No, Tri::Yes]), vec![Tri::Yes; 3]);
}

#[test]
fn a_moved_control_is_not_removed_silently() {
    let f = Facts { exists: true, origin: Origin::Program, wanted: false, fits: false, survives: false, moved: true, used: false, exported: false };
    assert_eq!(fate(f), (Fate::Remove, true));
}

#[test]
fn a_gift_that_somebody_uses_stays() {
    let g = Given { fresh: false, untouched: true, used: true, asked: true, leaves: false };
    assert_eq!(gift(g), (Gift::Refuse, false));
}
