//! Structured diagnostics. Every user-visible failure carries a stable code.
use serde::{Deserialize, Serialize};

/// Half-open UTF-8 byte range in a named source file.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default)]
pub struct Span {
    pub file: String,
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(file: &str, start: usize, end: usize) -> Self {
        Span { file: file.to_string(), start, end }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
    Note,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Label {
    pub span: Span,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fix {
    pub message: String,
    pub replacement: Option<String>,
    /// True only when the replacement has been re-checked by the compiler.
    pub safe: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub code: String,
    pub severity: Severity,
    pub message: String,
    pub primary: Option<Span>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secondary: Vec<Label>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logical_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fixes: Vec<Fix>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub macro_stack: Vec<Span>,
}

impl Diagnostic {
    pub fn new(code: &str, severity: Severity, message: impl Into<String>) -> Box<Self> {
        Box::new(Diagnostic {
            code: code.to_string(),
            severity,
            message: message.into(),
            primary: None,
            secondary: vec![],
            logical_path: None,
            contract: None,
            expected: None,
            actual: None,
            fixes: vec![],
            macro_stack: vec![],
        })
    }
    pub fn error(code: &str, message: impl Into<String>) -> Box<Self> {
        Self::new(code, Severity::Error, message)
    }
    pub fn warning(code: &str, message: impl Into<String>) -> Box<Self> {
        Self::new(code, Severity::Warning, message)
    }
    /// Something that is neither right nor wrong as far as anybody can tell before the program runs.
    pub fn note(code: &str, message: impl Into<String>) -> Box<Self> {
        Self::new(code, Severity::Note, message)
    }
    pub fn at(mut self: Box<Self>, span: &Span) -> Box<Self> {
        self.primary.get_or_insert_with(|| span.clone());
        self
    }
    pub fn label(mut self: Box<Self>, span: &Span, message: &str) -> Box<Self> {
        self.secondary.push(Label { span: span.clone(), message: message.to_string() });
        self
    }
    pub fn path(mut self: Box<Self>, path: &str) -> Box<Self> {
        self.logical_path.get_or_insert_with(|| path.to_string());
        self
    }
    pub fn contract(mut self: Box<Self>, source: &str) -> Box<Self> {
        self.contract = Some(source.to_string());
        self
    }
    pub fn types(mut self: Box<Self>, expected: impl ToString, actual: impl ToString) -> Box<Self> {
        self.expected = Some(expected.to_string());
        self.actual = Some(actual.to_string());
        self
    }
    pub fn fix(mut self: Box<Self>, message: impl Into<String>, replacement: Option<String>) -> Box<Self> {
        self.fixes.push(Fix { message: message.into(), replacement, safe: false });
        self
    }
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)?;
        if let Some(s) = &self.primary {
            write!(f, " ({}:{}..{})", s.file, s.start, s.end)?;
        }
        Ok(())
    }
}
impl std::error::Error for Diagnostic {}

pub type Res<T> = Result<T, Box<Diagnostic>>;

/// Shorthand for an error result.
pub fn err<T>(code: &str, message: impl Into<String>) -> Res<T> {
    Err(Diagnostic::error(code, message))
}

/// Stable code table (code, meaning). Codes named by the specification keep its meaning.
pub const CODES: &[(&str, &str)] = &[
    ("E101", "lexical error"),
    ("E102", "reader error: unbalanced or malformed form"),
    ("E103", "malformed special form"),
    ("E104", "module or asset cannot be resolved"),
    ("E121", "macro or static evaluation budget exhausted"),
    ("E122", "macro duplicates a stateful or effectful argument"),
    ("E123", "no macro rule matches, or a pattern is malformed"),
    ("E201", "unknown name"),
    ("E202", "duplicate definition, key or identifier"),
    ("E210", "incompatible type, unit or time domain"),
    ("E211", "wrong arity or unknown keyword argument"),
    ("E212", "numeric literal or static value is not representable"),
    ("W212", "literal has more digits than its type holds"),
    ("E221", "dynamic value used where a static size is required"),
    ("E222", "recursive function definitions"),
    ("E223", "ambiguous instance path or binder"),
    ("E301", "unknown operator class"),
    ("E302", "unknown parameter"),
    ("W311", "value is absent from an open menu"),
    ("W312", "unknown constraint recorded as unresolved"),
    ("W320", "what is drawn is probably not what was meant"),
    ("W321", "a parameter without effect beside the others that are set"),
    ("W322", "a channel or attribute that is probably missing"),
    ("W323", "operators that have to be equally long are not"),
    ("W324", "a value outside the range that the help or TouchDesigner names"),
    ("W325", "a value that needs another parameter, which the program does not set"),
    ("W326", "a parameter that TouchDesigner lets nobody set"),
    ("W327", "an operator that TouchDesigner has and lets nobody make"),
    ("N330", "something that only TouchDesigner can tell"),
    ("E313", "value outside a closed contract"),
    ("E320", "invalid port, slot or wire"),
    ("E330", "generated document violates the TDXN schema"),
    ("E401", "catalog or lock mismatch"),
    ("E410", "instantaneous cycle"),
    ("E420", "invalid state declaration or transition"),
    ("E451", "no backend or bound for an in-tick loop"),
    ("E452", "conflicting unordered external effects"),
    ("E460", "no native lowering for a logical operation"),
    ("E461", "operation cannot be simulated"),
    ("E470", "the optimizer broke its own contract; the build is refused"),
    ("E510", "merge conflict"),
    ("E521", "ambiguous origin (reserved for stage B node sharing)"),
    ("E610", "code is not permitted by the policy"),
    ("E622", "not exactly one Python expression"),
    ("E701", "transport or protocol failure"),
    ("E702", "required host capability is missing"),
    ("E703", "live mutation is disabled"),
    ("E710", "stale snapshot"),
    ("E711", "request identifier reused with a different hash"),
    ("E712", "identity, session or ownership is not confirmed"),
    ("E720", "outcome unknown: query status and snapshot before retrying"),
    ("E721", "partial application or read-back mismatch"),
    ("E730", "state reset or migration requires approval"),
    ("E731", "deletion or replacement is not authorized"),
    ("E801", "file or configuration error"),
];

/// What to do about a code, where its messages alone do not always say it.
pub const REPAIRS: &[(&str, &str)] = &[
    ("E410", "a loop needs an operator that waits for the next frame, see `tdl explain rec`"),
    (
        "E510",
        "the program and a person changed the same thing: `tdl sync resolve ADDRESS source` takes the program, `live` the network. Ask whose work it is first",
    ),
    (
        "E712",
        "common after TouchDesigner started again: look at the network and at `tdl doctor`. If it is the same project, `tdl sync adopt --confirm-session SESSION`",
    ),
    ("E720", "`tdl recover` asks what happened and writes nothing. Do not send again before"),
    (
        "E721",
        "the message names the step that failed. Correct its cause and review a new `tdl plan`, which goes on from what is there. Do not delete the confirmed state",
    ),
    ("E730", "`--approve` with the token that the message names, once whoever may lose work agrees"),
    (
        "E731",
        "`--approve` with the token that the message names, once whoever may lose work agrees. If it names no token, no approval helps: the message says what stands in the way",
    ),
];

/// `file:line:column: text` for one span.
pub fn line_text(text: &str, s: &Span) -> String {
    let (l, c) = crate::syntax::line_col(text, s.start);
    format!("{}:{l}:{c}: {}", s.file, text.get(s.start..s.end).unwrap_or_default())
}
