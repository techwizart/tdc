//! What an editor shows at one place of a program: suggestions, help, arguments and definitions.
use super::tree::{Def, Item, Local, Shape, chain, component, defs, keys, locals, option, settle};
use super::words::{COMPONENT, Keywords, RESERVED, WORDS, Word, keywords, word};
use crate::resolve::{Contents, Fit, Flag, Proof, any_of};
use crate::schema::{Class, Evidence, Menu, ParKind, Param, Target};
use crate::types::FAMILIES;
use std::ops::Range;

/// A definition of another module, with its short name.
pub struct Import {
    pub label: String,
    pub calls: Vec<Vec<String>>,
    pub doc: String,
    pub file: std::path::PathBuf,
    pub at: usize,
}

pub struct World<'a> {
    pub text: &'a str,
    pub items: &'a [Item],
    pub target: &'a Target,
    /// Operators in the live component that the program does not own: name and class.
    pub foreign: &'a [(String, String)],
    pub modules: Vec<String>,
    pub imports: Vec<Import>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sort {
    Function = 3,
    Variable = 6,
    Class = 7,
    Module = 9,
    Property = 10,
    Value = 12,
    Keyword = 14,
    Snippet = 15,
    Choice = 20,
}

#[derive(Clone, Debug)]
pub struct Offer {
    pub label: String,
    pub sort: Sort,
    pub detail: String,
    pub doc: String,
    /// Text with `$1` places, when it differs from the label.
    pub snippet: Option<String>,
    /// Smaller comes first.
    pub rank: u8,
}

fn offer(label: impl Into<String>, sort: Sort, detail: impl Into<String>, rank: u8) -> Offer {
    Offer { label: label.into(), sort, detail: detail.into(), doc: String::new(), snippet: None, rank }
}

pub struct Offers {
    /// Text that an offer replaces, up to the cursor.
    pub from: usize,
    pub list: Vec<Offer>,
}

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

fn flag_help(f: &Flag) -> String {
    format!("**:{}** flag\n\n{}\n\n{}", f.name, f.about, f.source)
}

