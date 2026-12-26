//! Reads a program while it is being typed. Unfinished forms and odd brackets are normal here, so this reader never fails.
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    List,
    Vector,
    Record,
    Atom,
    Str,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub shape: Shape,
    pub start: usize,
    pub end: usize,
    pub closed: bool,
    pub items: Vec<Item>,
}

impl Item {
    pub fn text<'t>(&self, text: &'t str) -> &'t str {
        &text[self.start..self.end]
    }

    pub fn span(&self) -> Range<usize> {
        self.start..self.end
    }

    /// First word of a list.
    pub fn head<'t>(&self, text: &'t str) -> Option<&'t str> {
        let h = self.items.first().filter(|h| self.shape == Shape::List && h.shape == Shape::Atom)?;
        Some(h.text(text))
    }

    fn holds(&self, at: usize) -> bool {
        match self.shape {
            Shape::Atom => self.start <= at && at <= self.end,
            _ => self.start < at && (at < self.end || !self.closed && at <= self.end),
        }
    }
}

#[derive(Default)]
struct Reader {
    open: Vec<Item>,
    out: Vec<Item>,
}

impl Reader {
    fn put(&mut self, x: Item) {
        self.open.last_mut().map_or(&mut self.out, |p| &mut p.items).push(x);
    }

    fn close(&mut self, end: usize, closed: bool) {
        if let Some(mut x) = self.open.pop() {
            (x.end, x.closed) = (end, closed);
            self.put(x);
        }
    }
}

pub fn read(text: &str) -> Vec<Item> {
    let b = text.as_bytes();
    let mut r = Reader::default();
    let item = |shape, start, end, closed| Item { shape, start, end, closed, items: vec![] };
    let mut i = 0;
    while i < b.len() {
        let start = i;
        match b[i] {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            b';' => i = text[i..].find('\n').map_or(b.len(), |n| i + n),
            c @ (b'(' | b'[' | b'{') => {
                // A bracket in the first column starts a definition, so an earlier form was left open.
                if c == b'(' && (i == 0 || b[i - 1] == b'\n') {
                    while !r.open.is_empty() {
                        r.close(i, false);
                    }
                }
                let shape = [Shape::List, Shape::Vector, Shape::Record][usize::from(c == b'[') + 2 * usize::from(c == b'{')];
                r.open.push(item(shape, i, i, false));
                i += 1;
            }
            c @ (b')' | b']' | b'}') => {
                let shape = [Shape::List, Shape::Vector, Shape::Record][usize::from(c == b']') + 2 * usize::from(c == b'}')];
                if let Some(k) = r.open.iter().rposition(|x| x.shape == shape) {
                    while r.open.len() > k + 1 {
                        r.close(i, false);
                    }
                    r.close(i + 1, true);
                }
                i += 1;
            }
            b'"' => {
                i += 1;
                while i < b.len() && !matches!(b[i], b'"' | b'\n') {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                let closed = b.get(i) == Some(&b'"');
                i = (i + usize::from(closed)).min(b.len());
                while !text.is_char_boundary(i) {
                    i += 1;
                }
                r.put(item(Shape::Str, start, i, closed));
            }
            _ => {
                while i < b.len() && !b" \t\r\n()[]{}\";".contains(&b[i]) {
                    i += 1;
                }
                r.put(item(Shape::Atom, start, i, true));
            }
        }
    }
    while !r.open.is_empty() {
        r.close(b.len(), false);
    }
    r.out
}

/// Everything around an offset, from the outside to the word or string under it.
pub fn chain(items: &[Item], at: usize) -> Vec<&Item> {
    let (mut out, mut here) = (vec![], items);
    while let Some(x) = here.iter().find(|x| x.holds(at)) {
        out.push(x);
        here = &x.items;
    }
    out
}

/// A definition at the top level of a file.
#[derive(Clone, Debug)]
pub struct Def<'t> {
    pub kind: &'t str,
    pub name: &'t str,
    pub name_at: Range<usize>,
    pub form: &'t Item,
    /// The comment directly above it.
    pub doc: String,
    /// One list of arguments per way to call it. Empty for values.
    pub calls: Vec<Vec<String>>,
}

pub fn defs<'t>(text: &'t str, items: &'t [Item]) -> Vec<Def<'t>> {
    let mut out = vec![];
    for f in items {
        let (Some(kind), Some(n)) = (f.head(text), f.items.get(1).filter(|n| n.shape == Shape::Atom)) else { continue };
        if !matches!(kind, "def" | "defn" | "defpatch" | "deftype" | "define-syntax" | "extern") {
            continue;
        }
        let words = |v: &[Item]| v.iter().map(|x| x.text(text).split_whitespace().collect::<Vec<_>>().join(" ")).collect::<Vec<_>>();
        let calls = match kind {
            "define-syntax" => rules(text, f).map(|(p, _)| words(p.items.get(1..).unwrap_or_default())).collect(),
            "defn" | "defpatch" => f.items.get(2).map(|p| words(&p.items)).into_iter().collect(),
            _ => vec![],
        };
        out.push(Def { kind, name: n.text(text), name_at: n.span(), form: f, doc: comment_before(text, f.start), calls });
    }
    out
}

