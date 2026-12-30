//! Typed Lisp for TouchDesigner. One import path for all crates of the workspace.
#![allow(clippy::result_large_err)]
pub use tdc_backend::{lower, snapshot};
pub use tdc_compiler::{builtins, check, compiler, elab, expression, native};
pub use tdc_cook as cook;
pub use tdc_ir::{contracts, graph, ir, kernel, validate};
pub use tdc_optimizer as optimizer;
pub use tdc_schema::{canon, controls, custom, learned, learning, registry, resolve, rules, schema};
pub use tdc_simulator::{native as native_sim, sim};
pub use tdc_sync::{client, files, import, journal, mcp, mock, plan, sync, tdxn, writeback};
pub use tdc_syntax::{diag, expand, syntax};
pub use tdc_types::{scalar, types};

pub mod create;
pub mod extract;
pub mod hosts;
pub mod layout;
pub mod lsp;
pub mod networks;
pub mod project;
pub mod readiness;
pub mod repl;
pub mod show;
pub mod verify;
