//! One entry point for the whole offline pipeline. The CLI, the REPL and the tests all use it.
use crate::check::check;
use crate::elab::elaborate;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::lower::{Assets, Policy, components, lower, node_name};
use tdc_ir::graph::{Graph, OriginMap, leaf};
use tdc_ir::ir::{Content, PVal, Program, Rhs};
use tdc_ir::validate::{Certificate, connectors, doubtful_ports, drawn, refused, replaced, settings, unconfirmed_loops, validate};
use tdc_optimizer::{OptLevel, Options, Report, finish, optimize_certified};
use tdc_schema::canon::sha256_hex;
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res, Severity};
use tdc_syntax::expand::{Budget, Sources, load};
use tdc_syntax::syntax::Name;
use tdc_types::types::Gid;

pub struct Job<'a> {
    pub file: &'a str,
    pub text: &'a str,
    pub sources: &'a dyn Sources,
    pub patch: &'a str,
    pub target: &'a Target,
    pub budget: Budget,
    /// Turns unknown contract facts into errors.
    pub strict: bool,
}

pub struct Logical {
    pub program: Program,
    pub certificate: Certificate,
    pub warnings: Vec<Diagnostic>,
    /// What only the host can tell. No mistake, also not in strict mode.
    pub notes: Vec<Diagnostic>,
    /// SHA-256 of every source file that took part.
    pub files: BTreeMap<String, String>,
    /// Text of every module, by the file that the spans name.
    pub texts: BTreeMap<String, String>,
    /// Absent at O0.
    pub optimization: Option<Report>,
}

pub struct Native {
    pub logical: Logical,
    pub graph: Graph,
    pub origins: OriginMap,
    /// SHA-256 of every other file whose content is part of the graph.
    pub assets: BTreeMap<String, String>,
}

struct Recorder<'a> {
    inner: &'a dyn Sources,
    files: RefCell<BTreeMap<String, String>>,
    texts: RefCell<BTreeMap<String, String>>,
}

impl Sources for Recorder<'_> {
    fn module(&self, name: &str) -> Option<(String, String)> {
        let (file, text) = self.inner.module(name)?;
        self.files.borrow_mut().insert(file.clone(), sha256_hex(text.as_bytes()));
        self.texts.borrow_mut().insert(file.clone(), text.clone());
        Some((file, text))
    }

    fn data(&self, path: &str) -> Res<(String, String)> {
        let (file, text) = self.inner.data(path)?;
        self.files.borrow_mut().insert(file.clone(), sha256_hex(text.as_bytes()));
        Ok((file, text))
    }
}

/// The same for the files that the policy permits.
struct Reader<'a> {
    inner: &'a dyn Assets,
    files: RefCell<BTreeMap<String, String>>,
}

impl Reader<'_> {
    fn note(&self, path: &str, content: &[u8]) {
        self.files.borrow_mut().insert(path.into(), sha256_hex(content));
    }
}

impl Assets for Reader<'_> {
    fn read(&self, path: &str) -> Res<String> {
        let text = self.inner.read(path)?;
        self.note(path, text.as_bytes());
        Ok(text)
    }

    fn bytes(&self, path: &str) -> Res<Option<Vec<u8>>> {
        let found = self.inner.bytes(path)?;
        found.iter().for_each(|b| self.note(path, b));
        Ok(found)
    }
}

