//! `tdl cook`: the offline model of when operators cook.
use super::args::Common;
use super::context::Ctx;
use super::output::{Output, did_you_mean, pretty};
use clap::{Args, Subcommand, ValueEnum};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tdl::cook::contract::{Contracts, Level};
use tdl::cook::scenario::{Arrival, Scenario};
use tdl::cook::{analyze, simulate};
use tdl::diag::{Diagnostic, Res, err};
use tdl::files::write_atomic;
use tdl::graph::Graph;
use tdl::optimizer::OptLevel;
use tdl::project::read_file;

#[derive(Args)]
pub(super) struct CookArgs {
    /// Program, or a native graph written by `tdl build` (native.json)
    file: Option<PathBuf>,
    /// Scenario with roots, flags and events (JSON). The options below replace its values
    #[arg(long)]
    scenario: Option<PathBuf>,
    #[arg(long)]
    frames: Option<u64>,
    #[arg(long)]
    fps: Option<f64>,
    /// Operator that something asks every frame. Repeat for more
    #[arg(long)]
    root: Vec<String>,
    /// Operator with an open viewer. Repeat for more
    #[arg(long)]
    viewer: Vec<String>,
    /// ID=live or ID=still: does new data arrive at this input of the network every frame? Repeat for more
    #[arg(long)]
    input: Vec<String>,
    /// The outputs of the program are not displayed
    #[arg(long)]
    no_outputs: bool,
    /// Weakest evidence that counts. `documented` gives wider ranges
    #[arg(long, value_enum, default_value = "inferred")]
    trust: Trust,
    /// Cook contracts: a name in `schemas/cook/` or a file
    #[arg(long, default_value = "offline")]
    contracts: PathBuf,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
pub(super) enum Trust {
    Inferred,
    Documented,
}

#[derive(Subcommand)]
pub(super) enum CookCmd {
    /// Demand, reasons, boundaries, open facts and candidates for a steady state
    Analyze {
        #[command(flatten)]
        args: CookArgs,
    },
    /// Cook counts frame by frame
    Simulate {
        #[command(flatten)]
        args: CookArgs,
        /// Also write a fixture with graph, scenario and predicted trace
        #[arg(long)]
        fixture: Option<PathBuf>,
    },
    /// Why one operator is expected to cook or not
    Explain {
        /// Logical id such as main/scale1
        operator: String,
        #[command(flatten)]
        args: CookArgs,
    },
    /// The same scenario at several optimization levels
    Compare {
        #[command(flatten)]
        args: CookArgs,
        #[arg(long, value_delimiter = ',', default_value = "0,1")]
        opt_levels: Vec<String>,
    },
    /// How much of the operator catalog the contracts describe, by evidence
    Coverage {
        #[arg(long, default_value = "offline")]
        contracts: PathBuf,
    },
}

pub(super) fn cook(c: &Common, command: CookCmd) -> Res<Output> {
    Ok(Output::Json(match command {
        CookCmd::Analyze { args } => {
            let m = Model::open(c, &args)?;
            let r = m.run(args.level())?;
            let strict = m.run(Level::Documented)?;
            let mut v = analyze::report(&r, Some(&strict), &m.contracts, &m.graph);
            v["ok"] = json!(true);
            v
        }
        CookCmd::Simulate { args, fixture } => {
            let m = Model::open(c, &args)?;
            let start = std::time::Instant::now();
            let r = m.run(args.level())?;
            let ms = start.elapsed().as_secs_f64() * 1e3;
            if let Some(p) = &fixture {
                let name = p.file_stem().unwrap_or_default().to_string_lossy();
                write_atomic(p, pretty(&r.fixture(&name, &m.contracts, &m.graph)).as_bytes())?;
            }
            json!({"ok": true, "model": analyze::model(&r, &m.contracts, &m.graph.build), "scenario": r.scenario, "summary": analyze::summary(&r),
                "operators": analyze::rows(&r), "fixture": fixture, "simulation_ms": ms})
        }
        CookCmd::Explain { operator, args } => {
            let m = Model::open(c, &args)?;
            let r = m.run(args.level())?;
            let Some(mut v) = analyze::explain(&r, &operator, &m.contracts, &m.graph) else {
                let hint = did_you_mean(&operator, m.graph.nodes.iter().map(|n| n.id.as_str()));
                return err("E801", format!("the graph has no operator {operator}{hint}"));
            };
            v["ok"] = json!(true);
            v
        }
        CookCmd::Compare { args, opt_levels } => compare(c, &args, &opt_levels)?,
        CookCmd::Coverage { contracts: name } => {
            let x = Ctx::new(c, None)?;
            let k = contracts(&x, &name)?;
            let v = k.coverage(&x.p.target.catalog);
            json!({"ok": true, "contracts": k.name, "revision": k.revision, "contract_builds": k.builds, "catalog": x.p.target.catalog.key(), "coverage": v})
        }
    }))
}

/// Everything that one run of the model needs.
struct Model {
    x: Ctx,
    contracts: Contracts,
    graph: Graph,
    scenario: Scenario,
}

impl Model {
    fn open(c: &Common, a: &CookArgs) -> Res<Model> {
        let x = context(c, a)?;
        Ok(Model { contracts: contracts(&x, &a.contracts)?, graph: graph(&x, a)?, scenario: a.scene()?, x })
    }

