//! Networks in which people work beside the program: what flows from ours to theirs and back, by wires, parameters and code.
use crate::common::*;
use proptest::prelude::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdl::graph::Graph;
use tdl::lower::Level;
use tdl::snapshot::Object;
use tdl::sync::Merged;

fn build(body: &str) -> Graph {
    ok(native_with(&format!("(module t)\n(defpatch main [] {body})"), Level::Open, &[], BTreeMap::new())).graph
}

fn theirs(name: &str, class: &str, inputs: &[&str], params: Value) -> Object {
    Object {
        name: name.into(),
        class: class.into(),
        handle: Some(format!("hand-{name}")),
        inputs: inputs.iter().map(|n| json!({"src": n, "out": 0})).collect(),
        params: serde_json::from_value(params).unwrap(),
        defaults_observed: true,
        consumers: Some(vec![]),
        ..Object::default()
    }
}

fn expression(text: &str) -> Value {
    json!({"mode": "expression", "expr": text})
}

fn constant(v: &str) -> Value {
    json!({"mode": "constant", "value": v})
}

/// Something of ours that reads `mine` by a wire, and gives it to `out`.
const CHOPS: &str =
    r#"(let [a (td/mathCHOP :id "a" :inputs [(external "mine" CHOP)]) out (td/nullCHOP :id "out" :inputs [a])] (outputs :out out))"#;
const TOPS: &str =
    r#"(let [a (td/levelTOP :id "a" :inputs [(external "mine" TOP)]) out (td/nullTOP :id "out" :inputs [a])] (outputs :out out))"#;
/// Only a parameter of ours reads `mine`.
const GAIN: &str = r#"(let [a (td/constantCHOP :id "a") out (td/mathCHOP :id "out" :inputs [a] :gain (channel (external "mine" CHOP) 0))] (outputs :out out))"#;

/// The network after the program was sent, with these operators of people in it.
fn network(body: &str, others: Vec<Object>) -> (World, Graph) {
    let g = build(body);
    let mut w = World::new(&g);
    w.live.objects.extend(others);
    (w, g)
}

/// The way of the loop that stops the plan, or nothing. Whatever happens, nobody touches what belongs to others.
#[track_caller]
fn stops(w: &mut World, g: &Graph) -> Option<String> {
    let m = w.merge(g, &Default::default());
    if let Some(c) = m.conflicts.first() {
        assert_eq!((m.conflicts.len(), c.code.as_str(), c.reason.as_str()), (1, "E510", "invalid_result"), "{:?}", m.conflicts);
        return Some(c.source.as_str().unwrap().split_once("cycle: ").expect("a cycle").1.to_string());
    }
    let before = w.live.clone();
    assert!(ok(w.sync(g, &Default::default())).operations.is_empty());
    assert_eq!(w.live, before);
    None
}

fn loops(m: &Merged) -> Vec<&String> {
    m.notes.iter().filter(|n| n.contains("cannot be excluded")).collect()
}

#[test]
fn a_certain_loop_through_an_operator_of_a_person_stops_the_plan() {
    let through_out = "main/a -> main/out -> external:mine";
    for (what, body, mine, way) in [
        ("a wire", CHOPS, theirs("mine", "lagCHOP", &["out"], json!({})), through_out),
        ("a channel", CHOPS, theirs("mine", "lagCHOP", &[], json!({"lag1": expression("op('out')[0]")})), ".lag1"),
        ("arithmetic", CHOPS, theirs("mine", "lagCHOP", &[], json!({"lag1": expression("(op('out')['x'] * 2.0)")})), ".lag1"),
        ("an export", CHOPS, theirs("mine", "lagCHOP", &[], json!({"lag1": {"mode": "export", "source": "out", "channel": 0}})), ".lag1"),
        ("a reference", TOPS, theirs("mine", "selectTOP", &[], json!({"top": constant("out")})), ".top"),
        ("a parameter", GAIN, theirs("mine", "lagCHOP", &[], json!({"lag1": expression("op('out').par.gain")})), "main/out.gain"),
        ("a bind", GAIN, theirs("mine", "lagCHOP", &[], json!({"lag1": {"mode": "bind", "expr": "op('out').par.gain"}})), "main/out.gain"),
    ] {
        let (mut w, g) = network(body, vec![mine]);
        let said = stops(&mut w, &g).unwrap_or_else(|| panic!("{what} is not seen"));
        assert!(said.contains(way) && said.contains("external:mine"), "{what}: {said}");
        // The program did nothing wrong and holds no manual value, so the message names what is not its own.
        let c = &w.merge(&g, &Default::default()).conflicts[0];
        assert_eq!(c.live["closes"], json!(["mine"]), "{what}");
        assert!(c.help().unwrap().contains("does not manage mine"), "{what}");
    }
}

