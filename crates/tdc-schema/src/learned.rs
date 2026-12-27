//! What a running TouchDesigner told about built-in operators, `tdl schema learn CLASS...`. The file lies beside the catalog, `td-KEY.learned.json`,
//! and belongs to its build and platform. It fills gaps, closes menus and takes the place of what only the help says. What is declared or reviewed
//! stays: where both disagree, the parameter lists the conflict. Every difference is written down, also a settled one, see `Outcome`.
//!
//! What belongs to one operator or one computer is no fact about a class. The bridge marks what two new operators do not agree about, and
//! `portable` leaves out every text of which nothing shows that it is public. The file says which of both it was, and holds neither value.
use crate::custom::{Learned, Told};
use crate::resolve::Fit;
use crate::resolve::switch;
use crate::schema::{
    Catalog, Cause, Class, DECLARED_ENDING, Discrepancy, Evidence, Fact, GENERIC, Menu, Observed, Outcome, ParKind, Param, Params,
    Property, Target,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use tdc_syntax::diag::{Diagnostic, Res};

const LEARNED_FORMAT: &str = "tdl.learned/2";
/// Ending of the file, in place of `.json`.
pub const LEARNED_ENDING: &str = ".learned.json";
/// Begins the text of every difference between an answer and the catalog. Only for people: what a difference means is its `Cause`.
const SAYS: &str = "a running TouchDesigner";
/// Marks a parameter that only one of two new operators had.
pub(crate) const WHOLE: &str = "parameter";

/// Answers of one TouchDesigner, by class.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answers {
    pub format: String,
    pub build: String,
    pub platform: String,
    /// A stand-in answered, and not TouchDesigner.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub modeled: bool,
    /// Classes of which that TouchDesigner could not make an operator, and why.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub failed: BTreeMap<String, String>,
    /// Classes that were asked for without an answer, and how often. Like `failed` this never leaves the project.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub silent: BTreeMap<String, u32>,
    pub classes: BTreeMap<String, Learned>,
}

/// Whether a running TouchDesigner contradicts what is declared or reviewed about a property of a parameter.
pub fn disputes(p: &Param, of: Property) -> bool {
    p.conflicts.iter().any(|c| c.cause == Cause::Told(of, Outcome::Contradicted))
}

/// A difference between an answer and the catalog. `rest` goes on after "a running TouchDesigner".
fn says(of: Property, outcome: Outcome, rest: String) -> Discrepancy {
    Discrepancy::new(Cause::Told(of, outcome), format!("{SAYS} {rest}"))
}

/// One that nobody settled: something surer stays.
fn differs(of: Property, rest: String) -> Discrepancy {
    says(of, Outcome::Contradicted, rest)
}

/// What somebody reviewed about a class and a running TouchDesigner can contradict.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reviewed {
    Inputs,
    Outputs,
    Content,
    Hierarchy,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Contradiction {
    pub class: String,
    pub what: Reviewed,
    pub reviewed: Value,
    pub told: Value,
    /// Where the reviewed fact stands.
    pub source: String,
}

