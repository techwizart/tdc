//! Controls of a component: sliders, switches and texts that a person moves in the host. `(component [speed (slider 0.5 0.0 2.0)] body)`.
//! The program owns which controls there are; their positions belong to the person and are never compared.
use crate::check::Checker;
use serde_json::{Value as Json, Value, json};
use std::collections::BTreeMap;
use tdc_syntax::diag::Res;
use tdc_syntax::syntax::{Name, Node, Syn};
use tdc_types::scalar::Lit;
use tdc_types::types::{Control, Expr, FAMILIES, PyAst, Ty};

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
pub const NAMES: [&str; 19] = [
    "slider",
    "toggle",
    "button",
    "hold",
    "choice",
    "combo",
    "text",
    "file",
    "save-file",
    "folder",
    "pick",
    "color",
    "rgba",
    "xy",
    "xyz",
    "xyzw",
    "uv",
    "uvw",
    "wh",
];
/// What `pick` can hold besides the operator families.
const PICKS: [&str; 4] = ["OP", "Object", "PanelCOMP", "TOPMulti"];
const FORMS: &str =
    "a slider, toggle, button, hold, choice, combo, text, file, save-file, folder, pick, color, rgba, xy, xyz, xyzw, uv, uvw or wh";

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

/// Checks the binding vector and brings its names into scope. The caller removes them again.
/// `:page "Name"` and `:header "Text"` stand between the controls and count for what follows.
pub(crate) fn bind(c: &mut Checker, bs: &[Syn]) -> Res<Vec<Control>> {
    let mut out: Vec<Control> = vec![];
    let mut taken: Vec<String> = vec![];
    let mut page: Option<String> = None;
    let mut take = |at: &Syn, own: Vec<String>| match own.iter().find(|x| taken.contains(x)) {
        Some(x) => Err(at.error("E202", format!("two controls would share the parameter name `{x}`"))),
        None => {
            taken.extend(own);
            Ok(())
        }
    };
    for b in bs.chunks(2) {
        let [n, form] = b else { return Err(b[0].error("E103", "controls are name/form pairs")) };
        if let Some(k) = n.kw() {
            let Node::Str(text) = &form.node else { return Err(form.error("E211", format!("`:{k}` takes a text in quotes"))) };
            if text.trim().is_empty() {
                return Err(form.error("E211", format!("the text of `:{k}` is empty")));
            }
            match k {
                "page" => page = Some(text.clone()),
                "header" => {
                    let plain: String = text.chars().filter(char::is_ascii_alphanumeric).collect();
                    let name = format!("Header{}", plain.to_lowercase());
                    take(n, vec![name.clone()])?;
                    out.push(Control {
                        binder: String::new(),
                        name,
                        label: text.clone(),
                        kind: "header",
                        args: vec![],
                        options: vec![],
                        page: page.clone(),
                        span: form.span().clone(),
                    });
                }
                _ => return Err(n.error("E211", "between controls stand only `:page \"Name\"` and `:header \"Text\"`")),
            }
            continue;
        }
        let name = n.sym().ok_or_else(|| n.error("E103", "a control needs a name"))?;
        let host = host_name(&name.text)
            .ok_or_else(|| n.error("E202", format!("`{}` cannot name a control; use letters, digits and `-`", name.text)))?;
        let (kind, args, options, ty) = form_of(c, form, &out)?;
        if let Some(k) = out.iter().find(|k| k.binder == name.text) {
            let d = n.error("E202", format!("`{}` names two controls, and the second would hide the first", name.text));
            // One with parts and one without can stand side by side in the host, where both have this name.
            let apart = parts(k.kind).is_empty() != parts(kind).is_empty();
            let more = if apart { format!("; `{}-` keeps the name in TouchDesigner", name.text) } else { String::new() };
            return Err(d.fix(format!("give the second another name{more}"), None));
        }
        let own = if parts(kind).is_empty() { vec![host.clone()] } else { parts(kind).iter().map(|p| format!("{host}{p}")).collect() };
        take(n, own)?;
        let label = name.text.replace(['-', '_'], " ");
        let label = label[..1].to_uppercase() + &label[1..];
        c.scope.push((name.clone(), ty));
        out.push(Control {
            binder: name.text.clone(),
            name: host,
            label,
            kind,
            args,
            options,
            page: page.clone(),
            span: form.span().clone(),
        });
    }
    Ok(out)
}

