//! A3 against the simulated host. Every outcome here is modeled; live conformance is pending.
mod common;
use common::rig::*;
use common::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
use tdl::client::{Approval, Change, Client, Profile, Store, apply, plan_change, recover};
use tdl::kernel::journal::Phase;
use tdl::mcp::{Http, Lost, Mcp, Transport};
use tdl::mock::{Fault, Host};
use tdl::schema::Target;
use tdl::snapshot::Snapshot;

#[test]
fn f06_create_change_and_empty_replan() {
    let mut r = Rig::ready();
    assert_eq!(r.writes(), 3);
    let handles: Vec<_> = r.live().objects.iter().map(|o| o.handle.clone()).collect();
    let c = r.change(&stage(2.0));
    assert!(c.plan.operations.is_empty());
    let c = r.change(&stage(3.0));
    assert_eq!(c.plan.operations.len(), 1);
    let got = ok(r.apply(&c));
    assert!(got.modeled && got.outcome == "confirmed" && !got.replayed);
    assert_eq!(r.writes(), 4);
    assert_eq!(handles, r.live().objects.iter().map(|o| o.handle.clone()).collect::<Vec<_>>());
    assert!(r.change(&stage(3.0)).plan.operations.is_empty());
}

#[test]
fn f07_and_f25_changed_network_is_stale() {
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    r.host.borrow_mut().edit("scale1", "gain", json!(4.0)).unwrap();
    let before = r.writes();
    assert_eq!(code(r.apply(&c)), "E710");
    assert_eq!((r.writes(), r.gain()), (before, json!(4.0)));
    // An unrelated managed field also advances the revision.
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    r.host.borrow_mut().edit("source1", "const0value", json!(0.5)).unwrap();
    assert_eq!(code(r.apply(&c)), "E710");
}

#[test]
fn a_race_after_the_client_check_is_stopped_by_the_host() {
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    r.fault(Fault::Race { object: "scale1".into(), param: "gain".into(), value: json!(4.0) });
    let before = r.writes();
    assert_eq!(code(r.apply(&c)), "E710");
    assert_eq!((r.writes(), r.gain(), r.base_gain()), (before, json!(4.0), json!(2.0)));
}

#[test]
fn f12_lost_reply_is_resolved_by_status_and_snapshot() {
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    r.fault(Fault::LoseReply);
    let a = r.approval(&c);
    assert_eq!(code(r.apply_as(&c, &a)), "E720");
    assert_eq!((r.writes(), r.base_gain()), (4, json!(2.0)));
    // Neither the same id nor a new id may write now.
    assert_eq!(code(r.apply_as(&c, &a)), "E720");
    assert_eq!(code(r.apply(&c)), "E720");
    assert_eq!(r.writes(), 4);
    r.reopen();
    let mut client = r.client();
    let got = ok(recover(&mut client, r.store(), target()));
    assert_eq!((got[0].status.as_str(), got[0].phase.as_str()), ("applied", "confirmed"));
    assert_eq!((r.writes(), r.base_gain()), (4, json!(3.0)));
    assert!(r.change(&stage(3.0)).plan.operations.is_empty());
}

#[test]
fn a_request_that_never_arrived_is_proven_not_applied() {
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    r.fault(Fault::LoseRequest);
    assert_eq!(code(r.apply(&c)), "E720");
    let mut client = r.client();
    assert_eq!(ok(recover(&mut client, r.store(), target()))[0].phase, "not_applied");
    ok(r.apply(&c));
    assert_eq!(r.writes(), 4);
}

#[test]
fn f22_replay_returns_the_receipt_without_writes() {
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    let a = r.approval(&c);
    let first = ok(r.apply_as(&c, &a));
    // The base revision of the plan is stale by now. The journal answers first.
    r.reopen();
    let again = ok(r.apply_as(&c, &a));
    assert!(again.replayed && again.operations == 0);
    assert_eq!(first.host_receipt, again.host_receipt);
    assert_eq!(r.writes(), 4);
}

