pub mod answers;
pub mod rig;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use tdl::compiler::Native;
use tdl::diag::{Diagnostic, Res};
use tdl::expand::Budget;
use tdl::ir::Program;
use tdl::optimizer::OptLevel;
use tdl::project::{Options, Project};
use tdl::registry::Registry;
use tdl::scalar::Lit;
use tdl::schema::{Catalog, Differences, Target};
use tdl::syntax::Name;
use tdl::types::Gid;

pub fn root() -> PathBuf {
    // The tests belong to `tdc-cli` but live at the root of the workspace.
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("workspace root").to_path_buf()
}

/// The default catalog and its adapters without the contracts, as the simulated host has them.
pub fn bare() -> Target {
    let r = Registry::open(&root().join("schemas")).expect("schemas");
    Target::new(r.catalog(None).expect("catalog"), r.adapters(None).expect("adapters")).expect("target")
}

pub fn target() -> &'static Target {
    static T: OnceLock<Target> = OnceLock::new();
    T.get_or_init(|| Registry::open(&root().join("schemas")).and_then(|r| r.target(None, None)).expect("target loads"))
}

/// The target of which a running TouchDesigner told how many wires its operators take and give.
pub fn measured() -> &'static Target {
    static T: OnceLock<Target> = OnceLock::new();
    T.get_or_init(|| {
        Registry::open(&root().join("schemas")).and_then(|r| r.target(Some("2025.33230-windows"), None)).expect("target loads")
    })
}

/// What the program makes of a file, without a process of its own: `tdl build` in `dir`, or the main file of the project there.
pub fn compiled(dir: &Path, file: Option<&Path>, patch: Option<&str>, catalog: Option<&str>, level: OptLevel) -> Native {
    let schemas = Some(root().join("schemas"));
    let mut p = ok(Project::open(&Options { dir: Some(dir.into()), schemas, catalog: catalog.map(Into::into), ..Options::default() }));
    p.manifest.optimization.level = level;
    let (name, text) = ok(p.source(file));
    let patch = patch.map_or_else(|| p.manifest.project.patch.clone(), String::from);
    ok(p.native_without_baseline(&name, &text, &patch))
}

/// All differences between two catalogs, as `schema diff` writes them.
pub fn diff(a: &Catalog, b: &Catalog) -> Value {
    json!(Differences::between(a, b))
}

pub fn read(p: &str) -> String {
    std::fs::read_to_string(root().join(p)).unwrap_or_else(|e| panic!("{p}: {e}"))
}

/// Every file below `crates` with its text, however the code is split into modules. Compare the names as paths and
/// never as text, because the separator depends on the system.
pub fn sources() -> Vec<(PathBuf, String)> {
    let crates = root().join("crates");
    let (mut out, mut dirs) = (vec![], vec![crates.clone()]);
    while let Some(d) = dirs.pop() {
        for p in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
            if p.is_dir() {
                dirs.push(p);
            } else {
                out.push((p.strip_prefix(&crates).unwrap().to_path_buf(), std::fs::read_to_string(&p).unwrap()));
            }
        }
    }
    out
}

/// The real program, for tests that run it as a user does.
#[expect(clippy::disallowed_methods, reason = "the tests start the program itself")]
pub fn tdl_command() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tdl"))
}

/// Everything except `.tdl`, which holds the state of whoever works there.
pub fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for f in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
        let at = to.join(f.file_name());
        if f.file_name() == ".tdl" {
        } else if f.file_type().unwrap().is_dir() {
            copy_dir(&f.path(), &at);
        } else {
            std::fs::copy(f.path(), at).unwrap();
        }
    }
}

/// Exit code and output of the real program, with the schemas of the directory or the built-in ones.
pub fn run_tdl(dir: &Path, args: &[&str]) -> (i32, String) {
    let o = tdl_command().current_dir(dir).env_remove("TDL_SCHEMAS").args(args).output().unwrap();
    (o.status.code().unwrap(), String::from_utf8(o.stdout).unwrap())
}

pub fn compile_with(text: &str, libs: &BTreeMap<String, String>, patch: &str) -> Res<(Program, Vec<Diagnostic>)> {
    let budget = Budget::default();
    let m = tdl::expand::load("test.tdl", text, libs, &budget)?;
    let (unit, mut w) = tdl::check::check(&m, target())?;
    let gid = Gid { module: unit.root.clone(), name: Name::plain(patch) };
    let (p, more) = tdl::elab::elaborate(&unit, &gid, target(), &budget)?;
    tdl::validate::validate(&p, target(), false)?;
    w.extend(more);
    Ok((p, w))
}

