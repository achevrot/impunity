//! The comments in examples/python tell which diagnostics are expected.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use impunity_rs::{CheckOptions, Severity, check_paths};

#[test]
fn examples_match_their_comments() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/python");
    let result = check_paths(std::slice::from_ref(&folder), &CheckOptions::default()).unwrap();
    assert!(result.files >= 13);

    let mut found: BTreeMap<(String, usize), Vec<(Severity, String)>> = BTreeMap::new();
    for diagnostic in result.diagnostics {
        let file = diagnostic.path.file_name().unwrap().to_string_lossy();
        found
            .entry((file.into_owned(), diagnostic.line))
            .or_default()
            .push((diagnostic.severity, diagnostic.message));
    }

    let mut problems = Vec::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "py") {
            continue;
        }
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        for (i, line) in fs::read_to_string(&path).unwrap().lines().enumerate() {
            let Some((_, comment)) = line.split_once("# impunity: ") else {
                continue;
            };
            let (kind, text) = comment.split_once(' ').unwrap_or((comment, ""));
            let severity = match kind {
                "ok" => continue, // reported below if there is a diagnostic
                "error" => Severity::Error,
                "warning" => Severity::Warning,
                "unchecked" => Severity::Unchecked,
                _ => panic!("{file}:{}: unknown comment {comment}", i + 1),
            };
            let diagnostics = found.remove(&(file.clone(), i + 1)).unwrap_or_default();
            if !diagnostics
                .iter()
                .any(|(s, message)| *s == severity && message.contains(text))
            {
                problems.push(format!("{file}:{}: {comment}, got {diagnostics:?}", i + 1));
            }
        }
    }
    for ((file, line), diagnostics) in found {
        problems.push(format!("{file}:{line}: unexpected {diagnostics:?}"));
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}