#[test]
fn f23_reused_id_with_another_plan() {
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    let a = r.approval(&c);
    ok(r.apply_as(&c, &a));
    let c2 = r.change(&stage(4.0));
    let a2 = Approval { plan_hash: c2.plan_hash.clone(), revision: None, ..a };
    assert_eq!(code(r.apply_as(&c2, &a2)), "E711");
    assert_eq!(r.writes(), 4);
}

#[test]
fn f24_substituted_object_is_not_written() {
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    r.host.borrow_mut().substitute("scale1").unwrap();
    assert_eq!(code(r.apply(&c)), "E712");
    // A new plan sees the substitution as well.
    assert_eq!(code(r.try_change(&stage(3.0))), "E712");
    assert_eq!((r.writes(), r.gain()), (3, json!(2.0)));
}

#[test]
fn f26_partial_batch_and_read_back_mismatch() {
    let two = |r: &mut Rig| {
        let mut g = stage(3.0);
        g.nodes[0].params.insert("const0value".into(), tdl::graph::Driver::Constant { value: json!(0.5) });
        r.change(&g)
    };
    for f in [
        Fault::StopAfter { count: 1 },
        Fault::Normalize { object: "scale1".into(), param: "gain".into(), value: json!(2.9) },
        Fault::ShortReceipt,
    ] {
        let mut r = Rig::ready();
        let c = two(&mut r);
        assert_eq!(c.plan.operations.len(), 2);
        let base = r.store().base.clone();
        r.fault(f.clone());
        let a = r.approval(&c);
        assert_eq!(code(r.apply_as(&c, &a)), "E721", "{f:?}");
        assert!(r.writes() > 3);
        assert_eq!(r.store().base, base, "{f:?}");
        r.reopen();
        assert_eq!(r.store().base, base);
        assert_eq!(code(r.apply_as(&c, &a)), "E720");
    }
}

#[test]
fn f27_stale_session_and_unconfirmed_owner() {
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    r.host.borrow_mut().restart(false);
    assert_eq!(code(r.apply(&c)), "E712");
    for owner in [None, Some("someone else".to_string())] {
        let mut r = Rig::ready();
        let c = r.change(&stage(3.0));
        r.host.borrow_mut().state.snapshot.objects[1].owner = owner;
        assert_eq!(code(r.apply(&c)), "E712");
        assert_eq!(r.writes(), 3);
    }
    // The root itself must belong to the project before anything is created in it.
    let mut r = Rig::new();
    r.host.borrow_mut().state.snapshot.root_object.as_mut().unwrap().owner = None;
    let c = r.change(&stage(2.0));
    assert_eq!(code(r.apply(&c)), "E712");
    assert_eq!(r.writes(), 0);
}

#[test]
fn f36_occupied_root_is_not_imported_into() {
    let mut r = Rig::new();
    let mine = json!({"name": "mine", "class": "nullCHOP", "handle": "u1"});
    r.host.borrow_mut().state.snapshot.objects.push(serde_json::from_value(mine).unwrap());
    assert_eq!(code(r.try_change(&stage(2.0))), "E731");
    let live = Snapshot::empty(ROOT, PROJECT, "s", "2025.33550");
    let p = plan_change(&stage(2.0), None, &live, &Default::default(), &Default::default(), &BTreeSet::new(), target())
        .unwrap()
        .change
        .unwrap()
        .plan;
    assert_eq!(code(tdl::client::embody_calls(&p, &r.live(), "x", target())), "E731");
    let calls = ok(tdl::client::embody_calls(&p, &live, "tdl-spec/0.2", target()));
    assert_eq!(calls, vec![serde_json::from_str::<Value>(&read("tests/fixtures/create.mcp.json")).unwrap()]);
}

