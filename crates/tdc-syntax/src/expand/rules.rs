//! `syntax-rules`: reads the rules of a macro, matches a use against its patterns and fills the template.
use crate::diag::{Diagnostic, Res};
use crate::syntax::{Mark, Name, Node, Origin, Syn};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub(super) struct Macro {
    pub(super) module: String,
    literals: Vec<Name>,
    rules: Vec<(Syn, Syn)>,
}

/// What the pattern variables stand for. A variable before `...` has one entry per repetition.
type Bindings = BTreeMap<Name, Bound>;

enum Bound {
    One(Syn),
    Many(Vec<Bindings>),
}

/// Whether a symbol of a macro use means the same as a literal of the macro.
type Same<'a> = &'a dyn Fn(&Name, &Name) -> bool;

impl Macro {
    /// Reads `(define-syntax name (syntax-rules ...))` of the given module.
    pub(super) fn read(module: &str, f: &Syn) -> Res<(Name, Macro)> {
        let shape = "expected `(define-syntax name (syntax-rules (literal ...) (pattern template) ...))`";
        let Some([_, name, rules]) = f.list() else { return Err(f.error("E123", shape)) };
        let (Some(name), Some([sr, lits, rules @ ..])) = (name.sym(), rules.list()) else { return Err(f.error("E123", shape)) };
        if sr.sym().is_none_or(|s| s.text != "syntax-rules") {
            return Err(sr.error("E123", "only `syntax-rules` transformers are supported; procedural macros are not available"));
        }
        let Some(lits) = lits.list() else { return Err(lits.error("E123", shape)) };
        let literals: Vec<Name> =
            lits.iter().map(|l| l.sym().cloned().ok_or_else(|| l.error("E123", "literals must be symbols"))).collect::<Res<_>>()?;
        let mut out = vec![];
        for r in rules {
            let Some([p, t]) = r.list() else { return Err(r.error("E123", "each rule is `(pattern template)`")) };
            if p.list().is_none_or(|l| l.first().is_none_or(|h| h.sym().is_none())) {
                return Err(p.error("E123", "a pattern is a list that starts with the macro name or `_`"));
            }
            let mut vars = BTreeMap::new();
            pattern_vars(p, &literals, 0, &mut vars, true)?;
            check_template(t, &vars, 0, true)?;
            out.push((p.clone(), t.clone()));
        }
        Ok((name.clone(), Macro { module: module.into(), literals, rules: out }))
    }

    /// Expands one use of the macro. `nodes` counts what all expansions together have made so far.
    pub(super) fn expand(&self, f: &Syn, id: u32, same: Same, nodes: &mut usize, limit: usize) -> Res<Syn> {
        let args = &f.list().expect("macro uses are lists")[1..];
        for (p, t) in &self.rules {
            let pats = &p.list().expect("validated")[1..];
            let mut b = BTreeMap::new();
            if self.match_seq(pats, args, same, &mut b) {
                let mark = Mark { id, module: self.module.clone() };
                // The first pass counts how often each argument is inserted, the second marks the copies.
                let mut first = Fill::new(&mark, f, None, *nodes, limit);
                first.fill(t, &b, false)?;
                let out = Fill::new(&mark, f, Some(&first.counts), *nodes, limit).fill(t, &b, false)?;
                *nodes = first.nodes;
                return Ok(out);
            }
        }
        let expected: Vec<String> = self.rules.iter().map(|r| r.0.print()).collect();
        Err(f.locate(Diagnostic::error("E123", "no macro rule matches this use").types(expected.join(" | "), f.print())))
    }

