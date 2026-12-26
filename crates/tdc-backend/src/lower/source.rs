//! Static reading of foreign source text: includes, brackets, uniforms and callbacks. Nothing here compiles or runs code.
use tdc_schema::rules::{ForeignKind, Language};
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_types::types::{Extern, Ty};

/// Files named by `#include` directives. Spaces, comments and line continuations do not hide one.
pub(super) fn includes(text: &str) -> Vec<String> {
    let text = uncommented(&text.replace("\\\r\n", "").replace("\\\n", ""), false);
    let directive = |l: &str| {
        l.trim()
            .strip_prefix('#')
            .and_then(|l| l.trim_start().strip_prefix("include"))
            .map(|l| l.trim().trim_matches(['"', '<', '>']).to_string())
    };
    text.lines().filter_map(directive).collect()
}

/// Whether a text can stand in a parameter as one Python expression: one line, with every bracket and quote closed.
pub fn one_expression(s: &str) -> bool {
    !s.trim().is_empty() && !s.contains(['\n', '\r']) && !s.trim_start().starts_with('=') && balanced(s)
}

fn balanced(s: &str) -> bool {
    let (mut stack, mut quote, mut skip) = (vec![], None, false);
    for c in s.chars() {
        if skip {
            skip = false;
        } else if let Some(q) = quote {
            match c {
                '\\' => skip = true,
                c if c == q => quote = None,
                _ => {}
            }
        } else {
            match c {
                '\'' | '"' => quote = Some(c),
                '#' | ';' => return false,
                '(' | '[' | '{' => stack.push(c),
                ')' | ']' | '}' => {
                    let open = [('(', ')'), ('[', ']'), ('{', '}')].iter().find(|p| p.1 == c).expect("listed").0;
                    if stack.pop() != Some(open) {
                        return false;
                    }
                }
                _ => {}
            }
        }
    }
    stack.is_empty() && quote.is_none()
}

/// Text without comments, so that declarations inside comments do not count. Python strings are emptied too.
fn uncommented(text: &str, python: bool) -> String {
    let mut o = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let end = |s: &str, stop: &str| s.find(stop).unwrap_or(s.len());
        if (python && c == '#') || (!python && rest.starts_with("//")) {
            rest = &rest[end(rest, "\n")..];
        } else if !python && rest.starts_with("/*") {
            rest = rest.get(2 + end(&rest[2..], "*/") + 2..).unwrap_or("");
            o.push(' ');
        } else if python && (c == '\'' || c == '"') {
            let long = c.to_string().repeat(3);
            let quote = if rest.starts_with(&long) { long } else { c.to_string() };
            rest = &rest[quote.len()..];
            while !rest.is_empty() && !rest.starts_with(&quote) {
                let skip = if rest.starts_with('\\') { 2 } else { 1 };
                rest = rest.char_indices().nth(skip).map_or("", |(i, _)| &rest[i..]);
            }
            rest = rest.get(quote.len()..).unwrap_or("");
            o.push_str("''");
        } else {
            o.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    o
}

/// Identifiers, numbers and single punctuation characters.
fn tokens(src: &str) -> Vec<&str> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = vec![];
    let mut rest = src.trim_start();
    while let Some(c) = rest.chars().next() {
        let n = if word(c) { rest.find(|c| !word(c)).unwrap_or(rest.len()) } else { c.len_utf8() };
        out.push(&rest[..n]);
        rest = rest[n..].trim_start();
    }
    out
}

/// Name and type of every declared uniform. Arrays have `[]` after the type, blocks have the type `block`.
fn uniforms(t: &[&str]) -> Vec<(String, String)> {
    let mut out = vec![];
    let at = |i: usize| t.get(i).copied().unwrap_or(";");
    let close = |mut i: usize| {
        while !matches!(at(i), "]" | ";") {
            i += 1;
        }
        i + 1
    };
    for start in (0..t.len()).filter(|i| t[*i] == "uniform") {
        let mut i = start + 1;
        while ["highp", "mediump", "lowp", "readonly", "writeonly", "coherent", "restrict", "volatile"].contains(&at(i)) {
            i += 1;
        }
        let mut ty = at(i).to_string();
        i += 1;
        if at(i) == "{" {
            out.push((ty, "block".into()));
            continue;
        }
        if at(i) == "[" {
            ty += "[]";
            i = close(i);
        }
        loop {
            let name = at(i).to_string();
            i += 1;
            let array = at(i) == "[";
            out.push((name, if array { format!("{ty}[]") } else { ty.clone() }));
            // An initializer may contain commas inside brackets.
            let mut depth = 0;
            while at(i) != ";" && !(at(i) == "," && depth == 0) {
                depth += match at(i) {
                    "(" | "[" | "{" => 1,
                    ")" | "]" | "}" => -1,
                    _ => 0,
                };
                i += 1;
            }
            if at(i) == ";" {
                break;
            }
            i += 1;
        }
    }
    out
}