impl Target {
    /// Where a running TouchDesigner of this build contradicts what somebody reviewed about a class: the adapter, the contracts, the list of
    /// inputs. The reviewed facts stay in use until somebody changes them.
    pub fn contradictions(&self) -> Vec<Contradiction> {
        let mut out = vec![];
        for (n, k) in self.catalog.classes.iter().filter(|(_, k)| !k.is_custom()) {
            let mut note = |what: Reviewed, reviewed: Value, told: Value, source: &str| {
                out.push(Contradiction { class: n.clone(), what, reviewed, told, source: source.into() });
            };
            let ports = self.ports();
            let same = ports.build == self.catalog.build && ports.platform.as_ref() == Some(&self.catalog.platform);
            let listed = ports.classes.get(n).filter(|_| same);
            let own = self.adapters.classes.get(n).filter(|_| self.adapters.reviewed(&self.catalog.build));
            // An answer, or else the list of inputs, which somebody asked for in the same way.
            if let (Some(a), Some([least, most])) = (own, k.observed.as_ref().and_then(|o| o.inputs).or(listed.copied())) {
                // The adapter may ask for more wires than TouchDesigner, or allow fewer. It must not promise what TouchDesigner refuses.
                if u32::from(a.min_inputs) < least || a.max_inputs.map_or(255, u32::from) > most {
                    note(Reviewed::Inputs, json!([a.min_inputs, a.max_inputs]), json!([least, most]), &a.evidence);
                }
            }
            let Some(o) = &k.observed else { continue };
            let own = self.adapters.classes.get(n).filter(|_| self.adapters.reviewed(&self.catalog.build));
            if let (Some(a), Some(outputs)) = (own, o.outputs)
                && u32::from(a.outputs) != outputs
            {
                note(Reviewed::Outputs, json!(a.outputs), json!(outputs), &a.evidence);
            }
            if let (Some(a), Some(b)) = (listed, o.inputs)
                && *a != b
            {
                note(Reviewed::Inputs, json!(a), json!(b), &ports.evidence);
            }
            let listed = self.text(n);
            let content = listed.map(|t| if t.table { "table" } else { "text" });
            if content != o.content.as_deref() {
                note(Reviewed::Content, json!(content), json!(o.content), listed.map_or("contracts.json does not list it", |t| &t.source));
            }
            if (self.stands_under(n, None) == Fit::Yes) != o.hangs {
                note(Reviewed::Hierarchy, json!(!o.hangs), json!(o.hangs), "`hierarchy` in contracts.json");
            }
        }
        out
    }
}

fn bad<T>(m: String) -> Res<T> {
    Err(Diagnostic::error("E401", m))
}

impl Answers {
    pub fn new(c: &Catalog, modeled: bool) -> Answers {
        let (build, platform) = (c.build.clone(), c.platform.clone());
        Answers {
            format: LEARNED_FORMAT.into(),
            build,
            platform,
            modeled,
            failed: BTreeMap::new(),
            silent: BTreeMap::new(),
            classes: BTreeMap::new(),
        }
    }

    /// The file for the answers about a catalog.
    pub fn place(catalog: &Path) -> PathBuf {
        catalog.with_extension(&LEARNED_ENDING[1..])
    }

    /// The answers about a catalog, if somebody accepted some.
    pub fn beside(catalog: &Path) -> Res<Option<Answers>> {
        let p = Self::place(catalog);
        if p.is_file() { Self::load(&p).map(Some) } else { Ok(None) }
    }

    pub fn load(path: &Path) -> Res<Answers> {
        let failed = |e: String| Diagnostic::error("E401", format!("{}: {e}", path.display()));
        let bytes = std::fs::read(path).map_err(|e| failed(e.to_string()))?;
        let invalid = |e: serde_json::Error| failed(format!("invalid answers of TouchDesigner: {e}"));
        let v: Value = serde_json::from_slice(&bytes).map_err(invalid)?;
        if v["format"] != LEARNED_FORMAT {
            let d = failed(format!("unsupported format {}, this version reads \"{LEARNED_FORMAT}\"", v["format"]));
            return Err(d.fix("remove this file and run `tdl schema learn` again for what you need", None));
        }
        serde_json::from_value(v).map_err(invalid)
    }

    /// One line for each class, so that a version control system shows what changed.
    pub fn to_json(&self) -> String {
        crate::schema::by_class(self, &self.classes)
    }

    /// Whether that TouchDesigner was asked about a class already.
    pub fn knows(&self, class: &str) -> bool {
        self.classes.contains_key(class) || self.failed.contains_key(class)
    }

    /// Notes an answer, without what belongs to one operator or one computer. The contracts of `t` say which menus grow, which have only numbers and which
    /// words are reviewed. Whether an operator may be made to ask it is another question, and no evidence.
    pub fn note(&mut self, t: &Target, declared: &Catalog, class: &str, told: Learned) {
        self.failed.remove(class);
        self.classes.insert(class.into(), portable(told, t, declared, class));
    }