#[test]
fn single_edit_maps_to_the_reviewed_embody_call() {
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    let calls = ok(tdl::client::embody_calls(&c.plan, &r.live(), "x", target()));
    assert_eq!(calls, vec![serde_json::from_str::<Value>(&read("tests/fixtures/gain.mcp.json")).unwrap()]);
}

#[test]
fn f37_no_write_without_host_guarantees() {
    for missing in ["object_identity", "conditional_write", "status"] {
        let mut r = Rig::ready();
        let c = r.change(&stage(3.0));
        r.host.borrow_mut().state.denied_capabilities.push(missing.into());
        assert_eq!(code(r.apply(&c)), "E702", "{missing}");
        assert_eq!(r.writes(), 3);
    }
    // A claim without the tool behind it does not count.
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    r.host.borrow_mut().state.disabled_tools.push("tdl_sim_status".into());
    assert_eq!(code(r.apply(&c)), "E702");
    // The Embody profile can read. Nothing it returns allows a write.
    let mut e = ok(r.connect("embody"));
    assert_eq!(e.info.capabilities, Default::default());
    let live = ok(e.snapshot(PROJECT, ROOT, target()));
    assert!(live.synthetic_identity && live.objects.len() == 3 && live.objects.iter().all(|o| o.handle.is_none()));
    let preview = plan_change(&stage(3.0), None, &live, &Default::default(), &Default::default(), &BTreeSet::new(), target())
        .unwrap()
        .change
        .unwrap();
    assert_eq!(preview.plan.operations.len(), 1);
    let a = r.approval(&preview);
    assert_eq!(code(apply(&mut e, r.store(), &preview, &a, target())), "E712");
    assert_eq!(r.writes(), 3);
}

#[test]
fn f38_ambiguous_timeout_stays_unknown() {
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    r.fault(Fault::LoseReply);
    assert_eq!(code(r.apply(&c)), "E720");
    // The host restarts and forgets. The status cannot be known and handles changed.
    r.host.borrow_mut().restart(true);
    r.reopen();
    let mut client = r.client();
    let got = ok(recover(&mut client, r.store(), target()));
    assert_eq!((got[0].status.as_str(), got[0].phase.as_str()), ("unavailable", "unknown"));
    assert_eq!((r.writes(), r.base_gain()), (4, json!(2.0)));
    assert_eq!(code(r.apply(&c)), "E720");
    // A person may give up on the answer. The base still does not move by itself.
    let key = r.store().journal.open_requests().remove(0);
    ok(r.store().journal.dismiss(&key, "checked by hand"));
    assert_eq!(r.base_gain(), json!(2.0));
    assert_eq!(code(r.try_change(&stage(3.0))), "E712");
    let live = r.live();
    let moved = ok(r.store().base.clone().unwrap().rebind(&live));
    ok(r.store().save_base(moved));
    assert!(r.change(&stage(3.0)).plan.operations.is_empty());
    assert_eq!(r.writes(), 4);
}

#[test]
fn unusable_replies_are_unknown_not_success() {
    for f in [Fault::Garbage, Fault::WrongId, Fault::ToolError] {
        let mut r = Rig::ready();
        let c = r.change(&stage(3.0));
        r.fault(f.clone());
        assert_eq!(code(r.apply(&c)), "E720", "{f:?}");
        assert_eq!(r.base_gain(), json!(2.0));
        let mut client = r.client();
        let want = if f == Fault::ToolError { "not_applied" } else { "confirmed" };
        assert_eq!(ok(recover(&mut client, r.store(), target()))[0].phase, want, "{f:?}");
    }
}

#[test]
fn status_loss_still_allows_confirmation_by_a_matching_snapshot() {
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    r.fault(Fault::LoseReply);
    assert_eq!(code(r.apply(&c)), "E720");
    r.fault(Fault::NoStatus);
    let mut client = r.client();
    let got = ok(recover(&mut client, r.store(), target()));
    assert_eq!((got[0].status.as_str(), got[0].phase.as_str()), ("unavailable", "confirmed"));
}

