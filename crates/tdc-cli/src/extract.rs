//! Reads the files of an installation with the scripts of `tools/schema/extract/`, which are part of this program.
//!
//! Beside the transport this is the only place that starts a program, and only `tdl schema generate` comes here. The program is a Python
//! interpreter without its environment (`-I`), it gets these scripts and nothing else to run, and what it reads is data for them.
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use tdc_syntax::diag::{Diagnostic, Res};

const PARTS: [(&str, &str); 4] = [
    ("declarations", include_str!("../../../tools/schema/extract/declarations.py")),
    ("pages", include_str!("../../../tools/schema/extract/pages.py")),
    ("install", include_str!("../../../tools/schema/extract/install.py")),
    ("extract", include_str!("../../../tools/schema/extract/extract.py")),
];
/// Sentences of the help about defaults and ranges that a person confirmed.
const APPROVED: &str = include_str!("../../../tools/schema/extract/approved.json");
/// Takes the scripts from standard input, so that no file of theirs has to lie anywhere.
const START: &str = "\
import json, sys, types
asked = json.load(sys.stdin.buffer)
for name, text in asked['parts']:
    sys.modules[name] = types.ModuleType(name)
    exec(compile(text, name + '.py', 'exec'), sys.modules[name].__dict__)
sys.modules['extract'].main(asked)
";
const PROBE: &str = "import sys; sys.exit(sys.version_info < (3, 9))";
/// Usual names of an interpreter. `py` is a launcher that has to be told which one.
const NAMES: [(&str, &[&str]); 3] = [("python3", &[]), ("python", &[]), ("py", &["-3"])];
/// Places of the interpreter that an installation brings along. The last resort, and only where this computer can run it.
const WITHIN: [&str; 2] = ["bin/python", "Contents/Frameworks/Python.framework/Versions/Current/bin/python3"];

/// An interpreter, and arguments that belong to its name.
struct Python(PathBuf, &'static [&'static str]);

impl Python {
    #[expect(clippy::disallowed_methods, reason = "runs only the scripts above, in an interpreter without its environment")]
    fn run(&self, code: &str, input: &[u8]) -> std::io::Result<Output> {
        let mut c = std::process::Command::new(&self.0);
        c.args(self.1).args(["-I", "-B", "-c", code]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn()?;
        if let Some(mut to) = child.stdin.take() {
            // It reads everything before it writes anything. If it stops earlier, its message says why.
            let _ = to.write_all(input);
        }
        child.wait_with_output()
    }

    fn works(&self) -> bool {
        self.run(PROBE, b"").is_ok_and(|o| o.status.success())
    }

    fn find(wish: Option<&Path>, install: &Path) -> Res<Python> {
        let none = |m: String| Err(Diagnostic::error("E801", m).fix("name an interpreter with `--python PATH`", None));
        if let Some(p) = wish {
            let own = Python(p.into(), &[]);
            return if own.works() { Ok(own) } else { none(format!("{} is no Python 3.9 or newer that runs here", p.display())) };
        }
        let within = WITHIN.iter().map(|p| install.join(format!("{p}{}", std::env::consts::EXE_SUFFIX))).filter(|p| p.is_file());
        let all = NAMES.iter().map(|(n, a)| Python(n.into(), a)).chain(within.map(|p| Python(p, &[])));
        all.into_iter().find(Python::works).map_or_else(
            || {
                let names = NAMES.map(|n| n.0).join(", ");
                none(format!(
                    "`tdl schema generate` needs Python 3.9 or newer, and only this command does. There is none among {names}, nor one in {} that runs on this computer",
                    install.display()
                ))
            },
            Ok,
        )
    }
}

/// What the scripts read, and which interpreter ran them.
pub struct Extracted {
    pub raw: Vec<u8>,
    pub python: PathBuf,
    /// Where build and platform come from, for the reader.
    pub notes: Vec<String>,
    /// Sentences that may name a default or a range.
    pub candidates: usize,
}

pub fn extract(install: &Path, build: Option<&str>, platform: Option<&str>, python: Option<&Path>) -> Res<Extracted> {
    let bad = |m: String| Diagnostic::error("E801", m);
    let folder = install.to_str().ok_or_else(|| bad(format!("{} is not a path in Unicode", install.display())))?;
    let python = Python::find(python, install)?;
    let approved: Value = serde_json::from_str(APPROVED).map_err(|e| bad(format!("approved.json: {e}")))?;
    let asked = json!({"parts": PARTS, "install": folder, "build": build, "platform": platform, "approved": approved});
    let o = python.run(START, asked.to_string().as_bytes()).map_err(|e| bad(format!("cannot run {}: {e}", python.0.display())))?;
    if !o.status.success() {
        let said = String::from_utf8_lossy(&o.stderr);
        return Err(bad(format!("cannot read the installation: {}", said.trim().lines().last().unwrap_or("Python gave no reason"))));
    }
    let v: Value = serde_json::from_slice(&o.stdout).map_err(|e| bad(format!("the extractor wrote no JSON: {e}")))?;
    let notes = v["notes"].as_array().into_iter().flatten().filter_map(|n| n.as_str().map(String::from)).collect();
    let candidates = v["candidates"].as_array().map_or(0, Vec::len);
    Ok(Extracted { raw: o.stdout, python: python.0, notes, candidates })
}