/// Texts of the arguments of the last `def entry(...)` at the top level. `None`: no such function.
fn arguments(src: &str, entry: &str) -> Option<Vec<String>> {
    let mut at = 0;
    let mut found = None;
    for l in src.split_inclusive('\n') {
        let open = l.strip_prefix("def ").and_then(|r| r.trim_start().strip_prefix(entry)).filter(|r| r.trim_start().starts_with('('));
        if let Some(r) = open {
            found = Some(at + l.len() - r.len() + r.find('(').expect("checked") + 1);
        }
        at += l.len();
    }
    let mut depth = 0;
    let mut parts = vec![String::new()];
    for c in src[found?..].chars() {
        match c {
            ')' if depth == 0 => break,
            ',' if depth == 0 => {
                parts.push(String::new());
                continue;
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        parts.last_mut().expect("never empty").push(c);
    }
    Some(parts)
}

/// Whether a function with these arguments accepts exactly one positional argument.
fn takes_one(arguments: &[String]) -> bool {
    let (mut most, mut least, mut rest, mut named) = (0, 0, false, false);
    for p in arguments.iter().map(|p| p.trim()).filter(|p| !p.is_empty() && *p != "/" && !p.starts_with("**")) {
        let optional = p.contains('=');
        if p.starts_with('*') {
            named = true;
            rest |= p.len() > 1;
        } else if named {
            // A required keyword-only argument is never supplied by the host.
            least += if optional { 0 } else { 2 };
        } else {
            most += 1;
            least += usize::from(!optional);
        }
    }
    least <= 1 && (most >= 1 || rest)
}

/// Static comparison of a source file with its declared interface. Returns facts that stay open.
/// Compilation stays a host check.
pub fn interface(e: &Extern, kind: &ForeignKind, text: &str) -> Res<Vec<String>> {
    let python = kind.language == Language::Python;
    let src = uncommented(text, python);
    if python { python_interface(e, kind, &src).map(|()| vec![]) } else { shader_interface(e, &src) }
}

fn mismatch(code: &str, e: &Extern, m: String) -> Box<Diagnostic> {
    Diagnostic::error(code, m).at(&e.span).contract(&format!("extern {}", e.asset))
}

fn python_interface(e: &Extern, kind: &ForeignKind, src: &str) -> Res<()> {
    let entry = e.entry.as_deref().unwrap_or_default();
    let Some(arguments) = arguments(src, entry) else {
        return Err(mismatch("E622", e, format!("{:?} does not define callback `{entry}`", e.asset)));
    };
    match kind.callbacks.get(entry) {
        Some(arg) if !takes_one(&arguments) => {
            Err(mismatch("E622", e, format!("callback `{entry}` of {:?} must accept one argument, `{arg}`", e.asset)))
        }
        _ => Ok(()),
    }
}

fn shader_interface(e: &Extern, src: &str) -> Res<Vec<String>> {
    let bad = |m: String| Err(mismatch("E621", e, m));
    if !balanced(&src.replace(['#', ';', '\''], " ")) {
        return bad(format!("{:?} has unbalanced brackets", e.asset));
    }
    let words = tokens(src);
    if !words.windows(2).any(|w| w == ["void", "main"]) {
        return bad(format!("{:?} has no `void main`", e.asset));
    }
    let declared = uniforms(&words);
    let mut open = vec![];
    for (name, ty) in &e.uniforms {
        let want = shader_type(ty);
        match declared.iter().find(|d| d.0 == *name) {
            Some((_, t)) if *t == want => {}
            Some((_, t)) => return bad(format!("uniform `{name}` is {t} in {:?}, declared as {want}", e.asset)),
            None => return bad(format!("uniform `{name}` is not declared in {:?}", e.asset)),
        }
        if words.iter().filter(|w| *w == name).count() == 1 {
            open.push(format!("uniform `{name}` is never read by {:?}", e.asset));
        }
    }
    // TouchDesigner declares uniforms of its own with these prefixes.
    let undeclared = |n: &str| !n.starts_with("sTD") && !n.starts_with("uTD") && !e.uniforms.iter().any(|u| u.0 == n);
    if let Some((n, _)) = declared.iter().find(|d| undeclared(&d.0)) {
        return bad(format!("uniform `{n}` of {:?} is missing from the contract", e.asset));
    }
    for w in words.windows(3).filter(|w| w[0].starts_with("sTD") && w[0].ends_with("Inputs") && w[1] == "[") {
        if w[2].trim_end_matches(['u', 'U']).parse::<usize>().is_ok_and(|n| n >= e.inputs.len()) {
            return bad(format!("{:?} samples input {}, but only {} are declared", e.asset, w[2], e.inputs.len()));
        }
    }
    Ok(open)
}

/// Name of a type in a shader.
fn shader_type(ty: &Ty) -> String {
    match ty {
        Ty::F32 => "float".into(),
        Ty::Int => "int".into(),
        Ty::Vec(n, _) => format!("vec{n}"),
        t => t.to_string(),
    }
}
