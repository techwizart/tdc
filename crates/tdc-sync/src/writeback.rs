//! Moves one override into the source text. Allowed only when exactly one literal can absorb it, and
//! accepted only after recompilation shows exactly that one changed field.
use serde_json::Value;
use tdc_compiler::compiler::Native;
use tdc_schema::canon::{canonical, es_number, sha256_hex};
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_syntax::syntax::{Cst, quote};

/// New text of the file that holds the literal.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub file: String,
    pub before: String,
    pub after: String,
    pub text: String,
}

fn refuse(id: &str, field: &str, m: impl Into<String>) -> Box<Diagnostic> {
    Diagnostic::error("E510", format!("{id}#{field} cannot be written back: {}; keep it as an override", m.into())).path(id)
}

/// `read` returns the current text of a source file. `rebuild` compiles with one file replaced.
pub fn write_back(
    now: &Native,
    id: &str,
    field: &str,
    value: &Value,
    read: impl Fn(&str) -> Res<String>,
    rebuild: impl Fn(&str, &str) -> Res<Native>,
) -> Res<Edit> {
    let fail = |m: String| refuse(id, field, m);
    if let Some(with) = now.graph.optimized.as_ref().and_then(|o| o.shared.get(id)) {
        return Err(Diagnostic::error(
            "E521",
            format!("{id}#{field} has no single source: this operator also computes {}", with.join(", ")),
        )
        .path(id));
    }
    let param = field.strip_prefix("par.").ok_or_else(|| fail("only constant parameters have a source literal".into()))?;
    let origins: Vec<_> =
        now.origins.entries.iter().filter(|o| o.physical == id && matches!(&o.field, Some(f) if f == field || f == param)).collect();
    let [o] = origins[..] else { return Err(fail(format!("{} origins were recorded", origins.len()))) };
    let (Some("unique_literal"), [span]) = (o.inverse.as_deref(), &o.spans[..]) else {
        return Err(fail("the value does not come from a single literal of its own".into()));
    };
    if value["mode"] != "constant" {
        return Err(fail("the new driver is not a constant".into()));
    }
    let text = read(&span.file)?;
    if now.origins.files.get(&span.file) != Some(&sha256_hex(text.as_bytes())) {
        return Err(fail("the source file changed after the build".into()));
    }
    let old = &text[span.start..span.end];
    let new = match &value["value"] {
        Value::Bool(b) => b.to_string(),
        Value::String(s) => quote(s),
        Value::Number(n) => match (n.as_i64(), old.contains(['.', 'e', 'E'])) {
            (Some(i), false) => i.to_string(),
            _ => {
                let s = es_number(n.as_f64().unwrap_or_default());
                if s.contains(['.', 'e']) { s } else { s + ".0" }
            }
        },
        _ => return Err(fail("the value has no literal form".into())),
    };
    let after = Cst::parse(&span.file, &text)?.replace(span, &new)?;
    let next = rebuild(&span.file, &after)?;
    let (a, b) = (now.graph.all_fields(), next.graph.all_fields());
    let mut changed = vec![];
    for k in a.keys().chain(b.keys().filter(|k| !a.contains_key(*k))) {
        let (x, y) = (a.get(k).cloned().unwrap_or_default(), b.get(k).cloned().unwrap_or_default());
        changed.extend(
            x.keys().chain(y.keys().filter(|f| !x.contains_key(*f))).filter(|f| x.get(*f) != y.get(*f)).map(|f| (k.clone(), f.clone())),
        );
    }
    let got = b.get(id).and_then(|f| f.get(field)).map(canonical);
    if changed != [(id.to_string(), field.to_string())] || got != Some(canonical(value)) {
        return Err(fail(format!("the edited program changes {} fields or yields another value", changed.len())));
    }
    Ok(Edit { file: span.file.clone(), before: old.into(), after: new, text: after })
}
