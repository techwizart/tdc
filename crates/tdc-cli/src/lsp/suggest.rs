//! What an editor shows at one place of a program: suggestions, help, arguments and definitions.
use super::tree::{Def, Item, Local, Shape, chain, defs, keys, locals, settle};
use super::words::{RESERVED, WORDS, Word, keywords, word};
use crate::schema::{Catalog, Class, Evidence, ParKind, Param};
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
    pub catalog: &'a Catalog,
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
        ParKind::Ref(x) => format!("(ref {x})"),
        ParKind::Unknown => "unknown".into(),
    }
}

fn param_help(class: &str, name: &str, p: &Param, c: &Catalog) -> String {
    let label = p.label.as_ref().map_or(String::new(), |l| format!(" ({l})"));
    let mut s = format!("**:{name}**{label} of `{class}`: {}\n\nPage {}", kind_name(&c.kind(p)), p.page);
    if let Some(m) = &p.menu {
        s += &format!("\n\nMenu: {}", m.values.iter().map(|v| format!("`\"{v}\"`")).collect::<Vec<_>>().join(" "));
    }
    for (what, f) in [("Default", &p.default), ("Range", &p.range)] {
        if let Some(f) = f {
            let how = if f.evidence >= Evidence::Observed { "as TouchDesigner tells" } else { "from the help, not measured" };
            s += &format!("\n\n{what}: `{}` ({how})", f.value);
        }
    }
    p.conflicts.iter().for_each(|x| s += &format!("\n\nNote: {x}"));
    s
}

fn class_help(name: &str, c: &Class) -> String {
    // The catalog names the help page of a class by its file.
    let page = c.doc.as_deref().unwrap_or(name).trim_end_matches(".htm");
    let title = page.replace('_', " ");
    let mut pages: Vec<&str> = c.params.values().map(|p| p.page.as_str()).filter(|p| !p.is_empty()).collect();
    pages.sort_unstable();
    pages.dedup();
    format!("**{title}**\n\n{} parameters. Pages: {}\n\n[Help](https://docs.derivative.ca/{})", c.params.len(), pages.join(", "), page)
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
        let (k, v) = self.catalog.classes.get_key_value(f.head(self.text)?.strip_prefix("td/")?)?;
        Some((k, v))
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
        let param = class.filter(|_| i.is_multiple_of(2)).and_then(|(c, k)| k.params.get(before(1)?.strip_prefix(':')?).map(|p| (c, p)));
        let list = if s.word.is_some_and(|w| w.shape == Shape::Str) {
            match (head, param) {
                (Some("external"), _) if i == 1 => {
                    self.foreign.iter().map(|(n, c)| offer(n, Sort::Value, format!("{c}, in TouchDesigner"), 0)).collect()
                }
                (_, Some((_, p))) => self.menu(p, false),
                _ => vec![],
            }
        } else if typed.starts_with(':') || class.is_some() && i % 2 == 1 {
            self.keywords(&s, p, i, &made, &env)
        } else if i == 0 && p.shape == Shape::List {
            self.heads(&made)
        } else if let Some((c, x)) = param {
            self.values(c, x, &made, &env)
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
        let class =
            |(n, c): (&String, &Class)| Offer { doc: class_help(n, c), ..offer(format!("td/{n}"), Sort::Class, c.family.clone(), 3) };
        v.extend(self.catalog.classes.iter().map(class));
        v
    }

    fn keywords(&self, s: &Spot, p: &'a Item, i: usize, made: &[Def<'a>], env: &[Local<'a>]) -> Vec<Offer> {
        let text = self.text;
        if let Some((name, c)) = self.class_of(p).filter(|_| i > 0) {
            let used: Vec<&str> = p.items.iter().filter(|x| s.word.is_none_or(|w| w.start != x.start)).map(|x| x.text(text)).collect();
            let free = |k: &str| !used.contains(&k);
            let mut v: Vec<Offer> = RESERVED
                .iter()
                .filter(|(k, _)| free(k))
                .map(|(k, d)| Offer {
                    doc: d.to_string(),
                    ..offer(*k, Sort::Keyword, "operator", if matches!(*k, ":id" | ":inputs") { 0 } else { 2 })
                })
                .collect();
            for (n, x) in &c.params {
                let label = format!(":{n}");
                if free(&label) {
                    let rank = if x.page == "Common" { 3 } else { 1 };
                    v.push(Offer {
                        doc: param_help(name, n, x, self.catalog),
                        ..offer(label, Sort::Property, kind_name(&self.catalog.kind(x)), rank)
                    });
                }
            }
            return v;
        }
        let property = |k: &str, d: &str| offer(k, Sort::Property, d, 0);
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
                    doc: param_help(c, n, x, self.catalog),
                    ..property(&format!(":{n}"), &kind_name(&self.catalog.kind(x)))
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

    fn menu(&self, p: &Param, quoted: bool) -> Vec<Offer> {
        let own = |v: &String| offer(if quoted { format!("\"{v}\"") } else { v.clone() }, Sort::Choice, "menu", 0);
        p.menu.iter().flat_map(|m| &m.values).map(own).collect()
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

    fn family(&self, class: &str) -> &'a str {
        self.catalog.classes.get(class).map_or("", |c| c.family.as_str())
    }

    fn values(&self, class: &str, p: &Param, made: &[Def<'a>], env: &[Local<'a>]) -> Vec<Offer> {
        let mut v = self.menu(p, true);
        let kind = self.catalog.kind(p);
        let ops = self.operators(made, env);
        match &kind {
            ParKind::Bool => v.extend(["true", "false"].map(|x| offer(x, Sort::Choice, "", 0))),
            ParKind::Ref(want) => {
                for (n, c) in &ops {
                    if c.is_none_or(|c| self.catalog.is_a(c, want)) {
                        v.push(offer(format!("(ref {n})"), Sort::Variable, c.unwrap_or("not known"), if c.is_some() { 0 } else { 2 }));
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
            v.push(offer(d.value.to_string(), Sort::Value, format!("default of {class}, from the help"), 1));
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
            class_help(n, self.catalog.classes.get(n)?)
        } else if let Some(k) = t.strip_prefix(':') {
            let p = s.parent()?;
            match self.class_of(p) {
                Some((c, class)) => match class.params.get(k) {
                    Some(x) => param_help(c, k, x, self.catalog),
                    None => RESERVED.iter().find(|r| r.0 == t)?.1.into(),
                },
                None => word_help(word(p.head(self.text)?)?),
            }
        } else if let Some(l) = locals(self.text, &s.around, self.text.len()).iter().rfind(|l| l.name == t) {
            let end = self.end(&made, &locals(self.text, &s.around, self.text.len()), t);
            let what = end.and_then(|e| e.head(self.text)).map_or(String::new(), |h| format!("\n\nMakes `{h}`"));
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
