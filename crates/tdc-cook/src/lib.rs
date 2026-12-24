//! When operators cook, without running them. Scheduling only: no values (except where `values` can follow them) and
//! no cost.
//!
//! A cook needs a request and a reason. Requests run against the dependencies, reasons run along them. Where the
//! contracts leave a fact open the answer is a range, and the range covers every way in which the fact can turn out.
//! All of this describes the model. It is not evidence about TouchDesigner.
#![allow(clippy::result_large_err)]
pub mod analyze;
pub mod contract;
pub mod network;
pub mod scenario;
pub mod simulate;
pub mod values;

pub use tdc_ir::kernel::cook::Tri;
