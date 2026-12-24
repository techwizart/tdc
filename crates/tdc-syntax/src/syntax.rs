//! Lossless concrete syntax: every byte of the source belongs to exactly one token.
use crate::diag::{Diagnostic, Res, Span, err};
use std::fmt::Write;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tok {
    Space,
    Comment,
    Open(char),
    Close(char),
    Str,
    Atom,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: Tok,
    pub start: usize,
    pub end: usize,
}

/// Token stream plus the forms built from it. Printing concatenates the tokens.
#[derive(Clone, Debug)]
pub struct Cst {
    pub file: String,
    pub text: Rc<str>,
    pub tokens: Vec<Token>,
    pub forms: Vec<Syn>,
}

/// Hygiene mark: one macro expansion and the module whose scope free names use.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Mark {
    pub id: u32,
    pub module: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Name {
    pub text: String,
    pub marks: Vec<Mark>,
}

impl Name {
    pub fn plain(text: &str) -> Self {
        Name { text: text.into(), marks: vec![] }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Sym(Name),
    Kw(String),
    Str(String),
    /// Integer literal.
    Int(i64),
    /// Decimal literal, with its source text.
    Dec(f64, String),
    Bool(bool),
    List(Vec<Syn>),
    Vector(Vec<Syn>),
    Record(Vec<(String, Span, Syn)>),
}

/// Origin of a form: where it was written and which expansions produced it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Origin {
    pub span: Span,
    /// Macro use sites, outermost first.
    pub stack: Vec<Span>,
    /// `(group, copy)`, set when one macro argument was substituted more than once.
    pub duplicate: Option<(String, u32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Syn {
    pub node: Node,
    pub origin: Rc<Origin>,
}

impl Syn {
    pub fn new(node: Node, span: Span) -> Self {
        Syn { node, origin: Rc::new(Origin { span, stack: vec![], duplicate: None }) }
    }
    pub fn with(&self, node: Node) -> Self {
        Syn { node, origin: self.origin.clone() }
    }
    pub fn span(&self) -> &Span {
        &self.origin.span
    }
    pub fn sym(&self) -> Option<&Name> {
        if let Node::Sym(n) = &self.node { Some(n) } else { None }
    }
    pub fn kw(&self) -> Option<&str> {
        if let Node::Kw(k) = &self.node { Some(k) } else { None }
    }
    pub fn list(&self) -> Option<&[Syn]> {
        if let Node::List(v) = &self.node { Some(v) } else { None }
    }
    pub fn vector(&self) -> Option<&[Syn]> {
        if let Node::Vector(v) = &self.node { Some(v) } else { None }
    }
    pub fn head(&self) -> Option<&Name> {
        self.list()?.first()?.sym()
    }
    /// Error located at this form, including its macro stack.
    pub fn error(&self, code: &str, message: impl Into<String>) -> Box<Diagnostic> {
        self.locate(Diagnostic::error(code, message))
    }
    pub fn locate(&self, d: Box<Diagnostic>) -> Box<Diagnostic> {
        let mut d = d;
        if d.primary.is_none() {
            d.primary = Some(self.origin.span.clone());
            d.macro_stack = self.origin.stack.clone();
        }
        d
    }
    /// Normalized source text of a form (comments are not part of a form).
    pub fn print(&self) -> String {
        let mut s = String::new();
        print(self, &mut s);
        s
    }
}

pub fn quote(s: &str) -> String {
    serde_json::to_string(s).expect("strings always serialize")
}

fn print(s: &Syn, out: &mut String) {
    let seq = |v: &[Syn], a: char, b: char, out: &mut String| {
        out.push(a);
        for (i, x) in v.iter().enumerate() {
            if i > 0 {
                out.push(' ');
            }
            print(x, out);
        }
        out.push(b);
    };
    match &s.node {
        Node::Sym(n) => {
            out.push_str(&n.text);
            for m in &n.marks {
                let _ = write!(out, "~{}", m.id);
            }
        }
        Node::Kw(k) => {
            let _ = write!(out, ":{k}");
        }
        Node::Str(v) => out.push_str(&quote(v)),
        Node::Int(i) => {
            let _ = write!(out, "{i}");
        }
        Node::Dec(_, t) => out.push_str(t),
        Node::Bool(b) => {
            let _ = write!(out, "{b}");
        }
        Node::List(v) => seq(v, '(', ')', out),
        Node::Vector(v) => seq(v, '[', ']', out),
        Node::Record(v) => {
            out.push('{');
            for (i, (k, _, x)) in v.iter().enumerate() {
                let _ = write!(out, "{}:{k} ", if i > 0 { " " } else { "" });
                print(x, out);
            }
            out.push('}');
        }
    }
}

/// Reader nesting limit: the tree is processed recursively.
pub const MAX_DEPTH: usize = 200;

fn lex(file: &str, text: &str) -> Res<Vec<Token>> {
    let b = text.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    let delimiter = |c: u8| matches!(c, b'(' | b')' | b'[' | b']' | b'{' | b'}' | b'"' | b';' | b' ' | b'\t' | b'\r' | b'\n');
    if text.starts_with('\u{feff}') {
        out.push(Token { kind: Tok::Space, start: 0, end: 3 });
        i = 3;
    }
    while i < b.len() {
        let start = i;
        let kind = match b[i] {
            b' ' | b'\t' | b'\r' | b'\n' => {
                while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\r' | b'\n') {
                    i += 1;
                }
                Tok::Space
            }
            b';' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                Tok::Comment
            }
            c @ (b'(' | b'[' | b'{') => {
                i += 1;
                Tok::Open(c as char)
            }
            c @ (b')' | b']' | b'}') => {
                i += 1;
                Tok::Close(c as char)
            }
            b'"' => {
                i += 1;
                loop {
                    match b.get(i) {
                        None => return Err(Diagnostic::error("E101", "unterminated string").at(&Span::new(file, start, i))),
                        Some(b'"') => break,
                        Some(b'\\') => i += 2,
                        Some(_) => i += 1,
                    }
                }
                i += 1;
                Tok::Str
            }
            _ => {
                while i < b.len() && !delimiter(b[i]) {
                    i += 1;
                }
                Tok::Atom
            }
        };
        out.push(Token { kind, start, end: i.min(b.len()) });
    }
    Ok(out)
}

