use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return play(true);
    }
    match args[0].as_str() {
        "play" | "serve" => play(!args.iter().any(|arg| arg == "--no-open")),
        "compile" | "check" => compile_cmd(&args[1..]),
        "run" => run_cmd(&args[1..]),
        "wasm" => wasm_cmd(&args[1..]),
        "format" => format_cmd(&args[1..]),
        "bootstrap" => bootstrap_cmd(),
        "help" | "--help" | "-h" => {
            usage();
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("unknown command `{other}`");
            usage();
            ExitCode::from(2)
        }
    }
}

fn usage() {
    println!(
        "Aster — local language workbench\n\n\
         Usage:\n  aster                       launch the Playground (opens the browser)\n  aster play [--no-open]      launch the Playground without opening a browser\n  aster compile <file>        type check, borrow check, optimize, emit WASM summary\n  aster check <file>          alias for compile\n  aster run <file>            run with the reference interpreter\n  aster wasm <file> [-o out]  write a WebAssembly module\n  aster format <file> [--check]\n  aster bootstrap             run the self-hosted lexer harness\n\n\
         The compiler is a library; the browser Playground is the product."
    );
}

fn play(open: bool) -> ExitCode {
    match aster_play::start(0, open) {
        Ok(server) => {
            if !open {
                println!("{}", server.url());
            }
            loop {
                std::thread::sleep(std::time::Duration::from_secs(3600));
            }
        }
        Err(err) => {
            eprintln!("failed to start Playground: {err}");
            ExitCode::FAILURE
        }
    }
}

fn read_source(path: &str) -> Result<String, String> {
    let source = std::fs::read_to_string(path)
        .map_err(|err| format!("cannot read `{path}`: {err}"))?;
    if source.len() > aster_lex::MAX_SOURCE_BYTES {
        return Err(format!(
            "`{path}` is {} bytes; the limit is {}",
            source.len(),
            aster_lex::MAX_SOURCE_BYTES
        ));
    }
    Ok(source)
}

fn compile_cmd(args: &[String]) -> ExitCode {
    let Some(path) = args.first() else {
        eprintln!("compile requires a file");
        return ExitCode::from(2);
    };
    let source = match read_source(path) {
        Ok(source) => source,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    };
    let report = aster_play::compile(path, &source, true);
    for diag in &report.diagnostics {
        eprintln!("{}", diag.rendered);
    }
    if !report.ok {
        return ExitCode::FAILURE;
    }
    println!("ok: {} token(s)", report.tokens.len());
    println!(
        "ssa: {} bytes, optimized: {} bytes, wasm: {} bytes",
        report.ir.len(),
        report.optimized_ir.len(),
        report.wasm.len()
    );
    for pass in &report.passes {
        println!(
            "  {:<18} blocks={:<4} insts={:<5} values={}",
            pass.name, pass.blocks, pass.insts, pass.values
        );
    }
    ExitCode::SUCCESS
}

fn run_cmd(args: &[String]) -> ExitCode {
    let Some(path) = args.first() else {
        eprintln!("run requires a file");
        return ExitCode::from(2);
    };
    let source = match read_source(path) {
        Ok(source) => source,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    };
    match aster_play::run_interpreted(path, &source) {
        Ok(result) => {
            print!("{}", result.output);
            println!("returned {}", result.return_value);
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn wasm_cmd(args: &[String]) -> ExitCode {
    let Some(path) = args.first() else {
        eprintln!("wasm requires a file");
        return ExitCode::from(2);
    };
    let output = args
        .iter()
        .position(|arg| arg == "-o")
        .and_then(|index| args.get(index + 1))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let mut path = PathBuf::from(path);
            path.set_extension("wasm");
            path
        });
    let source = match read_source(path) {
        Ok(source) => source,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    };
    let optimize = !args.iter().any(|arg| arg == "--no-opt");
    let report = aster_play::compile(path, &source, optimize);
    if !report.ok {
        for diag in &report.diagnostics {
            eprintln!("{}", diag.rendered);
        }
        return ExitCode::FAILURE;
    }
    match std::fs::write(&output, &report.wasm) {
        Ok(()) => {
            println!(
                "wrote {} ({} bytes)",
                output.display(),
                report.wasm.len()
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("cannot write {}: {err}", output.display());
            ExitCode::FAILURE
        }
    }
}

fn bootstrap_cmd() -> ExitCode {
    let cases = aster_self::default_cases();
    match aster_self::run(&cases) {
        Ok(report) => {
            println!(
                "self-hosted lexer: {}/{} cases, deterministic={}, wasm={} bytes",
                report.matched,
                report.cases,
                report.deterministic,
                report.stage1_wasm_bytes
            );
            for failure in &report.failures {
                eprintln!("failure: {failure}");
            }
            if report.ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(err) => {
            eprintln!("bootstrap failed: {err}");
            ExitCode::FAILURE
        }
    }
}

fn format_cmd(args: &[String]) -> ExitCode {
    let Some(path) = args.first() else {
        eprintln!("format requires a file");
        return ExitCode::from(2);
    };
    let check = args.iter().any(|arg| arg == "--check");
    let source = match read_source(path) {
        Ok(source) => source,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    };
    match aster_tools::format_source(&source) {
        Ok(formatted) => {
            if check {
                if formatted == source {
                    ExitCode::SUCCESS
                } else {
                    eprintln!("{path} is not formatted");
                    ExitCode::from(2)
                }
            } else if let Err(err) = std::fs::write(path, formatted) {
                eprintln!("cannot write `{path}`: {err}");
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(err) => {
            let file = aster_lex::SourceFile::new(path, &source);
            eprintln!("{}", err.render(&file));
            ExitCode::FAILURE
        }
    }
}
