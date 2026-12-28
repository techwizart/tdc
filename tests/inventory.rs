//! The whole operator inventory of the shipped catalogs, class by class: a program made from the declarations alone is parsed, checked, lowered,
//! planned, sent to the simulated host, imported and compiled again. No list of classes and no count stands here; the catalogs decide.
use crate::common::*;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};
use tdl::graph::Graph;
use tdl::lower::Level;
use tdl::optimizer::{OptLevel, Options};
use tdl::resolve::{Contents, Fit};
use tdl::schema::{ParKind, Params, Target};
use tdl::snapshot::Snapshot;

/// Every shipped catalog as the program loads it, but for one thing: the operators that TouchDesigner refuses to make count here as well. A network of an older project may
/// have them, so they have to go out and come back like all others. That no plan makes a new one is the last test in `learned.rs`.
fn targets() -> &'static [Target] {
    static T: OnceLock<Vec<Target>> = OnceLock::new();
    T.get_or_init(load_targets)
}

fn load_targets() -> Vec<Target> {
    let registry = ok(tdl::registry::Registry::open(&root().join("schemas")));
    let load = |p: std::path::PathBuf| ok(registry.target(p.to_str(), None));
    let mut files: Vec<_> = std::fs::read_dir(root().join("schemas")).unwrap().map(|f| f.unwrap().path()).collect();
    let catalog = |n: &str| n.starts_with("td-") && ![".help.json", ".learned.json", ".declared.json"].iter().any(|e| n.ends_with(e));
    files.retain(|p| catalog(p.file_name().unwrap().to_str().unwrap()));
    files.sort();
    let all_can_be_made = |t: Target| {
        let mut c = t.catalog.clone();
        c.classes.values_mut().filter_map(|k| k.observed.as_mut()).for_each(|o| o.refused = false);
        t.with_catalog(c)
    };
    files.into_iter().map(load).map(all_can_be_made).collect()
}

/// A class for operators that stand for a family or a class: the one that brings a value of the family into a network.
fn source<'a>(t: &'a Target, wanted: &'a str) -> &'a str {
    if wanted == "OP" {
        return source(t, "CHOP");
    }
    if let Some(r) = t.adapters.inputs.get(wanted) {
        return &r.class;
    }
    if wanted == "COMP" {
        return &t.adapters.lowering["component"].class;
    }
    if t.catalog.classes.contains_key(wanted) {
        return wanted;
    }
    t.catalog.classes.keys().find(|c| t.catalog.is_a(c, wanted)).unwrap_or_else(|| panic!("nothing is a {wanted}"))
}

/// The value of a number that every reviewed limit of the parameter allows, in whatever mode it holds.
fn within(t: &Target, class: &str, name: &str, x: f64) -> f64 {
    let low = t.settings(class, name).filter_map(|s| s.min).fold(x, f64::max);
    t.settings(class, name).filter_map(|s| s.max).fold(low, f64::min)
}

/// A value of the kind that the parameter takes, and in `before` the operator that it names. Nothing for an event, which is no state.
fn value(t: &Target, class: &str, name: &str, k: &str, before: &mut Vec<String>) -> Option<String> {
    let p = t.catalog.classes[class].params.get(name).unwrap();
    Some(match t.catalog.likely(p).unwrap_or_else(|| t.kind(class, name)) {
        ParKind::Float | ParKind::Unknown => format!("{:?}", within(t, class, name, 0.5)),
        ParKind::Int => (within(t, class, name, 1.0) as i64).to_string(),
        ParKind::Bool => "true".into(),
        ParKind::Str => "\"word\"".into(),
        ParKind::Menu | ParKind::OpenMenu => tdl::syntax::quote(
            p.menu.as_ref().map_or("word", |m| if m.numbers.is_some() { "1" } else { m.values.first().map_or("word", String::as_str) }),
        ),
        ParKind::Pulse => return None,
        ParKind::Ref(w) => {
            before.push(format!("{k} (td/{} :id \"{k}\")", source(t, &w[0])));
            format!("(ref {k})")
        }
    })
}

/// Names of all parameters of a class that a program can set: those of the catalog, which hold the first block of every numbered list, and one
/// more block.
fn settable(t: &Target, class: &str) -> Vec<String> {
    let c = &t.catalog.classes[class];
    let mut names: Vec<String> = c.params.iter().filter(|p| p.1.ty != Params::SEQUENCE).map(|p| p.0.clone()).collect();
    for (s, _) in c.params.iter().filter(|p| p.1.ty == Params::SEQUENCE) {
        let first = format!("{s}0");
        let more: Vec<String> = c.params.keys().filter_map(|k| Some(format!("{s}1{}", k.strip_prefix(&first)?))).collect();
        names.extend(more.into_iter().filter(|k| c.params.block(k).is_some()));
    }
    names
}

