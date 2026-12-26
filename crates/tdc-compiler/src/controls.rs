//! Controls of a component: sliders, switches and texts that a person moves in the host. `(component [speed (slider 0.5 0.0 2.0)] body)`.
//! The program owns which controls there are; their positions belong to the person and are never compared.
use crate::check::{Args, Checker};
use serde_json::{Value as Json, json};
use tdc_syntax::diag::Res;
use tdc_syntax::syntax::{Node, Syn};
use tdc_types::scalar::Lit;
use tdc_types::types::{Control, Expr, FAMILIES, Ty};

mod print;
pub use print::{Named, names, print};

/// Kinds of controls, in brackets of a component only, so a program may use the names for its own macros. Form, kind, parts.
/// A kind with parts gives a record with one number per part.
const KINDS: &[(&str, &str, &[&str])] = &[
    ("slider", "float", &[]),
    ("toggle", "toggle", &[]),
    ("button", "pulse", &[]),
    ("hold", "momentary", &[]),
    ("choice", "choice", &[]),
    ("combo", "combo", &[]),
    ("text", "text", &[]),
    ("file", "file", &[]),
    ("save-file", "savefile", &[]),
    ("folder", "folder", &[]),
    ("pick", "pick", &[]),
    ("color", "color", &["r", "g", "b"]),
    ("rgba", "rgba", &["r", "g", "b", "a"]),
    ("xy", "xy", &["x", "y"]),
    ("xyz", "xyz", &["x", "y", "z"]),
    ("xyzw", "xyzw", &["x", "y", "z", "w"]),
    ("uv", "uv", &["u", "v"]),
    ("uvw", "uvw", &["u", "v", "w"]),
    ("wh", "wh", &["w", "h"]),
];

pub const NAMES: [&str; KINDS.len()] = {
    let mut names = [""; KINDS.len()];
    let mut i = 0;
    while i < names.len() {
        names[i] = KINDS[i].0;
        i += 1;
    }
    names
};

/// What `pick` can hold besides the operator families.
const PICKS: [&str; 4] = ["OP", "Object", "PanelCOMP", "TOPMulti"];

/// Names of the parts of a control, empty for a single value.
pub(crate) fn parts(kind: &str) -> &'static [&'static str] {
    KINDS.iter().find(|k| k.1 == kind).map_or(&[], |k| k.2)
}

/// Name of the parameter: the host wants one capital letter and then small letters and digits.
fn host_name(n: &str) -> Option<String> {
    let plain: String = n.chars().filter(|c| !matches!(c, '-' | '_')).collect();
    let ok = plain.starts_with(|c: char| c.is_ascii_alphabetic()) && plain.chars().all(|c| c.is_ascii_alphanumeric());
    ok.then(|| plain[..1].to_uppercase() + &plain[1..].to_lowercase())
}

/// Name of the parameter that holds a header.
fn header_name(text: &str) -> String {
    let plain: String = text.chars().filter(char::is_ascii_alphanumeric).collect();
    format!("Header{}", plain.to_lowercase())
}

/// Label of a control that states none.
fn label_of(name: &str) -> String {
    let l = name.replace(['-', '_'], " ");
    l[..1].to_uppercase() + &l[1..]
}

/// Checks the binding vector and brings its names into scope. The caller removes them again.
/// `:page "Name"` and `:header "Text"` stand between the controls and count for what follows.
pub(crate) fn bind(c: &mut Checker, bs: &[Syn]) -> Res<Vec<Control>> {
    let mut out: Vec<Control> = vec![];
    let mut taken: Vec<String> = vec![];
    let mut page: Option<String> = None;
    for b in bs.chunks(2) {
        let [n, form] = b else { return Err(b[0].error("E103", "controls are name/form pairs")) };
        let k = match n.kw() {
            Some(k) => match separator(n, k, form)? {
                Separator::Page(p) => {
                    page = Some(p);
                    continue;
                }
                Separator::Header(k) => k,
            },
            None => control(c, n, form, &out)?,
        };
        let own =
            if parts(k.kind).is_empty() { vec![k.name.clone()] } else { parts(k.kind).iter().map(|p| format!("{}{p}", k.name)).collect() };
        if let Some(x) = own.iter().find(|x| taken.contains(x)) {
            return Err(n.error("E202", format!("two controls would share the parameter name `{x}`")));
        }
        taken.extend(own);
        out.push(Control { page: page.clone(), ..k });
    }
    Ok(out)
}