pub fn compile(text: &str) -> Res<Program> {
    compile_with(text, &BTreeMap::new(), "main").map(|x| x.0)
}

/// Compiles a `main` patch from its parameters and body.
pub fn patch(params: &str, body: &str) -> Res<Program> {
    compile(&format!("(module t)\n(defpatch main [{params}]\n  {body})"))
}

#[track_caller]
pub fn code<T>(r: Res<T>) -> String {
    match r {
        Ok(_) => panic!("expected a diagnostic"),
        Err(d) => d.code.clone(),
    }
}

#[track_caller]
pub fn ok<T>(r: Res<T>) -> T {
    r.unwrap_or_else(|d| panic!("{d}\n{}", serde_json::to_string_pretty(&*d).unwrap()))
}

pub fn lags(p: &Program) -> usize {
    p.bindings.iter().filter(|b| matches!(b.rhs, tdl::ir::Rhs::Lag { .. })).count()
}

pub const ROOT: &str = "/project1/tdl_sandbox";

pub fn native_with(text: &str, level: tdl::lower::Level, rules: &[&str], assets: BTreeMap<String, String>) -> Res<tdl::compiler::Native> {
    let libs = BTreeMap::new();
    let rules = rules.iter().map(|p| tdl::lower::AssetRule { path: p.to_string(), sha256: None, includes: vec![] }).collect();
    let policy = tdl::lower::Policy { level, rules, assets: &assets };
    tdl::compiler::Job { file: "test.tdl", text, sources: &libs, patch: "main", target: target(), budget: Budget::default(), strict: false }
        .native(&policy, ROOT)
}

/// Without libraries and assets, at one level of optimization or another.
pub fn native_at(text: &str, level: tdl::lower::Level, o: &tdl::optimizer::Options) -> Res<tdl::compiler::Native> {
    let (libs, assets) = (BTreeMap::new(), BTreeMap::new());
    let policy = tdl::lower::Policy { level, rules: vec![], assets: &assets };
    let budget = Budget::default();
    tdl::compiler::Job { file: "test.tdl", text, sources: &libs, patch: "main", target: target(), budget, strict: false }
        .native_with(&policy, ROOT, o)
}

pub fn graph(text: &str) -> tdl::graph::Graph {
    ok(native_with(text, tdl::lower::Level::Native, &[], BTreeMap::new())).graph
}

/// What stands in the network of a graph, by names. Ids, places in the editor and the order of the operators are left out.
pub fn network(g: &tdl::graph::Graph) -> BTreeMap<String, tdl::snapshot::Object> {
    let plain = |o: tdl::snapshot::Object| (o.name.clone(), tdl::snapshot::Object { logical_id: None, position: None, ..o });
    ok(tdl::tdxn::snapshot_of(g)).objects.into_iter().map(plain).collect()
}

#[track_caller]
pub fn named<'a>(g: &'a tdl::graph::Graph, name: &str) -> &'a tdl::graph::Node {
    g.nodes
        .iter()
        .find(|n| n.name == name)
        .unwrap_or_else(|| panic!("no {name} in {:?}", g.nodes.iter().map(|n| &n.name).collect::<Vec<_>>()))
}

pub fn report(n: &tdl::compiler::Native) -> &tdl::optimizer::Report {
    n.logical.optimization.as_ref().expect("O1 has a report")
}

pub fn inputs(kv: &[(&str, f32)]) -> BTreeMap<String, Lit> {
    kv.iter().map(|(k, v)| (k.to_string(), Lit::F32(*v))).collect()
}

/// Author, base and host of one synchronized project. The host is a model.
/// The first conflict of a merge as an error.
pub fn clean(m: &tdl::sync::Merged) -> Res<()> {
    m.conflicts.first().map_or(Ok(()), |c| Err(c.diagnostic()))
}

/// The snapshot that an import started from, out of its overlay.
pub fn restored(overlay: &serde_json::Value) -> Res<tdl::snapshot::Snapshot> {
    tdl::snapshot::Snapshot::parse(&overlay["snapshot"].to_string())
}

pub struct World {
    pub t: &'static Target,
    pub live: tdl::snapshot::Snapshot,
    pub base: tdl::sync::Base,
    pub handles: u64,
    /// New operators come with settings of their own, as on a real host.
    pub factory: bool,
}

