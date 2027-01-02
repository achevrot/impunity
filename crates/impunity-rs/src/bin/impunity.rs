use std::io::IsTerminal;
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
      --color <WHEN>       auto, always or never [default: auto]
      --search-path <DIR>  Folder with other Python packages used by the code
  -h, --help               Print help
  -V, --version            Print version

A diagnostic is ignored if its line contains the comment `# impunity: ignore`.

Diagnostics:
  error      The units do not match, or an explicit conversion is required
  warning    The units are different, and the decorator @impunity converts them
  unchecked  The unit of the value is unknown (only listed with --strict)

Exit status: 0 if there are only warnings, 1 if there are errors, 2 if the
arguments are not valid.";

fn main() -> ExitCode {
    let mut options = CheckOptions::default();
    let mut strict = false;
    let mut color = None;
    let mut paths = Vec::new();

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--strict" => strict = true,
            "--search-path" => match args.next() {
                Some(path) => options.search_paths.push(PathBuf::from(path)),
                None => return usage("--search-path needs a folder"),
            },
            "--color" => match args.next().as_deref() {
                Some("auto") => color = None,
                Some("always") => color = Some(true),
                Some("never") => color = Some(false),
                _ => return usage("--color needs auto, always or never"),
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
    let in_terminal = |is_terminal: bool| {
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
        color.unwrap_or(is_terminal && !no_color)
    };
    let colors = in_terminal(std::io::stdout().is_terminal());
    for diagnostic in &result.diagnostics {
        if !strict && diagnostic.severity == Severity::Unchecked {
            continue;
        }
        if colors {
            println!("{}", diagnostic.colored());
        } else {
            println!("{diagnostic}");
        }
    }

    let errors = result.count(Severity::Error);
    let unchecked = result.count(Severity::Unchecked);
    let colors = in_terminal(std::io::stderr().is_terminal());
    let count = |severity: Severity, label: &str| {
        let count = result.count(severity);
        let text = format!("{count} {label}");
        if colors && count > 0 {
            severity.paint(&text)
        } else {
            text
        }
    };
    eprintln!(
        "{} file(s) checked: {}, {}, {}{}",
        result.files,
        count(Severity::Error, "error(s)"),
        count(Severity::Warning, "warning(s)"),
        count(Severity::Unchecked, "value(s) with an unknown unit"),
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
