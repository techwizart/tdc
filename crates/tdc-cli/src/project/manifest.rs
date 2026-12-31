//! What `tdl.toml` says, and whether it can be meant that way.
use super::{config, read_file};
use crate::diag::Res;
use crate::expand::Budget;
use crate::lower::{AssetRule, Level};
use crate::optimizer::OptLevel;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

const FILE: &str = "tdl.toml";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub project: ProjectInfo,
    pub target: BTreeMap<String, TargetInfo>,
    #[serde(default)]
    pub policy: PolicyInfo,
    #[serde(default)]
    pub budget: BudgetInfo,
    #[serde(default)]
    pub optimization: OptimizationInfo,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct OptimizationInfo {
    /// `O0` (default) or `O1`.
    pub level: OptLevel,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectInfo {
    /// Stable identity. Part of every logical address on a host.
    pub id: String,
    #[serde(default = "main_file")]
    pub main: PathBuf,
    #[serde(default = "main_patch")]
    pub patch: String,
    #[serde(default = "src_dir")]
    pub modules: Vec<PathBuf>,
}

fn main_file() -> PathBuf {
    "src/main.tdl".into()
}
fn main_patch() -> String {
    "main".into()
}
fn src_dir() -> Vec<PathBuf> {
    vec!["src".into()]
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetInfo {
    pub root: String,
    /// Key such as `2025.33550-windows`, or a file. Default: `default.json` of the schema directory.
    #[serde(default)]
    pub catalog: Option<PathBuf>,
    #[serde(default)]
    pub adapters: Option<PathBuf>,
    /// Writes to the host are off unless the project turns them on here.
    #[serde(default)]
    pub mutations: bool,
    #[serde(default)]
    pub host: Option<HostInfo>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostInfo {
    pub profile: String,
    /// Starts a server that speaks MCP on standard input and output.
    #[serde(default)]
    pub command: Vec<String>,
    /// Address of a running server: loopback, or `http://PRIVATE-IPV4:PORT/mcp` in the local network.
    #[serde(default)]
    pub url: Option<String>,
    /// Turns authentication on. Names the environment variable that holds the shared token.
    #[serde(default)]
    pub token_env: Option<String>,
    #[serde(default = "timeout")]
    pub timeout_ms: u64,
}

fn timeout() -> u64 {
    10_000
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PolicyInfo {
    /// Restricts what a program may contain. Without the setting nothing is restricted.
    pub level: Level,
    pub strict: bool,
    pub assets: Vec<AssetRule>,
    /// Kinds of approvals that the project gives in advance. It prevents mistakes and is no boundary for whoever can edit this file.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub auto_approve: Vec<InAdvance>,
}

/// What a project may approve before anybody asks. Everything else needs a yes for the one case.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", try_from = "String")]
pub enum InAdvance {
    Delete,
    State,
}

impl TryFrom<String> for InAdvance {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        match s.as_str() {
            "delete" => Ok(InAdvance::Delete),
            "state" => Ok(InAdvance::State),
            _ => Err(format!(
                "`auto_approve` takes only \"delete\" and \"state\", not {s:?}; every other approval is given for one case, with `--approve`"
            )),
        }
    }
}

impl InAdvance {
    /// Whether this covers an approval that a plan needs, such as `delete:main/old`.
    pub fn covers(self, approval: &str) -> bool {
        approval.starts_with(match self {
            InAdvance::Delete => "delete:",
            InAdvance::State => "state:",
        })
    }
}

impl Default for PolicyInfo {
    fn default() -> Self {
        PolicyInfo { level: Level::Open, strict: false, assets: vec![], auto_approve: vec![] }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct BudgetInfo {
    pub depth: usize,
    pub nodes: usize,
    pub steps: usize,
}

impl Default for BudgetInfo {
    fn default() -> Self {
        let b = Budget::default();
        BudgetInfo { depth: b.depth, nodes: b.nodes, steps: b.steps }
    }
}

/// The project in `dir`, or else the one around the working directory. Without any, single files compile on their own.
pub(super) fn find(dir: Option<&Path>) -> Res<(PathBuf, Manifest)> {
    let has = |d: &Path| d.join(FILE).is_file();
    let found = match dir {
        Some(d) if !has(d) => return Err(config(format!("{} has no tdl.toml", d.display()))),
        Some(d) => Some(d.to_path_buf()),
        None => {
            let here = Path::new(".").canonicalize().map_err(|e| config(e.to_string()))?;
            here.ancestors().find(|d| has(d)).map(Path::to_path_buf)
        }
    };
    let Some(d) = found else { return Ok((".".into(), Manifest::of_single_files())) };
    let m = toml::from_str(&read_file(&d.join(FILE))?).map_err(|e| config(format!("tdl.toml: {e}")))?;
    Ok((d, m))
}

impl Manifest {
    /// Native policy, no host, placeholder identity.
    fn of_single_files() -> Manifest {
        let t = TargetInfo { root: "/project1/tdl_sandbox".into(), catalog: None, adapters: None, mutations: false, host: None };
        Manifest {
            project: ProjectInfo { id: "unnamed".into(), main: main_file(), patch: main_patch(), modules: vec![".".into()] },
            target: BTreeMap::from([("stage".into(), t)]),
            policy: PolicyInfo::default(),
            budget: BudgetInfo::default(),
            optimization: OptimizationInfo::default(),
        }
    }

    /// Name of the target that was asked for, or of the only one. Checks what the project does with names and paths later.
    pub(super) fn select(&self, wanted: Option<&str>) -> Res<String> {
        let name = match (wanted, self.target.len()) {
            (Some(n), _) => n.to_string(),
            (None, 1) => self.target.keys().next().cloned().unwrap_or_default(),
            _ => return Err(config("the project has several targets; choose one with --target")),
        };
        let info = self.target.get(&name).ok_or_else(|| config(format!("no target `{name}` in tdl.toml")))?;
        // It becomes the name of a directory.
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return Err(config(format!("target name {name:?} is not a plain word")));
        }
        if !info.root.strip_prefix('/').is_some_and(|r| r.split('/').all(crate::graph::valid_name)) {
            return Err(config(format!("root {:?} is not an absolute operator path", info.root)));
        }
        let leaves = |p: &&PathBuf| p.components().any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)));
        if let Some(p) = self.project.modules.iter().chain([&self.project.main]).find(leaves) {
            return Err(config(format!("{} leaves the project directory", p.display())));
        }
        Ok(name)
    }
}
