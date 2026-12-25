//! `tdl repl`: the loop around `tdl::repl` that reads lines and prints results.
use super::args::Common;
use super::context::Ctx;
use super::output::{Output, emit, human};
use serde_json::json;
use std::io::{BufRead, IsTerminal};
use tdl::diag::{Diagnostic, Res};
use tdl::repl::{Repl, brief, complete};

pub(super) fn repl(c: &Common, offline: bool) -> Res<Output> {
    let x = Ctx::new(c, None)?;
    let mut r = Repl::new(&x.p);
    r.offline = offline;
    let tty = std::io::stdin().is_terminal();
    let prompt = |s: &str| {
        if tty {
            eprint!("{s}");
        }
    };
    let (mut pending, mut failed) = (String::new(), false);
    prompt("tdl> ");
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|e| Diagnostic::error("E801", e.to_string()))?;
        pending += &line;
        pending.push('\n');
        if !pending.trim_start().starts_with(':') && !complete(&pending) {
            prompt("...> ");
            continue;
        }
        let text = std::mem::take(&mut pending);
        if !text.trim().is_empty() {
            failed |= !answer(&mut r, &text, tty);
        }
        if r.done {
            break;
        }
        prompt("tdl> ");
    }
    if !pending.trim().is_empty() {
        failed = true;
        emit(&format!("{}\n", json!({"ok": false, "diagnostics": [Diagnostic::error("E102", "the input ended inside a form")]})));
    }
    Ok(if failed && !tty {
        Output::Failed(json!({"ok": false, "note": "at least one input failed"}), 1)
    } else {
        Output::Raw(String::new())
    })
}

/// Runs one input and prints its result. False when it failed.
fn answer(r: &mut Repl, text: &str, tty: bool) -> bool {
    let v = match r.input(text) {
        Ok(v) => json!({"ok": true, "result": v}),
        Err(d) if tty => {
            eprintln!("{}", human(&d));
            return false;
        }
        Err(d) => json!({"ok": false, "diagnostics": [d]}),
    };
    match brief(&v["result"]).filter(|_| tty) {
        Some(s) => emit(&format!("{s}\n")),
        // One line per input keeps scripted sessions easy to read by machine.
        None => emit(&format!("{v}\n")),
    }
    v["ok"] == true
}
