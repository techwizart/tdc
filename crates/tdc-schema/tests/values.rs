//! Decisions about one value and about the wires of one operator, without anybody who words them. `tests/decisions.rs` asks the consumers.
use serde_json::{Value, json};
use tdc_schema::resolve::{Ends, Limit, Wires, switch};
use tdc_schema::schema::{Evidence, Fact, ParKind, Param, Takes};

fn ranged(range: Value, evidence: Evidence) -> Param {
    let mut p: Param = serde_json::from_value(json!({"type": "ParFloat", "page": "Main"})).unwrap();
    p.range = Some(Fact { value: range, evidence, source: "test".into() });
    p
}

#[test]
fn an_end_belongs_to_its_range_and_null_is_none() {
    let e = Ends::of(&json!([0, 1.5]));
    assert!(e.holds(0.0) && e.holds(1.5) && !e.holds(-0.1) && !e.holds(1.6));
    assert!(Ends::of(&json!([null, 1])).holds(-1e300) && !Ends::of(&json!([null, 1])).holds(2.0));
    for none in [json!([null, null]), json!(null), json!([])] {
        assert!(Ends::of(&none).open(), "{none}");
        assert!(ranged(none, Evidence::Declared).ends().is_none());
    }
}

#[test]
fn the_evidence_of_a_range_decides_what_follows() {
    let at = |e| ranged(json!([0, 1]), e);
    assert!(matches!(at(Evidence::Unknown).limit(2.0), Limit::Mentioned(_)));
    assert!(matches!(at(Evidence::Hint).limit(2.0), Limit::Mentioned(_)));
    assert!(matches!(at(Evidence::Declared).limit(2.0), Limit::Refused(_)));
    assert!(matches!(at(Evidence::Observed).limit(2.0), Limit::Moved(_)));
    assert!(matches!(at(Evidence::VerifiedContract).limit(2.0), Limit::Refused(_)));
    assert_eq!(at(Evidence::VerifiedContract).limit(1.0), Limit::Inside);
}

#[test]
fn a_stored_value_is_of_its_kind() {
    let reference = ParKind::Ref(vec!["TOP".into()]);
    for (kind, good, bad) in [
        (&ParKind::Float, vec![json!(1), json!(0.5)], vec![json!("1"), json!(true)]),
        (&ParKind::Int, vec![json!(1), json!(2.0)], vec![json!(0.5), json!("1")]),
        (&ParKind::Bool, vec![json!(true), json!(0), json!(1.0)], vec![json!(2), json!("on")]),
        (&ParKind::Pulse, vec![json!(false), json!(0)], vec![json!(true), json!(1)]),
        (&ParKind::Str, vec![json!("")], vec![json!(1)]),
        (&ParKind::Menu, vec![json!("add")], vec![json!(1)]),
        (&reference, vec![json!("moviein1")], vec![json!(null)]),
    ] {
        good.iter().for_each(|v| assert_eq!(kind.stores(v), Some(true), "{kind:?} {v}"));
        bad.iter().for_each(|v| assert_eq!(kind.stores(v), Some(false), "{kind:?} {v}"));
    }
    assert_eq!(ParKind::Unknown.stores(&json!(1)), None);
    assert_eq!([json!(true), json!(0), json!(2), json!("on")].map(|v| switch(&v)), [Some(true), Some(false), Some(true), None]);
}

#[test]
fn wires_are_counted_and_so_are_the_gaps_between_them() {
    let t = Takes { least: 1, most: 2, family: None, evidence: "test", certain: true };
    assert_eq!([(1, 1), (2, 2), (1, 2)].map(|(n, slots)| t.wires(n, slots)), [None; 3]);
    assert_eq!(t.wires(0, 0), Some(Wires::Few(1)));
    assert_eq!(t.wires(1, 3), Some(Wires::Many(2)));
}