    /// Notes that no operator could be made. The reason may pass, so an earlier answer stays.
    pub fn note_failure(&mut self, class: &str, why: &str) {
        self.failed.insert(class.into(), why.into());
    }

    /// Whether there is nothing in it.
    pub fn is_empty(&self) -> bool {
        self.classes.is_empty() && self.failed.is_empty() && self.silent.is_empty()
    }

    /// Takes the answers about some classes from another list of the same TouchDesigner. A failure is no answer about a class.
    pub fn take(&mut self, from: &Answers, wanted: impl Fn(&str) -> bool) -> Res<()> {
        if (&self.build, &self.platform, self.modeled) != (&from.build, &from.platform, from.modeled) {
            return bad("answers of a stand-in and answers of TouchDesigner cannot stand in one file; remove one of them".into());
        }
        self.classes.extend(from.classes.iter().filter(|x| wanted(x.0)).map(|(n, k)| (n.clone(), k.clone())));
        Ok(())
    }

    /// The files of a catalog with these answers: its sources, and last the catalog itself. So whoever stops in between leaves the old one, which is whole.
    pub fn files(&self, catalog: &Path, declared: &Catalog, resolved: &Catalog) -> Vec<(PathBuf, Vec<u8>)> {
        [
            (Catalog::declared_place(catalog), declared.to_json()),
            (Self::place(catalog), self.to_json()),
            (catalog.into(), resolved.to_json()),
        ]
        .map(|(p, text)| (p, text.into_bytes()))
        .into()
    }

    /// The one way to a catalog in use: all answers on top of the bare declarations of the same build and platform. What followed from other answers is no
    /// evidence, so a catalog that has some is refused.
    pub fn resolve(&self, declared: Catalog) -> Res<Catalog> {
        let mut c = declared;
        if c.classes.values().any(|k| k.observed.is_some()) {
            let m = format!(
                "answers belong on top of the declarations alone, and this catalog has some already; its file {DECLARED_ENDING} holds them"
            );
            return bad(m);
        }
        if (&self.build, &self.platform) != (&c.build, &c.platform) {
            let m = format!(
                "the answers beside the catalog come from TouchDesigner {} {}, the catalog describes {}",
                self.build,
                self.platform,
                c.target()
            );
            return Err(Diagnostic::error("E401", m).fix(format!("remove the file {LEARNED_ENDING} beside it, or learn again"), None));
        }
        let who = if self.modeled { "a stand-in for TouchDesigner" } else { "TouchDesigner" };
        let source = format!("{who} {} {}", self.build, self.platform);
        self.define(&mut c, &source);
        let mut classes = std::mem::take(&mut c.classes);
        for (name, told) in &self.classes {
            // An operator that the declarations do not have, such as a plugin, belongs into the list of the project.
            if let Some(k) = classes.get_mut(name) {
                class(&c, k, told, &source);
            }
        }
        c.classes = classes;
        c.validate()?;
        Ok(c)
    }
}

impl Answers {
    /// Gives a meaning to types that the declarations use and never define. One name is one type, so the answers about some of its parameters hold for
    /// all of them, if every answer says the same. `GENERIC` is no such name.
    fn define(&self, c: &mut Catalog, source: &str) {
        let mut said: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
        for (class, told) in &self.classes {
            let Some(k) = c.classes.get(class) else { continue };
            for (n, x) in told.params.iter().filter(|(_, x)| !x.varies.iter().any(|v| v == WHOLE)) {
                let undefined = k.params.get(n).map(|p| &p.ty).filter(|ty| *ty != GENERIC && !c.types.contains_key(*ty));
                if let Some(ty) = undefined {
                    said.entry(ty.clone()).or_default().insert(&x.ty);
                }
            }
        }
        for (ty, answers) in said {
            let [told] = &answers.into_iter().collect::<Vec<_>>()[..] else { continue };
            // What a menu or a pulse is hangs on its own name and not on its value.
            let by_value = |k: ParKind| !matches!(k, ParKind::Menu | ParKind::OpenMenu | ParKind::Pulse | ParKind::Unknown);
            let Some(value) = c.types.get(*told).cloned().filter(|_| by_value(c.kind(&of_type(told)))) else { continue };
            c.provenance.insert(format!("type {ty}"), format!("no file defines it; every answer of {source} says {told}"));
            c.types.insert(ty, value);
        }
    }
}

