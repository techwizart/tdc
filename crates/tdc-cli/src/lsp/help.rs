//! Help texts of the editor as Markdown: for classes, parameters, flags, words of the language and definitions.
use super::words::{RESERVED, Word};
use crate::resolve::{Fit, Flag, Resolution, State, any_of};
use crate::schema::{Class, Menu, ParKind, Param, Property, Target};

fn kind_name(k: &ParKind) -> String {
    match k {
        ParKind::Float => "number".into(),
        ParKind::Int => "whole number".into(),
        ParKind::Bool => "true or false".into(),
        ParKind::Str => "text".into(),
        ParKind::Menu | ParKind::OpenMenu => "menu".into(),
        ParKind::Pulse => "pulse".into(),
        ParKind::Ref(x) => format!("(ref {})", any_of(x)),
        ParKind::Unknown => "unknown".into(),
    }
}

pub(super) fn flag_help(f: &Flag) -> String {
    format!("**:{}** flag\n\n{}\n\n{}", f.name, f.about, f.source)
}

/// A text of the help as Markdown that shows its signs instead of obeying them.
pub(super) fn plain(text: &str) -> String {
    text.chars().fold(String::new(), |mut s, c| {
        if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#') {
            s.push('\\');
        }
        s.push(c);
        s
    })
}

fn item_help(class: &str, name: &str, m: &Menu, value: &str, t: &Target) -> String {
    let (label, about) = (m.labels.get(value).map_or("", String::as_str), t.told_item(class, name, value));
    let gap = if label.is_empty() || about.is_empty() { "" } else { ": " };
    let words = format!("{}{gap}{}", plain(label), plain(about));
    format!("`\"{value}\"`{}{words}", if words.is_empty() { "" } else { " " })
}

/// Kind of a parameter and its label, short enough for a list.
pub(super) fn param_line(class: &str, name: &str, t: &Target) -> String {
    let label = t.told(class, name).label;
    format!("{}{}{label}", kind_name(&t.kind(class, name)), if label.is_empty() { "" } else { ", " })
}

pub(super) fn param_help(class: &str, name: &str, p: &Param, t: &Target) -> String {
    let told = t.told(class, name);
    let label = if told.label.is_empty() { String::new() } else { format!(" ({})", told.label) };
    let mut s = format!("**:{name}**{label} of `{class}`: {}\n\n", kind_name(&t.kind(class, name)));
    if !told.about.is_empty() {
        s += &format!("{}\n\n", plain(told.about));
    }
    s += &format!("Page {}", p.page);
    if let Some(most) = p.menu.as_ref().and_then(|m| m.numbers) {
        s += &format!("\n\nMenu: the items have numbers and no names. Write a number from 0 to {most} as text");
    } else if let Some(m) = &p.menu {
        let items: Vec<String> = m.values.iter().map(|v| item_help(class, name, m, v, t)).collect();
        // Names alone stand in one line.
        let gap = if items.iter().any(|i| i.contains(' ')) { "\n- " } else { " " };
        s += &format!("\n\nMenu:{gap}{}", items.join(gap));
    }
    for (what, f) in [("Default", p.default.as_ref()), ("Range", p.ends().map(|e| e.1))] {
        if let Some(f) = f {
            let how = if f.evidence.measured() { "as TouchDesigner tells" } else { "from the help, not measured" };
            s += &format!("\n\n{what}: `{}` ({how})", f.value);
        }
    }
    for (what, of) in [("Menu", Property::Menu), ("Default", Property::Default)] {
        let why = match t.state(class, name, p, of) {
            State::Dynamic => "differs from one operator to the next",
            State::Filtered => "TouchDesigner told it, and it was left out because it may name something on one computer",
            _ => continue,
        };
        s += &format!("\n\n{what}: {why}");
    }
    if let Some(r) = t.reference(class, name) {
        s += match r.several {
            Fit::Yes => "\n\nTakes several operators, `[(ref a) (ref b)]`, or a pattern of names, `\"geo* ^geo7\"`",
            Fit::Open => "\n\nWhether it takes several operators or a pattern is not known",
            Fit::No => "\n\nTakes one operator",
        };
    }
    for r in t.settings(class, name) {
        let mode = r.when.as_ref().map(|w| (&w.param, w.is.iter().map(|v| format!("`{v}`")).collect::<Vec<_>>().join(" or ")));
        if let (Some(a), Some(b), false) = (r.min, r.max, r.runtime) {
            let only = mode.as_ref().map_or(String::new(), |(p, is)| format!(" while `:{p}` is {is}"));
            s += &format!("\n\nFrom {a} to {b}{only}");
        }
        if let Some(o) = &r.not_above {
            s += &format!("\n\nNot greater than `:{o}`");
        }
        if let Some(o) = r.needs.first() {
            let v = r.value.iter().map(|v| format!("`{v}`")).collect::<Vec<_>>().join(" or ");
            s += &format!("\n\n{v} needs `:{o}`");
        }
        if let Some((p, is)) = mode.filter(|_| !r.ranged()) {
            s += &format!("\n\nCounts only while `:{p}` is {is}");
        }
    }
    // Differences that are settled are no news for the reader.
    for f in t.findings_of(class, name, p).iter().filter(|f| f.resolution == Resolution::Unresolved) {
        s += &format!("\n\nNote: {}; {}", f.conflict, f.why);
    }
    if RESERVED.iter().any(|r| r.0.strip_prefix(':') == Some(name)) {
        s += &format!("\n\nWritten `:pars {{:{name} ...}}`, because `:{name}` is a word of the language");
    }
    s
}

pub(super) fn class_help(name: &str, c: &Class, t: &Target) -> String {
    // The catalog names the help page of a class by its file.
    let page = c.doc.as_deref().unwrap_or(name).trim_end_matches(".htm");
    let title = page.replace('_', " ");
    let mut pages: Vec<&str> = c.params.values().map(|p| p.page.as_str()).filter(|p| !p.is_empty()).collect();
    pages.sort_unstable();
    pages.dedup();
    let mut s = format!("**{title}**\n\n");
    let own = t.host_class(name);
    let about = t.texts().class(own).about;
    if !about.is_empty() {
        s += &format!("{}\n\n", plain(about));
    }
    for (i, about) in t.texts().inputs(own) {
        s += &format!("Input {i}: {}\n\n", plain(about));
    }
    s + &format!("{} parameters. Pages: {}\n\n[Help](https://docs.derivative.ca/{})", c.params.len(), pages.join(", "), page)
}

pub(super) fn call(name: &str, args: &str) -> String {
    if args.is_empty() { format!("({name})") } else { format!("({name} {args})") }
}

pub(super) fn word_help(w: &Word) -> String {
    format!("```tdl\n{}\n```\n{}", w.calls.iter().map(|c| call(w.name, c)).collect::<Vec<_>>().join("\n"), w.about)
}

pub(super) fn made_help(name: &str, kind: &str, calls: &[Vec<String>], doc: &str) -> String {
    let lines: Vec<String> = if calls.is_empty() { vec![name.into()] } else { calls.iter().map(|c| call(name, &c.join(" "))).collect() };
    let gap = if doc.is_empty() { "" } else { "\n\n" };
    format!("```tdl\n{}\n```\n{kind}{gap}{doc}", lines.join("\n"))
}
