//! Controls of a component: sliders, switches and texts that a person moves in the host. `(component [speed (slider 0.5 0.0 2.0)] body)`.
//! The program owns which controls there are; their positions belong to the person and are never compared.
use crate::check::{Args, Checker};
use serde_json::{Value as Json, json};
use std::rc::Rc;
use tdc_schema::controls::{self as table, in_block, parts};
use tdc_syntax::diag::Res;
use tdc_syntax::syntax::{Node, Syn};
use tdc_types::scalar::Lit;
use tdc_types::types::{Control, Expr, FAMILIES, Own, Ty};

mod print;
pub use print::{Named, names, print};

/// Kinds of controls, in brackets of a component only, so a program may use the names for its own macros. Form and kind.
/// A kind with parts gives a record with one number per part.
const KINDS: &[(&str, &str)] = &[
    ("slider", "float"),
    ("toggle", "toggle"),
    ("button", "pulse"),
    ("hold", "momentary"),
    ("choice", "choice"),
    ("combo", "combo"),
    ("text", "text"),
    ("file", "file"),
    ("save-file", "savefile"),
    ("folder", "folder"),
    ("pick", "pick"),
    ("python", "python"),
    ("sequence", "sequence"),
    ("color", "color"),
    ("rgba", "rgba"),
    ("xy", "xy"),
    ("xyz", "xyz"),
    ("xyzw", "xyzw"),
    ("uv", "uv"),
    ("uvw", "uvw"),
    ("wh", "wh"),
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

/// Name of the parameter: the host wants one capital letter and then small letters and digits.
pub(crate) fn host_name(n: &str) -> Option<String> {
    let plain: String = n.chars().filter(|c| !matches!(c, '-' | '_')).collect();
    let ok = plain.starts_with(|c: char| c.is_ascii_alphabetic()) && plain.chars().all(|c| c.is_ascii_alphanumeric());
    ok.then(|| plain[..1].to_uppercase() + &plain[1..].to_lowercase())
}

/// Name of the parameter that holds a header.
fn header_name(text: &str) -> String {
    let plain: String = text.chars().filter(char::is_ascii_alphanumeric).collect();
    let name = format!("Header{}", plain.to_lowercase());
    name[..name.len().min(table::NAME)].into()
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
        let mut own = table::names(&k.name, k.kind);
        // While a sequence is made, its first block has names without the number.
        own.extend(k.rows.iter().flat_map(|r| table::names(&(r.name[..1].to_uppercase() + &r.name[1..]), r.kind)));
        if let Some(x) = own.iter().find(|x| taken.contains(x)) {
            return Err(n.error("E202", format!("two controls would share the parameter name `{x}`")));
        }
        let numbered = |s: &str, x: &str| x.strip_prefix(s).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()));
        if let Some(o) =
            out.iter().find(|o| o.kind == "sequence" && numbered(&o.name, &k.name) || k.kind == "sequence" && numbered(&k.name, &o.name))
        {
            let m = format!("`{}` and `{}` could mean the same parameter: a sequence numbers its blocks after its name", k.name, o.name);
            return Err(n.error("E202", m));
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
            rows: vec![],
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
    let ((kind, args, options, ty), rows) = match form.head().map(|h| h.text.as_str()) {
        Some("sequence") => sequence(c, form)?,
        _ => form_of(c, form, before).map(|f| (f, vec![]))?,
    };
    if let Some(k) = before.iter().find(|k| k.binder == name.text) {
        let d = n.error("E202", format!("`{}` names two controls, and the second would hide the first", name.text));
        // One with parts and one without can stand side by side in the host, where both have this name.
        let apart = parts(k.kind).is_empty() != parts(kind).is_empty();
        let more = if apart { format!("; `{}-` keeps the name in TouchDesigner", name.text) } else { String::new() };
        return Err(d.fix(format!("give the second another name{more}"), None));
    }
    c.scope.push((name.clone(), ty));
    let label = label_of(&name.text);
    Ok(Control { binder: name.text.clone(), name: host, label, kind, args, options, page: None, rows, span: form.span().clone() })
}