/// Pattern and template of every rule of a macro.
pub fn rules<'t>(text: &'t str, def: &'t Item) -> impl Iterator<Item = (&'t Item, &'t Item)> {
    let body = def.items.get(2).filter(|r| r.head(text) == Some("syntax-rules"));
    body.into_iter().flat_map(|r| r.items.iter().skip(2)).filter_map(|r| Some((r.items.first()?, r.items.get(1)?)))
}

pub fn comment_before(text: &str, at: usize) -> String {
    let mut lines: Vec<&str> = text[..at].lines().rev().take_while(|l| l.trim_start().starts_with(';')).collect();
    lines.reverse();
    lines.iter().map(|l| l.trim_start().trim_start_matches(';').trim()).collect::<Vec<_>>().join("\n")
}

/// A name with the form it stands for, if that can be seen.
#[derive(Clone, Debug)]
pub struct Local<'t> {
    pub name: &'t str,
    pub at: Range<usize>,
    pub form: Option<&'t Item>,
}

fn pairs<'t>(text: &'t str, v: &'t Item) -> Vec<Local<'t>> {
    let named = |n: &'t Item| if n.shape == Shape::Vector { n.items.first() } else { Some(n) };
    let one = |p: &'t [Item]| {
        let n = named(&p[0]).filter(|n| n.shape == Shape::Atom && !n.text(text).starts_with(':'))?;
        Some(Local { name: n.text(text), at: n.span(), form: p.get(1) })
    };
    v.items.chunks(2).filter_map(one).collect()
}

fn option_before(text: &str, items: &[Item], i: usize) -> bool {
    i > 0 && items[i - 1].text(text).starts_with(':')
}

/// Value of an option such as `:class` in a form.
pub fn option<'t>(text: &'t str, f: &'t Item, name: &str) -> Option<&'t Item> {
    let i = f.items.iter().position(|x| x.shape == Shape::Atom && x.text(text) == name)?;
    f.items.get(i + 1)
}

/// Names that a form binds for its body.
pub fn binds<'t>(text: &'t str, f: &'t Item) -> Vec<Local<'t>> {
    let word = |n: &'t Item| Local { name: n.text(text), at: n.span(), form: None };
    let vector = |i: usize| f.items.get(i).filter(|v| v.shape == Shape::Vector);
    match f.head(text) {
        Some("let" | "rec" | "iterate") => vector(1).map_or(vec![], |v| pairs(text, v)),
        Some("component") => {
            let before = f.items.get(1..f.items.len().saturating_sub(1)).unwrap_or_default();
            let controls = before.iter().enumerate().find(|(i, x)| x.shape == Shape::Vector && !option_before(text, before, *i));
            let mut v = controls.map_or(vec![], |(_, v)| pairs(text, v));
            v.extend(option(text, f, ":as").map(word));
            v
        }
        Some("fn") => vector(1).map_or(vec![], |v| v.items.iter().filter(|x| x.shape == Shape::Atom).map(word).collect()),
        Some("for") => vector(1).and_then(|v| v.items.first()).map(word).into_iter().collect(),
        Some("defn" | "defpatch") => vector(2)
            .map_or(vec![], |v| v.items.iter().filter_map(|p| p.items.first()).filter(|x| x.shape == Shape::Atom).map(word).collect()),
        _ => vec![],
    }
}

fn words<'t>(x: &'t Item, out: &mut Vec<&'t Item>) {
    match x.shape {
        Shape::Atom => out.push(x),
        _ => x.items.iter().for_each(|y| words(y, out)),
    }
}

