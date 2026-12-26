//! Project manifest, lock file, module roots and local session state.
use crate::canon::{digest, sha256_hex};
use crate::client::{Client, PROFILES, Profile, Store};
use crate::compiler::{Job, Logical, Native};
use crate::diag::{Diagnostic, Res, err};
use crate::expand::{Budget, Sources};
use crate::journal::write_atomic;
use crate::lower::{AssetRule, Assets, Dir, Level, Policy};
use crate::mcp::{Endpoint, Http, Mcp, Process};
use crate::optimizer::{self, OptLevel};
use crate::registry::{Registry, is_path};
use crate::schema::{Adapters, Catalog, Target, Texts};
use crate::sync::{Base, Decisions, Overrides, optimizer_options};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

/// Schema directory, when it is not next to the project or the program.
pub const SCHEMAS_ENV: &str = "TDL_SCHEMAS";
/// Changes when the same input could compile to a different graph.
pub const ABI: &str = "tdl-abi/1";
/// Written into generated documents. It has no version so that builds stay comparable.
pub const GENERATOR: &str = "tdl-spec/0.2";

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

/// Settings of the person, outside every project.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct UserHosts {
    host: Vec<UserHost>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UserHost {
    url: String,
    token_env: String,
}

fn user_hosts() -> Res<PathBuf> {
    let set = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = set("XDG_CONFIG_HOME").or_else(|| Some(set("HOME")?.join(".config"))).ok_or_else(|| config("HOME is not set"))?;
    Ok(base.join("tdl/hosts.toml"))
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
}

