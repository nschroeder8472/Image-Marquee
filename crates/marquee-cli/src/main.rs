//! The `marquee` binary — the presentation layer, and the trust boundary.
//!
//! Composes the native port implementations, calls the pipeline, and turns
//! diagnostics into exit codes. Holds no logic the WASM driver lacks (§4.1):
//! everything here is argument parsing, filesystem access, and reporting.
//!
//! Layer 4 of the implementation plan, and the last of Phase 1.

mod cli;
#[cfg(test)]
mod end_to_end;
mod fonts;
mod mcp;
mod fs;
mod paths;
mod pipeline;
mod report;
mod serve;
mod verbs;

use std::process::ExitCode;

use clap::Parser;

use crate::cli::{Cli, Command};
use crate::pipeline::Session;
use crate::report::Exit;

fn main() -> ExitCode {
    let cli = Cli::parse();

    let root = match cli.project.clone().map(Ok).unwrap_or_else(std::env::current_dir) {
        Ok(root) => root,
        Err(error) => {
            eprintln!("error: the working directory is not readable: {error}");
            return Exit::Failed.into();
        }
    };
    if !root.is_dir() {
        eprintln!("error: {} is not a directory", root.display());
        return Exit::Failed.into();
    }

    let session = Session::open(&root);
    let exit = match &cli.command {
        Command::Render(args) => verbs::render::run(&session, args),
        Command::Validate(args) => verbs::validate::run(&session, args),
        Command::Serve(args) => verbs::host::run(&root, args),
        Command::Init(args) => verbs::scaffold::init(&session, args.directory.as_deref()),
        Command::Devices => verbs::scaffold::devices(&session.catalog),
        Command::Fonts { command } => verbs::scaffold::fonts(&session, command),
        Command::Mcp => mcp::stdio::run(session),
    };

    exit.into()
}
