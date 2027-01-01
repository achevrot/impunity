use std::path::PathBuf;
use std::process::ExitCode;

use impunity_rs::{CheckOptions, Severity, check_paths};

const HELP: &str = "\
Check the physical units in annotated Python code, without executing it.

Usage: impunity [OPTIONS] [PATH]...

Arguments:
  [PATH]...  Files and folders to check [default: .]

Options:
      --strict             Fail if the unit of a value cannot be inferred
      --search-path <DIR>  Folder with other Python packages used by the code
  -h, --help               Print help
  -V, --version            Print version

A diagnostic is ignored if its line contains the comment `# impunity: ignore`.

Exit status: 0 if the units are consistent, 1 if they are not, 2 if the
arguments are not valid.";

fn main() -> ExitCode {
    let mut options = CheckOptions::default();
    let mut strict = false;
    let mut paths = Vec::new();

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--strict" => strict = true,
            "--search-path" => match args.next() {
                Some(path) => options.search_paths.push(PathBuf::from(path)),
                None => return usage("--search-path needs a folder"),
            },
            "-h" | "--help" => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("impunity {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            option if option.starts_with('-') => {
                return usage(&format!("unknown option {option}"));
            }
            path => paths.push(PathBuf::from(path)),
        }
    }
    if paths.is_empty() {
        paths.push(PathBuf::from("."));
    }

    let result = match check_paths(&paths, &options) {
        Ok(result) => result,
        Err(err) => return usage(&err.to_string()),
    };
    for diagnostic in &result.diagnostics {
        if strict || diagnostic.severity == Severity::Error {
            println!("{diagnostic}");
        }
    }

    let errors = result.count(Severity::Error);
    let unchecked = result.count(Severity::Unchecked);
    eprintln!(
        "{} file(s) checked: {errors} error(s), {unchecked} value(s) with an unknown unit{}",
        result.files,
        if unchecked > 0 && !strict {
            " (use --strict to list them)"
        } else {
            ""
        }
    );
    if errors > 0 || (strict && unchecked > 0) {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn usage(message: &str) -> ExitCode {
    eprintln!("impunity: {message}");
    ExitCode::from(2)
}
