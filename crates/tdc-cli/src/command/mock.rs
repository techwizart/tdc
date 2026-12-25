//! `tdl mock`: the simulated host.
use super::args::Common;
use super::context::Ctx;
use super::output::Output;
use clap::Subcommand;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::rc::Rc;
use tdl::diag::{Diagnostic, Res, err};
use tdl::mock::{Fault, Host};

#[derive(Subcommand)]
pub(super) enum MockCmd {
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

pub(super) fn mock(c: &Common, state: PathBuf, cmd: MockCmd) -> Res<Output> {
    let x = Ctx::new(c, None)?;
    let state = if state.is_absolute() { state } else { x.p.dir.join(state) };
    let t = Rc::new(x.p.target.clone());
    if let MockCmd::Init = cmd {
        if state.exists() {
            return err("E801", format!("{} already exists", state.display()));
        }
        let h = Host::new(&x.p.info().root, &x.p.manifest.project.id, &t.catalog.build, t.clone()).persist_to(state.clone());
        h.save()?;
        return Ok(Output::Json(json!({"ok": true, "modeled": true, "state": state})));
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
    Ok(Output::Json(json!({"ok": true, "modeled": true, "state": h.state})))
}
