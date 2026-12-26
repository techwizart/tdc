//! Conservative graph optimizer. O0 changes nothing and is the reference; O1 applies local rules that hold for
//! every input under the scalar semantics of `tdc_types::scalar` and the operator models of the adapter file.
//!
//! Two principles keep manual edits meaningful:
//! - Only values that the compiler computes itself are rewritten. Operators, foreign code, state, inputs and
//!   external operators stay as written.
//! - A value disappears only when every reader can use its replacement. If its operator stays for any reason, all
//!   readers keep reading that operator, so an edit of it reaches the same places as without optimization.
#![allow(clippy::result_large_err)]
mod facts;
mod logical;
mod native;
mod physical;
mod report;
mod rules;

pub use physical::finish;
pub use report::{Applied, Eliminated, Metrics, Report, Skipped, is_report};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;
use tdc_ir::ir::{Program, Rhs};
use tdc_ir::validate::{Certificate, validate};
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum OptLevel {
    /// Reference: exactly what elaboration and lowering produce.
    #[default]
    O0,
    /// Local simplification, removal of pure values that nothing reads, combined and shared operators.
    O1,
}

impl OptLevel {
    pub fn name(self) -> &'static str {
        ["O0", "O1"][self as usize]
    }
}

/// Version of the rules. Raise it whenever a rule changes the graph of some program.
pub const RULES: u32 = 2;

/// Name of the level and its rules, for graphs, plans and lock files. `None` for the reference build.
pub fn ruleset(level: OptLevel) -> Option<String> {
    (level > OptLevel::O0).then(|| format!("{}/{RULES}", level.name()))
}

impl std::str::FromStr for OptLevel {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "O0" | "0" => Ok(OptLevel::O0),
            "O1" | "1" => Ok(OptLevel::O1),
            _ => Err("expected O0 or O1".into()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    pub level: OptLevel,
    /// Logical ids with a manual override or tombstone. Their operators stay, and nothing is assumed about their value.
    pub protected: BTreeSet<String>,
    /// Those of them that were only renamed. They stay, and their value is known.
    pub named: BTreeSet<String>,
    /// Operators with a manual wire or a manual setting that the program does not control. Their shape stays.
    pub fixed: BTreeSet<String>,
    /// Operators of the confirmed network. Among equal ones they are preferred, so that an edit elsewhere does not
    /// move a shared computation.
    pub existing: BTreeSet<String>,
    /// Operators that the confirmed network does not have, with the operator that computes their value there.
    pub merged: BTreeMap<String, String>,
    /// Leaves `before.operators` and `before.links` out of the report. They need one more lowering, which a caller that
    /// does not show them can save.
    pub skip_baseline: bool,
}

impl Options {
    /// An operator belongs to a value when it has the same id, or is one of the constants made for its operands.
    pub(crate) fn protects(&self, path: &str) -> bool {
        self.protected.iter().any(|p| p.strip_prefix(path).is_some_and(|r| r.is_empty() || r.starts_with("/const")))
    }
}

/// The passes run in this order, again and again, until none of them changes the program.
type Pass = fn(&mut Program, &Target, &Options, &mut Report) -> Res<bool>;
const LOGICAL: [(&str, Pass); 2] = [("simplify", logical::simplify), ("eliminate", logical::eliminate)];
/// Every round removes or simplifies at least one value, so ordinary programs need two or three.
const MAX_ROUNDS: usize = 32;

/// Optimizes a validated program in place. The result is validated again and compared with the original.
pub fn optimize(p: &mut Program, t: &Target, o: &Options) -> Res<Report> {
    if o.level == OptLevel::O0 {
        return Ok(Report::new(o.level, p));
    }
    optimize_certified(p, t, o, false).map(|x| x.0)
}

/// Like `optimize`, and hands over the certificate of the result, so that nobody has to validate it once more.
/// Of several errors the order is: an invalid result, a broken contract, an unknown fact in strict mode.
pub fn optimize_certified(p: &mut Program, t: &Target, o: &Options, strict: bool) -> Res<(Report, Certificate)> {
    let mut r = Report::new(o.level, p);
    if o.level == OptLevel::O0 {
        return Ok((r, validate(p, t, strict)?));
    }
    let start = Instant::now();
    let before = contract(p);
    r.converged = false;
    while !r.converged && r.rounds < MAX_ROUNDS {
        r.rounds += 1;
        r.skipped.clear();
        let mut changed = false;
        for (_, pass) in LOGICAL {
            changed |= pass(p, t, o, &mut r)?;
        }
        r.converged = !changed;
    }
    r.after.values = p.bindings.len();
    let certificate = validate(p, t, false)?;
    let after = contract(p);
    if let Some(k) = before.keys().chain(after.keys()).find(|k| before.get(*k) != after.get(*k)) {
        return Err(Diagnostic::error("E470", format!("the optimizer changed {k}; build with O0 and report this program")).path(k));
    }
    if strict {
        certificate.require_resolved()?;
    }
    r.elapsed += start.elapsed();
    Ok((r, certificate))
}

/// Everything that no optimization may change: operators, foreign code, state, inputs, external operators and
/// outputs. The source of a signal may change to an equal one, so only its presence is recorded.
fn contract(p: &Program) -> BTreeMap<String, Value> {
    let signal = |v: &mut Value| {
        if v.get("ref").is_some() {
            *v = json!("signal");
        }
    };
    let mut m = BTreeMap::new();
    for b in p.bindings.iter().filter(|b| !logical::computed(b)) {
        let mut v = p.binding(b);
        let rhs = &mut v["rhs"];
        match &b.rhs {
            Rhs::Native(_) => rhs["params"].as_array_mut().into_iter().flatten().filter_map(|p| p[1].get_mut("set")).for_each(signal),
            Rhs::Foreign { .. } => {
                rhs["uniforms"].as_array_mut().into_iter().flatten().filter_map(|u| u[1].as_array_mut()).flatten().for_each(signal)
            }
            // An operand of a state update may become a literal of the same value.
            Rhs::Lag { .. } => rhs["lag"] = json!("operand"),
            // `resample` and the like read the clock, so the value stays, but its operand may be simplified.
            Rhs::Prim(..) => rhs["args"] = json!("operands"),
            _ => {}
        }
        m.insert(b.path.clone(), v);
    }
    m.insert("states".into(), p.canonical_states());
    m.insert("outputs".into(), p.canonical_outputs());
    m
}