/// Names that can be used at an offset, inner ones last.
pub fn locals<'t>(text: &'t str, chain: &[&'t Item], at: usize) -> Vec<Local<'t>> {
    let mut out = vec![];
    for (i, f) in chain.iter().enumerate() {
        if f.shape != Shape::List {
            continue;
        }
        if i > 0 && chain[i - 1].head(text) == Some("syntax-rules") {
            let mut v = vec![];
            f.items.first().into_iter().for_each(|p| words(p, &mut v));
            let own = v.into_iter().filter(|x| !matches!(x.text(text), "_" | "..."));
            out.extend(own.map(|n| Local { name: n.text(text), at: n.span(), form: None }));
            continue;
        }
        let open = matches!(f.head(text), Some("rec"));
        // A form cannot use the name that it is bound to, nor a later one.
        out.extend(binds(text, f).into_iter().filter(|l| open || l.at.end < at && l.form.is_none_or(|x| x.end < at)));
    }
    out
}

/// Follows names, `let`, `component`, records and macros to the form that decides what a value is.
pub fn settle<'t>(text: &'t str, defs: &[Def<'t>], env: &mut Vec<Local<'t>>, x: &'t Item, depth: usize) -> Option<&'t Item> {
    follow(text, defs, env, x, depth, false)
}

/// The component form that a value comes from.
pub fn component<'t>(text: &'t str, defs: &[Def<'t>], env: &mut Vec<Local<'t>>, x: &'t Item) -> Option<&'t Item> {
    follow(text, defs, env, x, 0, true).filter(|f| f.head(text) == Some("component"))
}

/// With `whole` a component is an end of its own.
fn follow<'t>(text: &'t str, defs: &[Def<'t>], env: &mut Vec<Local<'t>>, x: &'t Item, depth: usize, whole: bool) -> Option<&'t Item> {
    if depth > 40 {
        return None;
    }
    if x.shape == Shape::Atom {
        let i = env.iter().rposition(|l| l.name == x.text(text))?;
        let form = env[i].form?;
        env.truncate(i);
        return follow(text, defs, env, form, depth + 1, whole);
    }
    let Some(head) = x.head(text) else { return Some(x) };
    match head {
        "let" | "rec" => {
            env.extend(binds(text, x));
            follow(text, defs, env, x.items.last()?, depth + 1, whole)
        }
        "component" if whole => Some(x),
        "with" => follow(text, defs, env, x.items.get(1)?, depth + 1, whole),
        "component" => {
            env.extend(binds(text, x));
            follow(text, defs, env, x.items.last()?, depth + 1, whole)
        }
        "clone" | "assert" => follow(text, defs, env, x.items.last()?, depth + 1, whole),
        "get" => {
            let r = settle(text, defs, env, x.items.get(1)?, depth + 1)?;
            let key = x.items.get(2)?.text(text);
            follow(text, defs, env, field(text, r, key)?, depth + 1, whole)
        }
        _ => {
            let Some(d) = defs.iter().find(|d| d.kind == "define-syntax" && d.name == head) else { return Some(x) };
            let args = &x.items[1..];
            let (p, t) = rules(text, d.form).find(|r| r.0.items.len() == x.items.len()).or_else(|| rules(text, d.form).next())?;
            let given = p.items.iter().skip(1).zip(args);
            env.extend(given.map(|(n, a)| Local { name: n.text(text), at: n.span(), form: Some(a) }));
            follow(text, defs, env, t, depth + 1, whole)
        }
    }
}

fn field<'t>(text: &'t str, record: &'t Item, key: &str) -> Option<&'t Item> {
    record.items.chunks(2).find(|p| p[0].text(text) == key)?.get(1)
}

pub fn keys<'t>(text: &'t str, record: &'t Item) -> Vec<&'t str> {
    if record.shape != Shape::Record {
        return vec![];
    }
    record.items.iter().step_by(2).map(|k| k.text(text)).filter(|k| k.starts_with(':')).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unfinished_text_keeps_its_shape() {
        let t = "(module m)\n(defpatch main []\n (let [a (td/x :g \"un\n b 2\n(defn f [[x T]] T x)\n";
        let v = read(t);
        assert_eq!(v.len(), 3);
        assert_eq!(v[2].head(t), Some("defn"));
        let at = t.find("un\n").unwrap() + 2;
        let c = chain(&v, at);
        assert_eq!(c.last().unwrap().shape, Shape::Str);
        assert_eq!(c[c.len() - 2].head(t), Some("td/x"));
        for i in 0..t.len() {
            read(&t[i..]);
            chain(&v, i);
        }
        assert_eq!(read(") ] a \"é\\").len(), 2);
    }

    #[test]
    fn names_are_followed_through_macros_and_records() {
        let t = "(define-syntax leg (syntax-rules () ((_ c k) (component (let [j (td/joint :id k) z (get {:q c} :q)] {:knee j :src z})))))\n(defpatch main [] (let [clock (td/clock) l (leg clock 2) x (get l :knee) y (get l :src)] (outputs :x x)))";
        let v = read(t);
        let d = defs(t, &v);
        assert_eq!(d[0].calls, [["c", "k"]]);
        let c = chain(&v, t.find("(outputs").unwrap() + 3);
        let env = locals(t, &c, t.len());
        let end = |n: &str| {
            let l = env.iter().rposition(|l| l.name == n).unwrap();
            settle(t, &d, &mut env[..l].to_vec(), env[l].form.unwrap(), 0).unwrap()
        };
        assert_eq!(end("x").head(t), Some("td/joint"));
        assert_eq!(end("y").head(t), Some("td/clock"));
        assert_eq!(keys(t, end("l")), [":knee", ":src"]);
    }
}
