//! `tdl arrange`: puts the operators of any network in order, whoever made it. Nothing but places changes.
use super::args::Common;
use super::output::{Output, pretty};
use clap::Args;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tdl::client::Client;
use tdl::diag::{Diagnostic, Res, err};
use tdl::networks::{Boxes, Network};
use tdl::project::{Options, Project, connect_to, read_file};

#[derive(Args)]
pub(super) struct ArrangeArgs {
    /// Component whose network is to be arranged, such as /project1
    #[arg(required_unless_present = "restore")]
    path: Option<String>,
    /// Also the networks in its components, at any depth
    #[arg(long, short)]
    recursive: bool,
    /// Move the operators. Without it nothing changes, and only the result is shown
    #[arg(long)]
    apply: bool,
    /// Directory for pictures of each network, before and after, as SVG
    #[arg(long)]
    pictures: Option<PathBuf>,
    /// Put everything back that a file of an earlier `--apply` names
    #[arg(long, conflicts_with_all = ["path", "recursive", "apply", "pictures"])]
    restore: Option<PathBuf>,
    /// Address of the bridge. Default: the host in tdl.toml
    #[arg(long)]
    url: Option<String>,
    /// Also networks in which an expression or a script reads the places of operators
    #[arg(long)]
    force: bool,
}

/// What a run moved, for the way back.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Moved {
    format: String,
    url: Option<String>,
    /// By component and operator: the box before and after.
    moves: BTreeMap<String, BTreeMap<String, [[i64; 4]; 2]>>,
}

const FORMAT: &str = "tdl.arranged/1";
/// Operators that move in one request.
const MOST: usize = 2000;

pub(super) fn arrange(c: &Common, a: ArrangeArgs) -> Res<Output> {
    if let Some(file) = &a.restore {
        return restore(c, file, a.url.as_deref());
    }
    let root = a.path.unwrap_or_default();
    let mut client = connect(c, a.url.as_deref())?;
    let (all, left_out) = read(&mut client, &root, a.recursive)?;
    let mut rows = vec![];
    let mut moves = BTreeMap::new();
    for n in &all {
        let readers: Vec<&str> = n.operators.iter().filter(|o| o.reads_places).map(|o| o.name.as_str()).collect();
        if !readers.is_empty() && !a.force {
            rows.push(json!({"path": n.path, "left_alone": format!("{} may read the places of operators; `--force` arranges it all the same", readers.join(", "))}));
            continue;
        }
        let Some(boxes) = n.improved() else {
            rows.push(json!({"path": n.path, "moves": 0, "in_order": true, "before": n.measure()}));
            continue;
        };
        let new = n.with(&boxes);
        let changed = changes(n, &boxes);
        if let Some(dir) = &a.pictures {
            pictures(dir, n, &new)?;
        }
        rows.push(json!({"path": n.path, "moves": changed.len(), "before": n.measure(), "after": new.measure()}));
        if !changed.is_empty() {
            moves.insert(n.path.clone(), changed);
        }
    }
    let mut v = json!({"ok": true, "applied": false, "networks": rows, "not_entered": left_out});
    if !a.apply || moves.is_empty() {
        if !moves.is_empty() {
            v["next"] = json!("nothing moved yet; add --apply");
        }
        return Ok(Output::Json(v));
    }
    allowed(c, a.url.as_deref())?;
    // Written before anything moves, so that there is a way back whatever happens.
    let file = fresh(c, a.url.as_deref(), &name(&root))?;
    let all = Moved { format: FORMAT.into(), url: a.url, moves };
    tdl::files::write_atomic(&file, pretty(&all).as_bytes())?;
    let done = send(&mut client, &all.moves)?;
    (v["applied"], v["moved"]) = (json!(true), done["moved"].clone());
    for k in ["kept", "gone"].into_iter().filter(|k| done[*k] != json!([])) {
        v[k] = done[k].clone();
    }
    v["restore"] = json!(format!("tdl arrange --restore '{}'", file.display()));
    Ok(Output::Json(v))
}

