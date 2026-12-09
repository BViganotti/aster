//! Optimizer benchmark suite: 20 programs, geometric-mean instruction speedup.

use aster_play::compile;
use aster_wasm::{run_wasm, RuntimeLimits};
use std::path::PathBuf;

#[test]
fn twenty_benchmarks_have_geomean_speedup() {
    let mut paths: Vec<PathBuf> = std::fs::read_dir("bench")
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().map(|ext| ext == "aster").unwrap_or(false))
        .collect();
    paths.sort();
    assert_eq!(paths.len(), 20, "benchmark suite must contain 20 programs");
    let mut log_sum = 0.0f64;
    let mut rows = Vec::new();
    for path in &paths {
        let source = std::fs::read_to_string(path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        eprintln!("bench: {name} ({} bytes)", source.len());
        let raw = compile(&name, &source, false);
        let optimized = compile(&name, &source, true);
        assert!(raw.ok, "{name} raw failed: {:?}", raw.diagnostics);
        assert!(
            optimized.ok,
            "{name} optimized failed: {:?}",
            optimized.diagnostics
        );
        let raw_run = run_wasm(&raw.wasm, &RuntimeLimits::default())
            .unwrap_or_else(|err| panic!("{name} raw wasm: {err}"));
        let opt_run = run_wasm(&optimized.wasm, &RuntimeLimits::default())
            .unwrap_or_else(|err| panic!("{name} optimized wasm: {err}"));
        assert_eq!(raw_run.output, opt_run.output, "{name} output mismatch");
        assert_eq!(
            raw_run.return_value.map(|v| v.display()),
            opt_run.return_value.map(|v| v.display()),
            "{name} return mismatch"
        );
        let raw_steps = raw_run.instructions.max(1) as f64;
        let opt_steps = opt_run.instructions.max(1) as f64;
        let speedup = raw_steps / opt_steps;
        log_sum += speedup.ln();
        rows.push((name, raw_steps as u64, opt_steps as u64, speedup));
    }
    let geomean = (log_sum / rows.len() as f64).exp();
    for (name, raw, opt, speedup) in &rows {
        println!("{name:<22} raw={raw:<9} opt={opt:<9} speedup={speedup:.2}x");
    }
    println!("geometric mean speedup: {geomean:.2}x");
    assert!(
        geomean >= 1.5,
        "optimizer geomean speedup {geomean:.2}x is below 1.5x"
    );
}