type Form = (&'static str, Vec<Expr>, Vec<(String, Json)>, Ty);

fn form_of(c: &mut Checker, s: &Syn, before: &[Control]) -> Res<Form> {
    let bad = |m: &str| s.error("E211", m.to_string());
    let items = s.list().ok_or_else(|| bad(&format!("a control is {FORMS}")))?;
    let head = items.first().and_then(Syn::sym).map_or("", |n| n.text.as_str());
    let Some((_, kind, own)) = KINDS.iter().find(|k| k.0 == head) else { return Err(bad(&format!("a control is {FORMS}"))) };
    let a = crate::check::split_args(&items[1..])?;
    let live = |t: Ty| Ty::Driver(Box::new(t));
    let mut options = vec![];
    for (k, at, v) in &a.kw {
        let value = match (*k, &v.node) {
            ("help" | "label", Node::Str(t)) => Json::from(t.clone()),
            ("line" | "locked", Node::Bool(b)) => Json::from(*b),
            ("clamp", Node::Bool(b)) if *kind == "float" || !own.is_empty() => Json::from(*b),
            ("min" | "max", Node::Int(_) | Node::Dec(..)) if !own.is_empty() => match v.node {
                Node::Int(i) => Json::from(i as f64),
                Node::Dec(d, _) => Json::from(d),
                _ => unreachable!("matched above"),
            },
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
            (
                kind,
                start,
                options,
                live(Ty::Ref(match what {
                    "Object" => "ObjectCOMP".into(),
                    "TOPMulti" => "TOP".into(),
                    w => w.into(),
                })),
            )
        }
        _ => return Err(bad(&format!("`{head}` does not take {} values", args.len()))),
    })
}

