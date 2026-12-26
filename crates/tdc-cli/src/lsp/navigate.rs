//! What an editor shows about the word under the cursor: help, ways to call a form, and where a name is defined.
use super::help::{call, class_help, flag_help, made_help, param_help, word_help};
use super::suggest::{Spot, World};
use super::tree::{Shape, locals};
use super::words::word;
use std::ops::Range;

/// A way to call something: its text, its arguments and its help.
pub type Signature = (String, Vec<String>, String);

impl<'a> World<'a> {
    pub fn hover(&self, at: usize) -> Option<(Range<usize>, String)> {
        let s = self.spot(at);
        let x = s.word?;
        let t = x.text(self.text);
        let made = self.made();
        let env = locals(self.text, &s.around, self.text.len());
        let help = if let Some(n) = t.strip_prefix("td/") {
            class_help(n, self.target.catalog.classes.get(n)?, self.target)
        } else if let Some(k) = t.strip_prefix(':') {
            self.option_help(&s, k)?
        } else if let Some(l) = env.iter().rfind(|l| l.name == t) {
            let end = self.end(&made, &env, t);
            let mut what = end.and_then(|e| e.head(self.text)).map_or(String::new(), |h| format!("\n\nMakes `{h}`"));
            if let Some(c) = self.home(&made, &env, t) {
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

    /// Help for the option `:k` of the form around it: a flag, a parameter, or a word of the language.
    fn option_help(&self, s: &Spot<'a>, k: &str) -> Option<String> {
        let p = s.parent()?;
        if self.record_of(s, p, ":flags").is_some() {
            return Some(flag_help(self.target.flags().iter().find(|f| f.name == k)?));
        }
        let Some((c, class, words)) = self.owner(p) else { return Some(word_help(word(p.head(self.text)?)?)) };
        let own = words.iter().find(|r| r.0.strip_prefix(':') == Some(k)).map(|r| r.1);
        match (own, class.params.get(k)) {
            (None, x) => Some(param_help(c, k, x?, self.target)),
            (Some(own), None) => Some(own.into()),
            (Some(own), Some(_)) => Some(format!("{own}\n\nThe parameter `{k}` of `{c}` is written `:pars {{:{k} ...}}`.")),
        }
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
