//! A project that is open: its source files, how it is compiled, and what this computer keeps about it. What `tdl.toml` says is in `manifest`, where
//! the declarations come from in `declarations`, what `tdl.lock` pins in `lock`, and the way to the host in `host`.
mod declarations;
mod host;
mod lock;
mod manifest;

pub use declarations::{CUSTOM, SCHEMAS_ENV, registry};
pub use host::connect_to;
pub use lock::{ABI, Lock};
pub use manifest::{BudgetInfo, HostInfo, InAdvance, Manifest, OptimizationInfo, PolicyInfo, ProjectInfo, TargetInfo};

use crate::canon::{digest, sha256_hex};
use crate::client::Store;
use crate::compiler::{Job, Logical, Native};
use crate::diag::{Diagnostic, Res, Span, err};
use crate::expand::{Budget, Sources};
use crate::files::write_atomic;
use crate::learning::Learning;
use crate::lower::{Assets, Dir, Policy};
use crate::optimizer::{self, OptLevel};
use crate::registry::Registry;
use crate::schema::Target;
use crate::sync::{Base, Decisions, Overrides, optimizer_options};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Written into generated documents. It has no version so that builds stay comparable.
pub const GENERATOR: &str = "tdl-spec/0.2";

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
    /// What the project permits, for files with data.
    pub policy: PolicyInfo,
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

    fn data(&self, path: &str) -> Res<(String, String)> {
        let policy = Policy { level: self.policy.level, rules: self.policy.assets.clone(), assets: &Dir(self.base.clone()) };
        Ok((path.into(), policy.listed(path, &Span::new(path, 0, 0))?))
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

impl Project {
    /// Schema directory of the project.
    pub fn registry(&self) -> Res<Registry> {
        registry(self.schemas.as_deref(), &self.dir)
    }

    /// What `tdl schema learn` may ask and keep. Without a schema directory nothing is reviewed.
    pub fn learning(&self) -> Res<Learning> {
        self.registry().map_or_else(|_| Ok(Learning::default()), |r| r.learning())
    }

    pub fn open(o: &Options) -> Res<Project> {
        let (dir, manifest) = manifest::find(o.dir.as_deref())?;
        let name = manifest.select(o.target.as_deref())?;
        let (target, catalog) = declarations::load(o, &dir, &manifest.target[&name])?;
        let roots = Roots { base: dir.clone(), dirs: manifest.project.modules.clone(), policy: manifest.policy.clone() };
        let p = Project { dir, manifest, name, target, catalog, roots, schemas: o.schemas.clone() };
        if !o.ignore_lock {
            p.check_lock()?;
        }
        Ok(p)
    }

    pub fn info(&self) -> &TargetInfo {
        &self.manifest.target[&self.name]
    }

    /// Source file given on the command line, or the main file of the project.
    pub fn source(&self, file: Option<&Path>) -> Res<(String, String)> {
        let p = file.map_or_else(|| self.dir.join(&self.manifest.project.main), Path::to_path_buf);
        let text = read_file(&p)?;
        Ok((p.display().to_string(), text))
    }

    /// Name of a source file in what a build writes: from the project on and with `/`, so that it is the same on every computer. Everything that
    /// opens a file keeps the name that the system uses.
    pub fn inside(&self, file: &str) -> String {
        let p = Path::new(file);
        let p = p.strip_prefix(&self.dir).unwrap_or(p);
        // One from elsewhere has no name that another computer would know.
        if p.is_absolute() { file.into() } else { slashes(&p.display().to_string(), std::path::MAIN_SEPARATOR) }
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
        self.native_with(file, text, patch, self.optimizer()?)
    }

    /// Like `native_without_baseline`, with what the optimizer shall know about a network.
    pub fn native_with(&self, file: &str, text: &str, patch: &str, o: optimizer::Options) -> Res<Native> {
        self.native_job(&self.job(file, text, patch), &optimizer::Options { skip_baseline: true, ..o })
    }

    /// The program as it goes into the network that this computer confirmed. The optimizer then keeps what is there and what a person changed, so the
    /// graph may differ from an ordinary build. It computes the same.
    pub fn native_for_network(&self, file: &str, text: &str, patch: &str, decisions: &Decisions) -> Res<Native> {
        self.native_with(file, text, patch, self.network_optimizer(decisions)?)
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

/// A relative path with `/`, from one of a system with this `separator`. Where that is `/` itself, a backslash is part of a name.
fn slashes(path: &str, separator: char) -> String {
    path.replace(separator, "/")
}

/// Random enough to tell requests apart. Carries no meaning.
pub fn request_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let seed = format!("{t}/{}/{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
    format!("req-{}", &crate::canon::sha256_hex(seed.as_bytes())[..20])
}

#[cfg(test)]
#[test]
fn a_file_has_the_same_name_from_every_system() {
    for (windows, linux) in [
        ("src\\main.tdl", "src/main.tdl"),
        // The directory comes from tdl.toml, the rest from the name of the module.
        ("src/lib\\a\\b.tdl", "src/lib/a/b.tdl"),
        ("stdlib/tdl\\forms.tdl", "stdlib/tdl/forms.tdl"),
        ("main.tdl", "main.tdl"),
    ] {
        assert_eq!((slashes(windows, '\\'), slashes(linux, '/')), (linux.to_string(), linux.to_string()));
    }
    assert_eq!(slashes("odd\\name.tdl", '/'), "odd\\name.tdl");
}