    fn match_seq(&self, pats: &[Syn], args: &[Syn], same: Same, b: &mut Bindings) -> bool {
        let Some(i) = pats.iter().position(is_ellipsis) else {
            return pats.len() == args.len() && pats.iter().zip(args).all(|(p, a)| self.matches(p, a, same, b));
        };
        let (before, item, after) = (&pats[..i - 1], &pats[i - 1], &pats[i + 1..]);
        if args.len() < before.len() + after.len() {
            return false;
        }
        let tail = args.len() - after.len();
        let mut many = vec![];
        for a in &args[before.len()..tail] {
            let mut one = BTreeMap::new();
            if !self.matches(item, a, same, &mut one) {
                return false;
            }
            many.push(one);
        }
        let mut vars = BTreeMap::new();
        if pattern_vars(item, &self.literals, 0, &mut vars, false).is_err() {
            return false;
        }
        // One entry per repetition variable; iterations are stored once under each name.
        let ok = before.iter().zip(args).all(|(p, a)| self.matches(p, a, same, b))
            && after.iter().zip(&args[tail..]).all(|(p, a)| self.matches(p, a, same, b));
        for v in vars.keys() {
            let column = many.iter_mut().map(|it| it.remove(v).map(|x| BTreeMap::from([(v.clone(), x)])).unwrap_or_default()).collect();
            b.insert(v.clone(), Bound::Many(column));
        }
        ok
    }

    fn matches(&self, p: &Syn, a: &Syn, same: Same, b: &mut Bindings) -> bool {
        match &p.node {
            Node::Sym(n) if n.text == "_" => true,
            Node::Sym(n) if self.literals.contains(n) => a.sym().is_some_and(|x| {
                let home = Name {
                    text: n.text.clone(),
                    marks: if n.marks.is_empty() { vec![Mark { id: 0, module: self.module.clone() }] } else { n.marks.clone() },
                };
                same(x, &home)
            }),
            Node::Sym(n) => {
                b.insert(n.clone(), Bound::One(a.clone()));
                true
            }
            Node::List(ps) => a.list().is_some_and(|xs| self.match_seq(ps, xs, same, b)),
            Node::Vector(ps) => a.vector().is_some_and(|xs| self.match_seq(ps, xs, same, b)),
            other => *other == a.node,
        }
    }
}

fn is_ellipsis(s: &Syn) -> bool {
    s.sym().is_some_and(|n| n.text == "...")
}

/// Number of `...` right after item `i`.
fn ellipses_after(v: &[Syn], i: usize) -> usize {
    v[i + 1..].iter().take_while(|x| is_ellipsis(x)).count()
}

fn pattern_vars(p: &Syn, lits: &[Name], depth: usize, out: &mut BTreeMap<Name, usize>, head: bool) -> Res<()> {
    match &p.node {
        Node::Sym(n) if n.text == "_" || lits.contains(n) => Ok(()),
        Node::Sym(n) if n.text == "..." => Err(p.error("E123", "`...` must follow a pattern")),
        Node::Sym(n) => match out.insert(n.clone(), depth) {
            None => Ok(()),
            Some(_) => Err(p.error("E123", format!("pattern variable `{}` is repeated", n.text))),
        },
        Node::List(v) | Node::Vector(v) => {
            let v = if head { &v[1..] } else { &v[..] };
            if v.iter().filter(|x| is_ellipsis(x)).count() > 1 || v.first().is_some_and(is_ellipsis) {
                return Err(p.error("E123", "a sequence pattern has at most one `...`, after an item"));
            }
            for (i, x) in v.iter().enumerate().filter(|(_, x)| !is_ellipsis(x)) {
                pattern_vars(x, lits, depth + usize::from(v.get(i + 1).is_some_and(is_ellipsis)), out, false)?;
            }
            Ok(())
        }
        Node::Record(_) => Err(p.error("E123", "record patterns are not supported")),
        _ => Ok(()),
    }
}