/// Bindings for one operator with the id `x`: every wire that the class needs, every parameter, switch and kind of content that it has. `form` is
/// the beginning of its constructor, `end` what follows the options.
fn bindings(t: &Target, class: &str, x: &str, form: &str, end: &str) -> String {
    let c = &t.catalog.classes[class];
    let mut before = vec![];
    let names = settable(t, class);
    let pars: Vec<String> = names
        .iter()
        .enumerate()
        .filter_map(|(i, n)| Some(format!(":{n} {}", value(t, class, n, &format!("{x}_r{i}"), &mut before)?)))
        .collect();
    let mut more = String::new();
    // A component gets its connectors from what stands in it.
    if c.family != "COMP" {
        let least = t.takes(class).map_or(0, |x| x.least);
        let wires: Vec<String> = (0..least).map(|i| format!("{x}_w{i}")).collect();
        before.extend(wires.iter().map(|w| format!("{w} (td/{} :id \"{w}\")", source(t, &c.family))));
        more += &format!(" :inputs [{}]", wires.join(" "));
    }
    if t.stands_under(class, None) == Fit::Yes {
        let above = ["ObjectCOMP", "PanelCOMP"].into_iter().find(|k| t.stands_under(class, Some(k)) == Fit::Yes).unwrap();
        before.push(format!("{x}_up (td/{} :id \"{x}_up\")", source(t, above)));
        more += &format!(" :under (ref {x}_up)");
    }
    match t.text(class) {
        Some(k) if k.table => more += r#" :content [["name" "value"] ["a \"b\"" ""]]"#,
        Some(_) => more += r#" :content "first\nsecond = 'x'\n""#,
        None => {}
    }
    let flags = t.flags().iter().filter(|f| !f.personal && t.has_flag(class, f) == Fit::Yes);
    let flags: Vec<String> = flags.map(|f| format!(":{} {}", f.name, if f.text { "\"#336699\"" } else { "true" })).collect();
    format!(
        "{}\n        {x} ({form} :id \"{x}\"{more} :flags {{{}}} :pars {{{}}}{end})\n        ",
        before.join("\n        "),
        flags.join(" "),
        pars.join(" ")
    )
}

fn operator(t: &Target, class: &str, x: &str) -> String {
    bindings(t, class, x, &format!("td/{class}"), "")
}

fn program(rows: &str, outputs: &str) -> String {
    format!("(module t)\n(defpatch main []\n  (let [{rows}]\n    (outputs {outputs})))\n")
}

fn build(t: &Target, text: &str, level: OptLevel) -> tdl::diag::Res<tdl::compiler::Native> {
    let (libs, assets) = (BTreeMap::new(), BTreeMap::new());
    let policy = tdl::lower::Policy { level: Level::Open, rules: vec![], assets: &assets };
    let budget = tdl::expand::Budget { steps: 100_000_000, nodes: 10_000_000, ..Default::default() };
    tdl::compiler::Job { file: "test.tdl", text, sources: &libs, patch: "main", target: t, budget, strict: false }.native_with(
        &policy,
        ROOT,
        &Options { level, ..Options::default() },
    )
}

/// Fields that the source leaves as they are, because TouchDesigner would load a file that nobody checked.
fn without_files(t: &Target, g: &Graph) -> BTreeMap<String, tdl::snapshot::Object> {
    let mut all = network(g);
    all.values_mut().for_each(|o| o.params.retain(|k, _| !t.loads(&o.class, k)));
    all
}

/// The way of one program there and back, at one level. What is wrong, with the step that said it.
fn round(t: &Target, text: &str, level: OptLevel) -> Result<(), String> {
    let say = |at: &'static str| move |d: Box<tdl::diag::Diagnostic>| format!("{at}: {} {}", d.code, d.message);
    let g = build(t, text, level).map_err(say("compile"))?.graph;
    let empty = Snapshot::empty(ROOT, "p1", "s1", &t.catalog.build);
    let none = BTreeSet::new();
    let ask = |live: &Snapshot, approvals: &BTreeSet<String>| {
        tdl::plan::build(&tdl::plan::Request { graph: &g, live, target: t, deletes: &none, approvals })
    };
    let first = ask(&empty, &none).map_err(say("plan"))?;
    let p = ask(&empty, &first.approvals_required).map_err(say("plan"))?;
    let live = tdl::plan::apply_model(&empty, &p, t, &mut 0).map_err(say("apply"))?;
    let bad = p.verify(&live, t);
    if !bad.is_empty() {
        return Err(format!("verify: {bad:?}"));
    }
    again(t, &g, &live, level)
}

