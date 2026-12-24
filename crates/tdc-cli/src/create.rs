//! `tdl new`: a project directory that people and agents can start with.
use crate::project::{registry, request_id};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tdc_schema::canon::sha256_hex;
use tdc_sync::journal::write_atomic;
use tdc_syntax::diag::{Diagnostic, Res, err};

const SKILL: &str = include_str!("../../../skills/tdl/SKILL.md");
const AGENTS: &str = include_str!("../templates/AGENTS.md");
const MAIN: &str = include_str!("../templates/main.tdl");
const MANIFEST: &str = include_str!("../templates/tdl.toml");

fn failed(p: &Path, e: std::io::Error) -> Box<Diagnostic> {
    Diagnostic::error("E801", format!("cannot write {}: {e}", p.display()))
}

/// Random enough to tell projects apart; it is no secret.
fn identity() -> String {
    let h = sha256_hex((request_id() + &request_id()).as_bytes());
    format!("{}-{}-4{}-a{}-{}", &h[..8], &h[8..12], &h[12..15], &h[15..18], &h[18..30])
}

/// Catalog and adapters of the build that is installed here, made with `tools/schema/from_install.py`. The newest one, by number.
fn local(schemas: Option<&Path>) -> Option<(String, PathBuf, PathBuf)> {
    let dir = registry(schemas, Path::new(".")).ok()?.dir.parent()?.join("local");
    let key = |p: &Path| Some(p.file_name()?.to_str()?.strip_prefix("catalog-")?.strip_suffix(".json")?.to_string());
    let number = |k: &str| k.split(|c: char| !c.is_ascii_digit()).filter_map(|x| x.parse::<u64>().ok()).collect::<Vec<_>>();
    let all = std::fs::read_dir(&dir).ok()?.filter_map(|e| key(&e.ok()?.path()));
    let k = all.filter(|k| dir.join(format!("adapters-{k}.json")).is_file()).max_by_key(|k| number(k))?;
    Some((k.clone(), dir.join(format!("catalog-{k}.json")), dir.join(format!("adapters-{k}.json"))))
}

/// Makes the project. In a directory that is one already only the skill is brought up to date.
pub fn create(dir: &Path, url: Option<&str>, schemas: Option<&Path>) -> Res<Value> {
    let known = dir.join("tdl.toml").exists();
    let url = match url {
        Some(u) if u.contains(['"', '\\', '\n']) || !u.starts_with("http") => return err("E801", format!("{u:?} is not an address")),
        Some(u) => u,
        None if known => "",
        None => return err("E801", "give the address that the bridge printed in TouchDesigner: tdl new DIR http://192.168.1.100:9876/mcp"),
    };
    std::fs::create_dir_all(dir).map_err(|e| failed(dir, e))?;
    let full = dir.canonicalize().map_err(|e| failed(dir, e))?;
    let base = full.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
    let mut name: String = base.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    if !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        name.insert_str(0, "p_");
    }
    let mut written = vec![];
    let mut put = |file: &str, text: &[u8], replace: bool| -> Res<()> {
        let p = full.join(file);
        if replace || !p.exists() {
            write_atomic(&p, text)?;
            written.push(file.to_string());
        }
        Ok(())
    };
    // A linked skill belongs to whoever made the link.
    let home = full.join(".agents/skills/tdl");
    if !home.is_symlink() {
        put(".agents/skills/tdl/SKILL.md", SKILL.as_bytes(), true)?;
    }
    put("AGENTS.md", AGENTS.as_bytes(), false)?;
    if !known {
        let mut lines = String::new();
        if let Some((k, catalog, adapters)) = local(schemas) {
            for (what, from) in [("catalog", catalog), ("adapters", adapters)] {
                let text = std::fs::read(&from).map_err(|e| Diagnostic::error("E801", format!("cannot read {}: {e}", from.display())))?;
                put(&format!("catalog/{what}-{k}.json"), &text, false)?;
                lines += &format!("{what} = \"catalog/{what}-{k}.json\"\n");
            }
        }
        put(".gitignore", b".tdl/\nchange.json\n", false)?;
        put("src/main.tdl", MAIN.replace("@NAME@", &name).as_bytes(), false)?;
        let text = MANIFEST.replace("@CATALOG@", &lines).replace("@ID@", &identity()).replace("@NAME@", &name).replace("@URL@", url);
        // Last: with this file the directory is a project.
        put("tdl.toml", text.as_bytes(), false)?;
    }
    let next =
        if known { "this is a project already; its skill is up to date now" } else { "go there and run `tdl doctor`, then `tdl send`" };
    Ok(json!({"ok": true, "directory": dir, "component": format!("/project1/{name}"), "written": written, "next": next}))
}
