//! `tdl verify`: what the running host says about every operator of the program, and what moves there.
use crate::project::Project;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;
use tdc_backend::snapshot::Snapshot;
use tdc_compiler::compiler::Native;
use tdc_ir::graph::{Graph, Node};
use tdc_sync::client::Client;
use tdc_syntax::diag::{Res, err};

/// Operators that the host looks at in one request.
const AT_ONCE: usize = 16;
const SAMPLES: u32 = 16;
const PAUSE: Duration = Duration::from_secs(2);
/// Sizes that image operators fall back to when nothing gives them one.
const FALLBACK: [[u64; 2]; 2] = [[128, 128], [256, 256]];

/// What to do about a bridge that does not tell enough.
pub const NEWER: &str = "take the bridge that comes with this tdl, 3.2.0 or newer, and run install.install()";

struct Look<'a> {
    client: Client,
    project: &'a str,
    root: &'a str,
}

impl Look<'_> {
    fn at(&mut self, names: &[String], preview: bool) -> Res<Vec<Value>> {
        let mut out = vec![];
        for some in names.chunks(if preview { 1 } else { AT_ONCE }) {
            let v = self.client.observe(self.project, self.root, some, if preview { 0 } else { SAMPLES }, true, preview)?;
            out.extend(v["operators"].as_array().cloned().unwrap_or_default());
        }
        Ok(out)
    }
}

/// Different values of every channel. How many samples a look returns depends on the moment, so their number says nothing.
fn values(v: &Value) -> Vec<Vec<String>> {
    let channels = v["channels"].as_array().into_iter().flatten();
    channels
        .map(|c| {
            let mut x: Vec<String> = c["values"].as_array().into_iter().flatten().map(Value::to_string).collect();
            x.sort();
            x.dedup();
            x
        })
        .collect()
}

/// Messages of a shader compiler, with the file of the project instead of the operator that holds its text.
fn compiler(text: &str, root: &str, g: &Graph) -> Vec<String> {
    let files: Vec<(String, &str)> =
        g.nodes.iter().filter_map(|n| Some((format!("{root}/{}:", n.name), n.content.as_ref()?.asset.as_deref()?))).collect();
    let one = |l: &str| files.iter().fold(l.trim().to_string(), |l, (at, file)| l.replace(at.as_str(), &format!("{file}:")));
    text.lines().filter(|l| l.contains("ERROR") || l.contains("WARNING")).map(one).collect()
}

/// `same` says whether the network holds what the program says.
pub fn verify(p: &Project, n: &Native, only: &[String], same: bool) -> Res<Value> {
    let i = p.info();
    let mut client = p.connect()?;
    client.compatible(&p.target)?;
    let live = client.snapshot(&p.manifest.project.id, &i.root, &p.target)?;
    let mine: Vec<(String, String)> =
        live.objects.iter().filter(|o| o.logical_id.is_some() && o.name != ".").map(|o| (o.name.clone(), o.class.clone())).collect();
    if mine.is_empty() {
        return err("E801", "nothing of this program is in the network yet; send it first");
    }
    let family = |name: &str| mine.iter().find(|o| o.0 == name).and_then(|o| p.target.catalog.classes.get(&o.1)).map(|c| c.family.as_str());
    let mut ends: Vec<String> = only.to_vec();
    if ends.is_empty() {
        let wires = n.graph.outputs.iter().flat_map(|o| &o.1);
        ends = wires.filter_map(|w| n.graph.node(&w.src)).map(|n| n.name.clone()).filter(|n| family(n) == Some("TOP")).collect();
        ends.dedup();
    }
    let mut look = Look { client, project: &p.manifest.project.id, root: &i.root };
    // An operator that nothing has asked for yet has no size and no values, and a new shader is compiled for a moment.
    if !ends.is_empty() {
        look.at(&ends, false)?;
        std::thread::sleep(PAUSE);
    }
    let names: Vec<String> = mine.iter().map(|o| o.0.clone()).collect();
    // What the compiler added, such as the connectors of components, only repeats a value.
    let own = |name: &String| !live.object(name).and_then(|o| o.logical_id.as_ref()).is_some_and(|i| n.graph.generated.contains(i));
    let numbers: Vec<String> = names.iter().filter(|n| family(n) == Some("CHOP") && own(n)).cloned().collect();
    let images =
        |look: &mut Look| -> Res<BTreeMap<String, Value>> { Ok(look.at(&ends, true)?.into_iter().map(|v| (name(&v), v)).collect()) };
    let first = look.at(&names, false)?;
    let before = images(&mut look)?;
    std::thread::sleep(PAUSE);
    let second = look.at(&numbers, false)?;
    let after = images(&mut look)?;

    let (errors, warnings, small) = problems(&first, &i.root, &n.graph);
    // An older bridge says nothing about exceptions in callbacks, and silence must not look like success.
    let python = |n: &Node| {
        n.params.contains_key("callbacks") || n.content.as_ref().and_then(|c| c.asset.as_ref()).is_some_and(|f| f.ends_with(".py"))
    };
    let unseen = first.iter().any(|v| v["script_errors"].is_null()) && n.graph.nodes.iter().any(python);
    let outputs: Vec<Value> = ends.iter().map(|k| image(k, &before[k], &after[k])).collect();
    // A small image is a hint only: some operators have that size by themselves.
    let mut v = json!({"ok": same && !unseen && errors.is_empty() && warnings.is_empty(), "operators": names.len(), "network_is_the_program": same, "not_in_the_program": others(p, &live),
        "errors": errors, "warnings": warnings, "small_images": small, "outputs": outputs, "signals": signals(&first, &second)});
    if unseen {
        v["not_checked"] = json!(format!("errors in Python code, which this bridge does not tell: {NEWER}"));
    }
    Ok(v)
}

