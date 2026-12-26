//! Type checking, elaboration and the compile pipeline.
#![allow(clippy::result_large_err)]
pub mod builtins;
pub mod check;
pub mod compiler;
mod component;
pub mod controls;
pub mod elab;
pub mod expression;
pub mod native;