/// Which page the parameter window shows. It stands on no page itself, no declaration names it, and it changes no network.
fn view_state(x: &Told) -> bool {
    x.page.is_empty() && x.ty == "ParPython"
}

/// What shows that a text names no computer, device, file or person: the help of this build has it, or somebody reviewed it. How a text looks proves
/// nothing, because `webcam1` and `studio_pc` look like the words of a developer.
struct Public<'a> {
    t: &'a Target,
    declared: &'a Catalog,
}

impl Public<'_> {
    fn menus(&self) -> impl Iterator<Item = &Menu> {
        self.declared.classes.values().flat_map(|k| k.params.values()).filter_map(|p| p.menu.as_ref()).filter(|m| !m.is_borrowed())
    }

    /// The help lists fonts too, and which of them a computer has is its own business. So a name with a capital or a space counts only where the help
    /// of the same parameter has it, which the caller knows.
    fn word(&self, w: &str) -> bool {
        let plain = !w.contains(char::is_whitespace) && !w.starts_with(char::is_uppercase);
        // A sign such as `*` says nothing, and neither does a small number.
        let empty = !w.contains(char::is_alphanumeric) || w.len() <= 2 && w.bytes().all(|b| b.is_ascii_digit());
        empty || self.t.reviewed_word(w) || plain && self.menus().any(|m| m.values.iter().any(|v| v == w))
    }

    /// Whether what the interface shows for an item is such a text, or only the name of it in other letters.
    fn label(&self, name: &str, label: &str) -> bool {
        let letters = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
        letters(name) == letters(label) || self.word(label) || self.menus().any(|m| m.labels.values().any(|l| l == label))
    }
}

/// An answer without everything that need not hold for another operator, project or computer. `varies` keeps what the bridge saw to differ between two
/// operators, and `filtered` what is left out here.
fn portable(mut k: Learned, t: &Target, declared: &Catalog, class: &str) -> Learned {
    let public = Public { t, declared };
    let declared = declared.classes.get(class);
    k.params.retain(|n, p| !view_state(p) || declared.is_some_and(|d| d.params.contains_key(n)));
    for (n, p) in &mut k.params {
        let known = declared.and_then(|d| d.params.get(n));
        settle(p, known.and_then(|k| k.menu.as_ref()).filter(|m| !m.is_borrowed()), &public);
        p.grows = t.menu_grows(class, n);
        let nameless = p.ty == "ParMenu" && p.menu.is_none() && !hides(&p.varies, "menu") && !hides(&p.filtered, "menu");
        let first = p.default.as_str().and_then(|d| d.parse::<u32>().ok());
        p.numbers = t.menu_numbers(class, n).filter(|most| nameless && first.is_some_and(|n| n <= *most));
        if known.is_some() {
            // The declarations have both, and every command reads this file.
            (p.page, p.style) = (String::new(), String::new());
        }
    }
    k
}

/// Whether a list of facts that are no facts about the class names this one.
fn hides(all: &[String], fact: &str) -> bool {
    all.iter().any(|v| v == fact || v == WHOLE)
}

