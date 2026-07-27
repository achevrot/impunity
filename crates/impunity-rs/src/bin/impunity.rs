use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use impunity_rs::{CheckOptions, CheckResult, Severity, check_path};
use tracing::{Level, debug, error, info, warn};
use tracing_subscriber::EnvFilter;

fn main() -> ExitCode {
    let subscriber = tracing_subscriber::fmt()
        .with_target(false)
        .with_writer(std::io::stderr);
    if let Ok(env_filter) = EnvFilter::try_from_default_env() {
        subscriber.with_env_filter(env_filter).init();
    } else {
        subscriber.with_max_level(Level::WARN).init();
    }

    let mut options = CheckOptions::default();
    let mut fixture_mode = false;
    let mut paths = Vec::new();

    for arg in env::args().skip(1) {
        match arg.as_str() {
            "--fixtures" => {
                fixture_mode = true;
                options.fixture_markers = true;
            }
            "--no-unsupported-warnings" => options.warn_unsupported = false,
            "-h" | "--help" => {
                print_help();
                return ExitCode::SUCCESS;
            }
            _ => paths.push(PathBuf::from(arg)),
        }
    }

    if paths.is_empty() {
        paths.push(PathBuf::from("examples/python"));
    }

    let mut combined = CheckResult::default();
    for path in paths {
        debug!(path = %path.display(), "checking path");
        match check_path(&path, &options) {
            Ok(result) => {
                combined.files += result.files;
                combined.diagnostics.extend(result.diagnostics);
            }
            Err(err) => {
                error!(path = %path.display(), error = %err, "failed to check path");
                return ExitCode::from(2);
            }
        }
    }

    report(&combined);

    if fixture_mode {
        info!(
            files = combined.files,
            failures = combined.failure_count(),
            "fixture check completed"
        );
        ExitCode::SUCCESS
    } else if combined.failure_count() > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn print_help() {
    println!(
        "impunity\n\nUsage:\n  impunity [--fixtures] [--no-unsupported-warnings] [PATH ...]\n\nChecks Python files for unit-compatibility diagnostics.\n\nOptions:\n  --fixtures                  Also read `# impunity:` fixture comments and exit success.\n  --no-unsupported-warnings   Do not emit diagnostics for unsupported AST nodes.\n\nEnvironment:\n  RUST_LOG=info|warn|error controls tracing verbosity."
    );
}

fn report(result: &CheckResult) {
    for diagnostic in &result.diagnostics {
        match diagnostic.severity {
            Severity::Ok => info!(
                path = %diagnostic.path.display(),
                line = diagnostic.line,
                message = %diagnostic.message,
                "unit check ok"
            ),
            Severity::Warning => warn!(
                path = %diagnostic.path.display(),
                line = diagnostic.line,
                message = %diagnostic.message,
                "unit warning"
            ),
            Severity::Error => error!(
                path = %diagnostic.path.display(),
                line = diagnostic.line,
                message = %diagnostic.message,
                "unit error"
            ),
            Severity::Unsupported => warn!(
                path = %diagnostic.path.display(),
                line = diagnostic.line,
                message = %diagnostic.message,
                "unsupported unit-analysis construct"
            ),
        }
    }

    eprintln!(
        "impunity: checked {} file(s), {} ok marker(s), {} warning(s), {} error(s), {} unsupported diagnostic(s)",
        result.files,
        result.count(Severity::Ok),
        result.count(Severity::Warning),
        result.count(Severity::Error),
        result.count(Severity::Unsupported),
    );
}