impl World {
    pub fn new(g: &tdl::graph::Graph) -> World {
        World::start(g, false)
    }

    pub fn start(g: &tdl::graph::Graph, factory: bool) -> World {
        World::on(target(), g, factory)
    }

    /// The model of a host with the build of this catalog.
    pub fn on(t: &'static Target, g: &tdl::graph::Graph, factory: bool) -> World {
        let live = tdl::snapshot::Snapshot::empty(ROOT, "p1", "s1", &t.catalog.build);
        let base =
            tdl::sync::Base::confirm(&tdl::graph::Graph { nodes: vec![], outputs: vec![], ..g.clone() }, &Default::default(), &live, t);
        let mut w = World { t, live, base, handles: 0, factory };
        ok(w.sync(g, &Default::default()));
        w
    }

    pub fn merge(&self, g: &tdl::graph::Graph, d: &tdl::sync::Decisions) -> tdl::sync::Merged {
        ok(tdl::sync::merge(&self.base, g, &self.live, d, self.t))
    }

    /// Pull, plan, modeled apply and read-back. All approvals are granted.
    pub fn sync(&mut self, g: &tdl::graph::Graph, d: &tdl::sync::Decisions) -> Res<tdl::plan::Plan> {
        let m = self.merge(g, d);
        clean(&m)?;
        let none = Default::default();
        let r = tdl::plan::Request { graph: &m.graph, live: &self.live, target: self.t, deletes: &m.deletes, approvals: &none };
        let first = tdl::plan::build(&r)?;
        let p = tdl::plan::build(&tdl::plan::Request { approvals: &first.approvals_required, ..r })?;
        self.live = tdl::plan::apply_model(&self.live, &p, self.t, &mut self.handles)?;
        if self.factory {
            for id in p.created() {
                let o = self.object(&id);
                if o.class.ends_with("CHOP") {
                    o.params.insert("autoexportroot".into(), serde_json::json!({"mode": "expression", "expr": "parent()"}));
                }
            }
        }
        let bad = p.verify(&self.live, self.t);
        assert!(bad.is_empty(), "read-back: {bad:?}");
        self.base = tdl::sync::Base::confirm(&m.author, &m.overrides, &self.live, self.t).learn(Some(&self.base), &p.created());
        let again = self.merge(g, &Default::default());
        assert!(again.conflicts.is_empty(), "{:?}", again.conflicts);
        let p2 = tdl::plan::build(&tdl::plan::Request {
            graph: &again.graph,
            live: &self.live,
            target: self.t,
            deletes: &again.deletes,
            approvals: &none,
        })?;
        assert!(p2.operations.is_empty(), "replan is not empty: {:?}", p2.operations);
        Ok(p)
    }

    pub fn object(&mut self, id: &str) -> &mut tdl::snapshot::Object {
        self.live.objects.iter_mut().find(|o| o.logical_id.as_deref() == Some(id)).unwrap_or_else(|| panic!("no {id}"))
    }

    pub fn edit(&mut self, id: &str, param: &str, v: f64) {
        self.object(id).params.insert(param.into(), serde_json::json!({"mode": "constant", "value": v}));
    }

    pub fn value(&mut self, id: &str, param: &str) -> f64 {
        self.object(id).params[param]["value"].as_f64().unwrap()
    }
}

/// A copy of the libraries, examples and schemas with neutral settings. The `tdl.toml` at the repository root belongs to
/// the user: it may name another host or catalog.
pub fn workspace() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        // One for each run, because several may go on at the same time. Those of earlier runs are removed.
        let all = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let old = |p: &Path| p.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e.as_secs() > 600));
        for p in std::fs::read_dir(all).unwrap().map(|e| e.unwrap().path()).filter(|p| old(p)) {
            let _ = std::fs::remove_dir_all(p);
        }
        let d = all.join(format!("workspace-{}", std::process::id()));
        for k in ["stdlib", "examples", "schemas", "tests/suites"] {
            copy_dir(&root().join(k), &d.join(k));
        }
        let settings = "[project]\nid = \"5d9b7a0e-7f0e-4b58-8a77-0c7f3b3f2a01\"\nmain = \"examples/offline/stage.tdl\"\nmodules = [\"stdlib\", \"examples\"]\n\n[target.stage]\nroot = \"/project1/tdl_sandbox\"\n";
        std::fs::write(d.join("tdl.toml"), settings).unwrap();
        d
    })
}