/// `(sequence 2 [name control ...])`: blocks that a person can add more of. The name gives a list with one record per block.
fn sequence(c: &mut Checker, s: &Syn) -> Res<(Form, Vec<Control>)> {
    let shape = "a sequence is `(sequence 2 [name control ...])`, a number of blocks and the controls of each";
    let a = crate::check::split_args(&s.list().expect("has a head")[1..])?;
    let [count, inner] = a.pos[..] else { return Err(s.error("E211", shape)) };
    let options = options(&a, "sequence", &[])?;
    let count = c.want_static(count, &Ty::Int, "the number of blocks")?;
    let bs = inner.vector().filter(|v| !v.is_empty()).ok_or_else(|| inner.error("E211", shape))?;
    let depth = c.scope.len();
    let mut rows: Vec<Control> = vec![];
    for b in bs.chunks(2) {
        let [n, form] = b else { return Err(b[0].error("E103", "controls are name/form pairs")) };
        if n.kw().is_some() || form.head().is_some_and(|h| h.text == "sequence") {
            return Err(n.error("E211", "a block holds plain controls, without pages, headers and other sequences"));
        }
        let mut k = control(c, n, form, &rows)?;
        k.name = k.name.to_lowercase();
        rows.push(k);
    }
    let fields = c.scope.drain(depth..).map(|(n, t)| (n.text, t)).collect();
    Ok((("sequence", vec![count], options, Ty::List(Box::new(Ty::Rec(fields)))), rows))
}

/// The parameters that controls give a component, for whoever sets or reads them from outside. Values are not known yet.
pub(crate) fn own(controls: &[Control]) -> Own {
    let row = |k: &Control| {
        let mut o = json!({"name": k.name, "label": k.label, "kind": k.kind, "page": k.page});
        k.options.iter().filter(|x| x.0 == "of").for_each(|(n, x)| o[n] = x.clone());
        if k.kind == "sequence" {
            (o["default"], o["rows"]) =
                (json!(1), k.rows.iter().map(|r| json!({"name": r.name, "label": r.label, "kind": r.kind, "of": of(r)})).collect());
        }
        o
    };
    let rows: Vec<Json> = controls.iter().map(row).collect();
    Rc::new(table::definitions(&Json::from(rows).to_string()))
}

fn of(k: &Control) -> Json {
    k.options.iter().find(|x| x.0 == "of").map_or(Json::Null, |x| x.1.clone())
}

/// What a control is called in the body, and what stands for it there. `blocks` is the number of blocks of a sequence.
pub(crate) fn stands_for<T>(
    k: &Control,
    blocks: usize,
    read: &dyn Fn(String) -> T,
    record: &dyn Fn(Vec<(String, T)>) -> T,
    list: &dyn Fn(Vec<T>) -> T,
) -> T {
    let one = |kind: &str, name: String| match parts(kind) {
        [] => read(name),
        all => record(all.iter().map(|p| (p.to_string(), read(format!("{name}{p}")))).collect()),
    };
    if k.kind != "sequence" {
        return one(k.kind, k.name.clone());
    }
    list(
        (0..blocks)
            .map(|i| record(k.rows.iter().map(|r| (r.binder.clone(), one(r.kind, in_block(&k.name, i, &r.name)))).collect()))
            .collect(),
    )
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
    let Some((_, kind)) = KINDS.iter().find(|k| k.0 == head) else { return Err(no_form()) };
    let own = parts(kind);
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
        ("python", 0 | 1) => (kind, all(&Ty::Str)?, options, live(Ty::Opaque("any".into()))),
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
            ("labels", Node::Vector(l)) if matches!(kind, "choice" | "combo") => {
                let one = |x: &Syn| if let Node::Str(t) = &x.node { Ok(t.clone()) } else { Err(x.error("E211", "`:labels` are texts, one for each choice")) };
                Json::from(l.iter().map(one).collect::<Res<Vec<_>>>()?)
            }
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
            _ => return Err(at.error("E211", "options are :label \"text\" :help \"text\" :line true :locked true :enable a-toggle, for choices :labels [\"A\" \"B\"], and for numbers :clamp false; :min and :max where a control has several numbers")),
        };
        options.push((k.to_string(), value));
    }
    Ok(options)
}

/// What the host needs to know about one control. Errors are plain sentences.
pub(crate) fn describe(k: &Control, v: &[Lit], choices: &[String], rows: Vec<Json>) -> Result<Json, String> {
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
        "sequence" => {
            let Some(Lit::Int(n @ 1..=100)) = v.first() else { return Err("a sequence starts with 1 to 100 blocks".into()) };
            (o["default"], o["rows"]) = (json!(n), Json::from(rows));
        }
        "choice" | "combo" => {
            let start = v[0].json();
            let double = choices.iter().enumerate().any(|(i, x)| x.is_empty() || choices[..i].contains(x));
            if double || choices.is_empty() || k.kind == "choice" && !choices.iter().any(|x| start == json!(x)) {
                return Err("the choices must differ, and the start must be one of them".into());
            }
            if o["labels"].as_array().is_some_and(|l| l.len() != choices.len()) {
                return Err("`:labels` needs one text for each choice".into());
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