fn settle(p: &mut Told, documented: Option<&Menu>, public: &Public) {
    // An answer that is judged again has lost these values before.
    let mut held = std::mem::take(&mut p.filtered);
    p.menu = p.menu.take().filter(|m| !m.is_empty());
    // TouchDesigner has a name that ends with a tab, and the help has it without. A space at the end tells nothing.
    let listed = |n: &str| documented.is_some_and(|d| d.values.iter().any(|v| v.trim() == n.trim()));
    let known = |n: &str| listed(n) || public.word(n);
    if let Some(m) = &p.menu {
        let steady = match p.ty.as_str() {
            "ParMenu" => m.iter().all(|n| known(n)) && (documented.is_some() || m.len() > 1),
            // The items of a text are suggestions and mostly depend on what is there: channels, attributes, fonts, devices.
            _ => m.iter().all(|n| listed(n)),
        };
        held.extend((!steady).then(|| "menu".to_string()));
        // A default that the menu does not offer is no value of a new operator.
        let offered = p.default.as_str().is_none_or(|d| p.ty != "ParMenu" || m.iter().any(|n| n == d));
        p.varies.extend((!offered).then(|| "default".to_string()));
    }
    if p.ty == "ParMenu" && p.default == "" {
        p.default = Value::Null;
    }
    if let Some(d) = p.default.as_str().filter(|d| !d.is_empty()) {
        // What stands below the operator itself is the same everywhere.
        let below = d.starts_with("./") && !d.contains("..");
        let file = p.ty.starts_with("ParFile") || p.ty == "ParFolder";
        let path = d.contains(['/', '\\']);
        held.extend((file || path && !below || !path && !known(d)).then(|| "default".to_string()));
    }
    p.varies.iter_mut().filter(|v| *v == "type").for_each(|v| *v = WHOLE.into());
    let said = std::mem::take(&mut p.varies);
    let gone = |f: &str| hides(&said, f) || hides(&held, f);
    if gone("menu") || p.menu.is_none() {
        p.menu = None;
    }
    if gone("menu_labels") || p.menu.is_none() {
        p.menu_labels = None;
    }
    // A label only explains, so one that may be private is left empty and the item stays.
    for (n, l) in p.menu.iter().flatten().zip(p.menu_labels.iter_mut().flatten()) {
        if !public.label(n, l) {
            l.clear();
        }
    }
    if p.menu == p.menu_labels {
        p.menu_labels = None;
    }
    if gone("default") {
        p.default = Value::Null;
    }
    if gone("range") {
        p.range = None;
    }
    p.read_only &= !gone("read_only");
    for (f, text) in [("label", &mut p.label), ("page", &mut p.page), ("style", &mut p.style)] {
        if gone(f) {
            text.clear();
        }
    }
    let of = |all: &[String]| -> Vec<String> {
        ["default", "menu", WHOLE, "range", "read_only"].into_iter().filter(|f| all.iter().any(|v| v == f)).map(String::from).collect()
    };
    p.varies = of(&said);
    // What differs between two operators is no fact at all, whether it is private or not.
    p.filtered = of(&held).into_iter().filter(|f| !hides(&p.varies, f)).collect();
}

fn class(c: &Catalog, k: &mut Class, told: &Learned, source: &str) {
    let first = |k: &Class, n: &str| {
        k.params.iter().any(|(s, p)| p.ty == Params::SEQUENCE && n.strip_prefix(s.as_str()).is_some_and(|r| r.starts_with('0')))
    };
    let absent: Vec<String> = k
        .params
        .iter()
        .filter(|(n, p)| !told.params.contains_key(*n) && p.ty != "ParHeader" && !first(k, n))
        .map(|x| x.0.clone())
        .collect();
    for n in &absent {
        dispute(&mut k.params, n, differs(Property::Presence, "has no such parameter in a new operator".into()));
    }
    let mut added = vec![];
    let mut left_out = 0;
    for (n, x) in &told.params {
        if x.varies.iter().any(|v| v == WHOLE) {
            match k.params.get_mut(n) {
                Some(p) => p.dynamic = vec![WHOLE.into()],
                None => left_out += 1,
            }
            continue;
        }
        // A later block of a numbered list is declared like the first one.
        let later = k.params.block(n).is_some();
        match k.params.get_mut(n) {
            Some(p) => param(c, p, x, source),
            None if later || view_state(x) => {}
            None if x.hidden || !c.types.contains_key(&x.ty) => left_out += 1,
            None => {
                let mut p = bare(x);
                param(c, &mut p, x, source);
                k.params.insert(n.clone(), p);
                added.push(n.clone());
            }
        }
        if let Some(s) = x.sequence.as_ref().filter(|s| k.params.get(s).is_some_and(|p| p.ty != Params::SEQUENCE)) {
            let what = format!("counts it to the numbered list {s:?}, which is declared as something else");
            dispute(&mut k.params, n, differs(Property::Sequence, what));
        }
    }
    if !told.varies.iter().any(|v| v == "groups") {
        groups(k, &told.groups);
    }
    let steady = |f: &str| !told.varies.iter().any(|v| v == f);
    // What stands in a component decides about its connectors.
    let wires = k.family != "COMP";
    k.observed = Some(Observed {
        inputs: (wires && steady("min_inputs") && steady("max_inputs")).then_some([told.min_inputs, told.max_inputs]),
        outputs: (wires && steady("outputs")).then_some(told.outputs),
        content: told.text.clone().filter(|_| steady("text")),
        hangs: told.hangs && steady("hangs"),
        added,
        left_out,
        source: source.into(),
    });
}

