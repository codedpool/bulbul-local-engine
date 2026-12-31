// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! The Bulbul engine program. The app starts it and talks protocol 2 over its
//! stdin and stdout; logs go to stderr. It ends when the app closes the pipe.

mod output;
mod serve;
mod live;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use bulbul_engine_protocol::PROTOCOL_VERSION;

const USAGE: &str = "usage: bulbul-engine --data-dir <folder> | --version";

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let mut data_dir: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--version") => {
                println!("bulbul-engine {} protocol {PROTOCOL_VERSION}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            Some("--data-dir") => data_dir = args.next().map(PathBuf::from),
            _ => {
                eprintln!("{USAGE}");
                return ExitCode::FAILURE;
            }
        }
    }
    let Some(data_dir) = data_dir else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };

    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_time().enable_io().build() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("bulbul-engine: couldn't start: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(serve::run(&data_dir));
    // Dropping the tasks ends the backends they hold.
    runtime.shutdown_timeout(Duration::from_secs(2));
    match result {
        Ok(writer) => {
            writer.close();
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("bulbul-engine: {e}");
            ExitCode::FAILURE
        }
    }
}
