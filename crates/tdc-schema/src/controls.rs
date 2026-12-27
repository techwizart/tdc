//! Custom parameters that a program gives a component, as the parameters of a catalog. So whoever sets, drives or reads one from outside is checked
//! like for every other parameter. The list itself is the JSON text in the field `@controls`; the compiler writes it, the bridge makes it.
use crate::schema::{Evidence, Fact, Menu, Param, Params};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Kind in the list, type in a catalog, last letters of the parameters where one control has several.
const KINDS: &[(&str, &str, &[&str])] = &[
    ("float", "ParFloat", &[]),
    ("int", "ParInt", &[]),
    ("toggle", "ParToggle", &[]),
    ("pulse", "ParPulse", &[]),
    ("momentary", "ParMomentary", &[]),
    ("choice", "ParMenu", &[]),
    ("combo", "ParStrMenu", &[]),
    ("text", "ParStr", &[]),
    ("file", "ParFile", &[]),
    ("savefile", "ParFileSave", &[]),
    ("folder", "ParFolder", &[]),
    ("python", "ParPython", &[]),
    ("color", "ParRGBA", &["r", "g", "b"]),
    ("rgba", "ParRGBA", &["r", "g", "b", "a"]),
    ("xy", "ParXYZW", &["x", "y"]),
    ("xyz", "ParXYZW", &["x", "y", "z"]),
    ("xyzw", "ParXYZW", &["x", "y", "z", "w"]),
    ("uv", "ParUVW", &["u", "v"]),
    ("uvw", "ParUVW", &["u", "v", "w"]),
    ("wh", "ParWH", &["w", "h"]),
];

/// Names of the parts of a control, empty for a single value.
pub fn parts(kind: &str) -> &'static [&'static str] {
    KINDS.iter().find(|k| k.0 == kind).map_or(&[], |k| k.2)
}

/// Names of the parameters that a control with this name has.
pub fn names(name: &str, kind: &str) -> Vec<String> {
    match parts(kind) {
        [] => vec![name.into()],
        all => all.iter().map(|p| format!("{name}{p}")).collect(),
    }
}

/// Name of the parameter `field` in block `i` of the sequence `name`.
pub fn in_block(name: &str, i: usize, field: &str) -> String {
    format!("{name}{i}{field}")
}

/// Most letters of a text and of a parameter name, most controls of a component and of a block. The bridge refuses more; `rules.py` has the same
/// numbers, and tests/fixtures/bridge/controls.json holds them for both.
pub const TEXT: usize = 999;
pub const NAME: usize = 81;
pub const CONTROLS: usize = 500;
pub const ROWS: usize = 100;

/// Why the bridge would not take a list of controls that the compiler made, and which control it is.
pub fn problem(rows: &[Value]) -> Option<(usize, String)> {
    fn long(v: &Value) -> bool {
        match v {
            Value::String(s) => s.chars().count() > TEXT,
            Value::Array(a) => a.iter().any(long),
            Value::Object(o) => o.values().any(long),
            _ => false,
        }
    }
    if rows.len() > CONTROLS {
        return Some((CONTROLS, format!("a component has at most {CONTROLS} controls, headers included")));
    }
    rows.iter().enumerate().find_map(|(i, r)| {
        let inner = r["rows"].as_array().map_or(&[][..], Vec::as_slice);
        let word = |r: &Value, k: &str| r[k].as_str().unwrap_or_default().to_string();
        let mut fields: Vec<String> = inner.iter().flat_map(|x| names(&word(x, "name"), &word(x, "kind"))).collect();
        fields.sort();
        let why = if long(r) {
            format!("a text of a control has at most {TEXT} letters")
        } else if [r].into_iter().chain(inner).any(|r| word(r, "name").len() > NAME) {
            format!("the name of a control has at most {NAME} letters and digits")
        } else if inner.len() > ROWS {
            format!("a block has at most {ROWS} controls")
        } else if let Some(w) = fields.windows(2).find(|w| w[0] == w[1]) {
            format!("two controls of a block would share the parameter name `{}`", w[0])
        } else {
            return None;
        };
        Some((i, why))
    })
}

