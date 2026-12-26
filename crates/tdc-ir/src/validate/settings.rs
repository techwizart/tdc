//! Whether the parameters of one operator agree with each other and with the operators that they name.
use super::provides::{length, name_of};
use crate::graph::{CONTROLS, is_custom};
use crate::ir::*;
use serde_json::Value;
use std::collections::BTreeSet;
use tdc_schema::resolve::Item;
use tdc_schema::resolve::{Ends, Limit, Proof, Setting, When};
use tdc_schema::schema::Param;
use tdc_schema::schema::{Fact, Target};
use tdc_syntax::diag::{Diagnostic, Res, Severity, Span};
use tdc_types::scalar::Lit;

/// What only the host can tell, one note for each row of the contracts and each question.
#[derive(Default)]
struct Open<'a>(Vec<(&'a Setting, u8, Box<Diagnostic>, usize)>);

impl<'a> Open<'a> {
    fn add(&mut self, s: &'a Setting, question: u8, d: Box<Diagnostic>) {
        match self.0.iter_mut().find(|o| std::ptr::eq(o.0, s) && o.1 == question) {
            Some(o) => o.3 += 1,
            None => self.0.push((s, question, d.contract(&s.source), 0)),
        }
    }

    fn notes(self) -> impl Iterator<Item = Diagnostic> {
        self.0.into_iter().map(|(_, _, mut d, more)| {
            if more > 0 {
                d.message += &format!(" ({more} more like this)");
            }
            *d
        })
    }
}

/// What was found so far, in the order in which it is told.
#[derive(Default)]
struct Report<'a> {
    out: Vec<Diagnostic>,
    open: Open<'a>,
}

/// Parameters without effect for one reason, so that one mistake gives one message.
struct Idle<'a> {
    setting: &'a Setting,
    /// The condition of the row, which does not hold.
    when: &'a When,
    /// What the other parameter holds instead of `when.is`.
    now: Value,
    names: Vec<&'a str>,
    at: &'a Span,
}

impl Idle<'_> {
    /// Whether a switch of the page is off. Then nothing on the page counts, so what else is wrong there is no news.
    fn is_off(&self) -> bool {
        self.when.otherwise.is_some()
    }
}

/// Whether the parameters of one operator agree with each other and with the operators that they name. What is certainly wrong is an error,
/// what is probably a mistake a warning. What only the host can tell is a note, and a value that changes while it runs is nothing at all.
pub fn settings(p: &Program, t: &Target) -> Res<Vec<Diagnostic>> {
    let mut r = Report::default();
    for b in &p.bindings {
        let Rhs::Native(n) = &b.rhs else { continue };
        Operator { p, t, b, n }.check(&mut r)?;
    }
    r.out.extend(r.open.notes());
    Ok(r.out)
}

/// One operator whose parameters are checked.
struct Operator<'a> {
    p: &'a Program,
    t: &'a Target,
    b: &'a Binding,
    n: &'a Native,
}

impl<'a> Operator<'a> {
    fn check(&self, r: &mut Report<'a>) -> Res<()> {
        let idle = self.idle(r);
        let off: BTreeSet<&str> = idle.iter().filter(|i| i.is_off()).flat_map(|i| i.names.iter().copied()).collect();
        // In another mode a value does no harm, whatever it is.
        let asleep: BTreeSet<&str> = idle.iter().flat_map(|i| i.names.iter().copied()).collect();
        for (k, v, at) in self.n.params.iter().filter(|q| !off.contains(q.0.as_str())) {
            if !asleep.contains(k.as_str()) {
                self.told(k, v, &at.span, r)?;
            }
            for s in self.rows(k, v) {
                if !asleep.contains(k.as_str()) {
                    self.limit(k, v, &at.span, s, r)?;
                }
                self.names(k, v, &at.span, s, r)?;
                self.runtime_limit(k, v, &at.span, s, r);
                self.needs(k, &at.span, s, r);
            }
        }
        self.lengths(&off, r);
        for i in idle.iter().filter(|i| i.is_off() || !i.names.iter().all(|k| off.contains(k))) {
            r.out.push(self.without_effect(i));
        }
        Ok(())
    }

