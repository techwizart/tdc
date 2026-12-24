//! Operator rules as data: which operator and parameter implement a generic operation, how the reference
//! model reads an operator, and which operators run user code. Rust names operations, never operators.
use crate::schema::{Catalog, ParKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Operations that lowering may ask for, with the operands a rule has to place.
pub const OPERATIONS: [(&str, &[&str]); 29] = [
    ("constant", &["value"]),
    ("scale", &["factor"]),
    ("offset", &["amount"]),
    ("add", &[]),
    ("subtract", &[]),
    ("multiply", &[]),
    ("divide", &[]),
    ("minimum", &[]),
    ("maximum", &[]),
    ("absolute", &[]),
    ("negate", &[]),
    ("clamp", &["low", "high"]),
    ("lag", &["attack", "release"]),
    ("blend", &["amount"]),
    ("frame-delay", &["source"]),
    ("text", &[]),
    ("component", &[]),
    ("enter CHOP", &["order"]),
    ("enter TOP", &["order"]),
    ("enter SOP", &["order"]),
    ("enter POP", &["order"]),
    ("enter DAT", &["order"]),
    ("enter MAT", &["order"]),
    ("leave CHOP", &["order"]),
    ("leave TOP", &["order"]),
    ("leave SOP", &["order"]),
    ("leave POP", &["order"]),
    ("leave DAT", &["order"]),
    ("leave MAT", &["order"]),
];

/// Implements one operation with one operator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub class: String,
    pub evidence: String,
    /// Constants that select the operation.
    #[serde(default)]
    pub values: BTreeMap<String, Value>,
    /// Operand to parameter.
    #[serde(default)]
    pub operands: BTreeMap<String, String>,
    /// Facts that stay open for every use of the rule.
    #[serde(default)]
    pub notes: Vec<String>,
}

/// A menu parameter that selects an arithmetic function.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub param: String,
    pub values: BTreeMap<String, String>,
    /// Without a value the model is undefined, even for one input.
    #[serde(default)]
    pub required: bool,
}

/// Reference model of an operator. It describes this repository's simulator, not TouchDesigner.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Model {
    Constant {
        value: String,
    },
    Identity,
    /// `offset + gain * fold(pre(x), ...)`. The linear part is computed in double precision and rounded once.
    Combine {
        #[serde(default)]
        pre: Option<Choice>,
        #[serde(default)]
        fold: Option<Choice>,
        #[serde(default)]
        gain: Option<String>,
        #[serde(default)]
        offset: Option<String>,
        /// The combined value is rounded to a sample before the linear part. Without evidence: false.
        #[serde(default)]
        fold_rounds: bool,
    },
    Clamp {
        #[serde(default)]
        when: BTreeMap<String, String>,
        low: String,
        high: String,
    },
    Lag {
        attack: String,
        release: String,
    },
    Blend {
        amount: String,
    },
    /// Previous frame of the operator that `source` refers to.
    Delay {
        source: String,
    },
    /// The parameters themselves are the value.
    Record,
}

const UNARY: [&str; 3] = ["same", "negate", "absolute"];
const FOLDS: [&str; 6] = ["+", "-", "*", "/", "min", "max"];

impl Model {
    /// Parameters the model gives a meaning. `None`: any.
    pub fn params(&self) -> Option<Vec<&str>> {
        Some(match self {
            Model::Constant { value } => vec![value],
            Model::Identity => vec![],
            Model::Combine { pre, fold, gain, offset, .. } => {
                pre.iter().chain(fold).map(|c| c.param.as_str()).chain(gain.iter().chain(offset).map(String::as_str)).collect()
            }
            Model::Clamp { when, low, high } => when.keys().map(String::as_str).chain([low.as_str(), high.as_str()]).collect(),
            Model::Lag { attack, release } => vec![attack, release],
            Model::Blend { amount } => vec![amount],
            Model::Delay { source } => vec![source],
            Model::Record => return None,
        })
    }

    pub fn has_memory(&self) -> bool {
        matches!(self, Model::Lag { .. } | Model::Delay { .. })
    }

