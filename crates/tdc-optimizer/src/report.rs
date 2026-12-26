//! What was done, what was left, and why.
use crate::OptLevel;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use tdc_ir::graph::Graph;
use tdc_ir::ir::Program;
use tdc_syntax::diag::Span;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Applied {
    pub rule: &'static str,
    /// Logical path of the rewritten value.
    pub value: String,
    /// Path or literal that readers use now. The value itself when it was rewritten in place.
    pub with: String,
    pub round: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Eliminated {
    pub id: String,
    /// `value` in the logical program, `operator` in the native graph.
    pub kind: &'static str,
    pub reason: String,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Skipped {
    pub id: String,
    pub rule: &'static str,
    pub reason: String,
}

/// Sizes only. They say nothing about the cost of a frame.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Metrics {
    pub values: usize,
    /// Absent when only the logical program was built.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operators: Option<usize>,
    /// Wires and parameter references between operators.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub links: Option<usize>,
}

impl Metrics {
    pub fn count(&mut self, g: &Graph) {
        self.operators = Some(g.nodes.len());
        self.links = Some(
            g.nodes.iter().map(|n| n.inputs.iter().flatten().count() + n.params.values().map(|d| d.sources().len()).sum::<usize>()).sum(),
        );
    }
}

/// Where the readers of a removed value look now.
#[derive(Clone, Debug)]
pub(crate) enum Moved {
    To(String),
    Literal(String),
}

/// Name of the format without its version.
const NAME: &str = "tdl.optimization/";
const FORMAT: &str = "tdl.optimization/2";

/// Whether this is the text of a report, of this version or an earlier one.
pub fn is_report(text: &[u8]) -> bool {
    let v: Option<serde_json::Value> = serde_json::from_slice(text).ok();
    v.is_some_and(|v| v["format"].as_str().is_some_and(|f| f.starts_with(NAME)))
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub format: &'static str,
    pub level: OptLevel,
    pub rounds: usize,
    /// False when the limit on rounds ended the work. The result is still valid.
    pub converged: bool,
    pub before: Metrics,
    pub after: Metrics,
    pub applied: Vec<Applied>,
    pub eliminated: Vec<Eliminated>,
    /// Opportunities seen in the last round and left alone.
    pub skipped: BTreeSet<Skipped>,
    /// How often each rule was applied.
    pub statistics: BTreeMap<&'static str, usize>,
    /// Operators of the reference build that do not exist, with the operator that computes their value. Empty if none.
    pub mapping: BTreeMap<String, String>,
    /// Time spent in the optimizer. Not part of the report, which is the same for the same program.
    #[serde(skip)]
    pub elapsed: std::time::Duration,
    #[serde(skip)]
    pub(crate) moved: BTreeMap<String, (&'static str, Moved)>,
    /// Source literals that a removed value used. An edit of one of them could not be told from an edit of a survivor.
    #[serde(skip)]
    pub(crate) retired: BTreeSet<Span>,
    #[serde(skip)]
    pub(crate) removed: Vec<tdc_ir::ir::Binding>,
}

impl Report {
    pub(crate) fn new(level: OptLevel, p: &Program) -> Report {
        let m = Metrics { values: p.bindings.len(), ..Metrics::default() };
        Report {
            format: FORMAT,
            level,
            rounds: 0,
            converged: true,
            before: m.clone(),
            after: m,
            applied: vec![],
            eliminated: vec![],
            skipped: BTreeSet::new(),
            statistics: BTreeMap::new(),
            mapping: BTreeMap::new(),
            elapsed: Default::default(),
            moved: BTreeMap::new(),
            retired: BTreeSet::new(),
            removed: vec![],
        }
    }

    pub(crate) fn skip(&mut self, id: &str, rule: &'static str, reason: impl Into<String>) {
        self.skipped.insert(Skipped { id: id.into(), rule, reason: reason.into() });
    }

    pub(crate) fn apply(&mut self, rule: &'static str, value: &str, with: String) {
        *self.statistics.entry(rule).or_default() += 1;
        self.applied.push(Applied { rule, value: value.into(), with, round: self.rounds });
    }

    /// Final place of a removed value: replacements may have been replaced themselves.
    pub(crate) fn place(&self, id: &str) -> Option<Moved> {
        let mut at = self.moved.get(id)?.1.clone();
        while let Moved::To(p) = &at {
            match self.moved.get(p) {
                Some((_, next)) => at = next.clone(),
                None => break,
            }
        }
        Some(at)
    }
}