#[test]
fn partial_snapshots_do_not_allow_writes() {
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    r.fault(Fault::Hide { object: "result1".into() });
    assert!(["E702", "E710"].contains(&code(r.apply(&c)).as_str()));
    r.fault(Fault::Hide { object: "result1".into() });
    assert_eq!(code(r.try_change(&stage(3.0))), "E702");
    assert_eq!(r.writes(), 3);
}

#[test]
fn approval_covers_one_exact_plan() {
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    let a = r.approval(&c);
    assert_eq!(code(r.apply_as(&c, &Approval { mutations: false, ..copy(&a) })), "E703");
    assert_eq!(code(r.apply_as(&c, &Approval { plan_hash: "0".into(), ..copy(&a) })), "E710");
    assert_eq!(code(r.apply_as(&c, &Approval { revision: Some("0".into()), ..copy(&a) })), "E710");
    assert_eq!(code(r.apply_as(&c, &Approval { root: "/other".into(), ..copy(&a) })), "E731");
    assert_eq!(code(r.apply_as(&c, &Approval { policy: "declared".into(), ..copy(&a) })), "E610");
    // Editing the file invalidates it, in the plan as well as in the state that would become the base.
    let mut v = serde_json::to_value(&c).unwrap();
    v["plan"]["operations"][0]["after"] = json!(99.0);
    assert_eq!(code(Change::parse(&v.to_string())), "E710");
    let mut v = serde_json::to_value(&c).unwrap();
    v["author"]["nodes"][1]["params"]["gain"]["value"] = json!(99.0);
    assert_eq!(code(Change::parse(&v.to_string())), "E710");
    assert_eq!(r.writes(), 3);
    ok(r.apply_as(&c, &a));
}

fn copy(a: &Approval) -> Approval {
    Approval {
        plan_hash: a.plan_hash.clone(),
        revision: a.revision.clone(),
        mutations: a.mutations,
        root: a.root.clone(),
        policy: a.policy.clone(),
        request_id: a.request_id.clone(),
    }
}

#[test]
fn crash_points_never_lose_or_repeat_a_write() {
    // Cut the journal after every record of a successful request and recover from there.
    let mut r = Rig::ready();
    let c = r.change(&stage(3.0));
    let dir = r.dir.path().join("session");
    let (journal, base) = (std::fs::read(dir.join("journal.jsonl")).unwrap(), std::fs::read(dir.join("base.json")).unwrap());
    let a = r.approval(&c);
    ok(r.apply_as(&c, &a));
    let full = std::fs::read(dir.join("journal.jsonl")).unwrap();
    let cuts: Vec<usize> = (journal.len()..=full.len()).filter(|i| *i == journal.len() || full[i - 1] == b'\n' || i % 97 == 0).collect();
    for cut in cuts {
        r.store = None;
        std::fs::write(dir.join("journal.jsonl"), &full[..cut]).unwrap();
        std::fs::write(dir.join("base.json"), &base).unwrap();
        r.reopen();
        let mut client = r.client();
        let key = r.store().journal.items.keys().find(|k| k.request_id == a.request_id).cloned();
        let sent = key.as_ref().is_some_and(|k| r.store().journal.items[k].entry.phase != Phase::Prepared);
        ok(recover(&mut client, r.store(), target()));
        if sent && r.store().journal.items[key.as_ref().unwrap()].entry.phase == Phase::Confirmed && cut < full.len() {
            assert_eq!(r.base_gain(), json!(3.0), "cut at {cut}");
        }
        let _ = r.apply_as(&c, &a);
        assert_eq!(r.writes(), 4, "cut at {cut}");
    }
}