impl Default for PolicyInfo {
    fn default() -> Self {
        PolicyInfo { level: Level::Open, strict: false, assets: vec![] }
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lock {
    pub abi: String,
    /// Fingerprint of catalog and adapters per target.
    pub targets: BTreeMap<String, String>,
    /// Digests of what decides beside them which programs are accepted: contracts of parameters, numbers of inputs, components from files. Lock
    /// files of earlier versions lack them and pin only `targets`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub facts: BTreeMap<String, BTreeMap<String, String>>,
    /// Level and version of the optimizer rules, if the optimizer is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optimizer: Option<String>,
}

/// The library that comes with the program. A project may replace a module by a file of the same name.
pub const LIBRARY: &[(&str, &str)] = &[
    ("tdl.forms", include_str!("../../../stdlib/tdl/forms.tdl")),
    ("tdl.panel", include_str!("../../../stdlib/tdl/panel.tdl")),
    ("tdl.workloads", include_str!("../../../stdlib/tdl/workloads.tdl")),
];

/// Directories that hold modules. `a.b` is `a/b.tdl` in the first root that has it, or a module of the library.
pub struct Roots {
    pub base: PathBuf,
    pub dirs: Vec<PathBuf>,
}

impl Sources for Roots {
    fn module(&self, name: &str) -> Option<(String, String)> {
        let rel: PathBuf = name.split('.').collect::<PathBuf>().with_extension("tdl");
        if !name.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')) {
            return None;
        }
        let own = self.dirs.iter().find_map(|d| {
            let shown = d.join(&rel);
            Some((shown.display().to_string(), std::fs::read_to_string(self.base.join(&shown)).ok()?))
        });
        own.or_else(|| LIBRARY.iter().find(|m| m.0 == name).map(|m| (format!("stdlib/{}", rel.display()), m.1.to_string())))
    }
}

/// Manifest, selected target and everything loaded for it.
pub struct Project {
    pub dir: PathBuf,
    pub manifest: Manifest,
    pub name: String,
    pub target: Target,
    /// File of the declarations in use.
    pub catalog: PathBuf,
    pub roots: Roots,
    schemas: Option<PathBuf>,
}

fn config(m: impl Into<String>) -> Box<Diagnostic> {
    Diagnostic::error("E801", m)
}

#[derive(Default)]
pub struct Options {
    pub dir: Option<PathBuf>,
    /// Schema directory. Default: `TDL_SCHEMAS`, then the parents of the project and of the program.
    pub schemas: Option<PathBuf>,
    pub target: Option<String>,
    pub catalog: Option<PathBuf>,
    pub adapters: Option<PathBuf>,
    /// Only for writing a new lock: the existing one is not compared.
    pub ignore_lock: bool,
    /// Only for learning operators: what was learned from another build is left out instead of refused.
    pub learning: bool,
}

pub fn read_file(p: &Path) -> Res<String> {
    let bytes = std::fs::read(p).map_err(|e| config(format!("cannot read {}: {e}", p.display())))?;
    String::from_utf8(bytes)
        .map_err(|e| Diagnostic::error("E101", format!("{} is not UTF-8 (byte {})", p.display(), e.utf8_error().valid_up_to())))
}

/// Schema directory for a project directory.
pub fn registry(schemas: Option<&Path>, dir: &Path) -> Res<Registry> {
    if let Some(d) = schemas.map(Path::to_path_buf).or_else(|| std::env::var_os(SCHEMAS_ENV).map(PathBuf::from)) {
        return Registry::open(&d);
    }
    let starts = [dir.canonicalize().ok(), std::env::current_exe().and_then(|p| p.canonicalize()).ok()];
    Registry::search(&starts.into_iter().flatten().collect::<Vec<_>>())
}

/// File of a catalog, given as a key of the schema directory or as a path.
fn catalog_file(schemas: Option<&Path>, dir: &Path, catalog: Option<&Path>) -> Res<PathBuf> {
    let name = catalog.map(|p| p.to_string_lossy());
    match (catalog, &name) {
        (Some(p), Some(n)) if is_path(n) => Ok(p.into()),
        _ => Ok(registry(schemas, dir)?.file(name.as_deref())),
    }
}

/// Loads a catalog and an adapter file. Each is a key of the schema directory or a path. Without adapters those of the directory are taken that
/// belong to the catalog.
pub fn load_target(schemas: Option<&Path>, dir: &Path, catalog: Option<&Path>, adapters: Option<&Path>) -> Res<Target> {
    let file = |p: Option<&Path>| p.filter(|p| is_path(&p.to_string_lossy())).map(Path::to_path_buf);
    let name = |p: Option<&Path>| p.map(|p| p.to_string_lossy().into_owned());
    let known = || registry(schemas, dir);
    let from = catalog_file(schemas, dir, catalog)?;
    let c = match file(catalog) {
        Some(p) => Catalog::load(&p)?,
        None => known()?.catalog(name(catalog).as_deref())?,
    };
    let a = match (file(adapters), name(adapters)) {
        (Some(p), _) => Adapters::load(&p)?,
        (None, Some(n)) => known()?.adapters(Some(&n))?,
        (None, None) => known()?.adapters_for(&c)?,
    };
    // A catalog of a project may be older than the files with texts. Those of the default catalog explain nearly all of it.
    let usual = known().ok().map(|r| Texts::beside(&r.file(None)));
    Ok(Target::new(c, a)?.with_texts([Texts::beside(&from)].into_iter().chain(usual).collect()))
}

/// File beside `tdl.toml` with the operators that `tdl schema learn` found.
pub const CUSTOM: &str = "custom-operators.json";

/// Adds the custom operators of a project, if it has any.
fn with_custom(dir: &Path, t: Target, learning: bool) -> Res<Target> {
    let p = dir.join(CUSTOM);
    if !p.is_file() {
        return Ok(t);
    }
    let c = crate::custom::Custom::parse(&read_file(&p)?)?;
    if learning && (c.build != t.catalog.build || c.components.values().any(|x| x.build != t.catalog.build)) {
        return Ok(t);
    }
    c.extend(t)
}

/// File in the schema directory with the numbers of inputs that a running TouchDesigner stated.
pub const PORTS: &str = "ports.json";

/// Adds what is known about inputs and references beyond the catalog, if the schema directory has it. Projects with their own catalog files
/// use it too. None of it is part of the fingerprint, which says what an accepted program becomes; `tdl lock` pins it separately.
pub fn with_facts(schemas: Option<&Path>, dir: &Path, mut t: Target) -> Res<Target> {
    let Ok(r) = registry(schemas, dir) else { return Ok(t) };
    let ports = r.dir.join(PORTS);
    if ports.is_file() {
        t = t.with_ports(tdc_schema::schema::Ports::parse(&read_file(&ports)?)?);
    }
    Ok(match r.contracts()? {
        Some(c) => t.with_contracts(&c),
        None => t,
    })
}

/// A file named in the manifest is relative to the project. A key stays as it is.
fn own(dir: &Path, v: &Option<PathBuf>) -> Option<PathBuf> {
    v.as_ref().map(|p| if is_path(&p.to_string_lossy()) { dir.join(p) } else { p.clone() })
}

impl Project {
    /// Schema directory of the project.
    pub fn registry(&self) -> Res<Registry> {
        registry(self.schemas.as_deref(), &self.dir)
    }

