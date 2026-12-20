use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use jpatch::{PatchError, apply, diff, merge_patch};
use serde::Serialize;
use serde_json::{Value, json};

mod json_input;

#[derive(Parser)]
#[command(name = "jpatch", version, about = "Apply and generate JSON patches")]
struct Cli {
    /// Indent JSON output.
    #[arg(long, global = true)]
    pretty: bool,
    /// Write errors as JSON to stderr.
    #[arg(long, global = true)]
    json_errors: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Apply an RFC 6902 JSON Patch.
    Apply(PatchArgs),
    /// Generate an RFC 6902 JSON Patch.
    Diff {
        /// Source document file or '-' for stdin.
        left: PathBuf,
        /// Target document file or '-' for stdin.
        right: PathBuf,
    },
    /// Apply an RFC 7396 JSON Merge Patch.
    Merge(PatchArgs),
}

#[derive(Args)]
struct PatchArgs {
    /// Patch file or '-' for stdin.
    #[arg(long, value_name = "FILE|-", required = true)]
    patch: PathBuf,
    /// Document file or '-' for stdin.
    #[arg(default_value = "-")]
    doc: PathBuf,
    /// Run the patch in memory and suppress output. Omit to print the result.
    #[arg(long)]
    check: bool,
}

enum CliError {
    Usage(String),
    Input(String),
    Json(String),
    Patch(PatchError),
    Output(String),
}

impl CliError {
    fn report(self, json_errors: bool) -> ExitCode {
        let (code, kind, message) = match &self {
            Self::Usage(message) => (2, "usage", message.clone()),
            Self::Input(message) => (2, "input_io", message.clone()),
            Self::Json(message) => (2, "invalid_json", message.clone()),
            Self::Patch(error) => (1, "patch_failed", error.to_string()),
            Self::Output(message) => (1, "output_io", message.clone()),
        };

        let mut stderr = io::stderr().lock();
        if json_errors {
            let mut diagnostic = json!({ "kind": kind, "message": message });
            if let Self::Patch(error) = self {
                diagnostic["index"] = json!(error.index);
                diagnostic["path"] = json!(error.path);
            }
            let _ = writeln!(stderr, "{diagnostic}");
        } else {
            let _ = writeln!(stderr, "jpatch: {message}");
        }
        ExitCode::from(code)
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().collect();
    // A parse error can prevent clap from returning the global flag.
    let json_errors = args
        .iter()
        .skip(1)
        .take_while(|argument| *argument != "--")
        .any(|argument| argument == "--json-errors");
    match Cli::try_parse_from(args) {
        Ok(cli) => {
            let json_errors = cli.json_errors;
            match run(cli) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => error.report(json_errors),
            }
        }
        Err(error) if error.use_stderr() && json_errors => {
            CliError::Usage(error.to_string()).report(true)
        }
        Err(error) => {
            let code = if error.use_stderr() { 2 } else { 0 };
            let _ = error.print();
            ExitCode::from(code)
        }
    }
}

fn run(cli: Cli) -> Result<(), CliError> {
    match cli.command {
        Command::Apply(args) => {
            let (mut doc, patch) = read_pair(
                &args.doc,
                &args.patch,
                json_input::unique_document,
                json_input::patch,
            )?;
            apply(&mut doc, &patch).map_err(CliError::Patch)?;
            if !args.check {
                write_json(&doc, cli.pretty)?;
            }
        }
        Command::Diff { left, right } => {
            let (left, right) =
                read_pair(&left, &right, json_input::document, json_input::document)?;
            write_json(&diff(&left, &right), cli.pretty)?;
        }
        Command::Merge(args) => {
            let (doc, patch) = read_pair(
                &args.doc,
                &args.patch,
                json_input::document,
                json_input::document,
            )?;
            let merged = merge_patch(&doc, &patch);
            if !args.check {
                write_json(&merged, cli.pretty)?;
            }
        }
    }
    Ok(())
}

fn read_pair<T>(
    first: &Path,
    second: &Path,
    decode_first: fn(&[u8]) -> serde_json::Result<Value>,
    decode_second: fn(&[u8]) -> serde_json::Result<T>,
) -> Result<(Value, T), CliError> {
    if first == Path::new("-") && second == Path::new("-") {
        return Err(CliError::Usage("only one input may read from stdin".into()));
    }
    Ok((
        read_json(first, decode_first)?,
        read_json(second, decode_second)?,
    ))
}

fn read_json<T>(path: &Path, decode: fn(&[u8]) -> serde_json::Result<T>) -> Result<T, CliError> {
    let bytes = if path == Path::new("-") {
        let mut bytes = Vec::new();
        io::stdin().lock().read_to_end(&mut bytes).map(|_| bytes)
    } else {
        fs::read(path)
    }
    .map_err(|error| CliError::Input(format!("{}: {error}", path.display())))?;
    decode(&bytes).map_err(|error| CliError::Json(format!("{}: {error}", path.display())))
}

fn write_json(value: &impl Serialize, pretty: bool) -> Result<(), CliError> {
    let mut stdout = io::stdout().lock();
    if pretty {
        serde_json::to_writer_pretty(&mut stdout, value)
    } else {
        serde_json::to_writer(&mut stdout, value)
    }
    .map_err(|error| CliError::Output(error.to_string()))?;
    stdout
        .write_all(b"\n")
        .and_then(|()| stdout.flush())
        .map_err(|error| CliError::Output(error.to_string()))
}