impl Job<'_> {
    pub fn logical(&self) -> Res<Logical> {
        let rec = Recorder {
            inner: self.sources,
            files: RefCell::new(BTreeMap::from([(self.file.to_string(), sha256_hex(self.text.as_bytes()))])),
            texts: RefCell::new(BTreeMap::from([(self.file.to_string(), self.text.to_string())])),
        };
        let modules = load(self.file, self.text, &rec, &self.budget)?;
        let (unit, mut warnings) = check(&modules, self.target)?;
        let gid = Gid { module: unit.root.clone(), name: Name::plain(self.patch) };
        let (program, more) = elaborate(&unit, &gid, self.target, &self.budget)?;
        warnings.extend(more);
        connectors(&program, self.target)?;
        let certificate = validate(&program, self.target, self.strict)?;
        warnings.extend(doubtful_ports(&program, self.target));
        warnings.extend(refused(&program, self.target));
        warnings.extend(unconfirmed_loops(&program, self.target));
        warnings.extend(drawn(&program, self.target));
        warnings.extend(replaced(&program));
        let (notes, more): (Vec<_>, Vec<_>) = settings(&program, self.target)?.into_iter().partition(|d| d.severity == Severity::Note);
        warnings.extend(more);
        if self.strict
            && let Some(w) = warnings.first()
        {
            let mut w = w.clone();
            w.severity = Diagnostic::error("E401", "").severity;
            return Err(Box::new(w));
        }
        Ok(Logical {
            program,
            certificate,
            warnings,
            notes,
            files: rec.files.into_inner(),
            texts: rec.texts.into_inner(),
            optimization: None,
        })
    }

    pub fn native(&self, policy: &Policy, root: &str) -> Res<Native> {
        self.native_with(policy, root, &Options::default())
    }

    /// Like `logical`, followed by the logical passes of the chosen level.
    pub fn logical_with(&self, o: &Options) -> Res<Logical> {
        let mut l = self.logical()?;
        let o = &Self::cautious(&l.program, o, &|_| None);
        self.optimize(&mut l, o)?;
        Ok(l)
    }

    /// Nobody knows what an opaque expression or a text of code reads. Every value whose operator it may name stays as it is.
    fn cautious(p: &Program, o: &Options, file: &dyn Fn(&str) -> Option<String>) -> Options {
        let native = p.bindings.iter().filter_map(|b| if let Rhs::Native(x) = &b.rhs { Some(&x.params) } else { None });
        let texts = native.flatten().filter_map(|q| if let PVal::Opaque { text, .. } = &q.1 { Some(text) } else { None });
        let code = p.bindings.iter().filter_map(|b| if let Rhs::Native(x) = &b.rhs { x.content.as_ref() } else { None });
        let code: Vec<String> = code
            .filter_map(|c| {
                if let Content::Asset(path) = c {
                    file(path)
                } else if let Content::Text(t) = c {
                    Some(t.clone())
                } else {
                    None
                }
            })
            .collect();
        let words: BTreeSet<&str> = texts.chain(&code).flat_map(|t| t.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')).collect();
        let mut o = o.clone();
        if !words.is_empty() {
            let named = p.bindings.iter().filter(|b| words.contains(leaf(&node_name(&b.path)))).map(|b| b.path.clone());
            let named: Vec<String> = named.filter(|id| !o.protected.contains(id)).collect();
            o.protected.extend(named.iter().cloned());
            o.named.extend(named);
        }
        o
    }

    fn optimize(&self, l: &mut Logical, o: &Options) -> Res<()> {
        if o.level > OptLevel::O0 {
            let (report, certificate) = optimize_certified(&mut l.program, self.target, o, self.strict)?;
            (l.optimization, l.certificate) = (Some(report), certificate);
        }
        Ok(())
    }

    /// Like `native`, with the logical and physical passes of the chosen level.
    pub fn native_with(&self, policy: &Policy, root: &str, o: &Options) -> Res<Native> {
        let mut logical = self.logical()?;
        // The unoptimized graph only gives the numbers to compare with, so its errors do not count.
        let measured = o.level > OptLevel::O0 && !o.skip_baseline;
        let baseline = measured.then(|| lower(&logical.program, self.target, policy, root, BTreeMap::new()).ok()).flatten();
        let o = &Self::cautious(&logical.program, o, &|path| policy.assets.read(path).ok());
        self.optimize(&mut logical, o)?;
        let read = Reader { inner: policy.assets, files: Default::default() };
        let policy = Policy { level: policy.level, rules: policy.rules.clone(), assets: &read };
        let (mut graph, mut origins) = lower(&logical.program, self.target, &policy, root, logical.files.clone())?;
        if let Some(r) = &mut logical.optimization {
            if let Some((g, _)) = baseline {
                r.before.count(&g);
            }
            finish(&logical.program, &mut graph, &mut origins, self.target, o, r)?;
        }
        components(&mut graph, &mut origins, self.target, &logical.program.named_directly())?;
        // The backend knows a component only by its contents.
        for o in origins.entries.iter_mut().filter(|o| o.field.is_none()) {
            if let Some((at, calls)) = logical.program.components.get(&o.physical) {
                (o.spans, o.calls, o.macros) = (vec![at.span.clone()], calls.clone(), at.stack.clone());
            }
        }
        if graph.settle_names()? && graph.blockers.is_empty() {
            graph.check(self.target)?;
        }
        Ok(Native { logical, graph, origins, assets: read.files.into_inner() })
    }
}
