//! Commands around a real host: a read-only health report and observation.
use crate::client::Client;
use crate::diag::{Diagnostic, Res};
use crate::project::Project;
use crate::snapshot::owner_tag;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// One line of the health report. `code` is absent for a passed check.
struct Check {
    name: &'static str,
    code: Option<&'static str>,
    detail: String,
    fix: &'static str,
}

/// Health of the way to the host and of the permission to write. Sends reads only.
pub struct Doctor {
    checks: Vec<Check>,
    extra: BTreeMap<&'static str, Value>,
}

impl Doctor {
    fn add(&mut self, name: &'static str, good: bool, code: &'static str, detail: String, fix: &'static str) -> bool {
        self.checks.push(Check { name, code: (!good).then_some(code), detail, fix: if good { "" } else { fix } });
        good
    }

    /// Report and the code of the first failed check.
    pub fn report(&self) -> (Value, Option<&'static str>) {
        let rows: Vec<Value> = self
            .checks
            .iter()
            .map(|c| {
                let mut v = json!({"check": c.name, "ok": c.code.is_none(), "detail": c.detail});
                if let Some(code) = c.code {
                    v["code"] = json!(code);
                    v["fix"] = json!(c.fix);
                }
                v
            })
            .collect();
        let first = self.checks.iter().find_map(|c| c.code);
        let mut v = json!({"ok": first.is_none(), "ready_to_write": first.is_none(), "checks": rows});
        for (k, x) in &self.extra {
            v[*k] = x.clone();
        }
        (v, first)
    }
}

pub fn doctor(p: &Project) -> Doctor {
    let mut d = Doctor { checks: vec![], extra: BTreeMap::new() };
    let i = p.info();
    let place = i.host.as_ref().and_then(|h| h.url.clone()).unwrap_or_else(|| "local process".into());
    let token = i.host.as_ref().is_some_and(|h| h.token_env.is_some());
    d.extra.insert("host", json!(place));
    d.extra.insert("authentication", json!(if token { "shared token" } else { "none" }));
    if place.starts_with("http:") {
        let note = "plain HTTP: anyone on the network can read the traffic; without a token anyone who reaches the port can use the enabled operations; a token can be copied from the traffic";
        d.extra.insert("transport_note", json!(note));
    }
    let client = match p.connect() {
        Ok(c) => c,
        Err(e) => {
            let (code, fix) = unreachable(&e);
            d.add("connection", false, code, e.message.clone(), fix);
            return d;
        }
    };
    d.add("connection", true, "", format!("{} answered", client.info.profile), "");
    inspect(&mut d, p, client);
    d
}

fn inspect(d: &mut Doctor, p: &Project, mut client: Client) {
    let i = p.info();
    let info = client.info.clone();
    d.extra.insert("session", json!(info.session));
    d.extra.insert("live_conformance", json!(if info.modeled { "modeled" } else { "unknown" }));
    d.extra.insert("capabilities", json!(info.capabilities));
    if !info.bridge.is_null() {
        d.extra.insert("bridge", info.bridge.clone());
    }
    let target = client.compatible(&p.target);
    let seen = format!("{} {}", info.build, info.platform.clone().unwrap_or_else(|| "(platform not reported)".into()));
    let said = target.as_ref().err().map_or(seen, |e| e.message.clone());
    d.add("target", target.is_ok(), "E401", said, "select the catalog of the installed build with `catalog` in tdl.toml");
    let c = info.capabilities;
    let all = c.conditional_write && c.object_identity && c.status;
    let lack = if all { "conditional write, object identity, status".into() } else { format!("missing: {}", info.unsupported.join(", ")) };
    d.add("capabilities", all, "E702", lack, "this host can only be read");
    let empty = network(d, p, &mut client);
    local_state(d, p, &info.session, empty);
    d.add(
        "writes here",
        i.mutations,
        "E703",
        if i.mutations { "enabled" } else { "disabled" }.into(),
        "set `mutations = true` for the target in tdl.toml",
    );
}

