//! Type checking, elaboration and the compile pipeline.
#![allow(clippy::result_large_err)]
pub mod builtins;
pub mod check;
pub mod compiler;
pub mod elab;
pub mod foreign;
pub mod native;
