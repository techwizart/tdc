//! `tdl schema show` and `find`: what one needs to choose and write a few operators, short enough to read whole.
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdc_schema::resolve::{Fit, any_of};
use tdc_schema::schema::{Class, Menu, ParKind, Param, Params, Target, nearest};

/// Page that nearly every operator has. Its parameters are only named.
const SHARED: &str = "Common";
/// Longer menus, such as lists of fonts, are cut.
const ITEMS: usize = 60;
/// Operators that `find` lists because of their descriptions, unless somebody wants all.
const FOUND: usize = 25;

/// A name as a program writes it, where a space or a tab at its end would not be seen.
fn shown(item: &str) -> String {
    if item.trim() == item { item.into() } else { crate::syntax::quote(item) }
}

fn kind(t: &Target, class: &str, name: &str, p: &Param) -> String {
    let items = |open: &str| match &p.menu {
        None => format!("{open}, items not known"),
        Some(Menu { numbers: Some(most), .. }) => format!("{open}  a number from 0 to {most} as text, items have no names"),
        Some(m) => {
            let more = m.values.len().saturating_sub(ITEMS);
            let rest = if more == 0 { String::new() } else { format!(" ... {more} more: tdl schema inspect {class} {name}") };
            format!("{open}  {}{rest}", m.values.iter().take(ITEMS).map(|v| shown(v)).collect::<Vec<_>>().join(" "))
        }
    };
    match t.kind(class, name) {
        ParKind::Float => "float".into(),
        ParKind::Int => "int".into(),
        ParKind::Bool => "true/false".into(),
        ParKind::Str => "text".into(),
        ParKind::Menu => items("menu"),
        ParKind::OpenMenu if p.menu.is_none() => "text".into(),
        ParKind::OpenMenu => items("text or"),
        ParKind::Pulse => "pulse".into(),
        ParKind::Ref(w) => match t.several(class, name) {
            Fit::Yes => format!("(ref {}), several as [...], or a pattern", any_of(&w)),
            Fit::Open => format!("(ref {})", any_of(&w)),
            Fit::No => format!("one (ref {})", any_of(&w)),
        },
        ParKind::Unknown => match t.catalog.likely(p) {
            Some(_) => format!("not known; the help says {}", p.help_style.as_deref().unwrap_or("nothing")),
            None => format!("not known ({})", p.ty),
        },
    }
}

/// A label, unless it only repeats the name.
fn label<'a>(t: &'a Target, class: &str, name: &str) -> &'a str {
    let l = t.told(class, name).label;
    let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    if plain(l) == plain(name) { "" } else { l }
}

/// What the help says about the parameters of one line, and about their items.
fn details(t: &Target, class: &str, names: &[&str]) -> String {
    let mut out = String::new();
    let mut said: Vec<&str> = vec![];
    for n in names {
        let about = t.told(class, n).about;
        if !about.is_empty() && !said.contains(&about) {
            said.push(about);
            out += &format!("      {about}\n");
        }
    }
    let k = t.catalog.classes.get(class).zip(names.first());
    let Some((m, n)) = k.and_then(|(k, n)| Some((k.params.get(n)?.menu.as_ref()?, n))) else { return out };
    for v in &m.values {
        let (l, about) = (m.labels.get(v).map_or("", String::as_str), t.told_item(class, n, v));
        let gap = if l.is_empty() || about.is_empty() { "" } else { ": " };
        if !(l.is_empty() && about.is_empty()) {
            out += &format!("      {} = {l}{gap}{about}\n", shown(v));
        }
    }
    out
}

fn block(t: &Target, class: &str, all: bool) -> Option<String> {
    let k = t.catalog.classes.get(class)?;
    let wires = t.takes(class).map(|k| {
        let n = match (k.least, k.most) {
            (_, 0) => "no inputs".to_string(),
            (a, b) if a == b => format!("{a} input{}", if a == 1 { "" } else { "s" }),
            (a, _) if k.is_open() => format!("{a} or more inputs"),
            (a, b) => format!("{a} to {b} inputs"),
        };
        if k.certain { n } else { format!("{n} (in {})", k.evidence) }
    });
    let mut out = format!("{class}{}\n", wires.map_or(String::new(), |w| format!("  {w}")));
    if t.creates(class) == Some(false) {
        out += "  TouchDesigner refuses to make a new one, so a program can only have one that is there already\n";
    }
    if let Some(x) = t.tox(class) {
        let list = |v: &[String]| if v.is_empty() { "none".to_string() } else { v.join(" ") };
        out = format!("{class}  a {} from {}  inputs: {}  outputs: {}\n", x.class, x.path, list(&x.inputs), list(&x.outputs));
    }
    let texts = t.texts();
    let about = texts.class(t.host_class(class)).about;
    if !about.is_empty() {
        out += &format!("  {about}\n");
    }
    for (i, about) in texts.inputs(t.host_class(class)) {
        out += &format!("  input {i}: {about}\n");
    }
    if let Some(x) = t.text(class) {
        out += &format!("  {:<18} {}\n", ":content", if x.table { "rows of cells, as [[...] ...]" } else { "text" });
    }
    if t.stands_under(class, None) != Fit::No {
        out += &format!("  {:<18} (ref ...) of the component above it, of the same kind\n", ":under");
    }
    // Neighbours of one group with the same kind share a line.
    let mut rows: Vec<(Vec<&str>, Option<&String>, String)> = vec![];
    let mut shared = vec![];
    for (n, p) in &k.params {
        if p.page == SHARED && !all {
            shared.push(n.as_str());
            continue;
        }
        let mut text =
            if p.ty == Params::SEQUENCE { format!("numbered: {n}0..., {n}1..., as many as needed") } else { kind(t, class, n, p) };
        if let Some(u) = p.group.as_ref().map(|g| format!("{g}unit")).filter(|u| u != n && k.params.contains_key(u)) {
            text += &format!("  unit: {u}");
        }
        if let Some((_, r)) = p.ends() {
            let end = |i: usize| if r.value[i].is_null() { String::new() } else { r.value[i].to_string() };
            text += &format!("  {}..{}", end(0), end(1));
        }
        if p.read_only {
            text += "  read-only";
        }
        // Nothing here means that nobody knows the default.
        if let Some(d) = &p.default {
            text += &format!("  default {}", d.value);
        }
        match rows.last_mut() {
            Some((names, g, same)) if g.is_some() && *g == p.group.as_ref() && *same == text => names.push(n),
            _ => rows.push((vec![n], p.group.as_ref(), text)),
        }
    }
    for (names, _, text) in rows {
        let mut labels: Vec<&str> = names.iter().map(|n| label(t, class, n)).filter(|l| !l.is_empty()).collect();
        labels.dedup();
        let labels = if labels.is_empty() { String::new() } else { format!("  -- {}", labels.join(", ")) };
        out += &format!("  {:<18} {text}{labels}\n", names.join(" "));
        if all {
            out += &details(t, class, &names);
        }
    }
    if !shared.is_empty() {
        out += &format!("  + common (described with --all): {}\n", shared.join(" "));
    }
    if all && !k.hidden.is_empty() {
        let names: Vec<&str> = k.hidden.keys().map(String::as_str).collect();
        out += &format!("  + hidden in TouchDesigner, no program can set them: {}\n", names.join(" "));
    }
    Some(out)
}

