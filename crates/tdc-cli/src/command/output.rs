//! What commands print and the exit codes that belong to it.
use super::args::Format;
use serde::Serialize;
use serde_json::Value;
use std::io::Write;
use std::path::PathBuf;
use tdl::diag::{Diagnostic, Res};
use tdl::journal::write_atomic;

/// Exit code for a diagnostic (specification section 13).
pub(crate) fn exit_code(code: &str) -> u8 {
    match code {
        "E701" | "E703" | "E801" => 2,
        "E510" | "E521" | "E710" | "E711" | "E712" | "E730" | "E731" => 3,
        "E401" | "E702" => 4,
        "E720" | "E721" => 5,
        _ => 1,
    }
}

/// Text of a file or an artifact.
pub(super) fn pretty(v: &impl Serialize) -> String {
    serde_json::to_string_pretty(v).expect("serializable") + "\n"
}

/// Ending of a message about an unknown name, with the known name that is most like it.
pub(super) fn did_you_mean<'a>(name: &str, known: impl Iterator<Item = &'a str>) -> String {
    tdl::schema::nearest(name, known).map_or(String::new(), |n| format!("; did you mean {n}?"))
}

/// What a command prints. Raw text is an artifact and replaces the JSON envelope.
pub(crate) enum Output {
    Json(Value),
    Raw(String),
    /// A complete report whose exit code is not zero.
    Failed(Value, u8),
}

pub(crate) fn emit(text: &str) {
    let mut out = std::io::stdout().lock();
    // A closed pipe is not an error of the program.
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
}

pub(crate) fn show(v: &Value, f: Format) {
    if f == Format::Text {
        for d in v["diagnostics"].as_array().into_iter().flatten() {
            if let Ok(d) = serde_json::from_value::<Diagnostic>(d.clone()) {
                eprintln!("{}", human(&d));
            }
        }
    }
    emit(&pretty(v));
}

pub(crate) fn human(d: &Diagnostic) -> String {
    let at = |s: &tdl::diag::Span| {
        std::fs::read_to_string(&s.file).map_or_else(
            |_| format!("{}:{}", s.file, s.start),
            |t| {
                let (l, c) = tdl::syntax::line_col(&t, s.start);
                format!("{}:{l}:{c}", s.file)
            },
        )
    };
    let mut s = d.primary.as_ref().map_or(String::new(), |p| at(p) + ": ");
    s += &format!("{}: {}", d.code, d.message);
    for l in &d.secondary {
        s += &format!("\n  {}: {}", at(&l.span), l.message);
    }
    for f in &d.fixes {
        s += &format!("\n  fix: {}", f.message);
    }
    for m in &d.macro_stack {
        s += &format!("\n  expanded from {}", at(m));
    }
    s
}

pub(super) fn write_or(out: Option<&PathBuf>, text: String) -> Res<Option<String>> {
    match out {
        Some(p) => write_atomic(p, text.as_bytes()).map(|()| None),
        None => Ok(Some(text)),
    }
}