enum Separator {
    Page(String),
    Header(Control),
}

fn separator(n: &Syn, k: &str, form: &Syn) -> Res<Separator> {
    let Node::Str(text) = &form.node else { return Err(form.error("E211", format!("`:{k}` takes a text in quotes"))) };
    if text.trim().is_empty() {
        return Err(form.error("E211", format!("the text of `:{k}` is empty")));
    }
    match k {
        "page" => Ok(Separator::Page(text.clone())),
        "header" => Ok(Separator::Header(Control {
            binder: String::new(),
            name: header_name(text),
            label: text.clone(),
            kind: "header",
            args: vec![],
            options: vec![],
            page: None,
            span: form.span().clone(),
        })),
        _ => Err(n.error("E211", "between controls stand only `:page \"Name\"` and `:header \"Text\"`")),
    }
}

/// `name (form ...)`. The caller adds the page.
fn control(c: &mut Checker, n: &Syn, form: &Syn, before: &[Control]) -> Res<Control> {
    let name = n.sym().ok_or_else(|| n.error("E103", "a control needs a name"))?;
    let host = host_name(&name.text)
        .ok_or_else(|| n.error("E202", format!("`{}` cannot name a control; use letters, digits and `-`", name.text)))?;
    let (kind, args, options, ty) = form_of(c, form, before)?;
    if let Some(k) = before.iter().find(|k| k.binder == name.text) {
        let d = n.error("E202", format!("`{}` names two controls, and the second would hide the first", name.text));
        // One with parts and one without can stand side by side in the host, where both have this name.
        let apart = parts(k.kind).is_empty() != parts(kind).is_empty();
        let more = if apart { format!("; `{}-` keeps the name in TouchDesigner", name.text) } else { String::new() };
        return Err(d.fix(format!("give the second another name{more}"), None));
    }
    c.scope.push((name.clone(), ty));
    let label = label_of(&name.text);
    Ok(Control { binder: name.text.clone(), name: host, label, kind, args, options, page: None, span: form.span().clone() })
}