#[test]
fn a_loop_goes_through_several_operators_of_people_and_through_components() {
    let far = vec![
        theirs("mine", "nullCHOP", &["between"], json!({})),
        theirs("between", "lagCHOP", &[], json!({"lag1": expression("op('last')[0]")})),
        theirs("last", "mathCHOP", &["out"], json!({})),
    ];
    let (mut w, g) = network(CHOPS, far);
    let way = stops(&mut w, &g).unwrap();
    assert!(["external:mine", "external:between.lag1", "external:last", "main/out"].iter().all(|x| way.contains(x)), "{way}");
    // Paths start where the operator stands, in a component of the program as well.
    let inside = r#"(let [box (component :id "box" (let [n (td/nullCHOP :id "n" :inputs [(external "box/mine" CHOP)])] n)) out (td/nullCHOP :id "out" :inputs [box])] (outputs :out out))"#;
    for (path, closed) in [("n", true), ("../out", true), ("/project1/tdl_sandbox/out", true), ("../n", false)] {
        let mine = theirs("box/mine", "lagCHOP", &[], json!({"lag1": expression(&format!("op('{path}')[0]"))}));
        let (mut w, g) = network(inside, vec![mine]);
        assert_eq!(g.root, "/project1/tdl_sandbox");
        assert_eq!(stops(&mut w, &g).is_some(), closed, "{path}");
    }
}

#[test]
fn valid_ways_back_stay_valid() {
    for (what, body, mine) in [
        ("a wire that waits", CHOPS, theirs("mine", "feedbackCHOP", &["out"], json!({}))),
        ("a reference that waits", TOPS, theirs("mine", "feedbackTOP", &[], json!({"top": constant("out")}))),
        // `gain` has a number here, so nothing has to be computed for it.
        ("a parameter that nothing drives", CHOPS, theirs("mine", "lagCHOP", &[], json!({"lag1": expression("op('a').par.gain")}))),
        // The value of `gain` comes from `mine`, but `mine` reads another parameter.
        ("another parameter", GAIN, theirs("mine", "lagCHOP", &[], json!({"lag1": expression("op('out').par.postoff")}))),
        ("something else of ours", GAIN, theirs("mine", "lagCHOP", &["a"], json!({"lag1": expression("op('a')[0]")}))),
        ("a number and the time", CHOPS, theirs("mine", "lagCHOP", &[], json!({"lag1": expression("math.sin(absTime.seconds * 2)")}))),
    ] {
        let (mut w, g) = network(body, vec![mine]);
        assert_eq!(stops(&mut w, &g), None, "{what}");
        let m = w.merge(&g, &Default::default());
        assert!(loops(&m).is_empty(), "{what}: {:?}", m.notes);
    }
}

#[test]
fn what_is_not_certain_is_said_and_stops_nothing() {
    let used = |mut o: Object, by: &str, w: &mut World| {
        w.object("main/out").consumers = Some(vec![by.into()]);
        o.consumers = Some(vec![]);
        o
    };
    // Code that is not understood names its operators in plain sight, and an Info CHOP may only look.
    for (what, body, mine, way) in [
        ("other code", CHOPS, theirs("mine", "lagCHOP", &[], json!({"lag1": expression("op('out')[0]*2")})), "external:mine.lag1"),
        ("quotes", CHOPS, theirs("mine", "lagCHOP", &[], json!({"lag1": expression("op(\"out\")[0]")})), "external:mine.lag1"),
        ("a parameter in it", GAIN, theirs("mine", "lagCHOP", &[], json!({"lag1": expression("op('out').par.gain*2")})), "main/out.gain"),
        ("a look", CHOPS, theirs("mine", "infoCHOP", &[], json!({"op": constant("out")})), "external:mine.op"),
    ] {
        let (mut w, g) = network(body, vec![mine]);
        assert_eq!(stops(&mut w, &g), None, "{what}");
        let m = w.merge(&g, &Default::default());
        assert!(loops(&m).len() == 1 && loops(&m)[0].contains(way), "{what}: {:?}", m.notes);
    }
    // The host tells who uses ours, also from inside of a component and from outside of the program.
    for (mine, by) in [("mine", "/project1/tdl_sandbox/mine"), ("mine", "/project1/tdl_sandbox/mine/deep/script")] {
        let (mut w, g) = network(CHOPS, vec![]);
        let o = used(theirs(mine, "baseCOMP", &[], json!({})), by, &mut w);
        w.live.objects.push(o);
        assert_eq!(stops(&mut w, &g), None);
        let m = w.merge(&g, &Default::default());
        assert!(loops(&m).len() == 1 && loops(&m)[0].contains("external:mine.contents"), "{by}: {:?}", m.notes);
    }
    // One that waits a frame is used as well, but its parameter says how.
    let (mut w, g) = network(TOPS, vec![]);
    let o = used(theirs("mine", "feedbackTOP", &[], json!({"top": constant("out")})), "/project1/tdl_sandbox/mine", &mut w);
    w.live.objects.push(o);
    assert!(loops(&w.merge(&g, &Default::default())).is_empty());
}