#[test]
fn damaged_journal_and_second_process_are_refused() {
    let mut r = Rig::ready();
    let dir = r.dir.path().join("session");
    assert_eq!(code(Store::open(&dir)), "E801");
    r.store = None;
    let path = dir.join("journal.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replacen("send", "sent", 1)).unwrap();
    assert_eq!(code(Store::open(&dir)), "E801");
    std::fs::write(&path, format!("{text}{{\"sum\": \"torn")).unwrap();
    ok(Store::open(&dir));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
}

#[test]
fn http_transport_reads_json_and_event_streams() {
    for sse in [false, true] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let t = std::thread::spawn(move || {
            let target = Rc::new(
                Target::load(&root().join("schemas/td-2025.33550-windows.json"), &root().join("schemas/adapters/stage-a.json")).unwrap(),
            );
            let mut h = Host::new(ROOT, PROJECT, "2025.33550", target);
            h.serve_http(&listener, sse, Some(6)).unwrap();
        });
        let http = ok(Http::new(&url, Some("secret".into()), Duration::from_secs(20)));
        let mut c = ok(Client::connect(ok(Mcp::connect(Box::new(http))), ok(Profile::named("simulated"))));
        assert!(ok(c.snapshot(PROJECT, ROOT, target())).objects.is_empty());
        t.join().unwrap();
    }
    for bad in ["https://127.0.0.1/", "http://example.com/", "http://8.8.8.8:9980/mcp", "http://127.0.0.1:1/a\r\nX: y"] {
        assert_eq!(code(Http::new(bad, None, Duration::from_secs(1))), "E801", "{bad}");
    }
}

/// Answers from a fixed list.
struct Script(Vec<Result<Value, Lost>>);

impl Transport for Script {
    fn exchange(&mut self, m: &Value, wants: Option<u64>) -> Result<Vec<Value>, Lost> {
        if wants.is_none() {
            return Ok(vec![]);
        }
        let mut v = if self.0.is_empty() { return Err(Lost("end".into())) } else { self.0.remove(0)? };
        if v["id"] == "same" {
            v["id"] = m["id"].clone();
        }
        Ok(vec![v])
    }
}

#[test]
fn malformed_servers_are_rejected() {
    let good = json!({"jsonrpc": "2.0", "id": "same", "result": {"protocolVersion": "2025-06-18", "serverInfo": {}}});
    let list = |r: Value| json!({"jsonrpc": "2.0", "id": "same", "result": r});
    let cases: Vec<(Vec<Value>, &str)> = vec![
        (vec![], "E701"),
        (vec![json!({"jsonrpc": "1.0", "id": "same", "result": {}})], "E701"),
        (vec![json!({"jsonrpc": "2.0", "id": 77, "result": {}})], "E701"),
        (vec![json!({"jsonrpc": "2.0", "id": "same", "result": {}, "error": {}})], "E701"),
        (vec![json!({"jsonrpc": "2.0", "id": "same", "error": {"code": 1, "message": "no"}})], "E701"),
        (vec![json!({"jsonrpc": "2.0", "id": "same", "result": {"protocolVersion": "1999-01-01"}})], "E702"),
        (vec![good.clone(), list(json!({}))], "E701"),
        (vec![good.clone(), list(json!({"tools": [{"name": "a"}, {"name": "a"}]}))], "E701"),
        (vec![good.clone(), list(json!({"tools": [{}]}))], "E701"),
    ];
    for (replies, want) in cases {
        let t = format!("{replies:?}");
        assert_eq!(code(Mcp::connect(Box::new(Script(replies.into_iter().map(Ok).collect())))), want, "{t}");
    }
    let m = ok(Mcp::connect(Box::new(Script(vec![Ok(good), Ok(list(json!({"tools": []})))]))));
    assert_eq!(code(Client::connect(m, ok(Profile::named("simulated")))), "E702");
}

#[test]
fn host_state_survives_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path: PathBuf = dir.path().join("host.json");
    let h = Host::new(ROOT, PROJECT, "2025.33550", shared()).persist_to(path.clone());
    h.save().unwrap();
    let again = Host::open(path, shared()).unwrap();
    assert_eq!(h.state.snapshot, again.state.snapshot);
}
