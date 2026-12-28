//! All tests that need several crates or the program itself, as one program: one link, and one catalog loaded for everybody.
//! `cargo test --test suite sync::` runs one module. A new file belongs in this list, or it does not run.
//! Not named `main.rs`: beside a file of that name proptest does not find `NAME.proptest-regressions`.
mod common;

mod acceptance;
mod agree;
mod audit;
mod bridge;
mod cli;
mod components;
mod connections;
mod cook;
mod decisions;
mod drivers;
mod extract;
mod foreign;
mod guides;
mod handmade;
mod histories;
mod identity;
mod instances;
mod interfaces;
mod inventory;
mod language;
mod learned;
mod limits;
mod lsp;
mod macros;
mod menus;
mod mixed;
mod optimizer;
mod panel;
mod pipeline;
mod platforms;
mod protocol;
mod resolve;
mod review;
mod roundtrip;
mod schema;
mod semantics;
mod sharing;
mod sync;
mod tdxn;
mod temporal;
mod tox;
mod upgrade;
mod workloads;
