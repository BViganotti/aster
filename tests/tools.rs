//! Formatter, LSP subset, and the local package registry.

use aster_tools::fmt::format_source;
use aster_tools::lsp::{definition, diagnostics, hover, rename, Position};
use aster_tools::pkg::{load_manifest, lock_text, resolve, LocalRegistry};

#[test]
fn formatter_roundtrips_examples() {
    for path in ["examples/hello.aster", "examples/enums.aster", "examples/structs.aster"] {
        let source = std::fs::read_to_string(path).unwrap();
        let once = format_source(&source).unwrap();
        let twice = format_source(&once).unwrap();
        assert_eq!(once, twice, "{path} formatter is not idempotent");
        aster_parse::parse_file(path, &once).unwrap();
    }
}

#[test]
fn lsp_tools_work_on_a_small_program() {
    let source = "struct P { x: i32 }\nfn add(a: i32, b: i32) -> i32 { a + b }\nfn main() -> i32 { let p = P { x: add(1, 2) }; p.x }\n";
    assert!(diagnostics(source).is_empty());
    let hover_text = hover(source, Position { line: 1, character: 3 }).unwrap();
    assert!(hover_text.contains("fn add"));
    let line = source.lines().nth(2).unwrap();
    let character = line.find("add").unwrap() as u32;
    let range = definition(source, Position { line: 2, character }).unwrap();
    assert_eq!(range.start.line, 1);
    let renamed = rename(source, Position { line: 1, character: 3 }, "plus").unwrap();
    assert!(renamed.contains("fn plus"));
    assert!(renamed.contains("plus(1, 2)"));
}

#[test]
fn package_manifest_and_registry_roundtrip() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("aster-tools-{nanos}"));
    let util = root.join("util");
    std::fs::create_dir_all(&util).unwrap();
    std::fs::write(
        root.join("aster.toml"),
        "name = \"app\"\nversion = \"0.1.0\"\n[dependencies]\nutil = \"util\"\n",
    )
    .unwrap();
    std::fs::write(
        util.join("aster.toml"),
        "name = \"util\"\nversion = \"0.2.0\"\n",
    )
    .unwrap();
    let manifest = load_manifest(&root.join("aster.toml")).unwrap();
    assert_eq!(manifest.name, "app");
    let resolution = resolve(&root).unwrap();
    assert_eq!(resolution.packages.len(), 2);
    assert!(lock_text(&resolution).contains("util"));
    let registry = LocalRegistry::open(root.join("registry")).unwrap();
    registry.add("util", "0.2.0", &util).unwrap();
    assert_eq!(registry.list().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&root);
}
