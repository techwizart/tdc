//! Bounded proofs K1-K10 over `crates/tdc-ir/src/kernel`, compiled from the production files.
//! The negative-control runner copies this crate and the kernel to a temporary tree and mutates the copy.
#[path = "../../../crates/tdc-ir/src/kernel/mod.rs"]
pub mod kernel;

#[cfg(kani)]
mod k1_slice;
#[cfg(kani)]
mod k2_edits;
#[cfg(kani)]
mod k3_merge;
#[cfg(kani)]
mod k4_authz;
#[cfg(kani)]
mod k5_journal;
#[cfg(kani)]
mod k6_temporal;
#[cfg(kani)]
mod k7_identity;
#[cfg(kani)]
mod k8_fuse;
#[cfg(kani)]
mod k9_cook;
#[cfg(kani)]
mod k10_own;
#[cfg(test)]
mod regressions;
