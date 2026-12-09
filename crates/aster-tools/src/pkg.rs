//! A local package registry and a tiny manifest format.
//!
//! The format is deliberately smaller than TOML:
//!
//! ```text
//! name = "demo"
//! version = "0.1.0"
//! [dependencies]
//! util = "../util"
//! ```
//!
//! Dependencies are local paths. Resolution is deterministic and cycle-checked.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const MAX_MANIFEST_BYTES: usize = 65_536;
pub const MAX_DEPENDENCIES: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub dependencies: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct PackageError {
    pub message: String,
}

impl std::fmt::Display for PackageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl PackageError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

pub fn parse_manifest(text: &str) -> Result<Manifest, PackageError> {
    if text.len() > MAX_MANIFEST_BYTES {
        return Err(PackageError::new(format!(
            "manifest exceeds {MAX_MANIFEST_BYTES} bytes"
        )));
    }
    let mut name = None;
    let mut version = None;
    let mut dependencies = BTreeMap::new();
    let mut in_dependencies = false;
    for (line_no, raw) in text.lines().enumerate() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if line == "[dependencies]" {
            in_dependencies = true;
            continue;
        }
        if line.starts_with('[') {
            return Err(PackageError::new(format!(
                "unknown section on line {}",
                line_no + 1
            )));
        }
        let (key, value) = line.split_once('=').ok_or_else(|| {
            PackageError::new(format!("expected `key = value` on line {}", line_no + 1))
        })?;
        let key = key.trim();
        let value = parse_value(value.trim()).ok_or_else(|| {
            PackageError::new(format!("invalid string on line {}", line_no + 1))
        })?;
        if in_dependencies {
            if dependencies.len() >= MAX_DEPENDENCIES {
                return Err(PackageError::new("too many dependencies"));
            }
            if dependencies.insert(key.to_string(), value).is_some() {
                return Err(PackageError::new(format!(
                    "duplicate dependency `{key}`"
                )));
            }
        } else {
            match key {
                "name" => name = Some(value),
                "version" => version = Some(value),
                other => {
                    return Err(PackageError::new(format!(
                        "unknown manifest key `{other}`"
                    )))
                }
            }
        }
    }
    let name = name.ok_or_else(|| PackageError::new("manifest is missing `name`"))?;
    let version = version.ok_or_else(|| PackageError::new("manifest is missing `version`"))?;
    if !valid_name(&name) {
        return Err(PackageError::new(format!("invalid package name `{name}`")));
    }
    if !valid_version(&version) {
        return Err(PackageError::new(format!("invalid version `{version}`")));
    }
    Ok(Manifest {
        name,
        version,
        dependencies,
    })
}

fn strip_comment(line: &str) -> &str {
    let mut in_string = false;
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_string => escaped = true,
            '"' => in_string = !in_string,
            '#' if !in_string => return &line[..index],
            _ => {}
        }
    }
    line
}

fn parse_value(value: &str) -> Option<String> {
    if value.len() < 2 || !value.starts_with('"') || !value.ends_with('"') {
        return None;
    }
    let inner = &value[1..value.len() - 1];
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                _ => return None,
            }
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
}

fn valid_version(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.chars().all(|ch| ch.is_ascii_digit()))
}

pub fn load_manifest(path: &Path) -> Result<Manifest, PackageError> {
    let text = std::fs::read_to_string(path)
        .map_err(|err| PackageError::new(format!("cannot read {}: {err}", path.display())))?;
    parse_manifest(&text)
}

#[derive(Clone, Debug)]
pub struct ResolvedPackage {
    pub name: String,
    pub version: String,
    pub path: PathBuf,
    pub dependencies: BTreeSet<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Resolution {
    pub packages: BTreeMap<String, ResolvedPackage>,
    pub order: Vec<String>,
}

pub fn resolve(start: &Path) -> Result<Resolution, PackageError> {
    let mut resolution = Resolution::default();
    let mut stack = Vec::new();
    let mut visited = BTreeSet::new();
    resolve_one(start, &mut resolution, &mut stack, &mut visited)?;
    Ok(resolution)
}

fn resolve_one(
    path: &Path,
    resolution: &mut Resolution,
    stack: &mut Vec<String>,
    visited: &mut BTreeSet<PathBuf>,
) -> Result<String, PackageError> {
    let directory = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent().unwrap_or(Path::new(".")).to_path_buf()
    };
    let canonical = directory
        .canonicalize()
        .map_err(|err| PackageError::new(format!("cannot resolve {}: {err}", directory.display())))?;
    if visited.contains(&canonical) {
        return Ok(resolution
            .packages
            .values()
            .find(|pkg| pkg.path == canonical)
            .map(|pkg| pkg.name.clone())
            .unwrap_or_default());
    }
    let manifest_path = if path.is_dir() {
        path.join("aster.toml")
    } else {
        path.to_path_buf()
    };
    let manifest = load_manifest(&manifest_path)?;
    if stack.contains(&manifest.name) {
        return Err(PackageError::new(format!(
            "dependency cycle involving `{}`",
            manifest.name
        )));
    }
    stack.push(manifest.name.clone());
    let mut dependencies = BTreeSet::new();
    for (name, dep_path) in &manifest.dependencies {
        let resolved_path = canonical.join(dep_path);
        let dep_name = resolve_one(&resolved_path, resolution, stack, visited)?;
        if dep_name != *name {
            return Err(PackageError::new(format!(
                "dependency `{name}` resolves to package `{dep_name}`"
            )));
        }
        dependencies.insert(name.clone());
    }
    stack.pop();
    visited.insert(canonical.clone());
    if !resolution.packages.contains_key(&manifest.name) {
        resolution.packages.insert(
            manifest.name.clone(),
            ResolvedPackage {
                name: manifest.name.clone(),
                version: manifest.version,
                path: canonical,
                dependencies,
            },
        );
        resolution.order.push(manifest.name.clone());
    }
    Ok(manifest.name)
}

