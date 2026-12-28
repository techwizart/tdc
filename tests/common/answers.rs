//! Answers of a running TouchDesigner for the tests in `learned.rs`, `menus.rs` and `audit.rs`: made up from the catalogs, or those that are shipped.
use super::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::OnceLock;
use tdl::custom::Learned;
use tdl::learned::Answers;
use tdl::learning::Learning;
use tdl::registry::Registry;
use tdl::resolve::Resolution;
use tdl::schema::{Catalog, Cause, Class, Param, Target};

pub fn registry() -> Registry {
    Registry::open(&root().join("schemas")).unwrap()
}

/// What may be asked and kept, as `tdl schema learn` has it.
pub fn rules() -> &'static Learning {
    static L: OnceLock<Learning> = OnceLock::new();
    L.get_or_init(|| registry().learning().unwrap())
}

/// Every target of the repository with the list of inputs, before a TouchDesigner told anything.
pub fn targets() -> &'static [Target] {
    static T: OnceLock<Vec<Target>> = OnceLock::new();
    T.get_or_init(|| {
        let r = registry();
        let load = |key: String| {
            let bare = Catalog::load_declared(&r.file(Some(&key))).unwrap();
            r.target(Some(&key), None).unwrap().with_catalog(bare)
        };
        r.keys().unwrap().into_iter().map(load).collect()
    })
}

/// One of them, or that of the default catalog.
pub fn declared(key: Option<&str>) -> &'static Target {
    let r = registry();
    let key = key.unwrap_or(r.default_key());
    targets().iter().find(|t| t.catalog.key() == key).unwrap()
}

/// The numbers of inputs that somebody counted in the very build of a target.
pub fn counted(t: &Target, name: &str) -> Option<[u32; 2]> {
    t.catalog.classes[name].inputs.as_ref().filter(|f| f.evidence.certain()).map(|f| f.value)
}

/// A TouchDesigner that agrees with every declaration, as it answers for one class.
pub fn agrees(t: &Target, name: &str) -> Learned {
    let k = &t.catalog.classes[name];
    let one = |(n, p): (&String, &Param)| {
        let mut v = json!({"type": p.ty, "label": format!("The {n}"), "page": p.page, "style": p.style.clone().unwrap_or_default()});
        if let Some(m) = &p.menu {
            v["menu"] = json!(m.values);
        }
        if let Some(d) = &p.default {
            v["default"] = d.value.clone();
        }
        if let Some(r) = &p.range {
            v["range"] = r.value.clone();
        }
        (n.clone(), v)
    };
    let params: BTreeMap<String, Value> = k.params.iter().filter(|p| p.1.ty != "ParHeader").map(one).collect();
    let [least, most] = counted(t, name).unwrap_or([0, 9999]);
    let text = t.text(name).map(|x| if x.table { "table" } else { "text" });
    let hangs = t.stands_under(name, None) == tdl::resolve::Fit::Yes;
    serde_json::from_value(
        json!({"label": name, "family": k.family, "custom": false, "min_inputs": least, "max_inputs": most, "outputs": 1,
        "params": params, "groups": k.groups, "text": text, "hangs": hangs}),
    )
    .unwrap()
}

pub fn with(t: &Target, told: impl IntoIterator<Item = (String, Learned)>) -> Target {
    by(rules(), t, told)
}

pub fn by(rules: &Learning, t: &Target, told: impl IntoIterator<Item = (String, Learned)>) -> Target {
    let mut a = Answers::new(&t.catalog, false);
    told.into_iter().for_each(|(n, k)| a.note(rules, &t.catalog, &n, k));
    let c = ok(a.resolve(t.catalog.clone()));
    ok(Catalog::parse(c.to_json().as_bytes()));
    t.clone().with_catalog(c)
}

/// One class of the default target with a changed answer.
pub fn asked(name: &str, change: impl Fn(&mut Value)) -> (Target, Class) {
    let t = declared(None);
    let mut v = json!(agrees(t, name));
    change(&mut v);
    let t = with(t, [(name.to_string(), serde_json::from_value(v).unwrap())]);
    let k = t.catalog.classes[name].clone();
    (t, k)
}

/// Whether a list looks like one that TouchDesigner defines: more than a start value, and no names of fonts, channels or devices.
pub fn fixed(items: &[String]) -> bool {
    items.len() > 1 && items.iter().all(|v| !v.contains(' ') && !v.starts_with(char::is_uppercase))
}

pub fn says(k: &Class, p: &str) -> Vec<String> {
    k.params.get(p).unwrap().conflicts.iter().filter(|c| matches!(c.cause, Cause::Told(..))).map(|c| c.text.clone()).collect()
}

pub fn diagnostics(t: &Target, body: &str) -> Vec<String> {
    let (libs, text) = (BTreeMap::new(), format!("(module t)\n(defpatch main []\n {body})"));
    let job = tdl::compiler::Job {
        file: "t.tdl",
        text: &text,
        sources: &libs,
        patch: "main",
        target: t,
        budget: Default::default(),
        strict: false,
    };
    match job.logical() {
        Ok(l) => l.warnings.iter().map(|d| format!("{} {}", d.code, d.message)).collect(),
        Err(d) => vec![format!("{} {}", d.code, d.message)],
    }
}