/// An empty file with a name of its own: with the state of the project, or here if there is only an address.
fn fresh(c: &Common, url: Option<&str>, name: &str) -> Res<PathBuf> {
    let dir = match url {
        Some(_) => c.project.clone().unwrap_or_default(),
        None => project(c)?.dir.join(".tdl/arranged"),
    };
    let cannot = |e: std::io::Error| Diagnostic::error("E801", format!("cannot write to {}: {e}", dir.display()));
    if !dir.as_os_str().is_empty() {
        std::fs::create_dir_all(&dir).map_err(cannot)?;
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    for k in 0.. {
        let file = dir.join(format!("arranged-{name}-{now}{}.json", if k == 0 { String::new() } else { format!("-{k}") }));
        match std::fs::File::create_new(&file) {
            Ok(_) => return Ok(file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(cannot(e)),
        }
    }
    unreachable!("some number is free")
}

fn name(path: &str) -> String {
    let name = path.trim_matches('/').replace(|c: char| !c.is_ascii_alphanumeric() && c != '_', "-");
    if name.is_empty() { "root".into() } else { name }
}

/// The address on the command line, or the host of the project here.
fn connect(c: &Common, url: Option<&str>) -> Res<Client> {
    match url {
        Some(u) => connect_to(u),
        None => project(c)?.connect(),
    }
}

fn project(c: &Common) -> Res<Project> {
    let o =
        Options { dir: c.project.clone(), schemas: c.schemas.clone(), target: c.target.clone(), ignore_lock: true, ..Options::default() };
    Project::open(&o).map_err(|d| {
        if d.code == "E801" { d.fix("name the bridge with --url, such as --url http://192.168.1.100:9876/mcp", None) } else { d }
    })
}

/// Whoever names an address and `--apply` has said it. A project can forbid all writes.
fn allowed(c: &Common, url: Option<&str>) -> Res<()> {
    if url.is_none() && !project(c)?.info().mutations {
        return err("E703", "writes are disabled for this target; set `mutations = true`");
    }
    Ok(())
}

/// The network at a path, with those in it if asked for, and the components that stay closed with the reason.
fn read(client: &mut Client, root: &str, deep: bool) -> Res<(Vec<Network>, BTreeMap<String, String>)> {
    let (mut all, mut closed) = (vec![], BTreeMap::new());
    let mut next = vec![root.to_string()];
    while !next.is_empty() {
        for v in client.networks(&next)? {
            let n: Network = serde_json::from_value(v).map_err(|e| Diagnostic::error("E701", format!("unusable network: {e}")))?;
            all.push(n);
        }
        let new = &all[all.len() - next.len()..];
        let at = |n: &Network, o: &str| format!("{}/{o}", n.path.trim_end_matches('/'));
        let inner = new.iter().flat_map(|n| n.operators.iter().map(move |o| (at(n, &o.name), o)));
        next = inner
            .filter_map(|(path, o)| {
                if let Some(why) = o.closed.as_ref().filter(|_| deep) {
                    closed.insert(path.clone(), why.clone());
                }
                (deep && o.inside).then_some(path)
            })
            .collect();
    }
    Ok((all, closed))
}

fn changes(n: &Network, boxes: &Boxes) -> BTreeMap<String, [[i64; 4]; 2]> {
    n.operators
        .iter()
        .filter_map(|o| Some((o, boxes.get(&o.name)?)))
        .filter(|(o, b)| o.area != **b)
        .map(|(o, b)| (o.name.clone(), [o.area, *b]))
        .collect()
}

fn pictures(dir: &Path, before: &Network, after: &Network) -> Res<()> {
    let cannot = |e: std::io::Error| Diagnostic::error("E801", format!("cannot write to {}: {e}", dir.display()));
    std::fs::create_dir_all(dir).map_err(cannot)?;
    for (n, when) in [(before, "before"), (after, "after")] {
        std::fs::write(dir.join(format!("{}.{when}.svg", name(&n.path))), n.picture()).map_err(cannot)?;
    }
    Ok(())
}

/// Moves everything, some thousand operators at a time.
fn send(client: &mut Client, moves: &BTreeMap<String, BTreeMap<String, [[i64; 4]; 2]>>) -> Res<Value> {
    let (mut moved, mut kept, mut gone) = (0, vec![], vec![]);
    let mut part = serde_json::Map::new();
    let mut size = 0;
    let mut flush = |part: &mut serde_json::Map<String, Value>| -> Res<()> {
        let v = client.relocate(Value::Object(std::mem::take(part)))?;
        moved += v["moved"].as_u64().unwrap_or(0);
        for (k, to) in [("kept", &mut kept), ("gone", &mut gone)] {
            to.extend(v[k].as_array().into_iter().flatten().cloned());
        }
        Ok(())
    };
    for (path, rows) in moves {
        if size > 0 && size + rows.len() > MOST {
            flush(&mut part)?;
            size = 0;
        }
        size += rows.len();
        part.insert(path.clone(), json!(rows));
    }
    if !part.is_empty() {
        flush(&mut part)?;
    }
    Ok(json!({"moved": moved, "kept": kept, "gone": gone}))
}

/// What a person moved since then stays where it is.
fn restore(c: &Common, file: &Path, url: Option<&str>) -> Res<Output> {
    let m: Moved = serde_json::from_str(&read_file(file)?).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", file.display())))?;
    if m.format != FORMAT {
        return err("E801", format!("{} has the format {}, expected {FORMAT}", file.display(), m.format));
    }
    let url = url.or(m.url.as_deref());
    allowed(c, url)?;
    let back =
        m.moves.iter().map(|(p, rows)| (p.clone(), rows.iter().map(|(n, [old, new])| (n.clone(), [*new, *old])).collect())).collect();
    let v = send(&mut connect(c, url)?, &back)?;
    Ok(Output::Json(json!({"ok": true, "restored": v["moved"], "kept": v["kept"], "gone": v["gone"]})))
}
