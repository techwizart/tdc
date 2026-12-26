//! What the client knows about a host: its profile, and what it said about itself in the greeting.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use tdc_syntax::diag::{Diagnostic, Res};

/// Which server tools carry which protocol message. Data, because deployed servers differ.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    pub kind: Kind,
    /// Where the claims in this file come from.
    pub evidence: String,
    pub tools: Tools,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Speaks the messages of specification section 12.5.
    TdlHost,
    /// Returns TDXN documents. Offers no identity, revision or conditional write.
    TdxnReader,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tools {
    pub hello: Option<String>,
    pub snapshot: Option<String>,
    pub apply: Option<String>,
    pub status: Option<String>,
    /// Presses one pulse parameter, for each request at most once.
    #[serde(default)]
    pub pulse: Option<String>,
    /// Read-only look at a few operators.
    #[serde(default)]
    pub observe: Option<String>,
    /// Moves operators of the project in the network editor and keeps its notes.
    #[serde(default)]
    pub layout: Option<String>,
    /// Lists and describes operator classes.
    #[serde(default)]
    pub classes: Option<String>,
    /// Says who made the custom parameters of components.
    #[serde(default)]
    pub ownership: Option<String>,
    /// Takes a file, checks its hash and keeps it for a later request. Runs nothing.
    #[serde(default)]
    pub asset: Option<String>,
    /// Loads such a file into a throw-away place and says what its component looks like from outside.
    #[serde(default)]
    pub component: Option<String>,
    /// Name of the path argument of a TDXN reader. Taken from the input schema when absent.
    pub path_argument: Option<String>,
    /// Further constant arguments of the snapshot tool of a TDXN reader.
    #[serde(default)]
    pub snapshot_arguments: BTreeMap<String, Value>,
}

/// Profiles that are part of the program. Any other name is a path.
pub const PROFILES: &[&str] = &["simulated", "embody", "touchdesigner"];

impl Profile {
    pub fn named(name: &str) -> Res<Profile> {
        let text = match name {
            "simulated" => include_str!("../../../../schemas/adapters/hosts/simulated.json").to_string(),
            "embody" => include_str!("../../../../schemas/adapters/hosts/embody.json").to_string(),
            "touchdesigner" => include_str!("../../../../schemas/adapters/hosts/touchdesigner.json").to_string(),
            path => std::fs::read_to_string(path).map_err(|e| Diagnostic::error("E801", format!("host profile {path}: {e}")))?,
        };
        serde_json::from_str(&text).map_err(|e| Diagnostic::error("E801", format!("host profile {name}: {e}")))
    }
}

/// Guarantees that the host has claimed and that the client may rely on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Caps {
    /// Preconditions are checked by the host in the same step as the write.
    pub conditional_write: bool,
    pub object_identity: bool,
    pub status: bool,
    /// Manages operators inside components that the program made.
    #[serde(default)]
    pub components: bool,
    /// Wires them through their connectors.
    #[serde(default)]
    pub component_wires: bool,
    /// Later blocks of numbered parameters, such as `const1value`.
    #[serde(default)]
    pub blocks: bool,
    /// Tells who made a custom parameter, and refuses to lose what a person made.
    #[serde(default)]
    pub ownership: bool,
    /// Reads and writes the switches of operators, and removes what TouchDesigner puts into a new component.
    #[serde(default)]
    pub flags: bool,
    /// Several operators in one parameter, with names that are read and written relative to the component around it.
    #[serde(default)]
    pub lists: bool,
    /// Switches that are set only on new operators, such as Viewer Active.
    #[serde(default)]
    pub personal: bool,
    /// Components from `.tox` files.
    #[serde(default)]
    pub tox: bool,
    /// Wires between components from top to bottom.
    #[serde(default)]
    pub under: bool,
    /// Custom parameters whose values belong to the program, those of clones, sequences and Python.
    #[serde(default)]
    pub driven: bool,
    /// Marks operators of people as ones of a program, as a step of a plan.
    #[serde(default)]
    pub adopt: bool,
    /// Makes and checks channel exports.
    #[serde(default)]
    pub exports: bool,
    /// Writes the comment and the color of an operator.
    #[serde(default)]
    pub looks: bool,
    /// Content of tables and of all operators for text, not only of the Text DATs that the compiler makes.
    #[serde(default)]
    pub texts: bool,
    /// Tells everything about built-in operators, and what differs from one to the next.
    #[serde(default)]
    pub detail: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Info {
    pub profile: String,
    pub evidence: String,
    pub server: Value,
    pub session: String,
    pub build: String,
    pub platform: Option<String>,
    pub capabilities: Caps,
    /// True when the host says that it is a simulation.
    pub modeled: bool,
    pub unsupported: Vec<String>,
    /// What the host permits now, as it describes it. Capabilities say what it can do.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub authorization: Value,
    /// Facts about the program on the host side.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub bridge: Value,
}