/// A text of the help as Markdown that shows its signs instead of obeying them.
fn plain(text: &str) -> String {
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
fn param_line(class: &str, name: &str, t: &Target) -> String {
    let label = t.told(class, name).label;
    format!("{}{}{label}", kind_name(&t.kind(class, name)), if label.is_empty() { "" } else { ", " })
}

fn param_help(class: &str, name: &str, p: &Param, t: &Target) -> String {
    let told = t.told(class, name);
    let label = if told.label.is_empty() { String::new() } else { format!(" ({})", told.label) };
    let mut s = format!("**:{name}**{label} of `{class}`: {}\n\n", kind_name(&t.kind(class, name)));
    if !told.about.is_empty() {
        s += &format!("{}\n\n", plain(told.about));
    }
    s += &format!("Page {}", p.page);
    if let Some(m) = &p.menu {
        let items: Vec<String> = m.values.iter().map(|v| item_help(class, name, m, v, t)).collect();
        // Names alone stand in one line.
        let gap = if items.iter().any(|i| i.contains(' ')) { "\n- " } else { " " };
        s += &format!("\n\nMenu:{gap}{}", items.join(gap));
    }
    for (what, f) in [("Default", &p.default), ("Range", &p.range)] {
        if let Some(f) = f.as_ref().filter(|f| f.value != serde_json::json!([null, null])) {
            let how = if f.evidence >= Evidence::Observed { "as TouchDesigner tells" } else { "from the help, not measured" };
            s += &format!("\n\n{what}: `{}` ({how})", f.value);
        }
    }
    if t.several(class, name) {
        s += "\n\nTakes several operators, `[(ref a) (ref b)]`, or a pattern of names, `\"geo* ^geo7\"`";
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
    for f in t.findings_of(class, name, p).iter().filter(|f| f.resolution == "unresolved") {
        s += &format!("\n\nNote: {}; {}", f.conflict, f.why);
    }
    if RESERVED.iter().any(|r| r.0.strip_prefix(':') == Some(name)) {
        s += &format!("\n\nWritten `:pars {{:{name} ...}}`, because `:{name}` is a word of the language");
    }
    s
}

fn class_help(name: &str, c: &Class, t: &Target) -> String {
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

fn call(name: &str, args: &str) -> String {
    if args.is_empty() { format!("({name})") } else { format!("({name} {args})") }
}

fn word_help(w: &Word) -> String {
    format!("```tdl\n{}\n```\n{}", w.calls.iter().map(|c| call(w.name, c)).collect::<Vec<_>>().join("\n"), w.about)
}

fn made_help(name: &str, kind: &str, calls: &[Vec<String>], doc: &str) -> String {
    let lines: Vec<String> = if calls.is_empty() { vec![name.into()] } else { calls.iter().map(|c| call(name, &c.join(" "))).collect() };
    let gap = if doc.is_empty() { "" } else { "\n\n" };
    format!("```tdl\n{}\n```\n{kind}{gap}{doc}", lines.join("\n"))
}

/// A way to call something: its text, its arguments and its help.
pub type Signature = (String, Vec<String>, String);

/// The place of the cursor.
struct Spot<'t> {
    word: Option<&'t Item>,
    /// Forms around it, outside first.
    around: Vec<&'t Item>,
    at: usize,
}

impl<'t> Spot<'t> {
    fn parent(&self) -> Option<&'t Item> {
        self.around.last().copied()
    }

    /// Number of finished items before the word in a form.
    fn index(&self, f: &Item) -> usize {
        let start = self.word.map_or(self.at, |w| w.start);
        f.items.iter().take_while(|x| x.end <= start && x.start < start).count()
    }
}

impl<'a> World<'a> {
    fn spot(&self, at: usize) -> Spot<'a> {
        let mut around = chain(self.items, at);
        let word = around.last().copied().filter(|x| matches!(x.shape, Shape::Atom | Shape::Str));
        if word.is_some() {
            around.pop();
        }
        Spot { word, around, at }
    }

    /// Class of the operator form, if the form makes an operator.
    fn class_of(&self, f: &Item) -> Option<(&'a str, &'a Class)> {
        let (k, v) = self.target.catalog.classes.get_key_value(f.head(self.text)?.strip_prefix("td/")?)?;
        Some((k, v))
    }

    /// Class of the component that a `component` form makes.
    fn component_class(&self, f: &Item) -> Option<(&'a str, &'a Class)> {
        if f.head(self.text) != Some("component") {
            return None;
        }
        let named = option(self.text, f, ":class").map(|c| c.text(self.text));
        let class = named.or_else(|| self.target.adapters.lowering.get("component").map(|r| r.class.as_str()))?;
        self.target.catalog.classes.get_key_value(class.strip_prefix("td/").unwrap_or(class)).map(|(k, v)| (k.as_str(), v))
    }

    /// Class whose parameters a form sets, and the keywords that are not parameters there.
    fn owner(&self, f: &Item) -> Option<(&'a str, &'a Class, Keywords)> {
        let operator = self.class_of(f).map(|(n, c)| (n, c, RESERVED));
        operator.or_else(|| self.component_class(f).map(|(n, c)| (n, c, COMPONENT)))
    }

    /// The operator whose `:pars` record `p` is.
    fn pars_of(&self, s: &Spot, p: &Item) -> Option<(&'a str, &'a Class)> {
        self.record_of(s, p, ":pars")
    }

    /// The parameter whose list of operators `p` is.
    fn list_of(&self, s: &Spot, p: &Item) -> Option<(&'a str, &'a String, &'a Param)> {
        let f = s.around.len().checked_sub(2).and_then(|k| s.around.get(k)).filter(|_| p.shape == Shape::Vector)?;
        let k = f.items.iter().position(|x| x.start == p.start)?.checked_sub(1)?;
        let (class, c, _) = self.owner(f)?;
        let (n, x) = c.params.get_key_value(f.items[k].text(self.text).strip_prefix(':')?)?;
        self.target.several(class, n).then_some((class, n, x))
    }

    /// The operator or component that holds the record `p` behind this word.
    fn record_of(&self, s: &Spot, p: &Item, word: &str) -> Option<(&'a str, &'a Class)> {
        let f = s.around.len().checked_sub(2).and_then(|k| s.around.get(k)).filter(|_| p.shape == Shape::Record)?;
        let k = f.items.iter().position(|x| x.start == p.start)?.checked_sub(1)?;
        self.owner(f).filter(|_| f.items[k].text(self.text) == word).map(|o| (o.0, o.1))
    }

    fn made(&self) -> Vec<Def<'a>> {
        defs(self.text, self.items)
    }

    /// Final form of a name in scope.
    fn end(&self, made: &[Def<'a>], env: &[Local<'a>], name: &str) -> Option<&'a Item> {
        let i = env.iter().rposition(|l| l.name == name)?;
        settle(self.text, made, &mut env[..i].to_vec(), env[i].form?, 0)
    }

    pub fn complete(&self, at: usize) -> Offers {
        let s = self.spot(at);
        let made = self.made();
        let env = locals(self.text, &s.around, at);
        let from = s.word.map_or(at, |w| w.start + usize::from(w.shape == Shape::Str));
        let typed = &self.text[from.min(at)..at];
        let text = self.text;
        let Some(p) = s.parent() else {
            let list = if s.word.is_some_and(|w| w.shape == Shape::Str) { vec![] } else { self.top() };
            return Offers { from, list };
        };
        let i = s.index(p);
        let before = |k: usize| i.checked_sub(k).and_then(|j| p.items.get(j)).map(|x| x.text(text));
        let head = p.head(text).filter(|_| i > 0);
        let class = if i > 0 { self.class_of(p) } else { None };
        // The parameter whose value stands here.
        let param = class
            .filter(|_| i.is_multiple_of(2))
            .or_else(|| self.component_class(p))
            .and_then(|(c, k)| k.params.get_key_value(before(1)?.strip_prefix(':')?).map(|(n, p)| (c, n, p)))
            .or_else(|| self.list_of(&s, p));
        let list = if s.word.is_some_and(|w| w.shape == Shape::Str) {
            match (head, param) {
                (Some("external"), _) if i == 1 => {
                    self.foreign.iter().map(|(n, c)| offer(n, Sort::Value, format!("{c}, in TouchDesigner"), 0)).collect()
                }
                (_, Some((c, n, p))) => self.menu(c, n, p, false),
                _ => vec![],
            }
        } else if let Some((c, _)) = self.record_of(&s, p, ":flags") {
            if i.is_multiple_of(2) { self.flags(c, p, &s) } else { ["true", "false"].map(|x| offer(x, Sort::Choice, "", 0)).into() }
        } else if head == Some("component") && before(1) == Some(":initial") {
            vec![offer(":empty", Sort::Choice, "without what TouchDesigner puts in", 0)]
        } else if typed.starts_with(':') || class.is_some() && i % 2 == 1 {
            self.keywords(&s, p, i, &made, &env)
        } else if i == 0 && p.shape == Shape::List {
            self.heads(&made)
        } else if let Some((c, n, x)) = param {
            self.values(c, n, x, &made, &env)
        } else if head == Some("component") && before(1) == Some(":class") {
            self.components()
        } else if head == Some("use") && i == 1 {
            self.modules.iter().map(|m| offer(m, Sort::Module, "module", 0)).collect()
        } else if self.wants_type(&s, p, i) {
            types()
        } else {
            self.names(&s, p, i, &made, &env)
        };
        Offers { from, list }
    }

    /// Definitions that may stand at the top level.
    fn top(&self) -> Vec<Offer> {
        let forms = ["module", "use", "def", "defn", "defpatch", "deftype", "define-syntax", "extern"];
        let body = |n: &str| match n {
            "defpatch" => "(defpatch ${1:main} []\n  (let [$2]\n    (outputs :${3:image} $0)))".to_string(),
            "defn" => "(defn ${1:name} [[${2:x} ${3:F32}]] ${4:F32}\n  $0)".into(),
            "define-syntax" => "(define-syntax ${1:name}\n  (syntax-rules ()\n    ((_ ${2:x})\n     $0)))".into(),
            n => format!("({n} $0)"),
        };
        forms
            .iter()
            .map(|n| Offer {
                snippet: Some(body(n)),
                doc: word_help(word(n).expect("listed")),
                ..offer(*n, Sort::Snippet, "definition", 0)
            })
            .collect()
    }

    fn heads(&self, made: &[Def]) -> Vec<Offer> {
        let mut v = vec![];
        for d in made.iter().filter(|d| matches!(d.kind, "defn" | "define-syntax" | "extern")) {
            let args = d.calls.first().map_or(String::new(), |c| c.join(" "));
            v.push(Offer { doc: made_help(d.name, d.kind, &d.calls, &d.doc), ..offer(d.name, Sort::Function, args, 0) });
        }
        for m in &self.imports {
            let args = m.calls.first().map_or(String::new(), |c| c.join(" "));
            v.push(Offer { doc: made_help(&m.label, "imported", &m.calls, &m.doc), ..offer(&m.label, Sort::Function, args, 1) });
        }
        let inner = WORDS.iter().filter(|w| {
            !matches!(w.name, "module" | "use" | "def" | "defn" | "defpatch" | "deftype" | "extern" | "define-syntax" | "begin")
        });
        v.extend(inner.map(|w| Offer { doc: word_help(w), ..offer(w.name, Sort::Keyword, w.calls[0], 2) }));
        let class = |(n, c): (&String, &Class)| Offer {
            doc: class_help(n, c, self.target),
            ..offer(format!("td/{n}"), Sort::Class, c.family.clone(), 3)
        };
        v.extend(self.target.catalog.classes.iter().map(class));
        v
    }

    /// Switches that a class has, except those that stand in the record already.
    fn flags(&self, class: &str, p: &Item, s: &Spot) -> Vec<Offer> {
        let used = |k: &str| p.items.iter().any(|x| s.word.is_none_or(|w| w.start != x.start) && x.text(self.text) == k);
        let one = |f: &Flag| {
            let label = format!(":{}", f.name);
            let fit = self.target.has_flag(class, f);
            let doc = flag_help(f);
            (fit != Fit::No && !used(&label))
                .then(|| Offer { doc, ..offer(label, Sort::Property, "flag", if fit == Fit::Yes { 0 } else { 2 }) })
        };
        self.target.flags().iter().filter_map(one).collect()
    }

    /// Classes that a program can fill, those that the help confirms first.
    fn components(&self) -> Vec<Offer> {
        let comps = self.target.catalog.classes.iter().filter(|c| c.1.family == "COMP");
        let one = |(n, c): (&String, &Class)| {
            let rank = match self.target.contents(n) {
                Some(k) if k.contents == Contents::Own => return None,
                Some(k) if k.evidence == Proof::Confirmed => 0,
                Some(_) => 1,
                None => 2,
            };
            Some(Offer { doc: class_help(n, c, self.target), ..offer(n, Sort::Class, "COMP", rank) })
        };
        comps.filter_map(one).collect()
    }

    fn keywords(&self, s: &Spot, p: &'a Item, i: usize, made: &[Def<'a>], env: &[Local<'a>]) -> Vec<Offer> {
        let text = self.text;
        if let Some((name, c, words)) = self.owner(p).filter(|_| i > 0) {
            let used: Vec<&str> = p.items.iter().filter(|x| s.word.is_none_or(|w| w.start != x.start)).map(|x| x.text(text)).collect();
            let free = |k: &str| !used.contains(&k);
            let mut v: Vec<Offer> = words
                .iter()
                .filter(|(k, _)| free(k))
                .map(|(k, d)| Offer {
                    doc: d.to_string(),
                    ..offer(*k, Sort::Keyword, "operator", if matches!(*k, ":id" | ":inputs" | ":class") { 0 } else { 2 })
                })
                .collect();
            for (n, x) in &c.params {
                let label = format!(":{n}");
                if RESERVED.iter().chain(words).any(|r| r.0 == label) {
                    if free(":pars") {
                        v.push(Offer {
                            doc: param_help(name, n, x, self.target),
                            snippet: Some(format!(":pars {{:{n} $0}}")),
                            ..offer(format!(":pars {{:{n} ...}}"), Sort::Property, param_line(name, n, self.target), 1)
                        });
                    }
                } else if free(&label) {
                    let rank = if x.page == "Common" { 3 } else { 1 };
                    v.push(Offer {
                        doc: param_help(name, n, x, self.target),
                        ..offer(label, Sort::Property, param_line(name, n, self.target), rank)
                    });
                }
            }
            return v;
        }
        let property = |k: &str, d: &str| offer(k, Sort::Property, d, 0);
        if let Some((name, c)) = self.pars_of(s, p) {
            let one = |(n, x): (&String, &Param)| {
                let own = RESERVED.iter().any(|r| r.0.strip_prefix(':') == Some(n));
                let o = offer(format!(":{n}"), Sort::Property, param_line(name, n, self.target), if own { 0 } else { 1 });
                Offer { doc: param_help(name, n, x, self.target), ..o }
            };
            return c.params.iter().map(one).collect();
        }
        match p.head(text) {
            Some("get") => {
                let env = &mut env.to_vec();
                let r = p.items.get(1).and_then(|x| settle(text, made, env, x, 0));
                r.map_or(vec![], |r| keys(text, r).into_iter().map(|k| property(k, "field")).collect())
            }
            Some("param") => {
                let target =
                    p.items.get(1).filter(|r| r.head(text) == Some("ref")).and_then(|r| self.end(made, env, r.items.get(1)?.text(text)));
                let found = target.and_then(|t| self.class_of(t));
                let one = |(n, x): (&String, &Param), c: &str| Offer {
                    doc: param_help(c, n, x, self.target),
                    ..property(&format!(":{n}"), &param_line(c, n, self.target))
                };
                found.map_or(vec![], |(c, k)| k.params.iter().map(|x| one(x, c)).collect())
            }
            Some("channel") => {
                let expr = s.around.iter().rev().find(|f| f.head(text) == Some("td-expr"));
                let reads = expr.and_then(|e| e.items.iter().position(|x| x.text(text) == ":reads").and_then(|k| e.items.get(k + 1)));
                reads.map_or(vec![], |r| keys(text, r).into_iter().map(|k| property(k, "read by this expression")).collect())
            }
            Some(h) => word(h).map_or(vec![], |w| keywords(w).into_iter().map(|k| property(k, h)).collect()),
            None => vec![],
        }
    }

    fn menu(&self, class: &str, name: &str, p: &Param, quoted: bool) -> Vec<Offer> {
        let own = |(m, v): (&Menu, &String)| {
            let o =
                offer(if quoted { format!("\"{v}\"") } else { v.clone() }, Sort::Choice, m.labels.get(v).map_or("menu", String::as_str), 0);
            Offer { doc: plain(self.target.told_item(class, name, v)), ..o }
        };
        p.menu.iter().flat_map(|m| m.values.iter().map(move |v| (m, v))).map(own).collect()
    }

    /// Operators in scope with their class, if it can be seen.
    fn operators(&self, made: &[Def<'a>], env: &[Local<'a>]) -> Vec<(&'a str, Option<&'a str>)> {
        let mut v: Vec<(&str, Option<&str>)> = vec![];
        for l in env.iter().rev() {
            if !v.iter().any(|x| x.0 == l.name) {
                v.push((l.name, self.end(made, env, l.name).and_then(|f| self.class_of(f)).map(|c| c.0)));
            }
        }
        v
    }

    /// Class of the component that a name stands for.
    fn home(&self, made: &[Def<'a>], env: &[Local<'a>], name: &str) -> Option<&'a str> {
        let i = env.iter().rposition(|l| l.name == name)?;
        let f = component(self.text, made, &mut env[..i].to_vec(), env[i].form?)?;
        self.component_class(f).map(|c| c.0)
    }

    fn family(&self, class: &str) -> &'a str {
        self.target.catalog.classes.get(class).map_or("", |c| c.family.as_str())
    }

    fn values(&self, class: &str, name: &str, p: &Param, made: &[Def<'a>], env: &[Local<'a>]) -> Vec<Offer> {
        let mut v = self.menu(class, name, p, true);
        let kind = self.target.kind(class, name);
        let ops = self.operators(made, env);
        match &kind {
            ParKind::Bool => v.extend(["true", "false"].map(|x| offer(x, Sort::Choice, "", 0))),
            ParKind::Ref(_) => {
                for (n, c) in &ops {
                    let home = self.home(made, env, n);
                    // A component may stand for itself or for the operator that it gives.
                    let whole = home.filter(|h| self.target.fit(class, name, h) == Fit::Yes);
                    let c = whole.or(*c).or(home);
                    let fit = c.map_or(Fit::Open, |c| self.target.fit(class, name, c));
                    if fit != Fit::No {
                        v.push(offer(format!("(ref {n})"), Sort::Variable, c.unwrap_or("not known"), if fit == Fit::Yes { 0 } else { 2 }));
                    }
                }
            }
            ParKind::Float | ParKind::Int => {
                for (n, c) in &ops {
                    if c.is_some_and(|c| self.family(c) == "CHOP") {
                        v.push(offer(format!("(channel {n} 0)"), Sort::Variable, "follows its first channel", 1));
                    }
                }
                let live = "(td-expr F32 :reads {:${1:x} (ref ${2:operator})} :body ${0:(channel :x 0)})";
                v.push(Offer {
                    snippet: Some(live.into()),
                    doc: word_help(word("td-expr").expect("listed")),
                    ..offer("(td-expr ...)", Sort::Snippet, "live expression", 1)
                });
            }
            _ => {}
        }
        if let Some(d) = &p.default {
            v.push(offer(
                d.value.to_string(),
                Sort::Value,
                format!(
                    "default of {class}, {}",
                    if d.evidence >= Evidence::Observed { "as TouchDesigner tells" } else { "from the help" }
                ),
                1,
            ));
        }
        let known = made.iter().filter(|d| d.kind == "def").map(|d| offer(d.name, Sort::Variable, "constant", 2));
        v.extend(known);
        v.extend(ops.iter().filter(|o| o.1.is_none()).map(|o| offer(o.0, Sort::Variable, "", 3)));
        v
    }

    fn wants_type(&self, s: &Spot, p: &Item, i: usize) -> bool {
        let up = |k: usize| s.around.len().checked_sub(k).and_then(|j| s.around.get(j));
        let head = p.head(self.text);
        match p.shape {
            Shape::Vector => {
                i == 1
                    && up(2).is_some_and(|v| v.shape == Shape::Vector)
                    && up(3).and_then(|f| f.head(self.text)).is_some_and(|h| matches!(h, "defn" | "defpatch"))
            }
            _ => matches!(
                (head, i),
                (Some("td-expr" | "Signal" | "List" | "Ref"), 1) | (Some("external" | "deftype" | "state"), 2) | (Some("defn"), 3)
            ),
        }
    }

    fn names(&self, s: &Spot, p: &Item, i: usize, made: &[Def<'a>], env: &[Local<'a>]) -> Vec<Offer> {
        let text = self.text;
        // A list of wires prefers operators of the same family.
        let owner = s.around.len().checked_sub(2).map(|k| s.around[k]).filter(|_| p.shape == Shape::Vector);
        let wires = owner.and_then(|f| {
            f.items
                .iter()
                .position(|x| x.start == p.start)
                .filter(|k| *k > 0 && f.items[k - 1].text(text) == ":inputs")
                .and(self.class_of(f))
        });
        let family = wires.map(|w| w.1.family.as_str()).or((p.head(text) == Some("channel") && i == 1).then_some("CHOP"));
        let mut v: Vec<Offer> = self
            .operators(made, env)
            .into_iter()
            .map(|(n, c)| {
                let good = c.zip(family).is_some_and(|(c, f)| self.family(c) == f);
                offer(n, Sort::Variable, c.unwrap_or(""), if good { 0 } else { 1 })
            })
            .collect();
        v.extend(
            made.iter().filter(|d| d.kind == "def").map(|d| Offer { doc: d.doc.clone(), ..offer(d.name, Sort::Variable, "constant", 1) }),
        );
        v.extend(
            made.iter()
                .filter(|d| d.kind == "defn")
                .map(|d| Offer { doc: made_help(d.name, d.kind, &d.calls, &d.doc), ..offer(d.name, Sort::Function, "function", 2) }),
        );
        v
    }

    pub fn hover(&self, at: usize) -> Option<(Range<usize>, String)> {
        let s = self.spot(at);
        let x = s.word?;
        let t = x.text(self.text);
        let made = self.made();
        let help = if let Some(n) = t.strip_prefix("td/") {
            class_help(n, self.target.catalog.classes.get(n)?, self.target)
        } else if let Some(k) = t.strip_prefix(':') {
            let p = s.parent()?;
            if self.record_of(&s, p, ":flags").is_some() {
                return Some((x.span(), flag_help(self.target.flags().iter().find(|f| f.name == k)?)));
            }
            match self.owner(p) {
                Some((c, class, words)) => match class.params.get(k) {
                    Some(x) if !words.iter().any(|r| r.0 == t) => param_help(c, k, x, self.target),
                    x => {
                        let own = words.iter().find(|r| r.0 == t)?.1;
                        let also =
                            x.map_or(String::new(), |_| format!("\n\nThe parameter `{k}` of `{c}` is written `:pars {{:{k} ...}}`."));
                        format!("{own}{also}")
                    }
                },
                None => word_help(word(p.head(self.text)?)?),
            }
        } else if let Some(l) = locals(self.text, &s.around, self.text.len()).iter().rfind(|l| l.name == t) {
            let end = self.end(&made, &locals(self.text, &s.around, self.text.len()), t);
            let mut what = end.and_then(|e| e.head(self.text)).map_or(String::new(), |h| format!("\n\nMakes `{h}`"));
            if let Some(c) = self.home(&made, &locals(self.text, &s.around, self.text.len()), t) {
                what += &format!("\n\nIn a component of the class `{c}`");
            }
            let first = l.form.map_or("argument", |f| f.text(self.text).lines().next().unwrap_or_default());
            format!("```tdl\n{t}  {first}\n```{what}")
        } else if let Some(d) = made.iter().find(|d| d.name == t) {
            made_help(d.name, d.kind, &d.calls, &d.doc)
        } else if let Some(m) = self.imports.iter().find(|m| m.label == t) {
            made_help(&m.label, "imported", &m.calls, &m.doc)
        } else {
            word_help(word(t)?)
        };
        Some((x.span(), help))
    }

    /// Ways to call the form around the cursor, and the argument that is being typed.
    pub fn signatures(&self, at: usize) -> Option<(Vec<Signature>, usize, usize)> {
        let s = self.spot(at);
        let f = s.around.iter().rev().find(|f| f.shape == Shape::List)?;
        let head = f.head(self.text)?;
        let i = s.index(f).checked_sub(1)?;
        let made = self.made();
        let list: Vec<Signature> = if let Some(d) = made.iter().find(|d| d.name == head && d.kind != "defpatch") {
            d.calls.iter().map(|c| (call(head, &c.join(" ")), c.clone(), d.doc.clone())).collect()
        } else if let Some(m) = self.imports.iter().find(|m| m.label == head) {
            m.calls.iter().map(|c| (call(head, &c.join(" ")), c.clone(), m.doc.clone())).collect()
        } else {
            word(head)?.calls.iter().map(|c| (call(head, c), vec![], word(head).expect("found").about.into())).collect()
        };
        let best = list.iter().position(|l| l.1.len() > i || l.1.last().is_some_and(|x| x == "...")).unwrap_or(0);
        (!list.is_empty()).then_some((list, best, i))
    }

    /// Where the name under the cursor is defined in this file.
    pub fn definition(&self, at: usize) -> Option<Range<usize>> {
        let s = self.spot(at);
        let t = s.word.filter(|w| w.shape == Shape::Atom)?.text(self.text);
        let env = locals(self.text, &s.around, self.text.len());
        env.iter()
            .rfind(|l| l.name == t)
            .map(|l| l.at.clone())
            .or_else(|| self.made().iter().find(|d| d.name == t).map(|d| d.name_at.clone()))
    }

    pub fn word_at(&self, at: usize) -> Option<&'a str> {
        Some(self.spot(at).word?.text(self.text))
    }
}

fn types() -> Vec<Offer> {
    let plain = ["F32", "F64", "Int", "Bool", "Str"].map(|t| offer(t, Sort::Class, "value", 0));
    let made = ["(Signal F32)", "(List OP)", "(Ref OP)"].map(|t| offer(t, Sort::Class, "type", 0));
    let family = FAMILIES.iter().map(|f| offer(*f, Sort::Class, "operator", 0));
    plain.into_iter().chain(made).chain(family).collect()
}
