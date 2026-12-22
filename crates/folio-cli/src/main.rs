mod commands;

use clap::error::ErrorKind;
use clap::Parser;
use commands::{format_json_error, Cli};
use std::process::ExitCode;

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => {
            if matches!(err.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion) {
                let _ = err.print();
                return ExitCode::SUCCESS;
            }
            let wants_json = std::env::args_os().any(|arg| arg == "--json");
            if wants_json {
                println!(
                    "{}",
                    format_json_error("invalid_args", err.to_string().trim())
                );
            } else {
                let _ = err.print();
            }
            return ExitCode::from(2);
        }
    };

    let wants_json = cli.command.wants_json();
    match commands::run(cli.command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            if wants_json {
                println!("{}", format_json_error(err.code, &err.message));
            } else {
                eprintln!("Error: {}", err.message);
            }
            ExitCode::FAILURE
        }
    }
}