/// A parameter of which only the answer is known.
fn bare(x: &Told) -> Param {
    Param { page: x.page.clone(), style: Some(x.style.clone()).filter(|s| !s.is_empty()), ..of_type(&x.ty) }
}

/// A parameter of which only the type is known.
fn of_type(ty: &str) -> Param {
    Param {
        ty: ty.into(),
        page: String::new(),
        label: None,
        style: None,
        help_style: None,
        group: None,
        menu: None,
        default: None,
        range: None,
        unit: None,
        conflicts: vec![],
        read_only: false,
        dynamic: vec![],
        filtered: vec![],
    }
}

fn dispute(all: &mut Params, name: &str, what: Discrepancy) {
    if let Some(p) = all.get_mut(name) {
        p.conflicts.push(what);
    }
}

/// Takes the lines of the parameter window. One that is declared in another way gives way, unless TouchDesigner shows that one as well.
fn groups(k: &mut Class, told: &BTreeMap<String, Vec<String>>) {
    let same = |a: &[String], b: &[String]| a.len() == b.len() && a.iter().all(|m| b.contains(m));
    let known: Vec<_> = told.iter().filter(|(_, all)| all.iter().all(|n| BTreeMap::contains_key(&k.params, n))).collect();
    for (name, members) in &known {
        if k.groups.values().any(|g| same(g, members)) {
            continue;
        }
        let shown = |g: &[String]| known.iter().any(|x| same(x.1, g));
        let other = k.groups.iter().filter(|(g, all)| (g == name || all.iter().any(|m| members.contains(m))) && !shown(all));
        let other: Vec<String> = other.map(|x| x.0.clone()).collect();
        let line = members.join(", ");
        for g in other {
            let was = k.groups.remove(&g).unwrap_or_default();
            for m in &was {
                if let Some(p) = k.params.get_mut(m).filter(|p| p.group.as_ref() == Some(&g)) {
                    p.group = None;
                }
            }
            let what = format!("decides the group {name}: {line}; declared is {g}: {}", was.join(", "));
            dispute(&mut k.params, &members[0], says(Property::Group, Outcome::Settled, what));
        }
        if k.groups.contains_key(*name) {
            let what = format!("shows {line} in one line called {name}, which is the name of another one");
            dispute(&mut k.params, &members[0], differs(Property::Group, what));
            continue;
        }
        k.groups.insert(name.to_string(), members.to_vec());
        for m in members.iter().filter(|m| m != name) {
            if let Some(p) = k.params.get_mut(m) {
                p.group = Some(name.to_string());
            }
        }
    }
}