    /// Value of another parameter in the program.
    fn find(&self, name: &str) -> Option<&'a PVal> {
        self.n.params.iter().find(|q| q.0 == name).map(|q| &q.1)
    }

    /// Whether the program sets the other parameter. Somebody may have set it by hand all the same.
    fn is_given(&self, name: &str) -> bool {
        !matches!(self.find(name), None | Some(PVal::ResetToDefault))
    }

    /// Rows that speak about this value of a parameter.
    fn rows(&self, k: &str, v: &PVal) -> impl Iterator<Item = &'a Setting> {
        self.t.settings(&self.n.class, k).filter(move |s| counts(s, v))
    }

    /// Whether the program says that the mode of the row is the one at hand.
    fn in_mode(&self, s: &Setting) -> bool {
        let is = |w: &When| matches!(self.find(&w.param), Some(PVal::Set(Atom::Lit(l, _))) if w.is.contains(&l.json()));
        s.when.iter().all(is)
    }

    /// Adds the place of the parameter to a message.
    fn at(&self, d: Box<Diagnostic>, at: &Span) -> Box<Diagnostic> {
        d.at(at).path(&self.b.path)
    }

    /// Parameters that do not count, because another one has the wrong value.
    fn idle(&self, r: &mut Report<'a>) -> Vec<Idle<'a>> {
        let mut idle: Vec<Idle> = vec![];
        for (k, v, at) in &self.n.params {
            if matches!(v, PVal::KeepObserved | PVal::ResetToDefault) {
                continue;
            }
            for s in self.rows(k, v).filter(|s| !s.same_length && !s.ranged()) {
                let Some(w) = &s.when else { continue };
                let now = match (self.find(&w.param), &w.otherwise) {
                    (Some(PVal::Set(Atom::Lit(l, _))), _) => l.json(),
                    (Some(PVal::ResetToDefault) | None, Some(x)) => x.clone(),
                    (Some(PVal::ResetToDefault) | None, None) => {
                        r.open.add(s, 0, self.open_mode(k, w, &at.span));
                        continue;
                    }
                    (Some(_), _) => continue,
                };
                if w.is.contains(&now) {
                    continue;
                }
                match idle.iter_mut().find(|i| std::ptr::eq(i.setting, s)) {
                    Some(i) => i.names.push(k),
                    None => idle.push(Idle { setting: s, when: w, now, names: vec![k], at: &at.span }),
                }
            }
        }
        idle
    }

    /// A custom parameter that the program gives this component.
    fn own(&self, k: &str) -> Option<Param> {
        let list = self.n.params.iter().filter(|_| is_custom(k)).find(|p| p.0 == CONTROLS)?;
        let PVal::Set(Atom::Lit(Lit::Str(list), _)) = &list.1 else { return None };
        tdc_schema::controls::find(&tdc_schema::controls::definitions(list), k).cloned()
    }

    fn open_mode(&self, k: &str, w: &When, at: &Span) -> Box<Diagnostic> {
        let is = either(&w.is);
        let m = format!("`{k}` of {} counts only while `{}` is {is}, and the program leaves that to TouchDesigner", self.n.class, w.param);
        self.at(Diagnostic::note("N330", m), at).fix(format!("set `:{} {is}` if that is meant", w.param), None)
    }

    /// What the catalog knows about the parameter, most of it from a running TouchDesigner. Reviewed rows know more, so where one gives a range this is silent.
    fn told(&self, k: &str, v: &PVal, at: &Span, r: &mut Report) -> Res<()> {
        let class = &self.n.class;
        let own = self.own(k);
        let Some(p) = own.as_ref().or_else(|| self.t.catalog.classes.get(class)?.params.get(k)) else { return Ok(()) };
        if let (Some(_), PVal::Set(Atom::Lit(Lit::Str(word), _))) = (&own, v)
            && let Item::Refused(m) = self.t.catalog.item(p, word.as_str())
        {
            let m = format!("{k} has no choice {word:?}; there are {}", m.values.join(", "));
            return Err(self.at(Diagnostic::error("E313", m), at));
        }
        if p.read_only {
            let m = format!("{class}.{k} is read-only in TouchDesigner, which refuses the value");
            r.out.push(*self.at(Diagnostic::warning("W326", m), at));
        }
        let Some(x) = number(v).filter(|_| self.rows(k, v).all(|s| !s.ranged())) else { return Ok(()) };
        let range = |f: &Fact<Value>| in_words(Ends::of(&f.value));
        match p.limit(x) {
            // A sentence of the help about a range is no reason to doubt a program.
            Limit::Inside | Limit::Mentioned(_) => Ok(()),
            Limit::Moved(f) => {
                let m = format!("{class}.{k} is {x}, but TouchDesigner keeps it {}", range(f));
                r.out.push(*self.at(Diagnostic::warning("W324", m), at).contract(&f.source));
                Ok(())
            }
            Limit::Refused(f) => {
                let m = format!("{class}.{k} is {x}, but it has to be {}", range(f));
                Err(self.at(Diagnostic::error("E313", m), at).contract(&f.source))
            }
        }
    }

    /// The range of a number. A range may hold in one mode only, and then the program has to say that this is the mode.
    fn limit(&self, k: &str, v: &PVal, at: &Span, s: &Setting, r: &mut Report) -> Res<()> {
        let Some(x) = number(v).filter(|_| !s.ranged() || self.in_mode(s)) else { return Ok(()) };
        let class = &self.n.class;
        let above = s.not_above.as_ref().and_then(|o| Some((o, number(self.find(o)?)?))).filter(|(_, y)| x > *y);
        let m = match above {
            Some((o, y)) => format!("{class}.{k} is {x}, but it must not be greater than `{o}`, which is {y}"),
            None if !s.runtime && outside(s, x) => format!("{class}.{k} is {x}, but it has to be {}", range(s)),
            None => return Ok(()),
        };
        if s.evidence == Proof::Confirmed {
            return Err(self.at(Diagnostic::error("E313", m), at).contract(&s.source));
        }
        r.out.push(*self.at(Diagnostic::warning("W324", m), at).contract(&s.source));
        Ok(())
    }

    /// Names of channels that another operator must have.
    fn names(&self, k: &str, v: &PVal, at: &Span, s: &'a Setting, r: &mut Report<'a>) -> Res<()> {
        let PVal::Set(Atom::Lit(Lit::Str(want), _)) = v else { return Ok(()) };
        if s.names_from.is_empty() {
            return Ok(());
        }
        let Some(d) = name_of(self.p, self.t, self.n, k, want, s) else { return Ok(()) };
        let d = self.at(d, at);
        match d.severity {
            Severity::Error => return Err(d),
            Severity::Warning => r.out.push(*d),
            Severity::Note => r.open.add(s, 1, d),
        }
        Ok(())
    }

    fn runtime_limit(&self, k: &str, v: &PVal, at: &Span, s: &'a Setting, r: &mut Report<'a>) {
        if let Some(x) = number(v).filter(|x| s.runtime && outside(s, *x)) {
            let m = format!("`{k}` of {} is {x}; on some computers or licenses it has to be {}", self.n.class, range(s));
            r.open.add(s, 2, self.at(Diagnostic::note("N330", m), at));
        }
    }

    /// Other parameters without which the value is useless. Somebody may have set one by hand, so this is never certain.
    fn needs(&self, k: &str, at: &Span, s: &Setting, r: &mut Report) {
        if s.needs.is_empty() || s.needs.iter().any(|o| self.is_given(o)) {
            return;
        }
        let class = &self.n.class;
        let known = |o: &&String| self.t.catalog.classes.get(class).is_some_and(|c| c.params.contains_key(o));
        let few = s.needs.iter().filter(known).take(3).map(|o| format!("`:{o}`")).collect::<Vec<_>>().join(" or ");
        let m = format!("`{k}` of {class} is {}, but the program does not set {few}, which that needs", either(&s.value));
        let d = self.at(Diagnostic::warning("W325", m), at).contract(&s.source);
        r.out.push(*d.fix(format!("add {few}"), None));
    }

    /// Operators in several parameters that have to be equally long.
    fn lengths(&self, off: &BTreeSet<&str>, r: &mut Report<'a>) {
        let mut sizes: Vec<(&Setting, &str, u64, VId, &Span)> = vec![];
        let mut dark: Vec<(&Setting, &str, VId, &Span)> = vec![];
        for (k, v, at) in self.n.params.iter().filter(|q| !off.contains(q.0.as_str())) {
            let PVal::Ref(v) = v else { continue };
            let Some(s) = self.t.settings(&self.n.class, k).find(|s| s.same_length && self.in_mode(s)) else { continue };
            match length(self.p, self.t, *v, 0) {
                Some(size) => sizes.push((s, k, size, *v, &at.span)),
                None => dark.push((s, k, *v, &at.span)),
            }
        }
        // One operator that stands in two parameters is as long as itself.
        if let Some(d) = dark.iter().find(|d| dark.iter().any(|x| x.2 != d.2) || !sizes.is_empty()) {
            let m = format!(
                "`{}` of {} takes instances from `{}`; only TouchDesigner knows whether all sources are equally long",
                d.1,
                self.n.class,
                self.p.path(d.2)
            );
            r.open.add(d.0, 3, self.at(Diagnostic::note("N330", m), d.3));
        }
        if let Some((a, c)) = sizes.first().and_then(|a| Some((a, sizes.iter().find(|c| c.2 != a.2)?))) {
            let m = format!(
                "`{}` takes {} instances from `{}`, but `{}` takes {} from `{}`; all sources have to be equally long",
                a.1,
                a.2,
                self.p.path(a.3),
                c.1,
                c.2,
                self.p.path(c.3)
            );
            r.out.push(*self.at(Diagnostic::warning("W323", m), c.4).contract(&a.0.source));
        }
    }

    fn without_effect(&self, i: &Idle) -> Diagnostic {
        let more = i.names.len().saturating_sub(3);
        let list = i.names.iter().take(3).map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ");
        let list = if more > 0 { format!("{list} and {more} more") } else { list };
        let have = if i.names.len() > 1 { "have" } else { "has" };
        let now = either(std::slice::from_ref(&i.now));
        let m = format!("{list} of {} {have} no effect while `{}` is {now}", self.n.class, i.when.param);
        let d = self.at(Diagnostic::warning("W321", m), i.at).contract(&i.setting.source);
        *d.fix(format!("set `:{} {}`, or leave the others out", i.when.param, either(&i.when.is)), None)
    }
}

/// The number that a program fixes for a parameter.
fn number(v: &PVal) -> Option<f64> {
    match v {
        PVal::Set(Atom::Lit(l, _)) => l.json().as_f64(),
        _ => None,
    }
}

/// Whether a row speaks about this value of its parameter.
fn counts(s: &Setting, v: &PVal) -> bool {
    s.value.is_empty() || matches!(v, PVal::Set(Atom::Lit(l, _)) if s.value.contains(&l.json()))
}

fn outside(s: &Setting, x: f64) -> bool {
    !s.ends().holds(x)
}

fn range(s: &Setting) -> String {
    in_words(s.ends())
}

fn in_words(e: Ends) -> String {
    let end = |m: Option<f64>, word: &str| m.map(|m| format!("{word} {m}"));
    [end(e.min, "at least"), end(e.max, "at most")].into_iter().flatten().collect::<Vec<_>>().join(" and ")
}

/// Values in words: `"a" or "b"`.
fn either(v: &[Value]) -> String {
    v.iter().map(|v| v.as_str().map_or_else(|| v.to_string(), |s| format!("{s:?}"))).collect::<Vec<_>>().join(" or ")
}
