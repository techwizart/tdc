//! The commands of `tdl`. Each module holds the options and the work of the commands on one subject.
pub(crate) mod args;
mod arrange;
mod compile;
mod context;
mod cook;
mod enrich;
mod generate;
mod host;
mod learn;
mod mock;
pub(crate) mod output;
mod plan;
mod repl;
mod schema;
mod send;
mod series;
mod simulate;
mod sync;
mod trial;
mod upgrade;

use args::{Cli, Cmd};
use output::Output;
use tdl::diag::Res;

pub(crate) fn run(cli: Cli) -> Res<Output> {
    let c = &cli.common;
    match cli.command {
        Cmd::New { dir, url } => {
            let key = c.catalog.as_ref().map(|p| p.to_string_lossy());
            tdl::create::create(&dir, url.as_deref(), c.schemas.as_deref(), key.as_deref()).map(Output::Json)
        }
        Cmd::Check { file } => compile::check(c, file.as_deref()),
        Cmd::Build(a) => compile::build(c, a),
        Cmd::Explain(a) => compile::explain(c, a),
        Cmd::Sim(a) => simulate::sim(c, a),
        Cmd::Cook { command } => cook::cook(c, command),
        Cmd::Schema { command } => schema::schema(c, command),
        Cmd::Snapshot { out, adopt } => host::snapshot(c, out, &adopt),
        Cmd::Import(a) => host::import(c, a),
        Cmd::Plan(a) => plan::plan(c, a),
        Cmd::Apply(a) => send::apply(c, a),
        Cmd::Send { approve, adopt, dry_run } => send::send(c, approve, adopt, dry_run),
        Cmd::Pulse { operator, param, request_id } => send::pulse(c, &operator, &param, request_id),
        Cmd::Verify { outputs } => host::verify(c, &outputs),
        Cmd::Status => sync::status(c),
        Cmd::Recover { dismiss, reason } => sync::recover(c, dismiss, reason),
        Cmd::Sync { command } => sync::sync(c, command),
        Cmd::Lock => compile::lock(c),
        Cmd::Test { suite } => simulate::test(c, &suite),
        Cmd::Repl { offline } => repl::repl(c, offline),
        Cmd::Lsp => {
            tdl::lsp::serve();
            // A connection to TouchDesigner may still be waiting in its thread.
            std::process::exit(0);
        }
        Cmd::Mock { state, command } => mock::mock(c, state, command),
        Cmd::Doctor => host::doctor(c),
        Cmd::Arrange(a) => arrange::arrange(c, a),
        Cmd::Layout { dry_run } => send::layout(c, dry_run, false),
        Cmd::Observe(a) => host::observe(c, a),
    }
}
