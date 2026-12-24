//! Command line interface. Results are JSON on standard output, logs go to standard error.
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use tdl::client::{Approval, Change, Store, apply, embody_calls, phase_name, plan_change, recover};
use tdl::compiler::Native;
use tdl::diag::{CODES, Diagnostic, Res, err};
use tdl::journal::{publish, write_atomic};
use tdl::mock::{Fault, Host};
use tdl::optimizer::OptLevel;
use tdl::project::{GENERATOR, Options, Project, load_target, read_file, request_id};
use tdl::readiness::Readiness;
use tdl::schema::Catalog;
use tdl::snapshot::Snapshot;
use tdl::sync::{Base, Choice, Decisions};

#[derive(Parser)]
#[command(name = "tdl", version, about = "Typed Lisp for TouchDesigner: offline compiler, planner and simulator")]
struct Cli {
    #[command(flatten)]
    common: Common,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Args, Clone)]
struct Common {
    /// Directory that holds tdl.toml. Default: the nearest parent directory that has one
    #[arg(long, global = true)]
    project: Option<PathBuf>,
    /// Target section of tdl.toml
    #[arg(long, global = true)]
    target: Option<String>,
    /// Directory with catalogs and adapter files
    #[arg(long, global = true)]
    schemas: Option<PathBuf>,
    /// Catalog key or file to use instead of the configured one
    #[arg(long, global = true)]
    catalog: Option<PathBuf>,
    /// Adapter name or file to use instead of the configured one
    #[arg(long, global = true)]
    adapters: Option<PathBuf>,
    /// Patch to compile
    #[arg(long, global = true)]
    patch: Option<String>,
    /// Optimization level O0 or O1. Default: `[optimization] level` of tdl.toml, or O0
    #[arg(long, global = true)]
    opt_level: Option<OptLevel>,
    #[arg(long, global = true, value_enum, default_value = "json")]
    format: Format,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Format {
    Json,
    Text,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Emit {
    /// Native graph
    Native,
    /// Canonical logical program
    Logical,
    /// Readable A-normal form
    Anf,
    Tdxn,
    TdxnJson,
    /// Provenance map
    Origins,
    /// What the optimizer did and left alone. Needs O1
    Optimization,
    /// Operators and wires in every network, busiest first
    Shape,
}

#[derive(Subcommand)]
enum Cmd {
    /// Make a project directory with a first program, instructions for agents and their skill. In an existing project: bring the skill up to date
    New {
        dir: PathBuf,
        /// Address that the bridge printed. Not needed in an existing project
        url: Option<String>,
    },
    /// Type-check a program and list what stays unresolved
    Check { file: Option<PathBuf> },
    /// Compile to a native graph or a document. Never connects to a host
    Build {
        file: Option<PathBuf>,
        #[arg(long, value_enum)]
        emit: Option<Emit>,
        #[arg(long, short)]
        out: Option<PathBuf>,
    },
    /// Trace a node or field to its source, a source position to nodes, or explain a diagnostic code
    Explain {
        /// Logical id such as main/scale1, or a code such as E410
        subject: Option<String>,
        #[arg(long)]
        field: Option<String>,
        /// Source position FILE:LINE:COLUMN
        #[arg(long)]
        at: Option<String>,
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Evaluate the CPU reference model
    Sim {
        file: Option<PathBuf>,
        /// JSON object of inputs, or a list with one object per frame
        #[arg(long)]
        inputs: Option<PathBuf>,
        #[arg(long, default_value_t = 1)]
        frames: usize,
        #[arg(long, default_value_t = 60.0)]
        fps: f64,
        /// Outputs to demand. Default: all
        #[arg(long)]
        demand: Vec<String>,
    },
    /// Offline model of when operators cook. Predictions, never observations
    Cook {
        #[command(subcommand)]
        command: CookCmd,
    },
    /// Catalog commands
    Schema {
        #[command(subcommand)]
        command: SchemaCmd,
    },
    /// Read the managed network from the host
    Snapshot {
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Turn a snapshot or a TDXN document into low-level source and an overlay
    Import {
        input: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value = "imported")]
        module: String,
        /// Overwrite existing output files
        #[arg(long)]
        replace: bool,
    },
    /// Plan the difference between the program and an observation
    Plan {
        file: Option<PathBuf>,
        /// Snapshot (JSON) or TDXN document. Default: read the host
        #[arg(long)]
        against: Option<PathBuf>,
        #[arg(long)]
        out: Option<PathBuf>,
        /// Approval listed by an earlier plan, for example state:main/lag1
        #[arg(long)]
        approve: Vec<String>,
        /// Conflict decision ADDRESS=source|live|pin
        #[arg(long)]
        decide: Vec<String>,
        /// Also print the reviewed Embody calls. They are never sent
        #[arg(long)]
        embody: bool,
    },
    /// Apply a change file at most once and confirm it by reading back
    Apply {
        change: PathBuf,
        /// Revision that was reviewed
        #[arg(long)]
        expect_revision: String,
        /// Plan hash that was reviewed. Default: the hash in the file
        #[arg(long)]
        expect_plan: Option<String>,
        /// Repeat an earlier request instead of making a new one
        #[arg(long)]
        request_id: Option<String>,
    },
    /// Plan, apply and sort in one step. Sends nothing if an approval or a decision is missing, and says which
    Send {
        /// Approval that an earlier `send` asked for, for example state:main/lag1. Repeat for more
        #[arg(long)]
        approve: Vec<String>,
        /// Only say what would change
        #[arg(long)]
        dry_run: bool,
    },
    /// Ask the host about every operator: errors, warnings, images without a source, and what moves. Takes a few seconds and cooks the operators
    Verify {
        /// Images to compare at two moments. Default: the outputs of the program
        outputs: Vec<String>,
    },
    /// Requests, base and overrides of the target
    Status,
    /// Resolve requests with an unknown outcome. Sends no writes
    Recover {
        /// Give up on one request after checking the host by hand. The base does not change
        #[arg(long)]
        dismiss: Option<String>,
        #[arg(long, requires = "dismiss")]
        reason: Option<String>,
    },
    /// Manual changes: pull, resolve, pin, release, write back
    Sync {
        #[command(subcommand)]
        command: SyncCmd,
    },
    /// Write catalog and compiler fingerprints to tdl.lock
    Lock,
    /// Run the project's test suites
    Test {
        #[arg(long, default_value = "regression")]
        suite: String,
    },
    /// Language server for editors, on standard input and output
    Lsp,
    /// Interactive session. Compiles and simulates here; `:look` reads from TouchDesigner
    Repl {
        /// Never connect to TouchDesigner. Otherwise `:look` reads from it
        #[arg(long)]
        offline: bool,
    },
    /// Read-only report: connection, authentication, target, root, permissions, open requests
    Doctor,
    /// Errors, cook facts and samples of a few operators, if the host permits it
    Observe {
        /// Operator names, or logical ids such as main/scale1
        #[arg(required = true)]
        names: Vec<String>,
        /// Samples per channel, at most 64
        #[arg(long, default_value_t = 1)]
        samples: u32,
        /// Cook the operators first. The host must permit it
        #[arg(long)]
        cook: bool,
        /// Write a small JPEG of one image operator. The host must permit it
        #[arg(long)]
        preview: Option<PathBuf>,
    },
    /// Sort the operators of the project in the network editor and write notes from the comments of the source
    Layout {
        /// Only print the positions and notes
        #[arg(long)]
        dry_run: bool,
    },
    /// Simulated host for tests and demonstrations
    Mock {
        #[arg(long, default_value = ".tdl/mock.json")]
        state: PathBuf,
        #[command(subcommand)]
        command: MockCmd,
    },
}

#[derive(Args)]
struct CookArgs {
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
enum Trust {
    Inferred,
    Documented,
}

#[derive(Subcommand)]
enum CookCmd {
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

#[derive(Subcommand)]
enum SchemaCmd {
    /// Short list of the parameters, menus and inputs of one or more classes, as text
    Show {
        #[arg(required = true)]
        classes: Vec<String>,
        /// Also describe the parameters of the page that nearly every operator has
        #[arg(long)]
        all: bool,
    },
    /// Show a class, or one parameter with its evidence
    Inspect {
        class: String,
        param: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Find classes by a part of their name, or by a parameter with that name
    Find {
        word: String,
        /// Only one family, such as CHOP
        family: Option<String>,
    },
    /// List the catalogs that can be selected
    List,
    /// Ask the running TouchDesigner for custom operators (plugins), or for the parameters and connectors of a component in a .tox file of the
    /// project, and save them in `custom-operators.json`
    Learn {
        /// Classes, such as `wave2CHOP`, or one file, such as `parts/pulse.tox`. Default: every custom operator that is installed
        names: Vec<String>,
        /// Name of the component from a file in a program. Default: the name of the file, such as `pulseCOMP`
        #[arg(long = "as")]
        name: Option<String>,
        /// Permission to load this file into TouchDesigner, where its code may run
        #[arg(long)]
        approve: Vec<String>,
        /// Only show what is there
        #[arg(long)]
        list: bool,
    },
    /// Where the sources of the catalog disagree about a parameter, and how that is resolved
    Conflicts {
        /// One row for every parameter instead of groups
        #[arg(long)]
        all: bool,
    },
    /// Compare two catalogs, each given as key or file
    Diff {
        from: PathBuf,
        to: PathBuf,
    },
    Counts,
    /// Normalize the output of the offline extractor. An existing directory gets `td-KEY.json`
    Import {
        input: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
}

#[derive(Subcommand)]
enum SyncCmd {
    /// Show manual changes. Without --dry-run, record them as overrides after the next apply
    Pull {
        file: Option<PathBuf>,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        against: Option<PathBuf>,
    },
    /// Store a decision for a conflict
    Resolve { address: String, choice: String },
    /// Protect the current value of a field from program changes
    Pin { id: String, field: String },
    /// Give a field back to the program
    Release { id: String, field: String },
    /// Move an override into the source literal it came from
    WriteBack { id: String, field: String },
    /// Carry the base over to a new host session after a person has checked the network
    Adopt {
        #[arg(long)]
        confirm_session: String,
        /// Accept that this operator was replaced within the session. Repeat for each one
        #[arg(long, conflicts_with = "existing")]
        replaced: Vec<String>,
        /// First base for operators that were marked on the host. The program must already describe them exactly
        #[arg(long)]
        existing: bool,
    },
}

#[derive(Subcommand)]
enum MockCmd {
    /// Create an empty managed root
    Init,
    /// Speak MCP on standard input and output
    Serve {
        /// Listen on a loopback address instead
        #[arg(long)]
        http: Option<String>,
    },
    /// Change a parameter as a person would
    Edit {
        object: String,
        param: String,
        value: String,
    },
    /// Replace an operator by another object with the same name
    Substitute {
        object: String,
    },
    /// Start a new session with new handles
    Restart {
        #[arg(long)]
        forget_receipts: bool,
    },
    /// Queue a failure, for example '{"fault":"lose_reply"}'
    Fault {
        fault: String,
    },
    Show,
}

/// Exit code for a diagnostic (specification section 13).
fn exit_code(code: &str) -> u8 {
    match code {
        "E701" | "E703" | "E801" => 2,
        "E510" | "E521" | "E710" | "E711" | "E712" | "E730" | "E731" => 3,
        "E401" | "E702" => 4,
        "E720" | "E721" => 5,
        _ => 1,
    }
}

/// What a command prints. Raw text is an artifact and replaces the JSON envelope.
enum Output {
    Json(Value),
    Raw(String),
    /// A complete report whose exit code is not zero.
    Failed(Value, u8),
}

fn main() -> std::process::ExitCode {
    // Deeply nested sources recurse deeply. The main thread has a small fixed stack.
    let run = std::thread::Builder::new().stack_size(512 << 20).spawn(real_main).expect("thread");
    std::process::ExitCode::from(run.join().unwrap_or(101))
}

fn emit(text: &str) {
    let mut out = std::io::stdout().lock();
    // A closed pipe is not an error of the program.
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
}

fn real_main() -> u8 {
    let cli = match Cli::try_parse() {
        Ok(c) => c,
        Err(e) => {
            let _ = e.print();
            return if e.use_stderr() { 2 } else { 0 };
        }
    };
    let format = cli.common.format;
    match run(cli) {
        Ok(Output::Raw(t)) => {
            emit(&t);
            0
        }
        Ok(Output::Json(v)) => {
            show(&v, format);
            0
        }
        Ok(Output::Failed(v, code)) => {
            show(&v, format);
            code
        }
        Err(d) => {
            if format == Format::Text {
                eprintln!("{}", human(&d));
            } else {
                show(&json!({"ok": false, "diagnostics": [d]}), format);
            }
            exit_code(&d.code)
        }
    }
}

fn show(v: &Value, f: Format) {
    if f == Format::Text {
        for d in v["diagnostics"].as_array().into_iter().flatten() {
            if let Ok(d) = serde_json::from_value::<Diagnostic>(d.clone()) {
                eprintln!("{}", human(&d));
            }
        }
    }
    emit(&(serde_json::to_string_pretty(v).expect("serializable") + "\n"));
}

fn human(d: &Diagnostic) -> String {
    let at = |s: &tdl::diag::Span| {
        std::fs::read_to_string(&s.file).map_or_else(
            |_| format!("{}:{}", s.file, s.start),
            |t| {
                let (l, c) = tdl::syntax::line_col(&t, s.start);
                format!("{}:{l}:{c}", s.file)
            },
        )
    };
    let mut s = d.primary.as_ref().map_or(String::new(), |p| at(p) + ": ");
    s += &format!("{}: {}", d.code, d.message);
    for l in &d.secondary {
        s += &format!("\n  {}: {}", at(&l.span), l.message);
    }
    for f in &d.fixes {
        s += &format!("\n  fix: {}", f.message);
    }
    for m in &d.macro_stack {
        s += &format!("\n  expanded from {}", at(m));
    }
    s
}

struct Ctx {
    p: Project,
    patch: String,
}

impl Ctx {
    /// A project whose learned operators may come from an earlier TouchDesigner.
    fn learning(c: &Common) -> Res<Ctx> {
        Ctx::open(c, None, true)
    }

    fn new(c: &Common, file: Option<&Path>) -> Res<Ctx> {
        Ctx::open(c, file, false)
    }

    fn open(c: &Common, file: Option<&Path>, learning: bool) -> Res<Ctx> {
        let mut o = Options {
            dir: c.project.clone(),
            schemas: c.schemas.clone(),
            target: c.target.clone(),
            catalog: c.catalog.clone(),
            adapters: c.adapters.clone(),
            ignore_lock: learning,
            learning,
        };
        // A file given from elsewhere belongs to the project around it.
        if o.dir.is_none()
            && let Some(f) = file.and_then(|f| f.canonicalize().ok())
        {
            o.dir = f.ancestors().skip(1).find(|d| d.join("tdl.toml").is_file()).map(Path::to_path_buf);
        }
        let mut p = Project::open(&o)?;
        if let Some(level) = c.opt_level {
            p.manifest.optimization.level = level;
        }
        let patch = c.patch.clone().unwrap_or_else(|| p.manifest.project.patch.clone());
        let mut x = Ctx { p, patch };
        x.p.decisions = x.decisions(&[])?;
        Ok(x)
    }

    fn native(&self, file: Option<&Path>) -> Res<Native> {
        let (name, text) = self.p.source(file)?;
        self.p.native(&name, &text, &self.patch)
    }

    fn layout(&self, n: &Native, file: Option<&Path>) -> Res<Option<tdl::layout::Layout>> {
        let (name, text) = self.p.source(file)?;
        Ok(tdl::layout::layout(n, &name, &text))
    }

    fn live(&self, against: Option<&Path>, graph: Option<&tdl::graph::Graph>) -> Res<Snapshot> {
        Ok(self.observe(against, graph)?.0)
    }

    /// Observation, and what is known about the host that gave it.
    fn observe(&self, against: Option<&Path>, graph: Option<&tdl::graph::Graph>) -> Res<(Snapshot, Option<tdl::client::Info>)> {
        let Some(path) = against else {
            let i = self.p.info();
            let mut client = self.p.connect()?;
            let s = client.snapshot(&self.p.manifest.project.id, &i.root, &self.p.target)?;
            return Ok((s, Some(client.info)));
        };
        let mut s = self.read_snapshot(path)?;
        if let Some(g) = graph.filter(|_| s.synthetic_identity) {
            tdl::tdxn::assume_identity(&mut s, g);
        }
        Ok((s, None))
    }

    fn read_snapshot(&self, path: &Path) -> Res<Snapshot> {
        let text = read_file(path)?;
        let v = tdl::tdxn::parse(&text)?;
        if v["format"] == tdl::snapshot::FORMAT {
            return Snapshot::parse(&text);
        }
        // Tolerant on purpose: this describes an existing network. What is not understood is kept and reported.
        tdl::tdxn::read(&v, &self.patch, &self.p.target)
    }

    fn decisions_path(&self) -> PathBuf {
        self.p.session_dir().join("decisions.json")
    }

    fn decisions(&self, extra: &[String]) -> Res<Decisions> {
        let path = self.decisions_path();
        let mut d: Decisions = if path.is_file() {
            serde_json::from_str(&read_file(&path)?).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", path.display())))?
        } else {
            Decisions::new()
        };
        for x in extra {
            let (a, c) = x.rsplit_once('=').ok_or_else(|| Diagnostic::error("E801", format!("{x:?} is not ADDRESS=CHOICE")))?;
            d.insert(a.into(), choice(c)?);
        }
        Ok(d)
    }
}

fn choice(c: &str) -> Res<Choice> {
    serde_json::from_value(json!(c)).map_err(|_| Diagnostic::error("E801", format!("unknown choice {c:?}; use source, live or pin")))
}

fn conflicts(m: Option<&tdl::sync::Merged>) -> Vec<Value> {
    m.into_iter()
        .flat_map(|m| &m.conflicts)
        .map(|c| {
            let mut v = serde_json::to_value(c).expect("serializable");
            v["address"] = json!(c.address());
            v
        })
        .collect()
}

fn write_or(out: Option<&PathBuf>, text: String) -> Res<Option<String>> {
    match out {
        Some(p) => write_atomic(p, text.as_bytes()).map(|()| None),
        None => Ok(Some(text)),
    }
}

fn run(cli: Cli) -> Res<Output> {
    let c = &cli.common;
    let pretty = |v: &Value| serde_json::to_string_pretty(v).expect("serializable") + "\n";
    Ok(Output::Json(match cli.command {
        Cmd::New { dir, url } => tdl::create::create(&dir, url.as_deref(), c.schemas.as_deref())?,
        Cmd::Check { file } => {
            let x = Ctx::new(c, file.as_deref())?;
            let (name, text) = x.p.source(file.as_deref())?;
            let l = x.p.logical(&name, &text, &x.patch)?;
            // A program can be valid without having a native form yet.
            let native = x.p.native(&name, &text, &x.patch);
            let n = native?;
            let mut diags = n.graph.blockers.clone();
            diags.extend(l.warnings.iter().cloned());
            let r = Readiness::of(&n, &x.p.target);
            json!({"ok": true, "can_be_sent": n.graph.blockers.is_empty(), "module": l.program.module, "patch": l.program.patch, "bindings": l.program.bindings.len(), "states": l.program.states.len(),
                "readiness": r, "unresolved": r.unresolved, "diagnostics": diags, "runtime_facts": l.notes, "inputs": x.p.inputs(&l.files)})
        }
        Cmd::Build { file, emit, out } => {
            let x = Ctx::new(c, file.as_deref())?;
            let (name, text) = x.p.source(file.as_deref())?;
            let artifact = match emit {
                Some(Emit::Logical) => pretty(&x.p.logical(&name, &text, &x.patch)?.program.canonical()),
                Some(Emit::Anf) => x.p.logical(&name, &text, &x.patch)?.program.listing() + "\n",
                Some(Emit::Native) => pretty(&json!(x.native(file.as_deref())?.graph)),
                Some(Emit::Shape) => pretty(&tdl::verify::shape(&x.native(file.as_deref())?.graph)),
                Some(Emit::Origins) => pretty(&json!(x.native(file.as_deref())?.origins)),
                Some(Emit::Optimization) => {
                    let r = x.native(file.as_deref())?.logical.optimization;
                    pretty(&json!(r.ok_or_else(|| Diagnostic::error("E801", "there is no optimization report at O0; use --opt-level O1"))?))
                }
                Some(k @ (Emit::Tdxn | Emit::TdxnJson)) => {
                    let g = x.native(file.as_deref())?.graph;
                    let doc = tdl::tdxn::export(&tdl::tdxn::snapshot_of(&g)?, GENERATOR, Some(&x.p.target))?;
                    tdl::tdxn::check(&doc, &x.p.target)?;
                    if k == Emit::Tdxn { tdl::tdxn::yaml(&doc) } else { pretty(&doc) }
                }
                None => {
                    let start = std::time::Instant::now();
                    let mut n = x.native(file.as_deref())?;
                    let total = start.elapsed();
                    let dir = x.p.dir.join(".tdl/build").join(&x.p.name);
                    let mut files = vec![
                        ("native.json", json!(n.graph)),
                        ("origins.json", json!(n.origins)),
                        ("logical.json", n.logical.program.canonical()),
                    ];
                    let report = n.logical.optimization.take();
                    files.extend(report.as_ref().map(|r| ("optimization.json", json!(r))));
                    for (f, v) in &files {
                        write_atomic(&out.as_ref().unwrap_or(&dir).join(f), pretty(v).as_bytes())?;
                    }
                    let readiness = Readiness::of(&n, &x.p.target);
                    let mut diags = n.graph.blockers.clone();
                    diags.extend(n.logical.warnings);
                    let mut v = json!({"ok": true, "fingerprint": n.graph.fingerprint(), "operators": n.graph.nodes.len(), "readiness": readiness, "unresolved": readiness.unresolved,
                        "written": files.iter().map(|f| f.0).collect::<Vec<_>>(), "directory": out.unwrap_or(dir), "diagnostics": diags, "runtime_facts": n.logical.notes, "inputs": x.p.inputs(&n.logical.files)});
                    if let Some(r) = report {
                        v["optimization"] = json!({"level": r.level, "before": r.before, "after": r.after, "applied": r.applied.len(), "statistics": r.statistics, "skipped": r.skipped.len(), "converged": r.converged,
                            "build_ms": total.as_secs_f64() * 1e3, "optimizer_ms": r.elapsed.as_secs_f64() * 1e3});
                    }
                    return Ok(Output::Json(v));
                }
            };
            match write_or(out.as_ref(), artifact)? {
                Some(t) => return Ok(Output::Raw(t)),
                None => json!({"ok": true, "written": out}),
            }
        }
        Cmd::Cook { command } => return cook(c, command),
        Cmd::Explain { subject, field, at, file } => explain(c, subject, field, at, file)?,
        Cmd::Sim { file, inputs, frames, fps, demand } => {
            let x = Ctx::new(c, file.as_deref())?;
            let (name, text) = x.p.source(file.as_deref())?;
            let l = x.p.logical(&name, &text, &x.patch)?;
            let spec: Value = match inputs {
                Some(p) => serde_json::from_str(&read_file(&p)?).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", p.display())))?,
                None => json!({}),
            };
            if !(fps.is_finite() && fps > 0.0) || frames > 1_000_000 {
                return err("E801", "fps must be positive and frames at most 1000000");
            }
            let mut s = tdl::sim::Sim::new(&l.program, &x.p.target)?;
            let demand: Vec<&str> = demand.iter().map(String::as_str).collect();
            let mut rows = vec![];
            for i in 0..frames {
                let row = spec.as_array().map_or(&spec, |a| a.get(i.min(a.len().saturating_sub(1))).unwrap_or(&Value::Null));
                let values = tdl::repl::inputs(&l.program, row)?;
                rows.push(s.step(&values, (!demand.is_empty()).then_some(&demand[..]), 1.0 / fps)?.json());
            }
            json!({"ok": true, "model": "tdl CPU reference, not TouchDesigner", "frames": rows})
        }
        Cmd::Schema { command: SchemaCmd::Show { classes, all } } => {
            let (text, good) = tdl::show::show(&Ctx::new(c, None)?.p.target, &classes, all);
            if !good && classes.len() == 1 {
                return err("E301", text.trim());
            }
            return Ok(Output::Raw(text));
        }
        Cmd::Schema { command } => schema(c, command)?,
        Cmd::Snapshot { out } => {
            let x = Ctx::new(c, None)?;
            let s = x.live(None, None)?;
            match write_or(out.as_ref(), pretty(&json!(s)))? {
                Some(t) => return Ok(Output::Raw(t)),
                None => {
                    json!({"ok": true, "written": out, "revision": s.revision(), "session": s.session, "complete": s.complete, "objects": s.objects.len()})
                }
            }
        }
        Cmd::Import { input, out, module, replace } => {
            let x = Ctx::new(c, None)?;
            let original = read_file(&input)?;
            let s = x.read_snapshot(&input)?;
            let mut i = tdl::import::import(&s, &module, &x.patch, &x.p.target)?;
            // The document itself, because reading it expands shared defaults and older notations.
            i.overlay["original"] = json!(original);
            let strict = if s.synthetic_identity { tdl::tdxn::validate(&tdl::tdxn::parse(&original)?, &x.p.target) } else { Ok(vec![]) };
            let (valid, open) = match strict {
                Ok(open) => (json!("passed"), open),
                Err(d) => (json!(d), vec![]),
            };
            let source = out.join(format!("{}.tdl", module.replace('.', "/")));
            let overlay = out.join("overlay.json");
            // The source comes last: once it exists, the import is complete.
            publish(&[(overlay.clone(), pretty(&i.overlay).into_bytes()), (source.clone(), i.source.into_bytes())], replace)?;
            json!({"ok": true, "source": source, "overlay": overlay, "report": i.report, "complete": s.complete, "strict_validation": valid, "unknown": open})
        }
        Cmd::Plan { file, against, out, approve, decide, embody } => {
            let mut x = Ctx::new(c, file.as_deref())?;
            x.p.decisions = x.decisions(&decide)?;
            let mut n = x.native(file.as_deref())?;
            // New operators get their place in the sorted network at once.
            if let Some(l) = x.layout(&n, file.as_deref())? {
                for node in &mut n.graph.nodes {
                    node.position = l.positions.get(&node.id).copied().unwrap_or(node.position);
                }
            }
            let (live, host) = x.observe(against.as_deref(), Some(&n.graph))?;
            if host.as_ref().is_some_and(|h| !h.capabilities.component_wires)
                && let Some(c) = n.graph.nodes.iter().find_map(|n| tdl::graph::container(&n.id))
            {
                return err(
                    "E702",
                    format!("{c} is a component with operators; the bridge needs version 2.3 for it: run install.install()"),
                );
            }
            let later = |n: &tdl::graph::Node| {
                let class = x.p.target.catalog.classes.get(&n.class)?;
                n.params.keys().find(|k| class.params.block(k).is_some()).map(|k| format!("{}.{k}", n.name))
            };
            if host.as_ref().is_some_and(|h| !h.capabilities.blocks)
                && let Some(p) = n.graph.nodes.iter().find_map(later)
            {
                return err(
                    "E702",
                    format!("{p} is a later block of a numbered list; the bridge needs version 2.7 for it: run install.install()"),
                );
            }
            if host.as_ref().is_some_and(|h| !h.capabilities.tox)
                && let Some(n) = n.graph.nodes.iter().find(|n| n.params.contains_key(tdl::graph::TOX))
            {
                let m = format!("{} comes from a .tox file; the bridge needs version 2.12 for it: run install.install()", n.name);
                return err("E702", m);
            }
            let state = |n: &tdl::graph::Node| n.params.keys().any(|k| tdl::graph::is_state(k)).then(|| n.name.clone());
            if host.as_ref().is_some_and(|h| !h.capabilities.flags)
                && let Some(n) = n.graph.nodes.iter().find_map(state)
            {
                return err(
                    "E702",
                    format!("{n} has `:flags` or `:initial`; the bridge needs version 2.9 for them: run install.install()"),
                );
            }
            let personal = |n: &tdl::graph::Node| n.params.keys().any(|k| x.p.target.is_personal(k)).then(|| n.name.clone());
            if host.as_ref().is_some_and(|h| !h.capabilities.personal)
                && let Some(n) = n.graph.nodes.iter().find_map(personal)
            {
                return err(
                    "E702",
                    format!("{n} has the flag `:active-viewer`; the bridge needs version 2.11 for it: run install.install()"),
                );
            }
            let mut base = if live.synthetic_identity { None } else { Store::read_base(&x.p.session_dir())? };
            // Everything of this project is gone: the component was emptied, or the host project was opened without saving.
            // One missing operator is a decision that is kept. A missing network is sent again.
            let gone = base.as_ref().is_some_and(|b| !b.objects.is_empty())
                && live.complete
                && live.objects.iter().all(|o| o.logical_id.is_none());
            if gone && live.objects.is_empty() {
                base = None;
            }
            let initial = if live.synthetic_identity { Default::default() } else { x.p.overrides(base.as_ref())? };
            let mut resumed = false;
            if host.is_some()
                && x.p.session_dir().join("journal.jsonl").exists()
                && let Some(b) = x.p.store().ok().and_then(|s| s.resumed(&live, &x.p.target))
            {
                (base, resumed) = (Some(b), true);
            }
            let p = plan_change(&n.graph, base.as_ref(), &live, &initial, &x.p.decisions, &approve.into_iter().collect(), &x.p.target)?;
            let Some(mut ch) = p.change else {
                return Ok(Output::Failed(json!({"ok": false, "conflicts": conflicts(p.merged.as_ref())}), 3));
            };
            // The finished plan and not the program: a list may also come from a person, as an override.
            if host.as_ref().is_some_and(|h| !h.capabilities.lists)
                && let Some(p) = ch.plan.first_list()
            {
                return err("E702", format!("{p} names several operators; the bridge needs version 2.10 for it: run install.install()"));
            }
            if host.is_some() && !ch.plan.control_lists().is_empty() {
                let more = x.p.connect()?.control_approvals(&x.p.manifest.project.id, &x.p.info().root, &ch.plan)?;
                ch.require(more);
            }
            let calls = if embody { json!(embody_calls(&ch.plan, &live, GENERATOR, &x.p.target)?) } else { Value::Null };
            if let Some(o) = &out {
                write_atomic(o, pretty(&json!(ch)).as_bytes())?;
            }
            let mut notes = ch.plan.notes.clone();
            if resumed {
                notes.push("a request stopped in the middle; this plan goes on with the operators that it had made".into());
            }
            if base.is_none() && gone {
                notes.push("nothing of the earlier network is left; this plan creates all of it again".into());
            }
            let mut v = json!({"ok": true, "plan_hash": ch.plan_hash, "base_revision": ch.plan.base_revision, "operations": ch.plan.operations, "state": ch.plan.state,
                "approvals_missing": ch.plan.missing_approvals(), "overrides": ch.overrides, "pulses_not_executed": ch.plan.pulses, "notes": notes, "written": out});
            v["changes"] = json!(ch.plan.changes());
            if base.is_some() || n.graph.optimized.is_some() {
                let from = base.as_ref().map(|b| tdl::client::ruleset(&b.author));
                v["optimizer"] = json!({"network": from, "program": tdl::client::ruleset(&n.graph)});
            }
            if embody {
                v["embody_calls_preview"] = calls;
            }
            // A locked store means that another process is applying something right now.
            let pending = host.is_some()
                && x.p.session_dir().join("journal.jsonl").exists()
                && x.p.store().map_or(true, |s| !s.journal.open_requests().is_empty());
            let r = Readiness::of(&n, &x.p.target).for_plan(&ch.plan, &live, host.as_ref(), x.p.info().mutations, pending);
            v["readiness"] = json!(r);
            v["unresolved"] = json!(r.unresolved);
            v
        }
        Cmd::Apply { change, expect_revision, expect_plan, request_id: id } => {
            let x = Ctx::new(c, None)?;
            let ch = Change::parse(&read_file(&change)?)?;
            let mut store = x.p.store()?;
            x.p.overrides(store.base.as_ref())?;
            let i = x.p.info();
            let a = Approval {
                plan_hash: expect_plan.unwrap_or_else(|| ch.plan_hash.clone()),
                revision: Some(expect_revision),
                mutations: i.mutations,
                root: i.root.clone(),
                policy: x.p.manifest.policy.level.name().into(),
                request_id: id.clone().unwrap_or_else(request_id),
            };
            if a.revision.as_ref() != Some(&ch.plan.base_revision) || a.plan_hash != ch.plan_hash {
                return err("E710", "the reviewed revision or hash does not belong to this change file");
            }
            if ch.plan.operations.is_empty() {
                tdl::client::settle(&mut x.p.connect()?, &mut store, &ch, &x.p.target)?;
                finish(&x, &store)?;
                return Ok(Output::Json(json!({"ok": true, "outcome": "nothing to do", "operations": 0})));
            }
            // Whoever gave the number knows it. `send` keeps it in the journal, where `recover` finds it.
            if id.is_none() {
                eprintln!("request {}", a.request_id);
            }
            let mut client = x.p.connect()?;
            // Before the request, and only for a plan that was approved: a file that is too large or missing leaves no open request.
            ch.plan.require_approvals()?;
            give_files(&x, &mut client, &ch.plan)?;
            let r = apply(&mut client, &mut store, &ch, &a, &x.p.target)?;
            finish(&x, &store)?;
            json!({"ok": true, "receipt": r})
        }
        Cmd::Send { approve, dry_run } => return send(c, approve, dry_run),
        Cmd::Verify { outputs } => {
            let plan = Cmd::Plan { file: None, against: None, out: None, approve: vec![], decide: vec![], embody: false };
            let same = matches!(run(Cli { common: c.clone(), command: plan })?, Output::Json(v) if v["operations"] == json!([]));
            let x = Ctx::new(c, None)?;
            let v = tdl::verify::verify(&x.p, &x.native(None)?, &outputs, same)?;
            return Ok(if v["ok"] == json!(true) { Output::Json(v) } else { Output::Failed(v, 1) });
        }
        Cmd::Status => {
            let x = Ctx::new(c, None)?;
            let s = x.p.store()?;
            let requests: Vec<Value> = s
                .journal
                .items
                .iter()
                .map(|(k, i)| json!({"request_id": k.request_id, "session": k.session, "plan_hash": i.plan_hash, "phase": phase_name(i.entry.phase), "open": i.open(), "dismissed": i.dismissed}))
                .collect();
            let base = s
                .base
                .as_ref()
                .map(|b| json!({"session": b.session, "revision": b.revision, "operators": b.objects.len(), "overrides": b.overrides}));
            json!({"ok": true, "requests": requests, "base": base, "mutations": x.p.info().mutations})
        }
        Cmd::Recover { dismiss, reason } => {
            let x = Ctx::new(c, None)?;
            let mut s = x.p.store()?;
            if let Some(id) = dismiss {
                let key = s
                    .journal
                    .open_requests()
                    .into_iter()
                    .find(|k| k.request_id == id)
                    .ok_or_else(|| Diagnostic::error("E801", format!("no open request {id}")))?;
                let reason = reason.ok_or_else(|| Diagnostic::error("E801", "--dismiss needs --reason"))?;
                s.journal.dismiss(&key, &reason)?;
                return Ok(Output::Json(
                    json!({"ok": true, "dismissed": id, "note": "the confirmed base is unchanged; plan again from a fresh snapshot"}),
                ));
            }
            if s.journal.open_requests().is_empty() {
                return Ok(Output::Json(json!({"ok": true, "requests": []})));
            }
            let r = recover(&mut x.p.connect()?, &mut s, &x.p.target)?;
            finish(&x, &s)?;
            let open = !s.journal.open_requests().is_empty() || r.iter().any(|r| r.phase == "partial");
            let v = json!({"ok": !open, "requests": r});
            return Ok(if open { Output::Failed(v, 5) } else { Output::Json(v) });
        }
        Cmd::Sync { command } => return sync(c, command),
        Cmd::Lock => {
            // The existing lock stays in place until the new one replaces it in one step.
            let o = Options {
                dir: Some(c.project.clone().unwrap_or_else(|| ".".into())),
                schemas: c.schemas.clone(),
                target: c.target.clone(),
                ignore_lock: true,
                ..Options::default()
            };
            json!({"ok": true, "lock": Project::open(&o)?.write_lock()?})
        }
        Cmd::Test { suite } => return test(c, &suite),
        Cmd::Repl { offline } => {
            return repl(c, offline);
        }
        Cmd::Lsp => {
            tdl::lsp::serve();
            // A connection to TouchDesigner may still be waiting in its thread.
            std::process::exit(0);
        }
        Cmd::Mock { state, command } => mock(c, state, command)?,
        Cmd::Doctor => {
            let x = Ctx::new(c, None)?;
            return Ok(match tdl::hosts::doctor(&x.p).report() {
                (v, None) => Output::Json(v),
                (v, Some(code)) => Output::Failed(v, exit_code(code)),
            });
        }
        Cmd::Layout { dry_run } => {
            let x = Ctx::new(c, None)?;
            let n = x.native(None)?;
            let l = x.layout(&n, None)?.unwrap_or_else(|| tdl::layout::Layout {
                positions: n.graph.nodes.iter().map(|n| (n.id.clone(), n.position)).collect(),
                notes: vec![],
            });
            if dry_run {
                return Ok(Output::Json(json!({"ok": true, "layout": l})));
            }
            let i = x.p.info();
            if !i.mutations {
                return err("E703", "writes are disabled for this target; set `mutations = true`");
            }
            let project = &x.p.manifest.project.id;
            let mut client = x.p.connect()?;
            client.compatible(&x.p.target)?;
            let live = client.snapshot(project, &i.root, &x.p.target)?;
            let at: BTreeMap<&str, [i64; 2]> = l.positions.iter().filter_map(|(id, p)| Some((live.by_id(id)?.name.as_str(), *p))).collect();
            if at.is_empty() {
                return err("E801", "nothing of this program is in the network yet; apply it first");
            }
            let v = client.layout(project, &i.root, json!(at), json!(l.notes))?;
            json!({"ok": true, "moved": v["moved"], "notes": v["notes"], "not_there": l.positions.len() - at.len()})
        }
        Cmd::Observe { names, samples, cook, preview } => {
            let x = Ctx::new(c, None)?;
            let base = Store::read_base(&x.p.session_dir())?;
            let names: Vec<String> =
                names.into_iter().map(|n| base.as_ref().and_then(|b| b.objects.get(&n)).map_or(n, |o| o.name.clone())).collect();
            if preview.is_some() && names.len() != 1 {
                return err("E801", "--preview needs exactly one operator");
            }
            let mut v = x.p.connect()?.observe(&x.p.manifest.project.id, &x.p.info().root, &names, samples, cook, preview.is_some())?;
            if let Some(o) = &preview {
                let one = &mut v["operators"][0];
                if let Some(t) = one["preview_jpeg_base64"].as_str() {
                    let data = tdl::hosts::base64(t)?;
                    write_atomic(o, &data)?;
                    one["preview"] = json!({"written": o, "bytes": data.len()});
                    one.as_object_mut().expect("an object").remove("preview_jpeg_base64");
                }
            }
            v["ok"] = json!(true);
            v
        }
    }))
}

/// The usual way from an edited program to the host. Every step is the command of the same name.
fn send(c: &Common, approve: Vec<String>, dry_run: bool) -> Res<Output> {
    let step = |command: Cmd| run(Cli { common: c.clone(), command });
    let dir = Ctx::new(c, None)?.p.session_dir();
    std::fs::create_dir_all(&dir).map_err(|e| Diagnostic::error("E801", format!("cannot write to {}: {e}", dir.display())))?;
    let change = dir.join("send.json");
    let _ = std::fs::remove_file(&change);
    let plan = Cmd::Plan { file: None, against: None, out: Some(change.clone()), approve, decide: vec![], embody: false };
    let p = match step(plan)? {
        Output::Json(v) => v,
        Output::Failed(mut v, code) => {
            v["sent"] = json!(false);
            let all = v["conflicts"].as_array().cloned().unwrap_or_default();
            let class: Vec<&str> = all.iter().filter(|c| c["field"] == "class").filter_map(|c| c["id"].as_str()).collect();
            v["next"] = if let Some(say) = replaced_by_hand(c, &all)? {
                json!(say)
            } else if class.is_empty() {
                json!("both sides changed; decide with `tdl sync resolve ADDRESS source|live`, then send again")
            } else {
                json!(format!(
                    "an operator cannot become another class. Give {} a new :id in the program; the old one is then deleted, which needs an approval",
                    class.join(", ")
                ))
            };
            return Ok(Output::Failed(v, code));
        }
        o => return Ok(o),
    };
    let mut v = json!({"ok": true, "sent": false, "changes": p["changes"], "notes": p["notes"]});
    let missing: Vec<&str> = p["approvals_missing"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !missing.is_empty() {
        v["ok"] = json!(false);
        v["approvals_missing"] = json!(missing);
        let all: Vec<String> = missing.iter().map(|a| format!("--approve '{a}'")).collect();
        v["next"] = json!(format!(
            "nothing was sent. `state:` starts an operator again, `delete:` removes something, `reset:` puts a control back to its start value, `adopt:` takes over a parameter that was made by hand, `load:` lets the code in a .tox file run in TouchDesigner: tdl send {}",
            all.join(" ")
        ));
        return Ok(Output::Failed(v, exit_code("E730")));
    }
    if dry_run {
        return Ok(Output::Json(v));
    }
    let text = |k: &str| p[k].as_str().unwrap_or_default().to_string();
    let apply =
        Cmd::Apply { change, expect_revision: text("base_revision"), expect_plan: Some(text("plan_hash")), request_id: Some(request_id()) };
    let done = step(apply).map_err(|d| {
        if d.code != "E721" {
            return d;
        }
        // The next plan knows which operators are new objects now.
        let again = Cmd::Plan { file: None, against: None, out: None, approve: vec![], decide: vec![], embody: false };
        let say = match step(again) {
            Ok(Output::Failed(v, _)) => replaced_by_hand(c, v["conflicts"].as_array().map_or(&[], Vec::as_slice)).ok().flatten(),
            _ => None,
        };
        match say {
            Some(s) => d.fix(s, None),
            None => d,
        }
    })?;
    match done {
        Output::Json(r) => v["outcome"] = r.get("outcome").or(r["receipt"].get("outcome")).cloned().unwrap_or(json!("applied")),
        o => return Ok(o),
    }
    v["sent"] = json!(p["operations"].as_array().is_some_and(|o| !o.is_empty()));
    if ["create", "delete", "rename", "wire"].iter().any(|k| p["changes"][*k] != 0)
        && let Output::Json(l) = step(Cmd::Layout { dry_run: false })?
    {
        v["layout"] = json!({"moved": l["moved"], "notes": l["notes"]});
    }
    Ok(Output::Json(v))
}

/// What to do about operators that are other objects than the confirmed ones, for example after a request that stopped in the middle.
fn replaced_by_hand(c: &Common, conflicts: &[Value]) -> Res<Option<String>> {
    let ids: BTreeSet<&str> = conflicts.iter().filter(|c| c["reason"] == "identity").filter_map(|c| c["id"].as_str()).collect();
    let x = Ctx::new(c, None)?;
    let Some(base) = Store::read_base(&x.p.session_dir())?.filter(|_| !ids.is_empty()) else { return Ok(None) };
    let session = x.live(None, None)?.session;
    let adopt = format!("tdl sync adopt --confirm-session {session}");
    if session != base.session {
        return Ok(Some(format!(
            "TouchDesigner or its bridge started again. If this is still the same network: `{adopt}`, then send again"
        )));
    }
    let (known, new): (Vec<&str>, Vec<&str>) = ids.into_iter().partition(|i| base.objects.contains_key(*i));
    let mut say = vec![];
    if !known.is_empty() {
        let list: Vec<String> = known.iter().map(|i| format!("--replaced '{i}'")).collect();
        say.push(format!("{} became new objects. To go on with them as they are now: `{adopt} {}`", known.join(", "), list.join(" ")));
    }
    if !new.is_empty() {
        say.push(format!("{} were made by a request that did not finish; delete them in TouchDesigner", new.join(", ")));
    }
    Ok(Some(say.join(". ") + ", then send again"))
}

/// Keeps the Git copy of the overrides equal to the confirmed base and drops used decisions.
fn finish(x: &Ctx, s: &Store) -> Res<()> {
    if let Some(b) = &s.base
        && s.journal.open_requests().is_empty()
    {
        x.p.save_overrides(&b.overrides)?;
        let _ = std::fs::remove_file(x.decisions_path());
    }
    Ok(())
}

fn explain(c: &Common, subject: Option<String>, field: Option<String>, at: Option<String>, file: Option<PathBuf>) -> Res<Value> {
    if let Some(m) = subject.as_deref().and_then(|s| CODES.iter().find(|c| c.0 == s)) {
        return Ok(json!({"ok": true, "code": m.0, "meaning": m.1}));
    }
    let x = Ctx::new(c, file.as_deref())?;
    let n = x.native(file.as_deref())?;
    let show = |s: &tdl::diag::Span| {
        let text = [PathBuf::from(&s.file), x.p.dir.join(&s.file)].iter().find_map(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        let (l, col) = tdl::syntax::line_col(&text, s.start);
        json!({"file": s.file, "line": l, "column": col, "start": s.start, "end": s.end, "text": text.get(s.start..s.end)})
    };
    let row = |o: &tdl::graph::Origin| {
        json!({"physical": o.physical, "field": o.field, "logical": o.logical, "passes": o.passes, "inverse": o.inverse.as_deref().unwrap_or("unresolved"),
            "source": o.spans.iter().map(show).collect::<Vec<_>>(), "calls": o.calls.iter().map(show).collect::<Vec<_>>(), "macros": o.macros.iter().map(show).collect::<Vec<_>>()})
    };
    if let Some(at) = at {
        let bad = || Diagnostic::error("E801", "--at needs FILE:LINE:COLUMN");
        let mut parts = at.rsplitn(3, ':');
        let (col, line) = (
            parts.next().and_then(|s| s.parse::<usize>().ok()).ok_or_else(bad)?,
            parts.next().and_then(|s| s.parse::<usize>().ok()).ok_or_else(bad)?,
        );
        let name = parts.next().ok_or_else(bad)?;
        let text = read_file(Path::new(name)).or_else(|_| read_file(&x.p.dir.join(name)))?;
        let off = text
            .char_indices()
            .map(|(i, _)| i)
            .find(|i| tdl::syntax::line_col(&text, *i) == (line, col))
            .ok_or_else(|| Diagnostic::error("E801", format!("{name} has no position {line}:{col}")))?;
        let hit = |s: &tdl::diag::Span| (s.file == name || Path::new(&s.file).ends_with(name)) && s.start <= off && off < s.end;
        let rows: Vec<Value> =
            n.origins.entries.iter().filter(|o| o.spans.iter().chain(&o.calls).chain(&o.macros).any(hit)).map(row).collect();
        return Ok(json!({"ok": true, "position": at, "physical": rows}));
    }
    let id = subject.ok_or_else(|| Diagnostic::error("E801", "name a logical id, a diagnostic code or --at"))?;
    let rows: Vec<Value> = n.origins.find(&id, field.as_deref()).into_iter().map(row).collect();
    let gone: Vec<_> = n.origins.eliminated.iter().filter(|e| e.0 == id).collect();
    if rows.is_empty() && gone.is_empty() {
        let near = tdl::schema::nearest(&id, n.origins.entries.iter().map(|e| e.physical.as_str()));
        return err("E201", format!("nothing is known about {id}{}", near.map_or(String::new(), |n| format!("; did you mean {n}?"))));
    }
    Ok(json!({"ok": true, "id": id, "origins": rows, "eliminated": gone}))
}

fn here(c: &Common) -> PathBuf {
    c.project.clone().unwrap_or_else(|| ".".into())
}

/// What the project has learned so far.
fn learned(path: &Path) -> Res<tdl::custom::Custom> {
    use tdl::custom::{Custom, FORMAT};
    if path.is_file() {
        return Custom::parse(&read_file(path)?);
    }
    Ok(Custom { format: FORMAT.into(), build: String::new(), classes: BTreeMap::new(), components: BTreeMap::new() })
}

/// Learns the public side of a component in a .tox file. TouchDesigner has to load it for that, so somebody has to say yes first.
fn learn_tox(c: &Common, file: &str, name: Option<String>, approve: &[String]) -> Res<Value> {
    use tdl::custom::{FORMAT2, Tox, class_name};
    use tdl::lower::{Assets, Dir, Level};
    let x = Ctx::learning(c)?;
    let place = x.p.dir.join(tdl::project::CUSTOM);
    let mut all = learned(&place)?;
    let policy = &x.p.manifest.policy;
    let rule = policy.assets.iter().find(|r| r.path == file);
    if policy.level < Level::Declared || rule.is_none() && policy.level != Level::Open {
        return err("E610", format!("the policy of the project does not permit {file:?}; see `policy` in tdl.toml"));
    }
    let data = Dir(x.p.dir.clone()).bytes(file)?;
    let data = data.ok_or_else(|| Diagnostic::error("E104", format!("{file:?} does not exist in {}", x.p.dir.display())))?;
    let sha = tdl::canon::sha256_hex(&data);
    if let Some(h) = rule.and_then(|r| r.sha256.as_ref()).filter(|h| **h != sha) {
        return Err(Diagnostic::error("E610", format!("{file:?} differs from the hash pinned in the manifest")).types(h, sha));
    }
    let known = all.components.iter().find(|k| k.1.path == file).map(|k| k.0.clone());
    let name = match name {
        Some(n) if n.ends_with("COMP") => n,
        Some(n) => n + "COMP",
        None => known.clone().unwrap_or_else(|| class_name(file)),
    };
    let taken = x.p.target.catalog.classes.contains_key(&name) && !all.components.contains_key(&name) || all.classes.contains_key(&name);
    if !tdl::graph::valid_name(&name) || x.p.target.adapters.code.runs_code(&name) || taken {
        return err(
            "E801",
            format!("{name} cannot be the name of this component, or an operator has it; choose another one with `--as NAME`"),
        );
    }
    if let Some(k) = all.components.get(&name).filter(|k| k.path != file) {
        return err("E801", format!("{name} is the component from {}; choose another name with `--as NAME`", k.path));
    }
    if let Some(k) = known.filter(|k| *k != name) {
        return err(
            "E801",
            format!(
                "{file} is {k} already. Under another name TouchDesigner would get other components; put a copy of the file under another path for that"
            ),
        );
    }
    let token = Tox::approval(file, &sha);
    if !approve.contains(&token) {
        let m =
            format!("TouchDesigner has to load {file} to describe it, and a .tox may hold code, which runs there then. Nothing was sent");
        return Err(Diagnostic::error("E731", m).fix(format!("tdl schema learn '{file}' --approve '{token}'"), None));
    }
    let mut client = x.p.connect()?;
    client.compatible(&x.p.target)?;
    client.asset(file, &data)?;
    let v = client.component(file, &sha, &token)?;
    let build = x.p.target.catalog.build.clone();
    let part = |k: &str| v[k].clone();
    let one: Tox =
        serde_json::from_value(json!({"path": file, "sha256": sha, "build": build, "class": part("class"), "inputs": part("inputs"),
        "outputs": part("outputs"), "interface": part("interface")}))
        .map_err(|e| Diagnostic::error("E701", format!("the host described {file} in an unknown way: {e}")))?;
    let old = all.components.insert(name.clone(), one.clone());
    if all.classes.is_empty() {
        all.build = build;
    }
    // Only a file that a project can open is written.
    all.format = FORMAT2.into();
    tdl::custom::check(&all, &x.p.target)?;
    write_atomic(&place, (serde_json::to_string_pretty(&all).expect("serializable") + "\n").as_bytes())?;
    let (now, was) = (&one.interface.params, old.as_ref().map(|o| &o.interface.params));
    let names =
        |f: &dyn Fn(&String) -> bool, of: &BTreeMap<String, tdl::custom::Told>| of.keys().filter(|k| f(k)).cloned().collect::<Vec<_>>();
    let mut out = json!({"ok": true, "component": name, "file": file, "sha256": sha, "class": one.class, "inputs": one.inputs, "outputs": one.outputs,
        "parameters": now.keys().collect::<Vec<_>>(), "written": place});
    if let Some(was) = was {
        out["changes"] = json!({"added": names(&|k| !was.contains_key(k), now), "removed": names(&|k| !now.contains_key(k), was),
            "another_kind": names(&|k| was.get(k).is_some_and(|w| w.ty != now[k].ty), now)});
    }
    Ok(out)
}

/// Gives the host the files that a plan loads. The host keeps them until the plan itself comes and does not run them before.
fn give_files(x: &Ctx, client: &mut tdl::client::Client, p: &tdl::plan::Plan) -> Res<()> {
    use tdl::lower::{Assets, Dir};
    let limit = |k: &str| client.info.bridge["limits"][k].as_u64().unwrap_or(u64::MAX);
    let (most, bytes, mut sum) = (limit("files"), limit("files_bytes"), 0);
    if p.loads().len() as u64 > most {
        return err(
            "E702",
            format!("the change loads {} files, the bridge takes at most {most} at once; send a smaller part first", p.loads().len()),
        );
    }
    for (path, _) in p.loads() {
        sum += Dir(x.p.dir.clone()).bytes(&path)?.map_or(0, |d| d.len() as u64);
    }
    if sum > bytes {
        return err(
            "E702",
            format!(
                "the files of this change have {} MB, the bridge takes at most {} MB at once; send a smaller part first",
                sum >> 20,
                bytes >> 20
            ),
        );
    }
    for (path, sha) in p.loads() {
        let data = Dir(x.p.dir.clone()).bytes(&path)?;
        let data = data.ok_or_else(|| Diagnostic::error("E104", format!("{path:?} does not exist, and TouchDesigner needs it now")))?;
        if tdl::canon::sha256_hex(&data) != sha {
            return Err(Diagnostic::error("E401", format!("{path:?} changed after its interface was learned"))
                .fix(format!("run `tdl schema learn {path}`, then send again"), None));
        }
        client.asset(&path, &data)?;
    }
    Ok(())
}

fn learn(c: &Common, names: Vec<String>, list: bool) -> Res<Value> {
    use tdl::custom::Learned;
    let x = Ctx::learning(c)?;
    let path = x.p.dir.join(tdl::project::CUSTOM);
    let mut client = x.p.connect()?;
    // What the project learned earlier is no reason to skip a class: the plugin may be newer now.
    let mut file = learned(&path)?;
    let builtin = |n: &str| x.p.target.catalog.classes.contains_key(n) && !file.classes.contains_key(n);
    let every = names.is_empty();
    let wanted: Vec<String> = if every {
        let v = client.classes(None)?;
        let families = v["families"].as_object().into_iter().flat_map(|f| f.values()).filter_map(Value::as_array).flatten();
        let all: BTreeSet<&str> = families.chain(v["custom_in_use"].as_array().into_iter().flatten()).filter_map(Value::as_str).collect();
        all.into_iter().filter(|n| !builtin(n)).map(String::from).collect()
    } else {
        if let Some(n) = names.iter().find(|n| builtin(n)) {
            return err("E801", format!("{n} is a built-in operator; the catalog has it already"));
        }
        names
    };
    let mut found: BTreeMap<String, Learned> = BTreeMap::new();
    let mut failed = serde_json::Map::new();
    for group in wanted.chunks(16) {
        let mut v = client.classes(Some(group))?;
        failed.extend(v["failed"].as_object().cloned().unwrap_or_default());
        let part: BTreeMap<String, Learned> =
            serde_json::from_value(v["classes"].take()).map_err(|e| Diagnostic::error("E701", format!("unusable description: {e}")))?;
        found.extend(part);
    }
    if every {
        // Built-in operators of a build that is newer than the catalog are another matter.
        found.retain(|_, k| k.custom);
    } else if let Some((_, why)) = failed.iter().next() {
        return err("E301", why.as_str().unwrap_or("the class cannot be created").to_string());
    }
    let row = |(n, k): (&String, &Learned)| json!({"class": n, "label": k.label, "family": k.family, "parameters": k.params.len(), "inputs": [k.min_inputs, k.max_inputs]});
    let rows: Vec<Value> = found.iter().map(row).collect();
    if list || found.is_empty() {
        return Ok(json!({"ok": true, "custom": rows, "failed": failed, "written": null}));
    }
    // An answer from another build than that of the catalog would describe other operators.
    client.compatible(&x.p.target)?;
    file.build = x.p.target.catalog.build.clone();
    file.classes.extend(found);
    let text = serde_json::to_string_pretty(&file).expect("serializable") + "\n";
    write_atomic(&path, text.as_bytes())?;
    Ok(json!({"ok": true, "learned": rows, "failed": failed, "written": path}))
}

fn schema(c: &Common, cmd: SchemaCmd) -> Res<Value> {
    Ok(match cmd {
        SchemaCmd::Show { .. } => unreachable!("prints text and is handled earlier"),
        SchemaCmd::Find { word, family } => {
            let t = Ctx::new(c, None)?.p.target;
            let (word, family) = (word.to_lowercase(), family.map(|f| f.to_uppercase()));
            let hit = |s: &str| s.to_lowercase().contains(&word);
            let of = t.catalog.classes.iter().filter(|(_, k)| family.as_ref().is_none_or(|f| k.family == *f));
            let (named, rest): (Vec<_>, Vec<_>) = of.partition(|(n, _)| hit(n));
            let by: BTreeMap<&String, Vec<&String>> = rest
                .iter()
                .map(|(n, k)| (*n, k.params.keys().filter(|p| hit(p)).collect::<Vec<_>>()))
                .filter(|r| !r.1.is_empty())
                .collect();
            json!({"ok": true, "classes": named.iter().map(|r| r.0).collect::<Vec<_>>(), "with_parameter": by})
        }
        SchemaCmd::List => {
            let r = tdl::project::registry(c.schemas.as_deref(), &here(c))?;
            let rows = r.keys()?.into_iter().map(|k| {
                let x = r.catalog(Some(&k))?;
                Ok(json!({"key": k, "build": x.build, "platform": x.platform, "default": k == r.default_key(), "counts": x.counts(), "fingerprint": x.fingerprint()}))
            });
            json!({"ok": true, "directory": r.dir, "catalogs": rows.collect::<Res<Vec<_>>>()?})
        }
        SchemaCmd::Learn { names, name, approve, list } => {
            let file = |n: &String| n.to_ascii_lowercase().ends_with(".tox");
            match &names[..] {
                [one] if file(one) && !list => learn_tox(c, one, name, &approve)?,
                v if v.iter().any(file) => return err("E801", "learn one .tox file at a time, without other names and without --list"),
                _ if name.is_some() || !approve.is_empty() => return err("E801", "`--as` and `--approve` belong to a .tox file"),
                _ => learn(c, names, list)?,
            }
        }
        SchemaCmd::Import { input, out } => {
            let raw = std::fs::read(&input).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", input.display())))?;
            let cat = Catalog::import(&raw)?;
            let out = if out.is_dir() { out.join(format!("td-{}.json", cat.key())) } else { out };
            write_atomic(&out, cat.to_json().as_bytes())?;
            json!({"ok": true, "key": cat.key(), "written": out, "counts": cat.counts(), "fingerprint": cat.fingerprint()})
        }
        SchemaCmd::Conflicts { all } => {
            let mut v = Ctx::new(c, None)?.p.target.conflicts(all);
            v["ok"] = json!(true);
            v
        }
        SchemaCmd::Diff { from, to } => {
            let load = |p: &Path| match p.to_string_lossy() {
                v if tdl::registry::is_path(&v) => Catalog::load(p),
                v => tdl::project::registry(c.schemas.as_deref(), &here(c))?.catalog(Some(&v)),
            };
            let d = tdl::schema::diff(&load(&from)?, &load(&to)?);
            json!({"ok": true, "diff": d})
        }
        SchemaCmd::Counts => {
            let t = load_target(c.schemas.as_deref(), &here(c), c.catalog.as_deref(), c.adapters.as_deref())?;
            json!({"ok": true, "key": t.catalog.key(), "target": t.catalog.target(), "counts": t.catalog.counts(), "fingerprint": t.catalog.fingerprint()})
        }
        SchemaCmd::Inspect { class, param, json: _ } => {
            let t = Ctx::new(c, None)?.p.target;
            let Some(k) = t.catalog.classes.get(&class) else {
                let near = tdl::schema::nearest(&class, t.catalog.classes.keys().map(String::as_str));
                return Err(Diagnostic::error(
                    "E301",
                    format!("no class {class} in {}{}", t.catalog.target(), near.map_or(String::new(), |n| format!("; did you mean {n}?"))),
                ));
            };
            let head = json!({"class": class, "target": t.catalog.target(), "capability": t.adapters.capability(&class), "contract": t.adapters.classes.get(&class),
                "live_status": t.adapters.live_status, "unknown_metadata": t.catalog.unknown_metadata});
            match param {
                Some(p) => {
                    let Some(x) = k.params.get(&p) else {
                        let near = tdl::schema::nearest(&p, k.params.keys().map(String::as_str));
                        return Err(Diagnostic::error(
                            "E302",
                            format!("{class} has no parameter {p}{}", near.map_or(String::new(), |n| format!("; did you mean {n}?"))),
                        ));
                    };
                    json!({"ok": true, "about": head, "param": p, "kind": format!("{:?}", t.kind(&class, &p)), "declared": x, "takes": t.reference(&class, &p), "findings": t.findings_of(&class, &p, x)})
                }
                None => json!({"ok": true, "about": head, "declared": k}),
            }
        }
    })
}

fn sync(c: &Common, cmd: SyncCmd) -> Res<Output> {
    let file = if let SyncCmd::Pull { file, .. } = &cmd { file.clone() } else { None };
    let x = Ctx::new(c, file.as_deref())?;
    let mut s = x.p.store()?;
    if let SyncCmd::Adopt { confirm_session, existing: true, .. } = &cmd {
        return adopt_existing(&x, &mut s, confirm_session);
    }
    let mut base: Base = s.base.clone().ok_or_else(|| Diagnostic::error("E801", "there is no confirmed base; apply a plan first"))?;
    // `flags.bypass` is the switch as a program writes it.
    let switch = |f: &str| x.p.target.flags().iter().find(|k| f.strip_prefix("flags.") == Some(&k.name)).map(|k| k.attribute.clone());
    let key = |f: &str| match switch(f) {
        Some(a) => format!("par.{}{a}", tdl::graph::FLAG),
        None if f.starts_with('@') => format!("par.{f}"),
        None if f.contains('.') || ["name", "content", "inputs"].contains(&f) => f.to_string(),
        None => format!("par.{f}"),
    };
    // Changing overrides while a write is unresolved would mix two histories.
    let settled = || {
        if s.journal.open_requests().is_empty() {
            Ok(())
        } else {
            err::<()>("E720", "a request has an unknown outcome; run `tdl recover` first")
        }
    };
    Ok(Output::Json(match cmd {
        SyncCmd::Pull { file, dry_run, against } => {
            let n = x.native(file.as_deref())?;
            let live = x.live(against.as_deref(), None)?;
            let m = tdl::sync::merge(&base, &n.graph, &live, &x.decisions(&[])?, &x.p.target)?;
            let report = json!({"ok": m.conflicts.is_empty(), "overrides": m.overrides, "conflicts": conflicts(Some(&m)), "deletes": m.deletes, "notes": m.notes, "dry_run": dry_run});
            if !m.conflicts.is_empty() {
                return Ok(Output::Failed(report, 3));
            }
            if !dry_run {
                settled()?;
                // Accepting an observation changes no field on the host. The program side must be unchanged,
                // otherwise a plan and an apply are needed first.
                let p = tdl::plan::build(&tdl::plan::Request {
                    graph: &m.graph,
                    live: &live,
                    target: &x.p.target,
                    deletes: &m.deletes,
                    approvals: &BTreeSet::new(),
                })?;
                if !p.operations.is_empty() {
                    return err(
                        "E510",
                        "the program changed as well; run `tdl plan` and `tdl apply`, which record the overrides together with the change",
                    );
                }
                let next = Base::confirm(&m.author, &m.overrides, &live, &x.p.target).learn(Some(&base), &Default::default());
                x.p.overrides(Some(&base))?;
                s.save_base(next)?;
                finish(&x, &s)?;
            }
            report
        }
        SyncCmd::Resolve { address, choice: ch } => {
            let mut d = x.decisions(&[])?;
            d.insert(address.clone(), choice(&ch)?);
            write_atomic(&x.decisions_path(), serde_json::to_string_pretty(&d).expect("serializable").as_bytes())?;
            json!({"ok": true, "address": address, "choice": ch, "note": "used by the next plan"})
        }
        SyncCmd::Pin { id, field } => {
            settled()?;
            x.p.overrides(Some(&base))?;
            let k = key(&field);
            let v = base.overrides.get(&id, &k).map(|o| o.value.clone()).or_else(|| base.confirmed.get(&id)?.get(&k).cloned());
            let v = v.ok_or_else(|| Diagnostic::error("E201", format!("{id}#{k} has no confirmed value to pin")))?;
            if v["mode"] == "opaque" || base.author.node(&id).is_none_or(|n| !base.author.fields(n).contains_key(&k)) {
                return err("E510", format!("{id}#{k} is not controlled by the program, so there is nothing to pin"));
            }
            base.overrides.set(&id, &k, v.clone(), true);
            s.save_base(base)?;
            finish(&x, &s)?;
            json!({"ok": true, "pinned": format!("{id}#{k}"), "value": v})
        }
        SyncCmd::Release { id, field } => {
            settled()?;
            x.p.overrides(Some(&base))?;
            let k = key(&field);
            if !base.overrides.release(&id, &k) {
                return err("E201", format!("{id}#{k} has no override"));
            }
            s.save_base(base)?;
            finish(&x, &s)?;
            json!({"ok": true, "released": format!("{id}#{k}"), "note": "the next plan restores the program value"})
        }
        SyncCmd::WriteBack { id, field } => {
            settled()?;
            x.p.overrides(Some(&base))?;
            let k = key(&field);
            let v = base
                .overrides
                .get(&id, &k)
                .map(|o| o.value.clone())
                .ok_or_else(|| Diagnostic::error("E201", format!("{id}#{k} has no override")))?;
            let (name, text) = x.p.source(None)?;
            let now = x.p.native(&name, &text, &x.patch)?;
            let place = |f: &str| if f == name { PathBuf::from(f) } else { x.p.dir.join(f) };
            let e = tdl::writeback::write_back(
                &now,
                &id,
                &k,
                &v,
                |f| read_file(&place(f)),
                |f, t| {
                    // The value is about to live in the source alone. If its operator then disappears, the write is refused.
                    let mut after = base.clone();
                    after.overrides.release(&id, &k);
                    let o = tdl::sync::optimizer_options(x.p.manifest.optimization.level, None, Some(&after), &Decisions::new());
                    if f == name {
                        return x.p.native_job(&x.p.job(&name, t, &x.patch), &o);
                    }
                    let swap = Swap { inner: &x.p.roots, file: f, text: t };
                    let mut job = x.p.job(&name, &text, &x.patch);
                    job.sources = &swap;
                    x.p.native_job(&job, &o)
                },
            )?;
            write_atomic(&place(&e.file), e.text.as_bytes())?;
            // The program now states the confirmed value itself.
            if let Some(n) = base.author.nodes.iter_mut().find(|n| n.id == id) {
                n.params.insert(k.trim_start_matches("par.").into(), tdl::graph::Driver::from_logical(&v));
            }
            base.overrides.release(&id, &k);
            s.save_base(base)?;
            finish(&x, &s)?;
            json!({"ok": true, "file": e.file, "before": e.before, "after": e.after})
        }
        SyncCmd::Adopt { confirm_session, replaced, .. } => {
            settled()?;
            let live = x.live(None, None)?;
            if live.session != confirm_session {
                return err("E712", format!("the host session is {}, not {confirm_session}", live.session));
            }
            tdl::plan::compatible_host(&live.build, live.platform.as_deref(), &x.p.target)?;
            let next = base.rebind_accepting(&live, &replaced.into_iter().collect())?;
            s.save_base(next)?;
            json!({"ok": true, "session": live.session, "note": "values changed in the meantime still show up as manual edits"})
        }
    }))
}

/// First base for a network that a person marked on the host. Nothing is written there, so the program has to
/// describe every marked operator exactly as it is.
fn adopt_existing(x: &Ctx, s: &mut Store, session: &str) -> Res<Output> {
    if s.base.is_some() {
        return err("E801", "there is a confirmed base already; `tdl sync adopt` without --existing carries it over");
    }
    if !s.journal.open_requests().is_empty() {
        return err("E720", "a request has an unknown outcome; run `tdl recover` first");
    }
    let n = x.native(None)?;
    let live = x.live(None, None)?;
    if live.session != session {
        return err("E712", format!("the host session is {}, not {session}", live.session));
    }
    if live.synthetic_identity || !live.complete {
        return err("E702", "adoption needs a complete snapshot with real identities");
    }
    let initial = x.p.overrides(None)?;
    let author = tdl::sync::steady(&n.graph, None, &live);
    let mut graph = initial.apply(&author);
    graph.nodes.iter_mut().for_each(|n| n.params.retain(|k, _| !x.p.target.is_personal(k)));
    let extra: Vec<&String> =
        live.objects.iter().filter_map(|o| o.logical_id.as_ref()).filter(|i| live.by_id(i).is_some() && graph.node(i).is_none()).collect();
    if !extra.is_empty() {
        return err("E731", format!("marked on the host, but not part of the program: {extra:?}"));
    }
    let none = BTreeSet::new();
    let p = tdl::plan::build(&tdl::plan::Request { graph: &graph, live: &live, target: &x.p.target, deletes: &none, approvals: &none })?;
    if !p.operations.is_empty() {
        let note = "the program does not describe the network yet; edit it until this list is empty, nothing was adopted";
        return Ok(Output::Failed(json!({"ok": false, "differences": p.operations, "note": note}), 3));
    }
    s.save_base(Base::confirm(&author, &initial, &live, &x.p.target))?;
    finish(x, s)?;
    Ok(Output::Json(json!({"ok": true, "session": live.session, "adopted": graph.nodes.iter().map(|n| &n.id).collect::<Vec<_>>()})))
}

/// Module sources with one file replaced.
struct Swap<'a> {
    inner: &'a dyn tdl::expand::Sources,
    file: &'a str,
    text: &'a str,
}

impl tdl::expand::Sources for Swap<'_> {
    fn module(&self, name: &str) -> Option<(String, String)> {
        let (f, t) = self.inner.module(name)?;
        Some(if f == self.file { (f, self.text.to_string()) } else { (f, t) })
    }
}

/// Suites are `tests/suites/NAME.json`: a list of cases with a file and an expectation.
fn test(c: &Common, suite: &str) -> Res<Output> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Case {
        name: String,
        file: PathBuf,
        #[serde(default)]
        patch: Option<String>,
        /// Expected diagnostic code.
        #[serde(default)]
        code: Option<String>,
        /// Fingerprint of the native graph.
        #[serde(default)]
        fingerprint: Option<String>,
        /// Frames with inputs and expected outputs.
        #[serde(default)]
        trace: Vec<Step>,
        #[serde(default = "fps")]
        fps: f64,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Step {
        #[serde(default)]
        inputs: Value,
        outputs: BTreeMap<String, Value>,
    }
    fn fps() -> f64 {
        60.0
    }
    let x = Ctx::new(c, None)?;
    if !suite.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return err("E801", "a suite name is a plain word");
    }
    let path = x.p.dir.join("tests/suites").join(format!("{suite}.json"));
    let cases: Vec<Case> =
        serde_json::from_str(&read_file(&path)?).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", path.display())))?;
    let mut rows = vec![];
    for k in &cases {
        let run = || -> Res<()> {
            let (name, text) = x.p.source(Some(&x.p.dir.join(&k.file)))?;
            let n = x.p.native(&name, &text, k.patch.as_deref().unwrap_or(&x.patch))?;
            if let Some(f) = &k.fingerprint
                && *f != n.graph.fingerprint()
            {
                return Err(Diagnostic::error("E461", "the native graph changed").types(f, n.graph.fingerprint()));
            }
            let mut s = tdl::sim::Sim::new(&n.logical.program, &x.p.target)?;
            for (i, t) in k.trace.iter().enumerate() {
                let f = s.step(&tdl::repl::inputs(&n.logical.program, &t.inputs)?, None, 1.0 / k.fps)?;
                for (o, want) in &t.outputs {
                    let got = f.output(o).map_or(Value::Null, |v| v.json());
                    let near = matches!((got.as_f64(), want.as_f64()), (Some(a), Some(b)) if (a - b).abs() <= 1e-6);
                    if !near && got != *want {
                        return Err(Diagnostic::error("E461", format!("frame {i}, output {o}")).types(want, got));
                    }
                }
            }
            Ok(())
        };
        let got = run();
        let ok = match (&got, &k.code) {
            (Ok(()), None) => true,
            (Err(d), Some(c)) => d.code == *c,
            _ => false,
        };
        rows.push(json!({"name": k.name, "passed": ok, "diagnostic": got.err()}));
    }
    let failed = rows.iter().filter(|r| r["passed"] == false).count();
    let v = json!({"ok": failed == 0, "suite": suite, "passed": rows.len() - failed, "failed": failed, "cases": rows});
    Ok(if failed == 0 && !rows.is_empty() { Output::Json(v) } else { Output::Failed(v, 1) })
}

fn repl(c: &Common, offline: bool) -> Res<Output> {
    let x = Ctx::new(c, None)?;
    let mut r = tdl::repl::Repl::new(&x.p);
    r.offline = offline;
    let tty = std::io::stdin().is_terminal();
    let prompt = |s: &str| {
        if tty {
            eprint!("{s}");
        }
    };
    let (mut pending, mut failed) = (String::new(), false);
    prompt("tdl> ");
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|e| Diagnostic::error("E801", e.to_string()))?;
        pending += &line;
        pending.push('\n');
        if !pending.trim_start().starts_with(':') && !tdl::repl::complete(&pending) {
            prompt("...> ");
            continue;
        }
        let text = std::mem::take(&mut pending);
        if !text.trim().is_empty() {
            let v = match r.input(&text) {
                Ok(v) => json!({"ok": true, "result": v}),
                Err(d) => {
                    failed = true;
                    if tty {
                        eprintln!("{}", human(&d));
                    }
                    json!({"ok": false, "diagnostics": [d]})
                }
            };
            match tdl::repl::brief(&v["result"]).filter(|_| tty) {
                Some(s) => emit(&format!("{s}\n")),
                None if tty && v["ok"] == false => {}
                // One line per input keeps scripted sessions easy to read by machine.
                None => emit(&format!("{v}\n")),
            }
        }
        if r.done {
            break;
        }
        prompt("tdl> ");
    }
    if !pending.trim().is_empty() {
        failed = true;
        emit(&format!("{}\n", json!({"ok": false, "diagnostics": [Diagnostic::error("E102", "the input ended inside a form")]})));
    }
    Ok(if failed && !tty {
        Output::Failed(json!({"ok": false, "note": "at least one input failed"}), 1)
    } else {
        Output::Raw(String::new())
    })
}

fn mock(c: &Common, state: PathBuf, cmd: MockCmd) -> Res<Value> {
    let x = Ctx::new(c, None)?;
    let state = if state.is_absolute() { state } else { x.p.dir.join(state) };
    let t = Rc::new(x.p.target.clone());
    if let MockCmd::Init = cmd {
        if state.exists() {
            return err("E801", format!("{} already exists", state.display()));
        }
        let h = Host::new(&x.p.info().root, &x.p.manifest.project.id, &t.catalog.build, t.clone()).persist_to(state.clone());
        h.save()?;
        return Ok(json!({"ok": true, "modeled": true, "state": state}));
    }
    let mut h = Host::open(state, t)?;
    match cmd {
        MockCmd::Init => {}
        MockCmd::Serve { http: None } => {
            h.serve_stdio()?;
            // Standard output belongs to the protocol.
            std::process::exit(0);
        }
        MockCmd::Serve { http: Some(a) } => {
            let l = std::net::TcpListener::bind(&a).map_err(|e| Diagnostic::error("E801", format!("{a}: {e}")))?;
            let at = l.local_addr().map_err(|e| Diagnostic::error("E801", e.to_string()))?;
            if !at.ip().is_loopback() {
                return err("E801", "the simulated host listens on loopback addresses only");
            }
            eprintln!("listening on http://{at}/mcp");
            h.serve_http(&l, false, None)?;
        }
        MockCmd::Edit { object, param, value } => {
            let v = serde_json::from_str(&value).unwrap_or(Value::String(value));
            h.edit(&object, &param, v)?;
        }
        MockCmd::Substitute { object } => h.substitute(&object)?,
        MockCmd::Restart { forget_receipts } => h.restart(forget_receipts),
        MockCmd::Fault { fault } => {
            let f: Fault = serde_json::from_str(&fault).map_err(|e| Diagnostic::error("E801", format!("unknown fault: {e}")))?;
            h.state.faults.push_back(f);
        }
        MockCmd::Show => {}
    }
    h.save()?;
    Ok(json!({"ok": true, "modeled": true, "state": h.state}))
}

fn cook(c: &Common, command: CookCmd) -> Res<Output> {
    use tdl::cook::{analyze, contract, scenario, simulate};
    let contracts = |x: &Ctx, name: &Path| -> Res<contract::Contracts> {
        let text = name.to_string_lossy();
        let path = if tdl::registry::is_path(&text) { name.to_path_buf() } else { x.p.registry()?.cook(&text)? };
        contract::Contracts::load(&path)
    };
    let scene = |a: &CookArgs, frames: u64| -> Res<scenario::Scenario> {
        let mut s = match &a.scenario {
            Some(p) => scenario::Scenario::parse(&read_file(p)?)?,
            None => scenario::Scenario { frames, ..Default::default() },
        };
        s.frames = a.frames.unwrap_or(s.frames);
        s.fps = a.fps.unwrap_or(s.fps);
        s.roots.extend(a.root.iter().cloned());
        s.viewers.extend(a.viewer.iter().cloned());
        for i in &a.input {
            let arrival = match i.rsplit_once('=') {
                Some((id, "live")) => (id, scenario::Arrival::Live),
                Some((id, "still")) => (id, scenario::Arrival::Still),
                _ => return err("E801", format!("write --input ID=live or --input ID=still, not `{i}`")),
            };
            s.inputs.insert(arrival.0.into(), arrival.1);
        }
        s.outputs &= !a.no_outputs;
        s.check()?;
        Ok(s)
    };
    let trust = |a: &CookArgs| if a.trust == Trust::Inferred { contract::Level::Inferred } else { contract::Level::Documented };
    let is_graph = |f: &Option<PathBuf>| f.as_ref().is_some_and(|f| f.extension().is_some_and(|e| e == "json"));
    let graph = |x: &Ctx, f: &Option<PathBuf>| -> Res<tdl::graph::Graph> {
        match f {
            Some(p) if is_graph(f) => {
                let g: tdl::graph::Graph =
                    serde_json::from_str(&read_file(p)?).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", p.display())))?;
                if g.format != tdl::graph::FORMAT {
                    return err("E801", format!("{} is not a native graph", p.display()));
                }
                Ok(g)
            }
            // The operators at the borders of components pass on what they get, so the model reads the real sources.
            f => Ok(x.native(f.as_deref())?.graph.direct()),
        }
    };
    let context = |f: &Option<PathBuf>| Ctx::new(c, f.as_deref().filter(|_| !is_graph(f)));
    Ok(Output::Json(match command {
        CookCmd::Coverage { contracts: name } => {
            let x = Ctx::new(c, None)?;
            let k = contracts(&x, &name)?;
            let v = k.coverage(&x.p.target.catalog);
            json!({"ok": true, "contracts": k.name, "revision": k.revision, "contract_builds": k.builds, "catalog": x.p.target.catalog.key(), "coverage": v})
        }
        CookCmd::Analyze { args } => {
            let x = context(&args.file)?;
            let (k, g, s) = (contracts(&x, &args.contracts)?, graph(&x, &args.file)?, scene(&args, 60)?);
            let r = simulate::run(&g, &x.p.target, &k, &s, trust(&args))?;
            let strict = simulate::run(&g, &x.p.target, &k, &s, contract::Level::Documented)?;
            let mut v = analyze::report(&r, Some(&strict), &k, &g);
            v["ok"] = json!(true);
            v
        }
        CookCmd::Simulate { args, fixture } => {
            let x = context(&args.file)?;
            let (k, g, s) = (contracts(&x, &args.contracts)?, graph(&x, &args.file)?, scene(&args, 60)?);
            let start = std::time::Instant::now();
            let r = simulate::run(&g, &x.p.target, &k, &s, trust(&args))?;
            let ms = start.elapsed().as_secs_f64() * 1e3;
            if let Some(p) = &fixture {
                let name = p.file_stem().unwrap_or_default().to_string_lossy();
                write_atomic(p, (serde_json::to_string_pretty(&r.fixture(&name, &k, &g)).expect("serializable") + "\n").as_bytes())?;
            }
            json!({"ok": true, "model": analyze::model(&r, &k, &g.build), "scenario": r.scenario, "summary": analyze::summary(&r),
                "operators": analyze::rows(&r), "fixture": fixture, "simulation_ms": ms})
        }
        CookCmd::Explain { operator, args } => {
            let x = context(&args.file)?;
            let (k, g, s) = (contracts(&x, &args.contracts)?, graph(&x, &args.file)?, scene(&args, 60)?);
            let r = simulate::run(&g, &x.p.target, &k, &s, trust(&args))?;
            let Some(mut v) = analyze::explain(&r, &operator, &k, &g) else {
                let near = tdl::schema::nearest(&operator, g.nodes.iter().map(|n| n.id.as_str()));
                let hint = near.map_or(String::new(), |n| format!("; did you mean {n}?"));
                return err("E801", format!("the graph has no operator {operator}{hint}"));
            };
            v["ok"] = json!(true);
            v
        }
        CookCmd::Compare { args, opt_levels } => {
            if is_graph(&args.file) {
                return err("E801", "a comparison compiles the program, so it needs a source file and not a native graph");
            }
            let mut runs = vec![];
            let s = scene(&args, 60)?;
            let mut model = Value::Null;
            for l in &opt_levels {
                let level: OptLevel = l
                    .parse()
                    .or_else(|_| format!("O{l}").parse())
                    .map_err(|_| Diagnostic::error("E801", format!("`{l}` is not an optimization level")))?;
                let mut x = context(&args.file)?;
                x.p.manifest.optimization.level = level;
                let (k, g) = (contracts(&x, &args.contracts)?, graph(&x, &args.file)?);
                let mut own = s.clone();
                // An optimized build can lack an operator that the scenario looks at.
                own.viewers.retain(|v| g.node(v).is_some());
                let r = simulate::run(&g, &x.p.target, &k, &own, trust(&args))?;
                model = analyze::model(&r, &k, &g.build);
                runs.push((format!("O{}", l.trim_start_matches(['O', 'o'])), r));
            }
            let [a, b] = &runs[..] else { return err("E801", "name two levels, for example --opt-levels 0,1") };
            json!({"ok": true, "model": model, "scenario": s, "comparison": analyze::compare((&a.0, &a.1), (&b.0, &b.1))})
        }
    }))
}
