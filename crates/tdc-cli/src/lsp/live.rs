//! Reads from a running TouchDesigner for the editor, in a thread of its own. It never writes and never cooks unasked.
use crate::client::Client;
use crate::diag::Res;
use crate::project::{Options, Project};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

/// Operators per request that a host accepts.
const GROUP: usize = 16;

pub struct Ask {
    pub dir: PathBuf,
    pub names: Vec<String>,
    pub cook: bool,
    /// Also list the operators that the program does not own.
    pub list: bool,
    pub token: u64,
}

pub struct Answer {
    pub token: u64,
    pub result: Result<Seen, String>,
}

#[derive(Default)]
pub struct Seen {
    pub rows: Vec<Value>,
    /// Name and class. `None` when it was not asked for.
    pub foreign: Option<Vec<(String, String)>>,
    pub operators: usize,
}

pub fn start(reply: impl Fn(Answer) + Send + 'static) -> Sender<Ask> {
    let (send, receive): (Sender<Ask>, Receiver<Ask>) = channel();
    std::thread::spawn(move || {
        let mut link: Option<(PathBuf, Project, Client)> = None;
        for a in receive {
            // A connection that was left alone for long may have ended, so the first failure is tried again.
            let known = link.is_some();
            let mut r = look(&mut link, &a);
            if r.is_err() && known {
                link = None;
                r = look(&mut link, &a);
            }
            if r.is_err() {
                link = None;
            }
            reply(Answer { token: a.token, result: r.map_err(|d| d.message.clone()) });
        }
    });
    send
}

fn look(link: &mut Option<(PathBuf, Project, Client)>, a: &Ask) -> Res<Seen> {
    if link.as_ref().is_none_or(|l| l.0 != a.dir) {
        let p = Project::open(&Options { dir: Some(a.dir.clone()), ignore_lock: true, ..Default::default() })?;
        let c = p.connect()?;
        *link = Some((a.dir.clone(), p, c));
    }
    let (_, p, c) = link.as_mut().expect("connected");
    let (id, root) = (&p.manifest.project.id, &p.info().root);
    let mut seen = Seen::default();
    let mut names = a.names.clone();
    if a.list {
        let s = c.snapshot(id, root, &p.target)?;
        // A name that is not there yet would make the host refuse the whole group.
        names.retain(|n| s.object(n).is_some_and(|o| o.logical_id.is_some()));
        seen.operators = s.objects.iter().filter(|o| o.logical_id.is_some()).count();
        seen.foreign = Some(s.objects.iter().filter(|o| o.logical_id.is_none()).map(|o| (o.name.clone(), o.class.clone())).collect());
    }
    for group in names.chunks(GROUP) {
        let v = c.observe(id, root, group, 1, a.cook, false)?;
        seen.rows.extend(v["operators"].as_array().into_iter().flatten().cloned());
    }
    Ok(seen)
}

fn number(v: &Value) -> String {
    let x = v.as_f64().unwrap_or(f64::NAN);
    let s = format!("{x:.3}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').into() } else { s }
}

/// Present value of an operator in a few words.
pub fn brief(row: &Value) -> Option<String> {
    let c: Vec<(&str, String)> = (row["channels"].as_array().into_iter().flatten())
        .filter_map(|c| Some((c["name"].as_str()?, number(c["values"].get(0)?))))
        .collect();
    match (&c[..], row["size"].as_array()) {
        ([one], _) => Some(one.1.clone()),
        ([], Some(s)) => Some(format!("{}x{}", s[0], s[1])),
        ([], None) => None,
        (many, _) => {
            let more = if many.len() > 3 { " ..." } else { "" };
            Some(many.iter().take(3).map(|(n, v)| format!("{n} {v}")).collect::<Vec<_>>().join("  ") + more)
        }
    }
}

/// Like `brief`, for a place in the middle of the code.
pub fn short(row: &Value) -> Option<String> {
    match row["channels"].as_array().map_or(0, Vec::len) {
        n if n > 4 => Some(format!("{n} channels")),
        _ => brief(row),
    }
}

pub fn error(row: &Value) -> Option<&str> {
    ["errors", "warnings"].iter().filter_map(|k| row[*k].as_str()).map(str::trim).find(|s| !s.is_empty())
}

/// One line of a hover.
pub fn line(row: &Value) -> String {
    let mut s = format!("`{}`", row["name"].as_str().unwrap_or_default());
    if let Some(v) = brief(row) {
        s += &format!(" **{v}**");
    }
    if let Some(ms) = row["cook"]["cpu_ms"].as_f64() {
        s += &format!(", last cook {ms:.3} ms");
    }
    if let Some(e) = error(row) {
        s += &format!("\n\n**{e}**");
    }
    s
}
