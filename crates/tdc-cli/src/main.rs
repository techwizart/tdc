//! Command line interface. Results are JSON on standard output, logs go to standard error.
mod command;

use clap::Parser;
use command::args::{Cli, Format};
use command::output::{Output, emit, exit_code, human, show};
use command::run;
use serde_json::json;

fn main() -> std::process::ExitCode {
    // Deeply nested sources recurse deeply. The main thread has a small fixed stack.
    let run = std::thread::Builder::new().stack_size(512 << 20).spawn(real_main).expect("thread");
    std::process::ExitCode::from(run.join().unwrap_or(101))
}

fn real_main() -> u8 {
    let cli = match Cli::try_parse() {
        Ok(c) => c,
        Err(e) => {
            let _ = e.print();
            return if e.use_stderr() { 2 } else { 0 };
        }
    };
    let format = cli.common.format;
    match run(cli) {
        Ok(Output::Raw(t)) => {
            emit(&t);
            0
        }
        Ok(Output::Json(v)) => {
            show(&v, format);
            0
        }
        Ok(Output::Failed(v, code)) => {
            show(&v, format);
            code
        }
        Err(d) => {
            if format == Format::Text {
                eprintln!("{}", human(&d));
            } else {
                show(&json!({"ok": false, "diagnostics": [d]}), format);
            }
            exit_code(&d.code)
        }
    }
}