fn symbol_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-_?/+*.=<>!%&".contains(c)
}

fn atom(file: &str, text: &str, t: &Token) -> Res<Syn> {
    let s = &text[t.start..t.end];
    let span = Span::new(file, t.start, t.end);
    let bad = |code: &str, m: String| Err(Diagnostic::error(code, m).at(&span));
    let node = if t.kind == Tok::Str {
        match serde_json::from_str::<String>(s) {
            Ok(v) => Node::Str(v),
            Err(e) => return bad("E101", format!("invalid string literal: {e}")),
        }
    } else if s == "true" || s == "false" {
        Node::Bool(s == "true")
    } else if let Some(k) = s.strip_prefix(':') {
        if k.is_empty() || !k.chars().all(symbol_char) {
            return bad("E101", format!("invalid keyword `{s}`"));
        }
        Node::Kw(k.into())
    } else {
        let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
        if digits.starts_with(|c: char| c.is_ascii_digit())
            || (digits.starts_with('.') && digits[1..].starts_with(|c: char| c.is_ascii_digit()))
        {
            if digits.chars().all(|c| c.is_ascii_digit()) {
                match s.parse::<i64>() {
                    Ok(i) => Node::Int(i),
                    Err(_) => return bad("E212", format!("integer `{s}` does not fit in 64 bits")),
                }
            } else {
                match s.parse::<f64>() {
                    Ok(f) if f.is_finite() && digits.chars().all(|c| c.is_ascii_digit() || "+-.eE".contains(c)) => Node::Dec(f, s.into()),
                    Ok(_) => return bad("E102", format!("numeric literal `{s}` is not finite")),
                    Err(_) => return bad("E101", format!("malformed number `{s}`")),
                }
            }
        } else if s.chars().all(symbol_char) {
            Node::Sym(Name::plain(s))
        } else {
            return bad("E101", format!("invalid character in symbol `{s}`; names are ASCII"));
        }
    };
    Ok(Syn::new(node, span))
}

struct Reader<'a> {
    file: &'a str,
    text: &'a str,
    tokens: &'a [Token],
    pos: usize,
}