fn param(c: &Catalog, p: &mut Param, x: &Told, source: &str) {
    p.label = Some(x.label.clone()).filter(|l| !l.is_empty());
    let (old, new) = (c.kind(p), c.kind(&bare(x)));
    let text = |k: &ParKind| matches!(k, ParKind::Str | ParKind::OpenMenu);
    match (&old, &new) {
        (_, ParKind::Unknown) => {}
        (ParKind::Unknown, _) => p.ty.clone_from(&x.ty),
        // A reference to any operator is what TouchDesigner calls those for which it has no better word.
        (ParKind::Ref(_), ParKind::Ref(w)) if *w == ["OP"] => {}
        (a, b) if a == b || text(a) && text(b) => {}
        _ => {
            // Then nobody knows which of both the rest of the answer fits.
            p.conflicts.push(differs(Property::Type, format!("says {}, declared is {}", x.ty, p.ty)));
            return;
        }
    }
    p.dynamic.clone_from(&x.varies);
    p.filtered.clone_from(&x.filtered);
    p.read_only = x.read_only;
    if matches!(new, ParKind::Menu | ParKind::OpenMenu) {
        menu(p, x, new == ParKind::Menu, source);
    }
    if let Some(d) = fitting(&new, &x.default) {
        fact(&mut p.default, &d, Property::Default, new == ParKind::Float, &mut p.conflicts, source);
    }
    if let Some(r) = x.range.as_ref().filter(|_| matches!(new, ParKind::Float | ParKind::Int)) {
        // Two empty ends are a fact as well: the parameter takes every number.
        fact(&mut p.range, &json!(r), Property::Range, new == ParKind::Float, &mut p.conflicts, source);
    }
}

/// A default in the form that a program writes. A value of another kind, such as the number of a menu item, is no answer to rely on.
fn fitting(kind: &ParKind, v: &Value) -> Option<Value> {
    match kind {
        ParKind::Bool => switch(v).map(Value::Bool),
        // A whole number that is written as a fraction is no answer of a whole kind.
        ParKind::Int if v.is_f64() => None,
        ParKind::Pulse => None,
        k => (k.stores(v) == Some(true)).then(|| v.clone()),
    }
}

/// Whether two values mean the same: numbers count, not how they are written. A parameter with `single` precision gives back the nearest number that it
/// can hold, so 0.4 and 0.4000000059604645 are the same there.
fn equal(a: &Value, b: &Value, single: bool) -> bool {
    let held = |x: f64| f64::from(x as f32);
    match (a, b) {
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| equal(a, b, single)),
        _ => a == b || a.as_f64().zip(b.as_f64()).is_some_and(|(a, b)| a == b || single && (held(a) == b || a == held(b))),
    }
}

/// Takes a default or a range. It replaces what only the help says; a declaration and a contract stay.
fn fact(known: &mut Option<Fact<Value>>, new: &Value, of: Property, single: bool, conflicts: &mut Vec<Discrepancy>, source: &str) {
    let what = of.word();
    if new.is_null() {
        return;
    }
    let value = match known.take() {
        Some(old) if equal(&old.value, new, single) => old.value,
        Some(old) if old.evidence.certain() => {
            conflicts.push(differs(of, format!("has the {what} {new}, declared is {}", old.value)));
            *known = Some(old);
            return;
        }
        Some(old) => {
            let rest = format!("decides the {what}: {new}; the help says {}", old.value);
            conflicts.push(says(of, Outcome::Settled, rest));
            new.clone()
        }
        None => new.clone(),
    };
    *known = Some(Fact { value, evidence: Evidence::Observed, source: source.into() });
}

/// Whether another operator may offer more than this list. The help is no witness against that, because it describes a new operator as well. Either
/// somebody reviewed that the items follow a mode, a file or a device, or the list shows it: a single item is only where such a menu starts, and names
/// with a capital or a space are those of things that a computer or a file has, such as fonts and channels.
fn may_grow(x: &Told, names: &[String]) -> bool {
    x.grows || names.len() < 2 || names.iter().any(|n| n.contains(' ') || n.starts_with(char::is_uppercase))
}