/// Checks that a template repeats its variables as deep as the pattern does. After `(... ...)` a `...` is an ordinary symbol.
fn check_template(t: &Syn, vars: &BTreeMap<Name, usize>, depth: usize, ell: bool) -> Res<()> {
    match &t.node {
        Node::Sym(n) => match vars.get(n) {
            Some(d) if *d > depth => Err(t.error("E123", format!("`{}` needs {} more `...` in the template", n.text, d - depth))),
            _ => Ok(()),
        },
        Node::List(v) if ell && v.len() == 2 && is_ellipsis(&v[0]) => check_template(&v[1], vars, depth, false),
        Node::List(v) | Node::Vector(v) if !ell => v.iter().try_for_each(|x| check_template(x, vars, depth, false)),
        Node::List(v) | Node::Vector(v) => {
            let mut i = 0;
            while i < v.len() {
                if is_ellipsis(&v[i]) {
                    return Err(v[i].error("E123", "`...` must follow a template item"));
                }
                let n = ellipses_after(v, i);
                if n > 0 && !repeats(&v[i], vars, depth + n) {
                    return Err(v[i].error("E123", "repeated template item has no repetition variable"));
                }
                check_template(&v[i], vars, depth + n, true)?;
                i += 1 + n;
            }
            Ok(())
        }
        Node::Record(v) => v.iter().try_for_each(|(_, _, x)| check_template(x, vars, depth, ell)),
        _ => Ok(()),
    }
}

/// Whether a variable in `t` has at least `depth` repetitions.
fn repeats(t: &Syn, vars: &BTreeMap<Name, usize>, depth: usize) -> bool {
    match &t.node {
        Node::Sym(n) => vars.get(n).is_some_and(|d| *d >= depth),
        Node::List(v) | Node::Vector(v) => v.iter().any(|x| repeats(x, vars, depth)),
        Node::Record(v) => v.iter().any(|(_, _, x)| repeats(x, vars, depth)),
        _ => false,
    }
}

type LeafKey = (Name, Vec<usize>);

struct Fill<'a> {
    mark: &'a Mark,
    use_site: &'a Syn,
    /// Occurrences seen so far for each substituted leaf.
    counts: HashMap<LeafKey, u32>,
    /// Totals from the counting pass.
    copies: Option<&'a HashMap<LeafKey, u32>>,
    /// Position of each repetition variable. Other variables have none, so that repeating one
    /// by an ellipsis over another variable counts as a copy.
    paths: HashMap<Name, Vec<usize>>,
    /// Expansion budget spent so far. Generated nodes count even if a later step discards them.
    nodes: usize,
    limit: usize,
}

impl<'a> Fill<'a> {
    fn new(mark: &'a Mark, use_site: &'a Syn, copies: Option<&'a HashMap<LeafKey, u32>>, nodes: usize, limit: usize) -> Self {
        Fill { mark, use_site, counts: HashMap::new(), copies, paths: HashMap::new(), nodes, limit }
    }

    fn charge(&mut self, n: usize) -> Res<()> {
        self.nodes += n;
        if self.nodes > self.limit {
            return Err(self.use_site.error("E121", format!("expansion exceeds the budget of {} nodes", self.limit)));
        }
        Ok(())
    }

    fn fill(&mut self, t: &Syn, b: &Bindings, literal_ellipsis: bool) -> Res<Syn> {
        self.charge(match t.sym().and_then(|n| b.get(n)) {
            Some(Bound::One(s)) => size(s),
            _ => 1,
        })?;
        let node = match &t.node {
            Node::Sym(n) => match b.get(n) {
                Some(Bound::One(s)) => return Ok(self.argument(n, s)),
                Some(Bound::Many(_)) => return Err(t.error("E123", format!("`{}` is used without `...`", n.text))),
                None => {
                    let mut marks = n.marks.clone();
                    marks.push(self.mark.clone());
                    Node::Sym(Name { text: n.text.clone(), marks })
                }
            },
            Node::List(v) if !literal_ellipsis && v.len() == 2 && is_ellipsis(&v[0]) => return self.fill(&v[1], b, true),
            Node::List(v) => Node::List(self.fill_seq(v, b, literal_ellipsis)?),
            Node::Vector(v) => Node::Vector(self.fill_seq(v, b, literal_ellipsis)?),
            Node::Record(v) => {
                Node::Record(v.iter().map(|(k, s, x)| Ok((k.clone(), s.clone(), self.fill(x, b, literal_ellipsis)?))).collect::<Res<_>>()?)
            }
            other => other.clone(),
        };
        let mut stack = self.use_site.origin.stack.clone();
        stack.push(self.use_site.span().clone());
        Ok(Syn { node, origin: Rc::new(Origin { span: t.span().clone(), stack, duplicate: None }) })
    }