    fn run(&self, trust: Level) -> Res<simulate::Run> {
        simulate::run(&self.graph, &self.x.p.target, &self.contracts, &self.scenario, trust)
    }
}

impl CookArgs {
    fn level(&self) -> Level {
        if self.trust == Trust::Inferred { Level::Inferred } else { Level::Documented }
    }

    fn is_graph(&self) -> bool {
        self.file.as_ref().is_some_and(|f| f.extension().is_some_and(|e| e == "json"))
    }

    /// The scenario of the file with the values of the options.
    fn scene(&self) -> Res<Scenario> {
        let mut s = match &self.scenario {
            Some(p) => Scenario::parse(&read_file(p)?)?,
            None => Scenario { frames: 60, ..Default::default() },
        };
        s.frames = self.frames.unwrap_or(s.frames);
        s.fps = self.fps.unwrap_or(s.fps);
        s.roots.extend(self.root.iter().cloned());
        s.viewers.extend(self.viewer.iter().cloned());
        for i in &self.input {
            let (id, arrival) = match i.rsplit_once('=') {
                Some((id, "live")) => (id, Arrival::Live),
                Some((id, "still")) => (id, Arrival::Still),
                _ => return err("E801", format!("write --input ID=live or --input ID=still, not `{i}`")),
            };
            s.inputs.insert(id.into(), arrival);
        }
        s.outputs &= !self.no_outputs;
        s.check()?;
        Ok(s)
    }
}

/// The project around the program. A native graph can lie anywhere.
fn context(c: &Common, a: &CookArgs) -> Res<Ctx> {
    Ctx::new(c, a.file.as_deref().filter(|_| !a.is_graph()))
}

fn contracts(x: &Ctx, name: &Path) -> Res<Contracts> {
    let text = name.to_string_lossy();
    let path = if tdl::registry::is_path(&text) { name.to_path_buf() } else { x.p.registry()?.cook(&text)? };
    Contracts::load(&path)
}

fn graph(x: &Ctx, a: &CookArgs) -> Res<Graph> {
    let Some(p) = a.file.as_ref().filter(|_| a.is_graph()) else {
        // The operators at the borders of components pass on what they get, so the model reads the real sources.
        return Ok(x.native(a.file.as_deref())?.graph.direct(&x.p.target));
    };
    let g: Graph = serde_json::from_str(&read_file(p)?).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", p.display())))?;
    if g.format != tdl::graph::FORMAT {
        return err("E801", format!("{} is not a native graph", p.display()));
    }
    Ok(g)
}

/// Runs the scenario at two optimization levels.
fn compare(c: &Common, a: &CookArgs, levels: &[String]) -> Res<Value> {
    if a.is_graph() {
        return err("E801", "a comparison compiles the program, so it needs a source file and not a native graph");
    }
    let (mut runs, mut model) = (vec![], Value::Null);
    let scenario = a.scene()?;
    for l in levels {
        let level: OptLevel = l
            .parse()
            .or_else(|_| format!("O{l}").parse())
            .map_err(|_| Diagnostic::error("E801", format!("`{l}` is not an optimization level")))?;
        let mut x = context(c, a)?;
        x.p.manifest.optimization.level = level;
        let (contracts, graph) = (contracts(&x, &a.contracts)?, graph(&x, a)?);
        let mut own = scenario.clone();
        // An optimized build can lack an operator that the scenario looks at.
        own.viewers.retain(|v| graph.node(v).is_some());
        let m = Model { x, contracts, graph, scenario: own };
        let r = m.run(a.level())?;
        model = analyze::model(&r, &m.contracts, &m.graph.build);
        runs.push((format!("O{}", l.trim_start_matches(['O', 'o'])), r));
    }
    let [a, b] = &runs[..] else { return err("E801", "name two levels, for example --opt-levels 0,1") };
    Ok(json!({"ok": true, "model": model, "scenario": scenario, "comparison": analyze::compare((&a.0, &a.1), (&b.0, &b.1))}))
}