    pub fn open(o: &Options) -> Res<Project> {
        let start = o.dir.clone().unwrap_or_else(|| ".".into());
        let found = if o.dir.is_some() {
            start.join("tdl.toml").is_file().then(|| start.clone())
        } else {
            let here = start.canonicalize().map_err(|e| config(e.to_string()))?;
            here.ancestors().find(|d| d.join("tdl.toml").is_file()).map(Path::to_path_buf)
        };
        let (dir, manifest) = match found {
            Some(d) => {
                let text = read_file(&d.join("tdl.toml"))?;
                (d, toml::from_str::<Manifest>(&text).map_err(|e| config(format!("tdl.toml: {e}")))?)
            }
            None if o.dir.is_some() => return Err(config(format!("{} has no tdl.toml", start.display()))),
            // Single files compile without a project: native policy, no host, placeholder identity.
            None => {
                let t = TargetInfo { root: "/project1/tdl_sandbox".into(), catalog: None, adapters: None, mutations: false, host: None };
                let project = ProjectInfo { id: "unnamed".into(), main: main_file(), patch: main_patch(), modules: vec![".".into()] };
                (
                    start,
                    Manifest {
                        project,
                        target: BTreeMap::from([("stage".into(), t)]),
                        policy: PolicyInfo::default(),
                        budget: BudgetInfo::default(),
                        optimization: OptimizationInfo::default(),
                    },
                )
            }
        };
        let name = match (&o.target, manifest.target.len()) {
            (Some(n), _) => n.clone(),
            (None, 1) => manifest.target.keys().next().cloned().unwrap_or_default(),
            _ => return Err(config("the project has several targets; choose one with --target")),
        };
        let info = manifest.target.get(&name).ok_or_else(|| config(format!("no target `{name}` in tdl.toml")))?;
        let segment = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !segment(&name) {
            return Err(config(format!("target name {name:?} is not a plain word")));
        }
        if !info.root.strip_prefix('/').is_some_and(|r| r.split('/').all(crate::graph::valid_name)) {
            return Err(config(format!("root {:?} is not an absolute operator path", info.root)));
        }
        for p in manifest.project.modules.iter().chain([&manifest.project.main]) {
            if p.components().any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_))) {
                return Err(config(format!("{} leaves the project directory", p.display())));
            }
        }
        let pick = |flag: &Option<PathBuf>, v: &Option<PathBuf>| flag.clone().or_else(|| own(&dir, v));
        let (catalog, adapters) = (pick(&o.catalog, &info.catalog), pick(&o.adapters, &info.adapters));
        let load = |adapters: Option<&Path>| load_target(o.schemas.as_deref(), &dir, catalog.as_deref(), adapters);
        let target = load(adapters.as_deref()).or_else(|d| {
            // The adapters of tdl.toml belong to its catalog. Another one on the command line may be for a build that they do not cover.
            let only_catalog = o.catalog.is_some() && o.adapters.is_none() && adapters.is_some();
            only_catalog.then(|| load(None).ok()).flatten().ok_or(d)
        })?;
        let target = with_custom(&dir, target, o.learning)?;
        let target = with_facts(o.schemas.as_deref(), &dir, target)?;
        let catalog = catalog_file(o.schemas.as_deref(), &dir, catalog.as_deref())?;
        let roots = Roots { base: dir.clone(), dirs: manifest.project.modules.clone() };
        let p = Project { dir, manifest, name, target, catalog, roots, schemas: o.schemas.clone() };
        if !o.ignore_lock {
            p.check_lock()?;
        }
        Ok(p)
    }

    pub fn info(&self) -> &TargetInfo {
        &self.manifest.target[&self.name]
    }

    fn check_lock(&self) -> Res<()> {
        let path = self.dir.join("tdl.lock");
        if !path.is_file() {
            return Ok(());
        }
        let l: Lock = toml::from_str(&read_file(&path)?).map_err(|e| config(format!("tdl.lock: {e}")))?;
        let now = self.target.fingerprint();
        // Lock files written before the optimizer had versions name none.
        let rules = optimizer::ruleset(self.manifest.optimization.level);
        if l.optimizer.is_some() && l.optimizer != rules {
            let m = "the optimizer differs from tdl.lock, so the network would change; run `tdl lock` after reviewing a plan";
            return Err(Diagnostic::error("E401", m).types(l.optimizer.unwrap_or_default(), rules.unwrap_or("O0".into())));
        }
        match l.targets.get(&self.name) {
            _ if l.abi != ABI => err(
                "E401",
                format!("tdl.lock was written for {}, this compiler is {ABI}; run `tdl lock` after reviewing the change", l.abi),
            ),
            Some(f) if *f != now => Err(Diagnostic::error(
                "E401",
                "the catalog or the adapters differ from tdl.lock; compare them with `tdl schema diff` and run `tdl lock`",
            )
            .types(f, now)
            .fix("a newer `tdl` may know more about the same operators: after `tdl lock`, `tdl plan` shows whether the network changes; neither sends anything", None)),
            _ => self.check_facts(l.facts.get(&self.name)),
        }
    }

    /// Compares what a lock file says about contracts, inputs and components. One without them says nothing.
    fn check_facts(&self, locked: Option<&BTreeMap<String, String>>) -> Res<()> {
        let Some(locked) = locked else { return Ok(()) };
        let now = self.target.facts();
        let other: Vec<&str> = locked
            .keys()
            .chain(now.keys().filter(|k| !locked.contains_key(*k)))
            .filter(|k| locked.get(*k) != now.get(*k))
            .map(String::as_str)
            .collect();
        if other.is_empty() {
            return Ok(());
        }
        let m = format!(
            "the reviewed facts differ from tdl.lock: {}. The same program may now give other errors and warnings",
            other.join(", ")
        );
        let fix = "run `tdl lock`, then `tdl check`. The network stays the same: these facts only decide what is accepted";
        Err(Diagnostic::error("E401", m).fix(fix, None))
    }

    /// What the lock file of the project covers, for a person who wants to know whether a build is reproducible.
    pub fn locked(&self) -> Res<&'static str> {
        let path = self.dir.join("tdl.lock");
        if !path.is_file() {
            return Ok("there is no tdl.lock; `tdl lock` pins the declarations");
        }
        if let Err(d) = self.check_lock() {
            return if d.code == "E401" { Ok("tdl.lock pins other declarations; `tdl lock` pins these") } else { Err(d) };
        }
        let l: Lock = toml::from_str(&read_file(&path)?).map_err(|e| config(format!("tdl.lock: {e}")))?;
        Ok(match (l.targets.contains_key(&self.name), l.facts.contains_key(&self.name)) {
            (true, true) => "tdl.lock pins catalog, adapters, contracts and ports",
            (true, false) => "tdl.lock pins only catalog and adapters; `tdl lock` adds contracts and ports",
            (false, _) => "tdl.lock does not name this target; `tdl lock` adds it",
        })
    }

    pub fn write_lock(&self) -> Res<Lock> {
        let mut l = Lock {
            abi: ABI.into(),
            targets: BTreeMap::new(),
            facts: BTreeMap::new(),
            optimizer: optimizer::ruleset(self.manifest.optimization.level),
        };
        for (n, i) in &self.manifest.target {
            let (c, a) = (own(&self.dir, &i.catalog), own(&self.dir, &i.adapters));
            let t = with_custom(&self.dir, load_target(self.schemas.as_deref(), &self.dir, c.as_deref(), a.as_deref())?, false)?;
            l.targets.insert(n.clone(), t.fingerprint());
            l.facts.insert(n.clone(), with_facts(self.schemas.as_deref(), &self.dir, t)?.facts());
        }
        write_atomic(&self.dir.join("tdl.lock"), toml::to_string(&l).expect("serializable").as_bytes())?;
        Ok(l)
    }

    /// Source file given on the command line, or the main file of the project.
    pub fn source(&self, file: Option<&Path>) -> Res<(String, String)> {
        let p = file.map_or_else(|| self.dir.join(&self.manifest.project.main), Path::to_path_buf);
        let text = read_file(&p)?;
        Ok((p.display().to_string(), text))
    }

    /// Name of a source file in what a build writes: from the project on, like the names of modules, so that it is the same on every computer.
    pub fn inside(&self, file: &str) -> String {
        Path::new(file).strip_prefix(&self.dir).map_or_else(|_| file.into(), |p| p.display().to_string())
    }

    pub fn budget(&self) -> Budget {
        let b = &self.manifest.budget;
        Budget { depth: b.depth, nodes: b.nodes, steps: b.steps }
    }

    pub fn job<'a>(&'a self, file: &'a str, text: &'a str, patch: &'a str) -> Job<'a> {
        Job { file, text, sources: &self.roots, patch, target: &self.target, budget: self.budget(), strict: self.manifest.policy.strict }
    }

    /// Compiles to the logical program at the level of the project. Like every build that is not for a network it depends on `inputs` alone.
    pub fn logical(&self, file: &str, text: &str, patch: &str) -> Res<Logical> {
        self.job(file, text, patch).logical_with(&self.optimizer()?)
    }

    pub fn native(&self, file: &str, text: &str, patch: &str) -> Res<Native> {
        self.native_job(&self.job(file, text, patch), &self.optimizer()?)
    }

    /// Like `native`, for a caller that does not show the numbers of the reference build. The report of the optimizer lacks them.
    pub fn native_without_baseline(&self, file: &str, text: &str, patch: &str) -> Res<Native> {
        let o = optimizer::Options { skip_baseline: true, ..self.optimizer()? };
        self.native_job(&self.job(file, text, patch), &o)
    }

    /// The program as it goes into the network that this computer confirmed. The optimizer then keeps what is there and what a person changed, so the
    /// graph may differ from an ordinary build. It computes the same.
    pub fn native_for_network(&self, file: &str, text: &str, patch: &str, decisions: &Decisions) -> Res<Native> {
        let o = optimizer::Options { skip_baseline: true, ..self.network_optimizer(decisions)? };
        self.native_job(&self.job(file, text, patch), &o)
    }

    /// Compiles one job with the policy of the project.
    pub fn native_job(&self, job: &Job, o: &optimizer::Options) -> Res<Native> {
        let assets = Dir(self.dir.clone());
        let p = &self.manifest.policy;
        job.native_with(&Policy { level: p.level, rules: p.assets.clone(), assets: &assets }, &self.info().root, o)
    }

    /// Hashes of the files that the policy lists: the pinned one, or that of the file as it is.
    pub fn listed(&self) -> BTreeSet<String> {
        let now = |path: &str| Some(sha256_hex(Dir(self.dir.clone()).read(path).ok()?.as_bytes()));
        self.manifest.policy.assets.iter().filter_map(|r| r.sha256.clone().or_else(|| now(&r.path))).collect()
    }

    /// Level of the project, and the operators with a manual value in its file of overrides. Nothing that only this computer knows.
    pub fn optimizer(&self) -> Res<optimizer::Options> {
        self.optimizer_with(|| Ok(None), &Decisions::new())
    }

    /// Also what the confirmed network has, and what a person decided about conflicts.
    pub fn network_optimizer(&self, decisions: &Decisions) -> Res<optimizer::Options> {
        self.optimizer_with(|| Store::read_base(&self.session_dir()), decisions)
    }

    fn optimizer_with(&self, base: impl Fn() -> Res<Option<Base>>, decisions: &Decisions) -> Res<optimizer::Options> {
        let level = self.manifest.optimization.level;
        if level == OptLevel::O0 {
            return Ok(Default::default());
        }
        Ok(optimizer_options(level, self.overrides_file()?.as_ref(), base()?.as_ref(), decisions))
    }

    pub fn session_dir(&self) -> PathBuf {
        self.dir.join(".tdl/sessions").join(&self.name)
    }

    pub fn store(&self) -> Res<Store> {
        Store::open(&self.session_dir())
    }

    fn overrides_path(&self) -> PathBuf {
        self.dir.join("overrides").join(format!("{}.json", self.name))
    }

    fn overrides_file(&self) -> Res<Option<Overrides>> {
        let p = self.overrides_path();
        if !p.is_file() {
            return Ok(None);
        }
        serde_json::from_str(&read_file(&p)?).map(Some).map_err(|e| config(format!("{}: {e}", p.display())))
    }

    /// Overrides kept in Git. They must agree with the confirmed base when there is one.
    pub fn overrides(&self, base: Option<&Base>) -> Res<Overrides> {
        let o = self.overrides_file()?;
        let p = self.overrides_path();
        match (o, base) {
            (Some(o), Some(b)) if o != b.overrides => err(
                "E510",
                format!(
                    "{} differs from the overrides of the confirmed base; restore it, then change overrides with `tdl sync`",
                    p.display()
                ),
            ),
            (Some(o), _) => Ok(o),
            (None, Some(b)) => Ok(b.overrides.clone()),
            (None, None) => Ok(Overrides::default()),
        }
    }

    pub fn save_overrides(&self, o: &Overrides) -> Res<()> {
        let p = self.overrides_path();
        if *o == Overrides::default() && !p.is_file() {
            return Ok(());
        }
        write_atomic(&p, (serde_json::to_string_pretty(o).expect("serializable") + "\n").as_bytes())
    }

    /// Reads the shared token. For a LAN host a file of the user must tie the variable to the address, so that a
    /// project from elsewhere cannot send a secret of its choice to an address of its choice.
    fn token(&self, url: &str, var: &str) -> Res<String> {
        let name_ok =
            var.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && var.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !name_ok {
            return Err(config(format!("token_env {var:?} is not the name of an environment variable")));
        }
        if !Endpoint::parse(url)?.is_loopback() {
            let p = user_hosts()?;
            let need = format!("[[host]]\nurl = {url:?}\ntoken_env = {var:?}");
            if let (Ok(a), Ok(b)) = (p.canonicalize(), self.dir.canonicalize())
                && a.starts_with(b)
            {
                return Err(config(format!("{} lies inside the project; keep it with your user settings", p.display())));
            }
            let known: UserHosts = if p.is_file() {
                toml::from_str(&read_file(&p)?).map_err(|e| config(format!("{}: {e}", p.display())))?
            } else {
                UserHosts::default()
            };
            if !known.host.iter().any(|h| h.url == url && h.token_env == var) {
                return Err(config(format!("sending {var} to {url} is not confirmed; add this to {}:\n{need}", p.display())));
            }
        }
        match std::env::var(var) {
            Ok(t) if !t.is_empty() && t.bytes().all(|b| b.is_ascii_graphic()) => Ok(t),
            Ok(_) => Err(config(format!("environment variable {var} is empty or has characters that a header cannot carry"))),
            Err(_) => Err(config(format!("environment variable {var} is not set"))),
        }
    }

    /// Connects to the configured host. `tdl` as a command means this executable.
    pub fn connect(&self) -> Res<Client> {
        let h = self
            .info()
            .host
            .as_ref()
            .ok_or_else(|| config(format!("target `{}` has no [target.{}.host] section", self.name, self.name)))?;
        let profile = match h.profile.as_str() {
            p if PROFILES.contains(&p) => Profile::named(p)?,
            p => Profile::named(&self.dir.join(p).display().to_string())?,
        };
        let timeout = Duration::from_millis(h.timeout_ms);
        let mcp = match (&h.url, h.command.first()) {
            (Some(u), None) => {
                let token = h.token_env.as_ref().map(|v| self.token(u, v)).transpose()?;
                Mcp::connect(Box::new(Http::new(u, token, timeout)?))?
            }
            (None, Some(c)) => {
                let mut command = h.command.clone();
                if c == "tdl" {
                    command[0] = std::env::current_exe().map_err(|e| config(e.to_string()))?.display().to_string();
                }
                Mcp::connect(Box::new(Process::spawn(&command, &self.dir, timeout)?))?
            }
            _ => return Err(config("a host needs either `command` or `url`")),
        };
        Client::connect(mcp, profile)
    }

    /// Everything that decides the output of an ordinary build, for reproducibility reports. Two builds with equal inputs give the same files.
    pub fn inputs(&self, patch: &str, n: &Native) -> Res<Value> {
        let (m, level) = (&self.manifest, self.manifest.optimization.level);
        // At O0 nobody asks for them.
        let overrides = if level == OptLevel::O0 { None } else { self.overrides_file()? };
        let files: BTreeMap<String, &String> = n.logical.files.iter().map(|(f, h)| (self.inside(f), h)).collect();
        Ok(json!({"abi": ABI, "target": self.target.fingerprint(), "facts": self.target.facts(), "catalog": self.target.catalog.key(),
            "adapters": self.target.adapters.name, "live_status": self.target.adapters.live_status, "root": self.info().root, "patch": patch,
            "policy": m.policy.level.name(), "strict": m.policy.strict, "listed_assets": m.policy.assets, "budget": m.budget,
            "optimizer": optimizer::ruleset(level).unwrap_or_else(|| level.name().into()), "overrides": overrides.map(|o| digest(&json!(o))),
            "files": files, "assets": n.assets}))
    }
}

/// Random enough to tell requests apart. Carries no meaning.
pub fn request_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let seed = format!("{t}/{}/{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
    format!("req-{}", &crate::canon::sha256_hex(seed.as_bytes())[..20])
}