/// Imports what stands there and compiles that to the same network.
fn again(t: &Target, g: &Graph, live: &Snapshot, level: OptLevel) -> Result<(), String> {
    let i = tdl::import::import_for(live, "imported", "main", t, Level::Open, &Default::default()).map_err(|d| format!("import: {d}"))?;
    let back = build(t, &i.source, level).map_err(|d| format!("compile again: {d}"))?.graph;
    let (a, b) = (without_files(t, g), without_files(t, &back));
    let differ: Vec<&String> = a.keys().chain(b.keys()).filter(|k| a.get(*k) != b.get(*k)).collect();
    if differ.is_empty() { Ok(()) } else { Err(format!("round trip: {differ:?}: {:#?}\n{}", i.report, i.source)) }
}

/// Does the work for all these classes of a catalog, for a part of them in each thread.
fn in_parts(classes: &[&String], size: usize, work: impl Fn(&[&String]) + Sync) {
    std::thread::scope(|s| classes.chunks(size).for_each(|part| drop(s.spawn(|| work(part)))));
}

/// The way of a program for each of these classes, at every level. Fails with every class that went wrong, by reason.
#[track_caller]
fn rounds(t: &Target, classes: &[&String], text: impl Fn(&str) -> String + Sync) {
    let bad: Mutex<BTreeMap<String, Vec<String>>> = Mutex::default();
    in_parts(classes, 25, |part| {
        for class in part {
            let text = text(class);
            for level in [OptLevel::O0, OptLevel::O1] {
                if let Err(e) = round(t, &text, level) {
                    bad.lock().unwrap().entry(e).or_default().push(format!("{class} {level:?}"));
                }
            }
        }
    });
    let bad = bad.into_inner().unwrap();
    let rows: Vec<String> = bad.iter().map(|(why, who)| format!("{} x {why:.400}: {:?}", who.len(), &who[..who.len().min(5)])).collect();
    assert!(rows.is_empty(), "{}\n{}", t.catalog.target(), rows.join("\n"));
}

#[test]
fn every_operator_of_the_catalogs_goes_out_and_comes_back() {
    for t in targets() {
        let classes: Vec<&String> = t.catalog.classes.keys().collect();
        rounds(t, &classes, |class| program(&operator(t, class, "x"), ":x x"));
    }
}

#[test]
fn every_component_that_a_program_may_fill_holds_a_network() {
    for t in targets() {
        let own = |class: &str| t.contents(class).is_some_and(|k| k.contents == Contents::Own);
        let classes: Vec<&String> = t.catalog.classes.iter().filter(|c| c.1.family == "COMP" && !own(c.0)).map(|c| c.0).collect();
        assert!(!classes.is_empty());
        rounds(t, &classes, |class| {
            // What stands in it reads an operator outside, and one outside reads what it gives.
            let class_of = source(t, "TOP");
            let body = format!(" (td/{class_of} :id \"inner\" :inputs [out])");
            let rows = bindings(t, class, "x", &format!("component :class {class}"), &body);
            program(&format!("out (td/{class_of} :id \"out\") {rows} after (td/{class_of} :id \"after\" :inputs [x])"), ":x after")
        });
    }
}