/// Text for all names, and whether every one of them is known.
pub fn show(t: &Target, classes: &[String], all: bool) -> (String, bool) {
    let mut good = true;
    let one = |c: &String| {
        block(t, c, all).unwrap_or_else(|| {
            good = false;
            let near = nearest(c, t.catalog.classes.keys().map(String::as_str));
            format!("{c}  is not in the catalog{}\n", near.map_or(String::new(), |n| format!("; did you mean {n}?")))
        })
    };
    let mut text = classes.iter().map(one).collect::<Vec<_>>().join("\n");
    if let Some(why) = &t.texts().problem {
        text += &format!("\nnote: {why}\n");
    } else if !all && good {
        text += "\n--all describes every parameter and menu item; `tdl schema inspect CLASS PARAMETER` one of them\n";
    }
    (text, good)
}

/// Operators that a word, or every one of several words, is about: by name, by the name of a parameter, or by what the help says.
pub fn find(t: &Target, words: &str, family: Option<&str>, all: bool) -> Value {
    let words: Vec<String> = words.to_lowercase().split_whitespace().map(String::from).collect();
    let family = family.map(str::to_uppercase);
    let hit = |s: &str| {
        let s = s.to_lowercase();
        !words.is_empty() && words.iter().all(|w| s.contains(w))
    };
    let of = t.catalog.classes.iter().filter(|(_, k)| family.as_ref().is_none_or(|f| k.family == *f));
    let (named, rest): (Vec<_>, Vec<_>) = of.partition(|(n, _)| hit(n));
    let mut by_param: BTreeMap<&str, Vec<&String>> = BTreeMap::new();
    let mut about: Vec<(&str, String)> = vec![];
    let mut in_param: Vec<(&str, Vec<String>)> = vec![];
    for (n, k) in rest {
        let names: Vec<&String> = k.params.keys().filter(|p| hit(p)).collect();
        if !names.is_empty() {
            by_param.insert(n, names);
        }
        let c = t.texts().class(t.host_class(n));
        if hit(&format!("{} {}", c.label, c.about)) {
            about.push((n, c.about.into()));
        } else {
            in_param.push((n, described(t, n, k, &hit)));
        }
    }
    in_param.retain(|x| !x.1.is_empty());
    // Many parameters about a subject mean an operator about it.
    in_param.sort_by_key(|x| std::cmp::Reverse(x.1.len()));
    let left = if all { usize::MAX } else { FOUND };
    let more = about.len().saturating_sub(left) + in_param.len().saturating_sub(left);
    let short = |v: Vec<String>| if all { v } else { v.into_iter().take(3).collect() };
    let mut out = json!({
        "ok": true,
        "classes": named.iter().map(|r| r.0).collect::<Vec<_>>(),
        "with_parameter": by_param,
        "described_as": about.into_iter().take(left).collect::<BTreeMap<_, _>>(),
        "described_in_parameters": in_param.into_iter().take(left).map(|(n, v)| json!({"class": n, "hits": v.len(), "such_as": short(v)})).collect::<Vec<_>>(),
    });
    let rest = (more > 0).then(|| format!("{more} more operators mention it; list them with --all, or name a family"));
    let notes: Vec<String> = rest.into_iter().chain(t.texts().problem.clone()).collect();
    if !notes.is_empty() {
        out["notes"] = json!(notes);
    }
    out
}

/// Parameters whose label or description fits. The page that nearly every operator has is no sign of a subject.
fn described(t: &Target, class: &str, k: &Class, hit: &dyn Fn(&str) -> bool) -> Vec<String> {
    let one = |(n, p): (&String, &Param)| {
        let s = t.told(class, n);
        (p.page != SHARED && !hit(n) && hit(&format!("{} {}", s.label, s.about)))
            .then(|| format!("{n}: {}", if s.about.is_empty() { s.label } else { s.about }))
    };
    k.params.iter().filter_map(one).collect()
}