type Form = (&'static str, Vec<Expr>, Vec<(String, Json)>, Ty);

fn live(t: Ty) -> Ty {
    Ty::Driver(Box::new(t))
}

fn form_of(c: &mut Checker, s: &Syn, before: &[Control]) -> Res<Form> {
    let bad = |m: &str| s.error("E211", m.to_string());
    let no_form = || {
        let (last, others) = NAMES.split_last().expect("there are kinds");
        bad(&format!("a control is a {} or {last}", others.join(", ")))
    };
    let items = s.list().ok_or_else(no_form)?;
    let head = items.first().and_then(Syn::sym).map_or("", |n| n.text.as_str());
    let Some((_, kind, own)) = KINDS.iter().find(|k| k.0 == head) else { return Err(no_form()) };
    let a = crate::check::split_args(&items[1..])?;
    let mut options = options(&a, kind, before)?;
    let args = &a.pos;
    let mut all = |t: &Ty| args.iter().map(|a| c.want_static(a, t, "a value of a control")).collect::<Res<Vec<_>>>();
    if !own.is_empty() {
        if args.len() != own.len() {
            return Err(bad(&format!("`{head}` takes {} numbers", own.len())));
        }
        return Ok((kind, all(&Ty::F32)?, options, Ty::Rec(own.iter().map(|p| (p.to_string(), live(Ty::F32))).collect())));
    }
    Ok(match (head, args.len()) {
        ("slider", 3) if args.iter().all(|a| matches!(a.node, Node::Int(_))) => ("int", all(&Ty::Int)?, options, live(Ty::Int)),
        ("slider", 3) => (kind, all(&Ty::F32)?, options, live(Ty::F32)),
        ("slider", _) => return Err(bad("a slider is `(slider start min max)`")),
        ("toggle", 1) => (kind, all(&Ty::Bool)?, options, live(Ty::Bool)),
        ("toggle", _) => return Err(bad("a toggle is `(toggle true)` or `(toggle false)`")),
        ("button" | "hold", 0) => (kind, vec![], options, live(Ty::Bool)),
        ("text" | "file" | "save-file" | "folder", 0 | 1) => (kind, all(&Ty::Str)?, options, live(Ty::Str)),
        ("choice" | "combo", 2) => {
            let start = c.want_static(args[0], &Ty::Str, "the first choice")?;
            let list = c.want_static(args[1], &Ty::List(Box::new(Ty::Str)), "the choices")?;
            (kind, vec![start, list], options, live(Ty::Str))
        }
        ("choice" | "combo", _) => return Err(bad("a choice is `(choice \"a\" [\"a\" \"b\"])`")),
        ("pick", 1 | 2) => {
            let what = args[0].sym().map_or("", |n| n.text.as_str());
            if !FAMILIES.contains(&what) && !PICKS.contains(&what) {
                return Err(bad("`pick` names what it accepts: OP, CHOP, TOP, SOP, POP, DAT, COMP, MAT, Object, PanelCOMP or TOPMulti"));
            }
            options.push(("of".into(), Json::from(what)));
            let start = args[1..].iter().map(|a| c.want_static(a, &Ty::Str, "the path of an operator")).collect::<Res<_>>()?;
            let class = match what {
                "Object" => "ObjectCOMP",
                "TOPMulti" => "TOP",
                w => w,
            };
            (kind, start, options, live(Ty::Ref(class.into())))
        }
        _ => return Err(bad(&format!("`{head}` does not take {} values", args.len()))),
    })
}

/// Keyword arguments of a control. Its kind decides which make sense.
fn options(a: &Args, kind: &str, before: &[Control]) -> Res<Vec<(String, Json)>> {
    let several = !parts(kind).is_empty();
    let mut options = vec![];
    for (k, at, v) in &a.kw {
        let value = match (*k, &v.node) {
            ("help" | "label", Node::Str(t)) => Json::from(t.clone()),
            ("line" | "locked", Node::Bool(b)) => Json::from(*b),
            ("clamp", Node::Bool(b)) if kind == "float" || several => Json::from(*b),
            ("min" | "max", Node::Int(i)) if several => Json::from(*i as f64),
            ("min" | "max", Node::Dec(d, _)) if several => Json::from(*d),
            ("enable", Node::Sym(n)) => {
                let k = before.iter().rev().find(|k| k.binder == n.text && matches!(k.kind, "toggle" | "momentary"));
                Json::from(k.ok_or_else(|| v.error("E211", "`:enable` names a toggle that stands before this control"))?.name.clone())
            }
            ("page" | "header", _) => {
                return Err(at.error("E211", format!("`:{k} \"Text\"` stands between the controls, in front of those it is for, not inside one")));
            }
            _ => return Err(at.error("E211", "options are :label \"text\" :help \"text\" :line true :locked true :enable a-toggle, and for numbers :clamp false; :min and :max where a control has several numbers")),
        };
        options.push((k.to_string(), value));
    }
    Ok(options)
}

/// What the host needs to know about one control. Errors are plain sentences.
pub(crate) fn describe(k: &Control, v: &[Lit], choices: &[String]) -> Result<Json, String> {
    let mut o = json!({"name": k.name, "label": k.label, "kind": k.kind});
    if let Some(p) = &k.page {
        o["page"] = json!(p);
    }
    for (n, x) in &k.options {
        o[n] = x.clone();
    }
    match k.kind {
        "int" | "float" => {
            let n: Vec<f64> = v.iter().filter_map(Lit::f64).collect();
            let free = o["clamp"] == json!(false);
            if n[1] >= n[2] || !free && (n[0] < n[1] || n[0] > n[2]) {
                return Err("a slider is `(slider start min max)` with min < max and the start between them".into());
            }
            (o["default"], o["min"], o["max"]) = (v[0].json(), v[1].json(), v[2].json());
        }
        "header" | "pulse" | "momentary" => {}
        "choice" | "combo" => {
            let start = v[0].json();
            let double = choices.iter().enumerate().any(|(i, x)| x.is_empty() || choices[..i].contains(x));
            if double || choices.is_empty() || k.kind == "choice" && !choices.iter().any(|x| start == json!(x)) {
                return Err("the choices must differ, and the start must be one of them".into());
            }
            (o["default"], o["choices"]) = (start, json!(choices));
        }
        _ if !parts(k.kind).is_empty() => {
            if o["min"].as_f64().zip(o["max"].as_f64()).is_some_and(|(a, b)| a >= b) {
                return Err("`:min` must be below `:max`".into());
            }
            o["default"] = v.iter().map(Lit::json).collect();
        }
        _ => o["default"] = v.first().map_or(json!(""), Lit::json),
    }
    Ok(o)
}