/// What the host needs to know about one control. Errors are plain sentences.
pub(crate) fn describe(k: &Control, v: &[Lit], choices: &[String]) -> Result<Value, String> {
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

/// The inverse of `bind` and `describe`: the brackets that make these controls, or `None` if no program can. `taken` are names that would hide
/// others in the body.
pub fn print(text: &str, taken: &dyn Fn(&str) -> bool) -> Option<String> {
    use tdc_syntax::syntax::quote;
    let rows: Vec<Value> = serde_json::from_str(text).ok()?;
    let float = |v: &Value| {
        let x = v.as_f64()?;
        let f = Lit::F32(x as f32);
        (f.finite() && f.json().as_f64() == Some(x)).then(|| format!("{x:?}"))
    };
    let label_of = |n: &str| {
        let l = n.replace(['-', '_'], " ");
        l[..1].to_uppercase() + &l[1..]
    };
    let mut out: Vec<String> = vec![];
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut binders: Vec<String> = vec![];
    let mut page: Option<&str> = None;
    for r in &rows {
        let o = r.as_object()?;
        let (name, label, kind) = (o.get("name")?.as_str()?, o.get("label")?.as_str()?, o.get("kind")?.as_str()?);
        let on = o.get("page").and_then(Value::as_str);
        if on != page {
            out.push(format!(":page {}", quote(on?)));
            page = on;
        }
        if kind == "header" {
            let plain: String = label.chars().filter(char::is_ascii_alphanumeric).collect();
            if name != format!("Header{}", plain.to_lowercase()) || label.trim().is_empty() {
                return None;
            }
            out.push(format!(":header {}", quote(label)));
            continue;
        }
        let word = |n: &str| n.starts_with(|c: char| c.is_ascii_alphabetic()) && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        let nice = label.to_lowercase().replace(' ', "-");
        let nice = Some(nice).filter(|n| word(n) && host_name(n).as_deref() == Some(name));
        let mut binder = nice.unwrap_or_else(|| name.to_lowercase());
        while taken(&binder) || binders.contains(&binder) {
            binder.push('-');
        }
        if !word(&binder) || host_name(&binder).as_deref() != Some(name) {
            return None;
        }
        binders.push(binder.clone());
        let head = KINDS.iter().find(|k| k.1 == if kind == "int" { "float" } else { kind })?;
        let start = o.get("default");
        let mut form = format!("({}", head.0);
        let mut used = vec!["name", "label", "kind", "page"];
        match kind {
            "int" | "float" => {
                for k in ["default", "min", "max"] {
                    let v = o.get(k)?;
                    let v = if kind == "int" { v.as_i64()?.to_string() } else { float(v)? };
                    form += &format!(" {v}");
                }
                used.extend(["default", "min", "max"]);
            }
            "toggle" => form += &format!(" {}", start?.as_bool()?),
            "pulse" | "momentary" => {}
            "choice" | "combo" => {
                let all = o.get("choices")?.as_array()?.iter().map(|c| c.as_str().map(quote)).collect::<Option<Vec<_>>>()?;
                form += &format!(" {} [{}]", quote(start?.as_str()?), all.join(" "));
                used.push("choices");
            }
            _ if !head.2.is_empty() => {
                let all = start?.as_array().filter(|a| a.len() == head.2.len())?;
                form += &format!(" {}", all.iter().map(float).collect::<Option<Vec<_>>>()?.join(" "));
            }
            _ => {
                if kind == "pick" {
                    form += &format!(" {}", o.get("of")?.as_str()?);
                    used.push("of");
                }
                let text = start?.as_str()?;
                if !text.is_empty() {
                    form += &format!(" {}", quote(text));
                }
            }
        }
        if !matches!(kind, "pulse" | "momentary") {
            used.push("default");
        }
        if label != label_of(&binder) {
            form += &format!(" :label {}", quote(label));
        }
        for (k, v) in o.iter().filter(|x| !used.contains(&x.0.as_str())) {
            let v = match (k.as_str(), v) {
                ("help", Value::String(t)) => quote(t),
                ("line" | "locked", Value::Bool(b)) => b.to_string(),
                ("clamp", Value::Bool(b)) if kind == "float" || !head.2.is_empty() => b.to_string(),
                ("min" | "max", v) if !head.2.is_empty() => format!("{:?}", v.as_f64()?),
                ("enable", Value::String(n)) => names.get(n)?.clone(),
                _ => return None,
            };
            form += &format!(" :{k} {v}");
        }
        if matches!(kind, "toggle" | "momentary") {
            names.insert(name.into(), binder.clone());
        }
        out.push(format!("{binder} {form})"));
    }
    (!rows.is_empty()).then(|| format!("[{}]", out.join(" ")))
}

/// Puts what a control or another expression stands for in the place where a body names it.
pub(crate) fn insert(body: &PyAst, with: &BTreeMap<String, PyAst>) -> PyAst {
    let sub = |x: &PyAst| Box::new(insert(x, with));
    match body {
        PyAst::Param(k, p) if p.is_empty() => with[k].clone(),
        PyAst::Bin(o, a, b) => PyAst::Bin(*o, sub(a), sub(b)),
        PyAst::Neg(a) => PyAst::Neg(sub(a)),
        PyAst::Call(f, v) => PyAst::Call(f, v.iter().map(|x| insert(x, with)).collect()),
        x => x.clone(),
    }
}

/// Gives the reads of an expression other names, so that two expressions can be put together.
pub(crate) fn rename(e: &PyAst, prefix: &str) -> PyAst {
    let sub = |x: &PyAst| Box::new(rename(x, prefix));
    let to = |k: &String| format!("{prefix}{k}");
    match e {
        PyAst::Num(n) => PyAst::Num(*n),
        PyAst::Bin(o, a, b) => PyAst::Bin(*o, sub(a), sub(b)),
        PyAst::Neg(a) => PyAst::Neg(sub(a)),
        PyAst::Call(f, v) => PyAst::Call(f, v.iter().map(|x| rename(x, prefix)).collect()),
        PyAst::Property(k, p) => PyAst::Property(to(k), p.clone()),
        PyAst::Param(k, p) => PyAst::Param(to(k), p.clone()),
        PyAst::Channel(k, p) => PyAst::Channel(to(k), p.clone()),
    }
}

/// Key under which a body reads a live value of the program by its name.
pub(crate) fn key_of(n: &Name, depth: usize) -> String {
    format!("{}@{depth}", n.text)
}