/// Component, completeness and ownership, as the host shows them. Says whether the component is known to be empty.
fn network(d: &mut Doctor, p: &Project, client: &mut Client) -> bool {
    let root = &p.info().root;
    let mine = &p.manifest.project.id;
    match client.snapshot(mine, root, &p.target) {
        Err(e) => {
            d.add("snapshot", false, "E701", e.message.clone(), "read the message; nothing was changed");
            false
        }
        Ok(s) => {
            let tag = owner_tag(mine);
            let owned = s.objects.iter().filter(|o| o.owner.as_deref() == Some(tag.as_str())).count();
            d.extra.insert("operators", json!({"managed": owned, "other": s.objects.len() - owned}));
            d.extra.insert("revision", json!(s.revision()));
            let missing = s.root_object.as_ref().is_some_and(|r| r.handle == crate::snapshot::ROOT_NEW);
            d.add("component", true, "", format!("{} {}", root, if missing { "will be created" } else { "exists" }), "");
            d.add(
                "snapshot",
                s.complete,
                "E702",
                if s.complete { "complete" } else { "partial" }.into(),
                "the host could not read the whole component",
            );
            let claimed = s.root_object.as_ref().is_some_and(|r| r.owner.as_deref() == Some(tag.as_str()));
            d.add(
                "ownership",
                claimed,
                "E712",
                format!("{} {} this project", root, if claimed { "belongs to" } else { "does not belong to" }),
                "claim the component on the host",
            );
            s.objects.is_empty()
        }
    }
}

/// Requests and the confirmed base that this computer keeps.
fn local_state(d: &mut Doctor, p: &Project, session: &str, empty: bool) {
    match p.store() {
        Err(e) => {
            d.add("local state", false, "E801", e.message.clone(), "another tdl process may be working in this project");
        }
        Ok(s) => {
            let open = s.journal.open_requests().len();
            d.add("open requests", open == 0, "E720", format!("{open}"), "run `tdl recover`");
            if let Some(b) = &s.base {
                let same = b.session == session || empty;
                let text = if empty {
                    "belongs to a network that is gone; the next plan creates it again"
                } else if same {
                    "matches the host"
                } else {
                    "comes from an earlier host session"
                };
                d.add("base", same, "E712", text.into(), "check the network, then run `tdl sync adopt --confirm-session SESSION`");
            }
        }
    }
}

/// Code and advice for a host that could not be reached.
fn unreachable(e: &Diagnostic) -> (&'static str, &'static str) {
    const ADVICE: [(&str, &str); 5] = [
        ("401", "set token_env and the same token on both sides, or remove it on both sides"),
        ("authentication is off", "remove token_env here, or set Token Environment Variable on the bridge component"),
        ("421", "use exactly the address and port that the bridge listens on"),
        ("did not take the request", "TouchDesigner is busy or the callback of the bridge is off: run install.inspect() in the Textport"),
        (
            "cannot connect",
            "is TouchDesigner running, is the bridge started, does the firewall rule name this computer, is the address still right?",
        ),
    ];
    let fix = ADVICE.iter().find(|a| e.message.contains(a.0)).map_or("see docs/BRIDGE.md, troubleshooting", |a| a.1);
    (["E702", "E801"].into_iter().find(|c| *c == e.code).unwrap_or("E701"), fix)
}

/// Standard base64, for previews.
pub fn base64(text: &str) -> Res<Vec<u8>> {
    let bad = || Diagnostic::error("E701", "the preview is not base64");
    let t = text.trim_end_matches('=');
    let (mut out, mut acc, mut bits) = (Vec::with_capacity(t.len() * 3 / 4), 0u32, 0u32);
    for c in t.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(bad()),
        };
        acc = acc << 6 | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_vectors() {
        for (a, b) in [("", ""), ("Zg==", "f"), ("Zm8=", "fo"), ("Zm9v", "foo"), ("Zm9vYmFy", "foobar")] {
            assert_eq!(super::base64(a).unwrap(), b.as_bytes());
        }
        assert!(super::base64("Zm9v!").is_err());
    }
}