/// The parameters of a list of controls, by name. A text that is no such list has none.
pub fn definitions(text: &str) -> BTreeMap<String, Param> {
    let rows: Vec<Value> = serde_json::from_str(text).unwrap_or_default();
    let mut out = BTreeMap::new();
    for r in &rows {
        let (Some(name), Some(kind)) = (r["name"].as_str(), r["kind"].as_str()) else { continue };
        if kind == "sequence" {
            out.insert(name.into(), plain(Params::SEQUENCE, r));
            for i in 0..r["default"].as_u64().unwrap_or(0) as usize {
                for x in r["rows"].as_array().into_iter().flatten() {
                    out.extend(one(x).into_iter().map(|(n, p)| (in_block(name, i, &n), p)));
                }
            }
            continue;
        }
        out.extend(one(r));
    }
    out
}

/// The parameter with this name. Every block of a sequence is like its first one, so that one speaks for those that do not exist yet.
pub fn find<'a>(all: &'a BTreeMap<String, Param>, name: &str) -> Option<&'a Param> {
    let later = || {
        all.iter().filter(|(_, p)| p.ty == Params::SEQUENCE).find_map(|(s, _)| {
            let rest = name.strip_prefix(s.as_str())?;
            let field = rest.trim_start_matches(|c: char| c.is_ascii_digit());
            // The host writes the number of a block without zeros in front.
            let number = &rest[..rest.len() - field.len()];
            let usual = matches!(number.len(), 1..=3) && (number == "0" || !number.starts_with('0'));
            all.get(&in_block(s, 0, field)).filter(|_| usual)
        })
    };
    all.get(name).or_else(later)
}

/// The parameters of one control that is no sequence.
pub fn one(r: &Value) -> Vec<(String, Param)> {
    let (name, kind) = (r["name"].as_str().unwrap_or_default(), r["kind"].as_str().unwrap_or_default());
    let ty = match kind {
        "pick" => format!("Par{}", r["of"].as_str().unwrap_or("OP")),
        _ => match KINDS.iter().find(|k| k.0 == kind) {
            Some(k) => k.1.to_string(),
            None => return vec![],
        },
    };
    let several = !parts(kind).is_empty();
    let row = |(i, n): (usize, String)| {
        let mut p = plain(&ty, r);
        p.group = several.then(|| name.to_string());
        p.default = fact(if several { &r["default"][i] } else { &r["default"] });
        (n, p)
    };
    names(name, kind).into_iter().enumerate().map(row).collect()
}

fn fact(v: &Value) -> Option<Fact<Value>> {
    (!v.is_null()).then(|| Fact { value: v.clone(), evidence: Evidence::Declared, source: SOURCE.into() })
}

const SOURCE: &str = "the list of controls in the program";

fn plain(ty: &str, r: &Value) -> Param {
    let holds = |k: &str| if r["clamp"] == json!(false) || r.get(k).is_none() { Value::Null } else { r[k].clone() };
    let range = json!([holds("min"), holds("max")]);
    let menu = r["choices"].as_array().map(|c| Menu {
        values: c.iter().filter_map(Value::as_str).map(String::from).collect(),
        // Nothing but the program decides about its own choices.
        closed: r["kind"] == "choice",
        evidence: Evidence::Declared,
        source: SOURCE.into(),
        numbers: None,
        labels: BTreeMap::new(),
    });
    Param {
        ty: ty.into(),
        page: r["page"].as_str().unwrap_or("Controls").into(),
        label: r["label"].as_str().map(String::from),
        style: None,
        help_style: None,
        group: None,
        menu,
        default: None,
        range: if range == json!([null, null]) { None } else { fact(&range) },
        unit: None,
        conflicts: vec![],
        read_only: false,
        dynamic: vec![],
        filtered: vec![],
    }
}
