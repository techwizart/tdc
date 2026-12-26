//! The text of an expression as `render` in `tdc-ir/contracts.rs` prints it, read back. Knows nothing about the network.
use crate::import::leaf;
use tdc_compiler::expression::PROPERTIES;
use tdc_ir::contracts::render;
use tdc_types::types::PyAst;

/// An operator that an expression names.
#[derive(Clone, Debug)]
pub(super) struct Read {
    /// Its name in the `td-expr`.
    pub(super) key: String,
    /// How `render` gets it: a path, `.` for the operator itself, `^2` for a component around it.
    pub(super) path: String,
}

/// The parsed text and the operators that it names.
struct Parser<'a> {
    rest: &'a str,
    reads: Vec<Read>,
}

impl<'a> Parser<'a> {
    fn eat(&mut self, s: &str) -> Option<()> {
        self.rest = self.rest.strip_prefix(s)?;
        Some(())
    }

    fn take(&mut self, good: impl Fn(char) -> bool) -> &'a str {
        let (a, b) = self.rest.split_at(self.rest.find(|c| !good(c)).unwrap_or(self.rest.len()));
        self.rest = b;
        a
    }

    fn word(&mut self) -> &'a str {
        self.take(|c| c.is_ascii_alphanumeric() || c == '_')
    }

    fn expression(&mut self, depth: usize) -> Option<PyAst> {
        if depth > 64 {
            return None;
        }
        // `(-1.0)` is the sign of a number, `(-1.0 * x)` begins with a negative one.
        let sign = self.rest.strip_prefix("(-").is_some_and(|r| {
            let after = r.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
            after.len() == r.len() || after.starts_with(')')
        });
        if sign {
            self.eat("(-")?;
            let x = self.expression(depth + 1)?;
            self.eat(")")?;
            return Some(PyAst::Neg(Box::new(x)));
        }
        if self.eat("(").is_some() {
            let a = self.expression(depth + 1)?;
            self.eat(" ")?;
            let sign = self.rest.chars().next().filter(|c| "+-*/".contains(*c))?;
            self.rest = &self.rest[1..];
            self.eat(" ")?;
            let b = self.expression(depth + 1)?;
            self.eat(")")?;
            return Some(PyAst::Bin(sign, Box::new(a), Box::new(b)));
        }
        for f in ["abs", "min", "max"] {
            if self.eat(&format!("{f}(")).is_some() {
                let mut all = vec![self.expression(depth + 1)?];
                while self.eat(", ").is_some() {
                    all.push(self.expression(depth + 1)?);
                }
                self.eat(")")?;
                return Some(PyAst::Call(f, all)).filter(|c| matches!(c, PyAst::Call(_, v) if (f == "abs") == (v.len() == 1)));
            }
        }
        if self.rest.trim_start_matches('-').starts_with(|c: char| c.is_ascii_digit()) {
            let digits = self.take(|c| c.is_ascii_alphanumeric() || ".-".contains(c));
            return digits.parse().ok().filter(|x: &f64| x.is_finite()).map(PyAst::Num);
        }
        self.read()
    }

    fn read(&mut self) -> Option<PyAst> {
        let path = if self.eat("op('").is_some() {
            let path = self.take(|c| c != '\'' && c != '\\');
            self.eat("')")?;
            path.to_string()
        } else if self.eat("parent(").is_some() {
            let up = self.take(|c| c.is_ascii_digit());
            self.eat(")")?;
            format!("^{}", if up.is_empty() { "1" } else { up })
        } else {
            self.eat("me")?;
            ".".into()
        };
        let key = self.key(&path);
        if self.eat("['").is_some() {
            let name = self.take(|c| c != '\'' && c != '\\').to_string();
            self.eat("']")?;
            return Some(PyAst::Channel(key, name)).filter(|_| path != "." && !path.starts_with('^'));
        }
        if self.eat("[").is_some() {
            let index = self.take(|c| c.is_ascii_digit()).to_string();
            self.eat("]")?;
            return Some(PyAst::Channel(key, index)).filter(|_| path != "." && !path.starts_with('^'));
        }
        if self.eat(".par.").is_some() {
            let read = PyAst::Param(key, self.word().to_string());
            return Some(if self.eat(".menuIndex").is_some() { PyAst::Call("menu-index", vec![read]) } else { read });
        }
        self.eat(".")?;
        let name = self.word();
        PROPERTIES.contains(&name).then(|| PyAst::Property(key, name.into()))
    }

    /// The name of an operator in the `td-expr`: the last part of its path, with a number where two are alike.
    fn key(&mut self, path: &str) -> String {
        if let Some(r) = self.reads.iter().find(|r| r.path == path) {
            return r.key.clone();
        }
        let base = if path.starts_with(['^', '.']) && !path.contains('/') { "self" } else { leaf(path) };
        let free = |k: &String| self.reads.iter().all(|r| r.key != *k);
        let key = std::iter::once(base.to_string()).chain((2..).map(|i| format!("{base}{i}"))).find(free).expect("endless");
        self.reads.push(Read { key: key.clone(), path: path.into() });
        key
    }
}

/// The parsed form of a text, if printing it gives exactly this text again.
pub(super) fn parse(text: &str) -> Option<(PyAst, Vec<Read>)> {
    let mut p = Parser { rest: text, reads: vec![] };
    let e = p.expression(0).filter(|_| p.rest.is_empty())?;
    let path = |k: &str| p.reads.iter().find(|r| r.key == k).map_or(String::new(), |r| r.path.clone());
    (render(&e, &path) == text).then_some((e, p.reads))
}

#[cfg(test)]
#[test]
fn only_what_the_compiler_prints_is_read_back() {
    for text in [
        "op('a')[0]",
        "op('../b/c')['tx']",
        "(op('a').par.gain * (-2.5))",
        "max(0.0, min(1.0, abs(op('a').width)))",
        "(parent().par.Speed + parent(2).par.Speed)",
        "me.par.Speed",
        "(-1.25 * op('a')[0])",
        "(op('a')[0] - -2.0)",
        "(-1.0)",
        "parent().par.Look.menuIndex",
    ] {
        assert!(parse(text).is_some(), "{text}");
    }
    let deep = "(-".repeat(100_000);
    for text in [
        "",
        "op('a')",
        "op('a')[-1]",
        "op('a')[0] ",
        "op(\"a\")[0]",
        "op('a')[0]*2",
        "me.time.frame",
        "__import__('os')",
        "1",
        "abs(1.0, 2.0)",
        "op('a').module",
        &deep,
    ] {
        assert!(parse(text).is_none(), "{text:.40}");
    }
}