/// A menu that has no names in a new operator. That alone proves nothing: with a review its items have numbers, and the words of the help are wrong
/// there. A number as the default without one leaves open what the items are. Any other menu gets them from a file or another operator.
fn nameless(p: &mut Param, x: &Told, source: &str) {
    let Some(most) = x.numbers.filter(|_| !x.grows) else {
        let number = x.default.as_str().is_some_and(|d| d.parse::<u32>().is_ok());
        p.dynamic.extend((x.grows || !number).then(|| "menu".to_string()));
        return;
    };
    let old = p.menu.take().filter(|m| !m.is_borrowed());
    if let Some(m) = old {
        let words = m.values.iter().map(|v| format!("{v:?}")).collect::<Vec<_>>().join(", ");
        if m.evidence.certain() {
            p.conflicts.push(differs(Property::Menu, format!("has a menu without names, declared are {words}")));
            p.menu = Some(m);
            return;
        }
        let rest = format!("decides the menu, which has numbers and no names; items that only {} names: {words}", m.source);
        p.conflicts.push(says(Property::Menu, Outcome::Settled, rest));
    }
    let (source, labels) = (source.into(), BTreeMap::new());
    p.menu = Some(Menu { values: vec![], closed: true, evidence: Evidence::Observed, source, numbers: Some(most), labels });
}

/// The menu of a parameter. The items are those that TouchDesigner offers. The list is complete if it cannot grow and the help of the same build names
/// exactly the same items for this very parameter. All of this is evidence about the parameter, so the same evidence closes it on every class. Items that
/// only the help names are written down and are no items; in an open list they are a warning, not an error. Of a text the items are suggestions, so
/// there they stay.
fn menu(p: &mut Param, x: &Told, strict: bool, source: &str) {
    let Some(names) = &x.menu else {
        if strict && !hides(&x.varies, "menu") && !hides(&x.filtered, "menu") {
            nameless(p, x, source);
        }
        return;
    };
    let old = p.menu.take().filter(|m| !m.is_borrowed());
    let list = |all: &[String]| all.iter().map(|v| format!("{v:?}")).collect::<Vec<_>>().join(", ");
    let missing: Vec<String> = old.iter().flat_map(|m| &m.values).filter(|v| !names.contains(v)).cloned().collect();
    let same = old.as_ref().is_some_and(|m| missing.is_empty() && names.iter().all(|n| m.values.contains(n)));
    if let Some(m) = old.as_ref().filter(|m| m.evidence.certain()) {
        if !same {
            let rest = format!("has the items {}, declared are {}", list(names), list(&m.values));
            p.conflicts.push(differs(Property::Menu, rest));
        }
        p.menu = old;
        return;
    }
    let grows = may_grow(x, names);
    let page = old.as_ref().map_or(String::new(), |m| m.source.clone());
    if !missing.is_empty() && strict {
        // Where the menu may grow nobody knows whether another operator has them.
        let (outcome, what) = if grows {
            (Outcome::Incomplete, "does not offer documented items in a new operator".to_string())
        } else {
            (Outcome::Settled, format!("decides the menu; items that only {page} names"))
        };
        p.conflicts.push(says(Property::Menu, outcome, format!("{what}: {}", list(&missing))));
    }
    let told = names.iter().zip(x.menu_labels.iter().flatten()).filter(|(n, l)| n != l && !l.is_empty());
    let mut labels: BTreeMap<String, String> = old.into_iter().flat_map(|m| m.labels).collect();
    labels.extend(told.map(|(n, l)| (n.clone(), l.clone())));
    let mut values = names.clone();
    // A list is only as sure as its weakest item.
    let (mut evidence, mut from) = (Evidence::Observed, source.to_string());
    if strict {
        labels.retain(|n, _| names.contains(n));
    } else if !missing.is_empty() {
        values.extend(missing);
        (evidence, from) = (Evidence::Hint, page);
    }
    p.menu = Some(Menu { values, closed: strict && !grows && same, evidence, source: from, numbers: None, labels });
}
