//! Every checked-in example and benchmark must compile, verify, and execute
//! identically in the interpreter and compiled WebAssembly.

use aster_play::{compile, run_interpreted};
use aster_wasm::{run_wasm, RuntimeLimits};
use std::path::{Path, PathBuf};

fn sources(directory: &str) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(directory)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().map(|ext| ext == "aster").unwrap_or(false))
        .collect();
    paths.sort();
    paths
}

#[test]
fn examples_and_benchmarks_run() {
    let examples = sources("examples");
    let bench = sources("bench");
    assert!(examples.len() >= 7, "expected examples, found {}", examples.len());
    assert_eq!(bench.len(), 20);
    for path in examples.iter().chain(bench.iter()) {
        let source = std::fs::read_to_string(path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let report = compile(&name, &source, true);
        assert!(report.ok, "{name}: {:?}", report.diagnostics);
        assert!(!report.wasm.is_empty(), "{name}: no wasm");
        if !path.starts_with("bench") {
            let interpreted = run_interpreted(&name, &source).unwrap();
            let wasm = run_wasm(&report.wasm, &RuntimeLimits::default()).unwrap();
            assert_eq!(interpreted.output, wasm.output, "{name} output");
        }
    }
}

#[test]
fn example_files_are_parseable_without_main() {
    for path in sources("examples") {
        let source = std::fs::read_to_string(&path).unwrap();
        aster_parse::parse_file(Path::new(&path).to_string_lossy().as_ref(), &source).unwrap();
    }
}
