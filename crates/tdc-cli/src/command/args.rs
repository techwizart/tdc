//! The command line: options that every command takes, and the list of commands.
use super::arrange::ArrangeArgs;
use super::compile::{BuildArgs, ExplainArgs};
use super::cook::CookCmd;
use super::host::{ImportArgs, ObserveArgs};
use super::mock::MockCmd;
use super::plan::PlanArgs;
use super::schema::SchemaCmd;
use super::send::ApplyArgs;
use super::simulate::SimArgs;
use super::sync::SyncCmd;
use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;
use tdl::optimizer::OptLevel;

#[derive(Parser)]
#[command(name = "tdl", version, about = "Typed Lisp for TouchDesigner: offline compiler, planner and simulator")]
pub(crate) struct Cli {
    #[command(flatten)]
    pub(crate) common: Common,
    #[command(subcommand)]
    pub(super) command: Cmd,
}

#[derive(Args, Clone)]
pub(crate) struct Common {
    /// Directory that holds tdl.toml. Default: the nearest parent directory that has one
    #[arg(long, global = true)]
    pub(super) project: Option<PathBuf>,
    /// Target section of tdl.toml
    #[arg(long, global = true)]
    pub(super) target: Option<String>,
    /// Directory with catalogs and adapter files
    #[arg(long, global = true)]
    pub(super) schemas: Option<PathBuf>,
    /// Catalog key or file to use instead of the configured one
    #[arg(long, global = true)]
    pub(super) catalog: Option<PathBuf>,
    /// Adapter name or file to use instead of the configured one
    #[arg(long, global = true)]
    pub(super) adapters: Option<PathBuf>,
    /// Patch to compile
    #[arg(long, global = true)]
    pub(super) patch: Option<String>,
    /// Optimization level O0 or O1. Default: `[optimization] level` of tdl.toml, or O0
    #[arg(long, global = true)]
    pub(super) opt_level: Option<OptLevel>,
    #[arg(long, global = true, value_enum, default_value = "json")]
    pub(crate) format: Format,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
pub(crate) enum Format {
    Json,
    Text,
}

#[derive(Subcommand)]
pub(super) enum Cmd {
    /// Make a project directory with a first program, and `AGENTS.md` and a skill for coding agents. In an existing project: bring the skill up to date.
    /// With `--catalog KEY` the project gets its own copy of these declarations
    New {
        dir: PathBuf,
        /// Address that the bridge printed. Not needed in an existing project
        url: Option<String>,
    },
    /// Type-check a program and list what stays unresolved
    Check { file: Option<PathBuf> },
    /// Compile to a native graph or a document. Never connects to a host
    Build(BuildArgs),
    /// Trace a node or field to its source, a source position to nodes, or explain a diagnostic code or a word of the language, such as `component`, `slider` or `:under`
    Explain(ExplainArgs),
    /// Evaluate the CPU reference model
    Sim(SimArgs),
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
        /// Operator that people made and that the program is to take over, with everything in it, or '*'. Repeat for more
        #[arg(long)]
        adopt: Vec<String>,
    },
    /// Turn a snapshot or a TDXN document into low-level source and an overlay
    Import(ImportArgs),
    /// Plan the difference between the program and an observation
    Plan(PlanArgs),
    /// Apply a change file at most once and confirm it by reading back
    Apply(ApplyArgs),
    /// Plan, apply and sort in one step. Sends nothing if an approval or a decision is missing, and says which
    ///
    /// Approvals begin with what they permit: `delete:` removes something, `state:` starts an operator again, `reset:` puts a control back to its
    /// start value, `adopt:` takes over what a person made, `load:` lets the code in a file run in TouchDesigner. They may cost work that somebody
    /// did by hand, so ask that person first.
    Send {
        /// Approval that an earlier `send` asked for, for example state:main/lag1. Repeat for more
        #[arg(long)]
        approve: Vec<String>,
        /// Take over an operator that people made and that the program describes, with everything in it, or '*'. Repeat for more
        #[arg(long)]
        adopt: Vec<String>,
        /// Only say what would change
        #[arg(long)]
        dry_run: bool,
    },
    /// Press a pulse that the program declares with `(pulse)`, once
    Pulse {
        /// Logical id or name of the operator, such as main/timer1
        operator: String,
        /// The parameter, such as start
        param: String,
        /// Ask again for an earlier request whose answer was lost. It is never pressed twice
        #[arg(long)]
        request_id: Option<String>,
    },
    /// Ask the host about every operator: errors, warnings, images without a source, and what moves. Takes a few seconds and cooks the operators
    ///
    /// `ok` is true if there are no errors and warnings and the network is the program. `network_is_the_program` is true with values that a person
    /// changed, which `tdl plan` lists under `overrides`; it is false while something is still to be sent, in conflict or deleted by hand. Whether the result looks
    /// right, reacts to people or runs fast enough, nobody can tell from this.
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
    /// Errors, cook facts and samples of a few operators
    ///
    /// `tdl observe .` or the name of a component shows where its controls stand now. A short event can fall between two samples. Forced cooks and
    /// the times of single operators do not say how many frames per second the project reaches.
    Observe(ObserveArgs),
    /// Sort the operators of the project in the network editor and write notes from the comments of the source
    Layout {
        /// Only print the positions and notes
        #[arg(long)]
        dry_run: bool,
    },
    /// Arrange any network in TouchDesigner from left to right, also one that was made by hand. Needs no TDL source and changes nothing but places
    ///
    /// Shows how much better the network could be read, and with `--pictures` how it would look. `--apply` moves the operators and writes a file for
    /// the way back. Annotations keep what stands in them. Components that follow a master or are private stay as they are.
    Arrange(ArrangeArgs),
    /// Simulated host for tests and demonstrations
    Mock {
        #[arg(long, default_value = ".tdl/mock.json")]
        state: PathBuf,
        #[command(subcommand)]
        command: MockCmd,
    },
}