impl Reader<'_> {
    fn peek(&mut self) -> Option<&Token> {
        while matches!(self.tokens.get(self.pos)?.kind, Tok::Space | Tok::Comment) {
            self.pos += 1;
        }
        self.tokens.get(self.pos)
    }

    fn form(&mut self, depth: usize) -> Res<Syn> {
        let t = self.peek().expect("caller checked for a token").clone();
        let span = Span::new(self.file, t.start, t.end);
        self.pos += 1;
        let open = match t.kind {
            Tok::Open(c) => c,
            Tok::Close(c) => return Err(Diagnostic::error("E102", format!("unexpected `{c}`")).at(&span)),
            _ => return atom(self.file, self.text, &t),
        };
        if depth >= MAX_DEPTH {
            return Err(Diagnostic::error("E102", format!("forms nest deeper than {MAX_DEPTH}")).at(&span));
        }
        let close = match open {
            '(' => ')',
            '[' => ']',
            _ => '}',
        };
        let mut items = vec![];
        let end = loop {
            match self.peek().cloned() {
                None => return Err(Diagnostic::error("E102", format!("unclosed `{open}`")).at(&span)),
                Some(Token { kind: Tok::Close(c), start, end }) => {
                    self.pos += 1;
                    if c != close {
                        let here = Span::new(self.file, start, end);
                        return Err(Diagnostic::error("E102", format!("expected `{close}`, found `{c}`"))
                            .at(&here)
                            .label(&span, "opened here"));
                    }
                    break end;
                }
                Some(_) => items.push(self.form(depth + 1)?),
            }
        };
        let whole = Span::new(self.file, t.start, end);
        let node = match open {
            '(' => Node::List(items),
            '[' => Node::Vector(items),
            _ => {
                let mut fields: Vec<(String, Span, Syn)> = vec![];
                let mut it = items.into_iter();
                while let Some(k) = it.next() {
                    let Some(key) = k.kw().map(str::to_string) else {
                        return Err(k.error("E102", "record keys must be keywords"));
                    };
                    let Some(v) = it.next() else {
                        return Err(k.error("E102", format!("record key `:{key}` has no value")));
                    };
                    if let Some((_, first, _)) = fields.iter().find(|f| f.0 == key) {
                        return Err(k.error("E202", format!("duplicate record key `:{key}`")).label(first, "first use"));
                    }
                    fields.push((key, k.span().clone(), v));
                }
                Node::Record(fields)
            }
        };
        Ok(Syn::new(node, whole))
    }
}

impl Cst {
    pub fn parse(file: &str, text: &str) -> Res<Cst> {
        let tokens = lex(file, text)?;
        let mut r = Reader { file, text, tokens: &tokens, pos: 0 };
        let mut forms = vec![];
        while r.peek().is_some() {
            forms.push(r.form(0)?);
        }
        Ok(Cst { file: file.into(), text: text.into(), forms, tokens })
    }

    pub fn from_bytes(file: &str, bytes: &[u8]) -> Res<Cst> {
        match std::str::from_utf8(bytes) {
            Ok(t) => Self::parse(file, t),
            Err(e) => {
                let at = e.valid_up_to();
                err::<Cst>("E101", "source is not valid UTF-8").map_err(|d| d.at(&Span::new(file, at, at + 1)))
            }
        }
    }

    pub fn print(&self) -> String {
        self.tokens.iter().map(|t| &self.text[t.start..t.end]).collect()
    }

    /// Replaces one byte range and leaves every other byte untouched.
    pub fn replace(&self, span: &Span, with: &str) -> Res<String> {
        let exact = self.tokens.iter().any(|t| t.start == span.start && t.end == span.end && matches!(t.kind, Tok::Atom | Tok::Str));
        if span.file != self.file || !exact {
            return err("E510", "the source literal is no longer at the recorded position");
        }
        Ok(format!("{}{}{}", &self.text[..span.start], with, &self.text[span.end..]))
    }
}

/// 1-based line and column (in characters) of a byte offset.
pub fn line_col(text: &str, offset: usize) -> (usize, usize) {
    let mut at = offset.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let before = &text[..at];
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    (line, col)
}

/// Parts of `(component :class CLASS :tx 0.0 [name control ...] body)`. Everything before the body may be left out.
pub struct ComponentForm<'s> {
    /// Name, keyword and value.
    pub options: Vec<(&'s str, &'s Syn, &'s Syn)>,
    pub controls: Option<&'s Syn>,
    pub body: &'s Syn,
}

impl<'s> ComponentForm<'s> {
    pub fn read(s: &'s Syn) -> Res<ComponentForm<'s>> {
        let shape =
            "expected `(component body)`, before the body optionally `:class CLASS`, `:PARAMETER value ...` and `[name control ...]`";
        let Some((body, mut rest)) = s.list().and_then(|v| v.get(1..)).and_then(<[Syn]>::split_last) else {
            return Err(s.error("E211", shape));
        };
        let mut f = ComponentForm { options: vec![], controls: None, body };
        while let Some(x) = rest.first() {
            if let Some(k) = x.kw() {
                let Some(v) = rest.get(1) else {
                    return Err(x.error("E211", format!("`:{k}` has no value, or the component has no body")));
                };
                if f.options.iter().any(|o| o.0 == k) {
                    return Err(x.error("E202", format!("`:{k}` is given twice")));
                }
                f.options.push((k, x, v));
                rest = &rest[2..];
            } else if f.controls.is_none() && x.vector().is_some() {
                f.controls = Some(x);
                rest = &rest[1..];
            } else {
                return Err(x.error("E211", shape));
            }
        }
        Ok(f)
    }

    pub fn option(&self, name: &str) -> Option<&'s Syn> {
        self.options.iter().find(|o| o.0 == name).map(|o| o.2)
    }
}