#[test]
fn code_that_may_reach_anything_is_named() {
    for text in ["op(me.fetch('x'))[0]", "op('a' + str(me.digits))[0]", "mod.tools.value()", "me.inputs[0][0]"] {
        let (mut w, g) = network(CHOPS, vec![theirs("mine", "lagCHOP", &[], json!({"lag1": expression(text)}))]);
        assert_eq!(stops(&mut w, &g), None, "{text}");
        let m = w.merge(&g, &Default::default());
        assert!(loops(&m).len() == 1 && loops(&m)[0].contains("read by mine.lag1"), "{text}: {:?}", m.notes);
    }
    // A form that this version does not know.
    let (w, g) = network(CHOPS, vec![theirs("mine", "lagCHOP", &[], json!({"lag1": {"mode": "unknown", "text": "x"}}))]);
    assert_eq!(loops(&w.merge(&g, &Default::default())).len(), 1);
    // In a project too large to search nobody knows who uses ours.
    let (mut w, g) = network(CHOPS, vec![theirs("mine", "constantCHOP", &[], json!({}))]);
    assert!(loops(&w.merge(&g, &Default::default())).is_empty());
    w.object("main/out").consumers = None;
    assert_eq!(loops(&w.merge(&g, &Default::default())).len(), 1);
    // What nothing of ours reads is nobody's business here.
    let (w, g) = network(
        CHOPS.replace("(external \"mine\" CHOP)", "(td/constantCHOP :id \"s\")").as_str(),
        vec![theirs("mine", "lagCHOP", &["out"], json!({"lag1": expression("mod.x()")}))],
    );
    assert!(loops(&w.merge(&g, &Default::default())).is_empty());
}

/// Nothing else in the network gives a reason to look: the only thing to say is what nobody knows.
#[test]
fn an_unknown_read_is_said_also_when_it_is_the_only_finding() {
    let body = r#"(let [a (td/constantCHOP :id "a" :const0value (keep-observed))] (outputs :a a))"#;
    let (mut w, g) = network(body, vec![]);
    w.object("main/a").params.insert("const0value".into(), json!({"mode": "future", "of": "a later build"}));
    let m = w.merge(&g, &Default::default());
    assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
    assert!(
        m.notes.iter().any(|n| n.contains("nobody can tell everything that is read by") && n.contains("a.const0value")),
        "{:?}",
        m.notes
    );
}

#[test]
fn values_of_people_on_our_operators_count() {
    let body = r#"(let [a (td/mathCHOP :id "a" :inputs [(td/constantCHOP :id "s")] :gain 2.0) out (td/nullCHOP :id "out" :inputs [a])] (outputs :out out))"#;
    let with = |param: &str, inputs: &[&str]| {
        let (mut w, g) = network(body, vec![theirs("mine", "lagCHOP", inputs, json!({}))]);
        w.object("main/a").params.insert(param.into(), expression("op('mine')[0]"));
        w.merge(&g, &Default::default())
    };
    // In place of a value of the program, which can have it back.
    let m = with("gain", &["out"]);
    let c = &m.conflicts[0];
    assert!(c.source.as_str().unwrap().contains("main/a.gain"), "{:?}", c.source);
    assert!(c.live["closes"].as_array().unwrap().contains(&json!("main/a.gain")), "{:?}", c.live);
    assert!(c.help().unwrap().contains("tdl sync release main/a par.gain"), "{:?}", c.help());
    // What the program leaves to a person stays, whatever it leads to.
    let m = with("postoff", &["out"]);
    assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
    assert!(loops(&m).len() == 1 && loops(&m)[0].contains("main/a.postoff"), "{:?}", m.notes);
    // Nothing comes back.
    for param in ["gain", "postoff"] {
        let m = with(param, &[]);
        assert!(m.conflicts.is_empty() && loops(&m).is_empty(), "{param}: {:?}", m.notes);
    }
}