fn name(v: &Value) -> String {
    v["name"].as_str().unwrap_or_default().to_string()
}

/// Operators in components of the program that the program did not make. They cook and render like the others.
fn others(p: &Project, live: &Snapshot) -> Vec<Value> {
    let home = |n: &str| n.rsplit_once('/').map_or(String::new(), |x| x.0.to_string());
    let docked = |n: &str| {
        live.objects.iter().any(|o| {
            home(&o.name) == home(n)
                && o.logical_id.is_some()
                && o.opaque["docked"].as_array().is_some_and(|d| d.iter().any(|d| n.rsplit('/').next() == d.as_str()))
        })
    };
    let foreign = live.objects.iter().filter(|o| o.logical_id.is_none() && o.name.contains('/') && !docked(&o.name));
    foreign
        .map(|o| {
            let from = match o.opaque["factory"].as_str() {
                Some("untouched") => "TouchDesigner",
                Some("unknown") => "TouchDesigner, or made by hand in its place",
                Some(_) => "TouchDesigner, changed by hand",
                None => "made by hand",
            };
            let mut row = json!({"name": o.name, "class": o.class, "from": from});
            // What a Render TOP shows although the program does not know it.
            if p.target.flags().iter().any(|f| f.name == "render" && o.flags.get(&f.attribute) == Some(&true)) {
                row["drawn"] = json!(true);
            }
            row
        })
        .collect()
}

/// Errors, warnings, and images that have only a fallback size. An error in a script is told once: the operator that runs the code and the one that
/// holds it both know it.
fn problems(looks: &[Value], root: &str, g: &Graph) -> (Vec<Value>, Vec<Value>, Vec<Value>) {
    let plain = |v: &Value| v.as_str().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
    let mut said: Vec<String> = looks.iter().map(|v| plain(&v["errors"])).collect();
    let mut scripts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for v in looks {
        for m in v["script_errors"].as_array().into_iter().flatten().map(plain) {
            if !said.iter().any(|s| s.contains(&m)) {
                scripts.entry(name(v)).or_default().push(m.clone());
                said.push(m);
            }
        }
    }
    let messages = |key: &str| -> Vec<Value> {
        let one = |v: &Value| {
            let script = scripts.get(&name(v)).filter(|_| key == "errors").into_iter().flatten().cloned();
            let text = std::iter::once(plain(&v[key])).chain(script).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
            if text.is_empty() {
                return None;
            }
            let mut row = json!({"name": name(v), "text": text});
            let more = compiler(v["compile"].as_str().unwrap_or_default(), root, g);
            if !more.is_empty() {
                row["compiler"] = json!(more);
            }
            Some(row)
        };
        looks.iter().filter_map(one).collect()
    };
    let small = looks.iter().filter(|v| FALLBACK.iter().any(|s| v["size"] == json!(s)));
    let small = small.map(|v| json!({"name": name(v), "size": v["size"]})).collect();
    (messages("errors"), messages("warnings"), small)
}

/// An output of the program at two moments.
fn image(name: &str, before: &Value, after: &Value) -> Value {
    let mut row = json!({"name": name, "size": after["size"]});
    match (before["preview_jpeg_base64"].as_str(), after["preview_jpeg_base64"].as_str()) {
        (Some(x), Some(y)) => row["moves"] = json!(x != y),
        _ => row["not_compared"] = after["preview_unsupported"].clone(),
    }
    row
}

/// Which signals have other values at the second moment.
fn signals(first: &[Value], second: &[Value]) -> Value {
    let old: BTreeMap<String, Vec<Vec<String>>> = first.iter().map(|v| (name(v), values(v))).collect();
    let (moves, still): (Vec<&Value>, Vec<&Value>) = second.iter().partition(|v| old.get(&name(v)) != Some(&values(v)));
    let zero = |c: &Vec<Vec<String>>| !c.is_empty() && c.iter().flatten().all(|x| x.parse::<f64>() == Ok(0.0));
    let silent: Vec<String> = still.iter().filter(|v| zero(&values(v))).map(|v| name(v)).collect();
    let still: Vec<String> = still.iter().map(|v| name(v)).filter(|n| !silent.contains(n)).collect();
    json!({"move": moves.iter().map(|v| name(v)).collect::<Vec<_>>(), "stand_still": still, "only_zero": silent})
}

/// Operators and wires of every network, busiest first.
pub fn shape(g: &Graph) -> Value {
    let mut nets: BTreeMap<&str, Vec<(&str, usize)>> = BTreeMap::new();
    for n in g.nodes.iter().filter(|n| n.name != ".") {
        let at = n.name.rsplit_once('/').map_or("", |x| x.0);
        nets.entry(at).or_default().push((&n.name, n.inputs.iter().flatten().count()));
    }
    let mut rows: Vec<(usize, Value)> = nets
        .iter()
        .map(|(at, v)| {
            let wires = v.iter().map(|x| x.1).sum();
            let most = v.iter().max_by_key(|x| x.1).expect("not empty");
            (wires, json!({"network": if at.is_empty() { "." } else { at }, "operators": v.len(), "wires": wires, "most_inputs": {"name": most.0, "inputs": most.1}}))
        })
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.0));
    json!(rows.into_iter().map(|r| r.1).collect::<Vec<_>>())
}