    fn vocabulary(&self) -> Result<(), String> {
        let Model::Combine { pre, fold, .. } = self else { return Ok(()) };
        for (c, known) in [(pre, &UNARY[..]), (fold, &FOLDS[..])] {
            if let Some(v) = c.iter().flat_map(|c| c.values.values()).find(|v| !known.contains(&v.as_str())) {
                return Err(format!("unknown function `{v}`"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    Python,
    Glsl,
}

/// One kind of `extern` declaration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForeignKind {
    pub language: Language,
    pub evidence: String,
    /// Operators that this kind of code may drive.
    pub classes: Vec<String>,
    /// Parameter that points to the text. Without it the kind has no lowering.
    #[serde(default)]
    pub code_param: Option<String>,
    #[serde(default)]
    pub values: BTreeMap<String, Value>,
    /// Options an author has to state.
    #[serde(default)]
    pub required_options: Vec<String>,
    /// Known callbacks and the name of their only argument. Empty: the names are not checked.
    #[serde(default)]
    pub callbacks: BTreeMap<String, String>,
}

/// Recognizes operators and parameters through which user code enters a network. There is no default:
/// an adapter file without these rules is refused, because it would let code pass unnoticed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodeRules {
    pub evidence: String,
    pub class_prefixes: Vec<String>,
    pub class_substrings: Vec<String>,
    pub classes: Vec<String>,
    pub param_suffixes: Vec<String>,
    /// Prefix and suffix of a parameter name.
    pub param_shapes: Vec<(String, String)>,
    /// Parameters that carry code only on operators that run code.
    pub params_of_code_classes: Vec<String>,
}

impl CodeRules {
    /// Operators that exist to run user code.
    pub fn runs_code(&self, class: &str) -> bool {
        self.class_prefixes.iter().any(|p| class.starts_with(p))
            || self.class_substrings.iter().any(|p| class.contains(p))
            || self.classes.iter().any(|c| c == class)
    }

    /// Parameters through which an operator receives code: callback tables, shader sources, inline Python.
    pub fn carries_code(&self, class: &str, param: &str, kind: &ParKind) -> bool {
        let text = matches!(kind, ParKind::Str | ParKind::OpenMenu) || *kind == ParKind::Ref(vec!["DAT".into()]);
        let named = self.param_suffixes.iter().any(|s| param.ends_with(s))
            || self.param_shapes.iter().any(|(a, b)| param.starts_with(a) && param.ends_with(b));
        let own = matches!(kind, ParKind::Ref(_)) || self.params_of_code_classes.iter().any(|p| p == param);
        text && (named || (self.runs_code(class) && own))
    }
}

/// Every rule must name real operators and parameters of the catalog. Returns the first violation.
pub(crate) fn check(a: &crate::schema::Adapters, c: &Catalog) -> Result<(), String> {
    let class = |what: &str, k: &str| c.classes.get(k).ok_or_else(|| format!("{what} names unknown class {k}"));
    let params = |what: &str, k: &str, names: &mut dyn Iterator<Item = &String>| {
        let cls = class(what, k)?;
        for p in names {
            if !cls.params.contains_key(p) {
                return Err(format!("{what} names unknown parameter {k}.{p}"));
            }
        }
        Ok(())
    };
    for (op, r) in &a.lowering {
        let what = format!("lowering rule `{op}`");
        let Some((_, roles)) = OPERATIONS.iter().find(|o| o.0 == op) else { return Err(format!("{what} implements no known operation")) };
        params(&what, &r.class, &mut r.values.keys().chain(r.operands.values()))?;
        if !r.operands.keys().map(String::as_str).eq(sorted(roles)) {
            return Err(format!("{what} must place exactly the operands {roles:?}"));
        }
    }
    for (family, r) in &a.inputs {
        let what = format!("input rule `{family}`");
        params(&what, &r.class, &mut r.values.keys().chain(r.operands.values()))?;
        if c.classes[&r.class].family != *family || !r.operands.is_empty() {
            return Err(format!("{what} needs an operator of that family and no operands"));
        }
    }
    for (name, k) in &a.classes {
        let Some(m) = &k.model else { continue };
        let what = format!("model of {name}");
        m.vocabulary().map_err(|e| format!("{what}: {e}"))?;
        let cls = class(&what, name)?;
        if let Some(p) = m.params().unwrap_or_default().iter().find(|p| !cls.params.contains_key(p)) {
            return Err(format!("{what} names unknown parameter {p}"));
        }
        if m.has_memory() && !k.stateful {
            return Err(format!("{what} keeps memory, but the contract is not stateful"));
        }
    }
    let code = &a.code;
    if code.class_prefixes.is_empty() || code.param_suffixes.is_empty() {
        return Err("the code rules recognize nothing".into());
    }
    for (kind, k) in &a.foreign {
        let what = format!("foreign kind `{kind}`");
        for cls in &k.classes {
            params(&what, cls, &mut k.values.keys().chain(&k.code_param))?;
            if !code.runs_code(cls) {
                return Err(format!("{what} drives {cls}, which the code rules do not recognize"));
            }
        }
    }
    Ok(())
}

fn sorted<'a>(v: &[&'a str]) -> std::vec::IntoIter<&'a str> {
    let mut v = v.to_vec();
    v.sort_unstable();
    v.into_iter()
}