#[test]
fn a_loop_that_only_people_made_is_theirs() {
    let others = vec![
        theirs("mine", "mathCHOP", &["x"], json!({})),
        theirs("x", "mathCHOP", &["y"], json!({})),
        theirs("y", "mathCHOP", &["x"], json!({})),
    ];
    let (mut w, g) = network(CHOPS, others.clone());
    assert_eq!(stops(&mut w, &g), None);
    // It hides none that leads through the program, even if that is longer.
    let mut more = others;
    more[2].inputs.push(json!({"src": "out", "out": 0}));
    let (mut w, g) = network(CHOPS, more);
    let way = stops(&mut w, &g).unwrap();
    assert!(["main/a", "main/out", "external:y", "external:x", "external:mine"].iter().all(|x| way.contains(x)), "{way}");
}

/// One operator of a random network: whether it is ours, whether its wire waits a frame, whom the wire and the parameter `gain` read, and whether
/// the parameter reads only the same parameter of the other one.
type Row = (bool, bool, Option<usize>, Option<(usize, bool)>);

/// Whether a value depends on itself on a way through one of ours, found by following every dependency. The parameter of `i` is `i + n`.
fn closed(rows: &[Row]) -> bool {
    let n = rows.len();
    let mut needs = vec![vec![false; 2 * n]; 2 * n];
    for (i, (_, waits, wire, param)) in rows.iter().enumerate() {
        if let Some(j) = wire {
            needs[i][*j] = !waits;
        }
        if let Some((j, only)) = param.filter(|_| !waits) {
            needs[i][i + n] = true;
            // Nothing has to be done for a parameter that is a number.
            if !only || rows[j].3.is_some() && !rows[j].1 {
                needs[i + n][if only { j + n } else { j }] = true;
            }
        }
    }
    for k in 0..2 * n {
        for a in 0..2 * n {
            for b in 0..2 * n {
                needs[a][b] |= needs[a][k] && needs[k][b];
            }
        }
    }
    (0..2 * n).any(|x| rows[x % n].0 && needs[x][x])
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]
    /// Nothing is missed and nothing is made up, wherever the border between the program and people runs.
    #[test]
    fn loops_across_the_border_are_found_exactly(
        rows in prop::collection::vec((any::<bool>(), prop::bool::weighted(0.2), prop::option::weighted(0.7, 0..6usize), prop::option::weighted(0.5, (0..6usize, any::<bool>()))), 6)
    ) {
        // Ours read ours only in the order of the source; everything else is free.
        let fits = |i: usize, j: &usize| !rows[i].0 || !rows[*j].0 || *j < i;
        let rows: Vec<Row> = rows.iter().enumerate().map(|(i, r)| (r.0, r.1, r.2.filter(|j| fits(i, j)), r.3.filter(|p| fits(i, &p.0)))).collect();
        prop_assume!(rows.iter().any(|r| r.0));
        let class = |i: usize| if rows[i].1 { "feedbackCHOP" } else { "mathCHOP" };
        let named = |j: usize| if rows[j].0 { format!("n{j}") } else { format!("(external \"n{j}\" td/{})", class(j)) };
        // `feedbackCHOP` has no `gain`, so one that waits has no parameter to read.
        let read = |i: usize| rows[i].3.filter(|(j, only)| !(rows[i].1 || *only && rows[*j].1));
        let (mut ours, mut others, mut outs) = (vec![], vec![], vec![]);
        for (i, r) in rows.iter().enumerate() {
            if r.0 {
                let wire = r.2.map_or("start".into(), named);
                let lag = read(i).map_or(String::new(), |(j, only)| {
                    format!(" :gain (td-expr F32 :reads {{:x (ref {})}} :body {})", named(j), if only { "(param :x :gain)" } else { "(channel :x 0)" })
                });
                ours.push(format!("n{i} (td/{} :id \"n{i}\" :inputs [{wire}]{lag})", class(i)));
                outs.push(format!(":n{i} n{i}"));
            } else {
                let lag = read(i).map(|(j, only)| expression(&if only { format!("op('n{j}').par.gain") } else { format!("op('n{j}')[0]") }));
                let wire = r.2.map(|j| format!("n{j}"));
                others.push(theirs(&format!("n{i}"), class(i), &wire.iter().map(String::as_str).collect::<Vec<_>>(), lag.map_or(json!({}), |l| json!({"gain": l}))));
            }
        }
        let rows: Vec<Row> = rows.iter().enumerate().map(|(i, r)| (r.0, r.1, r.2, read(i))).collect();
        let (w, g) = network(&format!("(let [start (td/constantCHOP :id \"start\") {}] (outputs {}))", ours.join(" "), outs.join(" ")), others);
        let m = w.merge(&g, &Default::default());
        prop_assert_eq!(!m.conflicts.is_empty(), closed(&rows), "{:?}\n{:?}", rows, m.conflicts);
        prop_assert!(m.conflicts.iter().all(|c| c.reason == "invalid_result"), "{:?}", m.conflicts);
        prop_assert!(loops(&m).is_empty(), "{:?}", m.notes);
    }
}
