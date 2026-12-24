//! Small, dependency-free decision core shared by the CLI, Kani and Verus.
//!
//! Everything here works on interned integers. Callers map strings to integers with
//! `crate::canon::Interner`; that mapping is an (unverified, tested) adapter.
//! `verus --crate-type=lib crates/tdc-ir/src/kernel/mod.rs` verifies these exact files.
#![allow(clippy::all)]
#![allow(unused_imports, unused_parens, unused_braces, dead_code)]

pub mod authz;
pub mod cook;
pub mod edits;
pub mod fuse;
pub mod identity;
pub mod journal;
pub mod live;
pub mod merge;
pub mod own;
pub mod rank;
pub mod share;
pub mod slice;