/// All classes in a few programs, through the protocol, the journal and the checks of the simulated host.
#[test]
fn the_simulated_host_takes_every_operator() {
    for t in targets() {
        // A copy keeps a fingerprint that is known.
        t.fingerprint();
        let classes: Vec<&String> = t.catalog.classes.keys().collect();
        in_parts(&classes, 100, |part| {
            let t = Rc::new(t.clone());
            let rows: String = part.iter().enumerate().map(|(i, c)| operator(&t, c, &format!("x{i}"))).collect();
            let g = ok(build(&t, &program(&rows, ":x x0"), OptLevel::O0)).graph;
            let host = Rc::new(RefCell::new(tdl::mock::Host::new(ROOT, "p1", &t.catalog.build, t.clone())));
            let dir = tempfile::tempdir().unwrap();
            let mut store = ok(tdl::client::Store::open(&dir.path().join("session")));
            let connect = || {
                let mcp = ok(tdl::mcp::Mcp::connect(Box::new(tdl::mock::Local(host.clone()))));
                ok(tdl::client::Client::connect(mcp, ok(tdl::client::Profile::named("simulated"))))
            };
            let live = ok(connect().snapshot("p1", ROOT, &t));
            let none = Default::default();
            let ask = |base: Option<&tdl::sync::Base>, live: &Snapshot, yes: &BTreeSet<String>| {
                ok(tdl::client::plan_change(&g, base, live, &none, &Default::default(), yes, &Default::default(), &t))
                    .change
                    .expect("no conflict")
            };
            let yes = ask(None, &live, &BTreeSet::new()).plan.approvals_required;
            let change = ask(None, &live, &yes);
            let a = tdl::client::Approval {
                plan_hash: change.plan_hash.clone(),
                revision: Some(change.plan.base_revision.clone()),
                mutations: true,
                root: ROOT.into(),
                policy: "open".into(),
                request_id: "r1".into(),
            };
            ok(tdl::client::apply(&mut connect(), &mut store, &change, &a, &t));
            let live = ok(connect().snapshot("p1", ROOT, &t));
            assert!(ask(store.base.as_ref(), &live, &BTreeSet::new()).plan.operations.is_empty());
            again(&t, &g, &live, OptLevel::O0).unwrap_or_else(|e| panic!("{e:.3000}"));
        });
    }
}

/// Nothing is known about the results of these operators, so nothing may be merged, removed, moved or calculated.
#[test]
fn operators_without_an_adapter_are_left_alone() {
    let cook = ok(tdl::cook::contract::Contracts::parse(&read("schemas/cook/offline.json")));
    for t in targets() {
        let foreign: Vec<&String> = t.catalog.classes.keys().filter(|c| !t.adapters.classes.contains_key(*c)).collect();
        assert!(!foreign.is_empty());
        for class in foreign {
            let family = &t.catalog.classes[class].family;
            // Two equal ones, one that nobody reads, and arithmetic around them that the optimizer simplifies.
            let least = t.takes(class).map_or(0, |x| x.least);
            let inputs = |s: &str| (0..least).map(|_| s).collect::<Vec<_>>().join(" ");
            let one = |x: &str| format!("{x} (td/{class} :id \"{x}\" :inputs [{}])", inputs("src"));
            let mut rows = format!("src (td/{} :id \"src\") {} {} {}", source(t, family), one("a"), one("b"), one("unread"));
            let mut outputs = ":a a :b b".to_string();
            if family == "CHOP" {
                rows += " u (+ (* (channel a 0) 1.0) -0.0) v (+ (* (channel b 0) 1.0) -0.0)";
                outputs += " :sum (+ u v)";
            }
            let text = program(&rows, &outputs);
            let [plain, best] = [OptLevel::O0, OptLevel::O1].map(|l| ok(build(t, &text, l)));
            let ours = |g: &Graph| {
                let all = network(g);
                ["src", "a", "b", "unread"].map(|n| all[n].clone())
            };
            assert_eq!(ours(&plain.graph), ours(&best.graph), "{class}");
            let place = |g: &Graph| {
                g.nodes.iter().map(|n| n.name.clone()).filter(|n| ["a", "b", "unread"].contains(&n.as_str())).collect::<Vec<_>>()
            };
            assert_eq!(place(&plain.graph), place(&best.graph), "{class}");
            assert!(best.graph.optimized.iter().all(|o| o.shared.is_empty() && !o.moved.contains_key("main/a")), "{class}");

            let p = &plain.logical.program;
            let f = ok(ok(tdl::sim::Sim::new(p, t)).step(&BTreeMap::new(), None, 1.0 / 60.0));
            assert_eq!(f.unsupported.len(), f.outputs.len(), "{class}: {:?}", f.outputs);

            if !cook.classes.contains_key(class) {
                let (none, flags, arrivals) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
                let r = tdl::cook::network::Reading {
                    contracts: &cook,
                    trust: tdl::cook::contract::Level::Inferred,
                    assume: &none,
                    flags: &flags,
                    inputs: &arrivals,
                    cooking: true,
                };
                let n = tdl::cook::network::Network::build(&plain.graph, &r);
                let o = &n.ops[n.index["main/a"]];
                assert!(o.state.is_none() && o.effects.is_none() && !o.through, "{class}: {o:?}");
            }
        }
    }
}
