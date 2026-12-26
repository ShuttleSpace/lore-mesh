use std::env;
use std::process::ExitCode;

use lo_api::{exit_code_for_error, redact_secrets, ApiError, ErrorCategory};

use crate::cli::support::{envelope, parse_args};

mod cli;

const SCHEMA_VERSION: &str = "1.0";
const CLI_VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    let parsed = match parse_args() {
        Ok(p) => p,
        Err(message) => {
            let json = env::args().any(|a| a == "--json" || a == "--jsonl");
            if let Some(topic) = message.strip_prefix("help:") {
                return crate::cli::help::emit_help(Some(topic), json);
            }
            let err = ApiError::new("USAGE_ERROR", ErrorCategory::Validation, message);
            if json {
                eprintln!("{}", envelope(false, "unknown", "null".into(), Some(&err)));
            } else {
                eprintln!("{}", redact_secrets(&err.message));
            }
            return ExitCode::from(2);
        }
    };

    if parsed.command == "help" {
        let topic = parsed.args.join(" ");
        return crate::cli::help::emit_help(
            if topic.is_empty() {
                None
            } else {
                Some(topic.as_str())
            },
            parsed.json,
        );
    }

    let result = cli::commands::run_with_operation(&parsed);
    match result {
        Ok(data) => {
            if parsed.json {
                println!("{}", envelope(true, &parsed.command, data, None));
            } else {
                println!("{data}");
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            let code = exit_code_for_error(&err);
            if parsed.json {
                eprintln!(
                    "{}",
                    envelope(false, &parsed.command, "null".into(), Some(&err))
                );
            } else {
                eprintln!("{}: {}", err.code, redact_secrets(&err.message));
            }
            ExitCode::from(code as u8)
        }
    }
}