/// A project with schemas of its own, the file of its catalog, and the files of that catalog with one answer. No TouchDesigner listens there.
pub fn with_one_answer() -> (tempfile::TempDir, std::path::PathBuf, Vec<(std::path::PathBuf, Vec<u8>)>) {
    let t = declared(None);
    let mut a = Answers::new(&t.catalog, false);
    a.note(rules(), &t.catalog, "mathCHOP", agrees(t, "mathCHOP"));
    let resolved = ok(a.resolve(t.catalog.clone()));
    let d = tempfile::tempdir().unwrap();
    let schemas = d.path().join("schemas");
    copy_dir(&root().join("schemas"), &schemas);
    let file = Registry::open(&schemas).unwrap().file(None);
    std::fs::create_dir_all(d.path().join("src")).unwrap();
    std::fs::write(d.path().join("src/main.tdl"), "(module main)\n(defpatch main [] (outputs :t (td/textDAT :id \"t\")))\n").unwrap();
    let host = "[target.stage.host]\nprofile = \"touchdesigner\"\nurl = \"http://127.0.0.1:9/mcp\"\n";
    std::fs::write(d.path().join("tdl.toml"), format!("[project]\nid = \"p\"\n[target.stage]\nroot = \"/project1/p\"\n{host}")).unwrap();
    let files = a.files(&file, &t.catalog, &resolved);
    (d, file, files)
}

/// Runs a command there.
pub fn at(d: &tempfile::TempDir, exit: i32, args: &[&str]) -> Value {
    let (code, out) = run_tdl(d.path(), &[args, &["--schemas", d.path().join("schemas").to_str().unwrap()]].concat());
    assert_eq!(code, exit, "{args:?}: {out}");
    serde_json::from_str(&out).unwrap()
}

pub fn sources(d: &tempfile::TempDir) -> Value {
    at(d, 0, &["schema", "audit"])["learning"]["sources"].clone()
}

/// What names a place on one computer or in one network, or a person: a path, a drive, an address, a computer as Windows names it.
pub fn private(text: &str) -> bool {
    let numbers = |w: &str| w.split('.').filter(|n| n.parse::<u8>().is_ok()).count() == 4 && w.split('.').count() == 4;
    let word = |w: &str| {
        let drive = w.as_bytes().get(1) == Some(&b':') && w.as_bytes()[0].is_ascii_alphabetic() && w.len() > 2;
        let path = w.len() > 1 && w.starts_with(['/', '~']);
        drive || path || numbers(w) || w.contains("DESKTOP-") || w.contains("LAPTOP-") || w.contains("//")
    };
    // Two letters for a tab or a new line name nothing.
    let sign = ["\\t", "\\n", "\\r"].contains(&text);
    !sign && (text.contains(['\\', '@']) || text.split_whitespace().any(word))
}

/// The target with these answers in use, and the answers themselves.
pub fn real() -> &'static (Target, Answers) {
    static T: OnceLock<(Target, Answers)> = OnceLock::new();
    T.get_or_init(|| {
        let file = registry().file(Some(REAL));
        (declared(Some(REAL)).clone().with_catalog(ok(Catalog::load(&file))), ok(Answers::beside(&file)).unwrap())
    })
}

pub const REAL: &str = "2025.33230-windows";

pub fn found(t: &Target, class: &str, name: &str) -> Vec<(Resolution, String)> {
    t.findings_of(class, name, &t.catalog.classes[class].params[name]).into_iter().map(|f| (f.resolution, f.conflict)).collect()
}

/// A class of the default target of which the help says this about one parameter, after an answer about it.
pub fn known(class: &str, name: &str, field: &str, value: Value, told: Value) -> (Target, Param) {
    let t = declared(None);
    let answer = {
        let mut v = json!(agrees(t, class));
        v["params"][name][field] = told;
        serde_json::from_value::<Learned>(v).unwrap()
    };
    let mut c = t.catalog.clone();
    let p = c.classes.get_mut(class).unwrap().params.get_mut(name).unwrap();
    let mut v = json!(p);
    v[field] = if field == "menu" {
        json!({"values": value, "closed": false, "evidence": "Hint", "source": "somebody"})
    } else {
        json!({"value": value, "evidence": "Hint", "source": "somebody"})
    };
    *p = serde_json::from_value(v).unwrap();
    let t = with(&t.clone().with_catalog(c), [(class.to_string(), answer)]);
    let p = t.catalog.classes[class].params[name].clone();
    (t, p)
}

/// Every parameter of a target with its class.
pub fn params(t: &Target) -> impl Iterator<Item = (&String, &String, &Param)> {
    t.catalog.classes.iter().flat_map(|(n, k)| k.params.iter().map(move |(p, x)| (n, p, x)))
}