pub fn lock_text(resolution: &Resolution) -> String {
    let mut out = String::from("# generated by aster; do not edit\n");
    for name in &resolution.order {
        if let Some(pkg) = resolution.packages.get(name) {
            out.push_str(&format!(
                "{} = \"{}\" # {}\n",
                pkg.name,
                pkg.version,
                pkg.path.display()
            ));
        }
    }
    out
}

#[derive(Clone, Debug)]
pub struct RegistryEntry {
    pub name: String,
    pub version: String,
    pub path: String,
}

#[derive(Clone, Debug)]
pub struct LocalRegistry {
    pub root: PathBuf,
}

impl LocalRegistry {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, PackageError> {
        let root = root.into();
        std::fs::create_dir_all(&root)
            .map_err(|err| PackageError::new(format!("cannot create registry: {err}")))?;
        Ok(Self { root })
    }

    fn index_path(&self) -> PathBuf {
        self.root.join("index")
    }

    pub fn add(&self, name: &str, version: &str, path: &Path) -> Result<(), PackageError> {
        if !valid_name(name) || !valid_version(version) {
            return Err(PackageError::new("invalid package name or version"));
        }
        let canonical = path
            .canonicalize()
            .map_err(|err| PackageError::new(format!("cannot resolve package path: {err}")))?;
        let mut entries = self.list()?;
        if entries
            .iter()
            .any(|e| e.name == name && e.version == version)
        {
            return Err(PackageError::new(format!(
                "`{name}` version `{version}` is already registered"
            )));
        }
        entries.push(RegistryEntry {
            name: name.into(),
            version: version.into(),
            path: canonical.display().to_string(),
        });
        self.write(&entries)
    }

    pub fn list(&self) -> Result<Vec<RegistryEntry>, PackageError> {
        let path = self.index_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let text = std::fs::read_to_string(&path)
            .map_err(|err| PackageError::new(format!("cannot read registry index: {err}")))?;
        let mut entries = Vec::new();
        for (line_no, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() != 3 {
                return Err(PackageError::new(format!(
                    "malformed registry line {}",
                    line_no + 1
                )));
            }
            entries.push(RegistryEntry {
                name: parts[0].to_string(),
                version: parts[1].to_string(),
                path: parts[2].to_string(),
            });
        }
        Ok(entries)
    }

    fn write(&self, entries: &[RegistryEntry]) -> Result<(), PackageError> {
        let mut text = String::from("# name\tversion\tpath\n");
        for entry in entries {
            text.push_str(&format!(
                "{}\t{}\t{}\n",
                entry.name, entry.version, entry.path
            ));
        }
        std::fs::write(self.index_path(), text)
            .map_err(|err| PackageError::new(format!("cannot write registry index: {err}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("aster-pkg-{name}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_manifest() {
        let manifest = parse_manifest(
            "name = \"demo\"\nversion = \"0.1.0\"\n[dependencies]\nutil = \"../util\" # local\n",
        )
        .unwrap();
        assert_eq!(manifest.name, "demo");
        assert_eq!(manifest.dependencies.get("util").unwrap(), "../util");
    }

    #[test]
    fn rejects_malformed_manifests() {
        assert!(parse_manifest("name = demo\nversion = \"0.1.0\"").is_err());
        assert!(parse_manifest("name = \"demo\"\nversion = \"x\"").is_err());
        assert!(parse_manifest("name = \"demo\"\nversion = \"0.1.0\"\n[unknown]").is_err());
    }

    #[test]
    fn resolves_path_dependencies_and_lockfile() {
        let root = temp_dir("resolve");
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
        let resolution = resolve(&root).unwrap();
        assert_eq!(resolution.packages.len(), 2);
        assert!(lock_text(&resolution).contains("util = \"0.2.0\""));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn detects_dependency_cycles() {
        let root = temp_dir("cycle");
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::create_dir_all(root.join("b")).unwrap();
        std::fs::write(
            root.join("a/aster.toml"),
            "name = \"a\"\nversion = \"0.1.0\"\n[dependencies]\nb = \"../b\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("b/aster.toml"),
            "name = \"b\"\nversion = \"0.1.0\"\n[dependencies]\na = \"../a\"\n",
        )
        .unwrap();
        assert!(resolve(&root.join("a")).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn local_registry_roundtrip() {
        let root = temp_dir("registry");
        let pkg = root.join("pkg");
        std::fs::create_dir_all(&pkg).unwrap();
        let registry = LocalRegistry::open(root.join("registry")).unwrap();
        registry.add("demo", "0.1.0", &pkg).unwrap();
        let entries = registry.list().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "demo");
        assert!(registry.add("demo", "0.1.0", &pkg).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