    /// The argument that `n` stands for. A form that is inserted more than once is marked as a copy.
    fn argument(&mut self, n: &Name, s: &Syn) -> Syn {
        let key = (n.clone(), self.paths.get(n).cloned().unwrap_or_default());
        let seen = self.counts.entry(key.clone()).or_insert(0);
        *seen += 1;
        if !matches!(s.node, Node::List(_) | Node::Vector(_) | Node::Record(_)) || self.copies.is_none_or(|c| c[&key] < 2) {
            return s.clone();
        }
        let group = format!("{}:{}:{:?}", self.mark.id, n.text, key.1);
        let origin = Origin { duplicate: Some((group, *seen)), ..(*s.origin).clone() };
        Syn { node: s.node.clone(), origin: Rc::new(origin) }
    }

    fn fill_seq(&mut self, v: &[Syn], b: &Bindings, literal_ellipsis: bool) -> Res<Vec<Syn>> {
        let mut out = vec![];
        let mut i = 0;
        while i < v.len() {
            let n = if literal_ellipsis { 0 } else { ellipses_after(v, i) };
            self.repeat(&v[i], b, n, literal_ellipsis, &mut out)?;
            i += 1 + n;
        }
        Ok(out)
    }

    /// Fills `t` once for each repetition of its variables, `n` levels deep.
    fn repeat(&mut self, t: &Syn, b: &Bindings, n: usize, literal_ellipsis: bool, out: &mut Vec<Syn>) -> Res<()> {
        if n == 0 {
            out.push(self.fill(t, b, literal_ellipsis)?);
            return Ok(());
        }
        let mut names = BTreeSet::new();
        names_in(t, &mut names);
        let columns: Vec<(&Name, usize)> = b
            .iter()
            .filter(|x| names.contains(x.0))
            .filter_map(|(k, x)| if let Bound::Many(m) = x { Some((k, m.len())) } else { None })
            .collect();
        let Some((first, len)) = columns.first().copied() else { return Err(t.error("E123", "nothing to repeat")) };
        if let Some((other, found)) = columns.iter().find(|c| c.1 != len) {
            let m = format!("repetition lengths differ: `{}` has {len}, `{}` has {found}", first.text, other.text);
            return Err(self.use_site.error("E123", m));
        }
        for i in 0..len {
            for (k, _) in &columns {
                self.paths.entry((*k).clone()).or_default().push(i);
            }
            self.repeat(t, &repetition(b, &names, i), n - 1, literal_ellipsis, out)?;
            for (k, _) in &columns {
                self.paths.get_mut(*k).expect("pushed above").pop();
            }
        }
        Ok(())
    }
}

/// The variables as repetition `i` sees them: the repeated `names` give their entry `i`.
fn repetition(b: &Bindings, names: &BTreeSet<Name>, i: usize) -> Bindings {
    let one = |(k, x): (&Name, &Bound)| match x {
        Bound::Many(m) if names.contains(k) => Some((k.clone(), m.get(i)?.get(k)?.share())),
        x => Some((k.clone(), x.share())),
    };
    b.iter().filter_map(one).collect()
}

fn size(s: &Syn) -> usize {
    1 + match &s.node {
        Node::List(v) | Node::Vector(v) => v.iter().map(size).sum(),
        Node::Record(v) => v.iter().map(|x| size(&x.2)).sum(),
        _ => 0,
    }
}

fn names_in(t: &Syn, out: &mut BTreeSet<Name>) {
    match &t.node {
        Node::Sym(n) => {
            out.insert(n.clone());
        }
        Node::List(v) | Node::Vector(v) => v.iter().for_each(|x| names_in(x, out)),
        Node::Record(v) => v.iter().for_each(|(_, _, x)| names_in(x, out)),
        _ => {}
    }
}

impl Bound {
    fn share(&self) -> Bound {
        match self {
            Bound::One(s) => Bound::One(s.clone()),
            Bound::Many(v) => Bound::Many(v.iter().map(|m| m.iter().map(|(k, b)| (k.clone(), b.share())).collect()).collect()),
        }
    }
}
