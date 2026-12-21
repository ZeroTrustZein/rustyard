//! Crates an app builds from a copy in its own repository instead of from
//! crates.io, through `[patch]`, `[replace]` or a `.cargo/config.toml`.
//! cargo-deny takes such a copy for the app's own code and never looks at it,
//! so each copy is compared with the crates.io release it says it is, and the
//! source review reads what it changes.

use crate::collect::{File, Priority};
use crate::plain;
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Files `cargo package` writes that a copy of a release leaves out.
const PACKAGING: [&str; 4] = ["Cargo.lock", ".cargo-ok", ".cargo_vcs_info.json", "Cargo.toml.orig"];
/// The largest `.crate` file downloaded to compare a copy with.
const MAX_CRATE: u64 = 50_000_000;

#[derive(Debug, Default)]
pub struct Patches {
    /// Folders of the copies compared with crates.io. The source review reads
    /// their diffs in place of their files.
    pub dirs: Vec<PathBuf>,
    /// What each compared copy changes, for the source review.
    pub diffs: Vec<File>,
    /// One line per compared copy, for the Dependencies check.
    pub copies: Vec<String>,
    /// Replacements that could not be compared: a maintainer looks at them.
    pub unchecked: Vec<String>,
}

#[derive(Debug, PartialEq)]
enum Found {
    Copy { key: String, dir: PathBuf },
    Unchecked(String),
}

pub async fn check(src: &Path) -> Patches {
    let mut patches = Patches::default();
    let own = own_dirs(src);
    let found: Vec<Found> = find(src)
        .into_iter()
        .filter(|f| !matches!(f, Found::Copy { dir, .. } if own.iter().any(|o| o.starts_with(dir))))
        .collect();
    if found.is_empty() {
        return patches;
    }
    let client = reqwest::Client::new();
    for f in found {
        match f {
            Found::Unchecked(why) => patches.unchecked.push(why),
            Found::Copy { key, dir } => match compare(&client, src, &dir).await {
                Ok(c) => {
                    patches.copies.push(c.line);
                    patches.diffs.extend(c.diff);
                    patches.dirs.push(dir);
                }
                Err(why) => patches.unchecked.push(format!("{} ({key}): {why}", rel(src, &dir))),
            },
        }
    }
    patches
}

/// Every crate replacement in the workspace's `Cargo.toml` and its
/// `.cargo/config.toml`.
fn find(src: &Path) -> Vec<Found> {
    let mut found = Vec::new();
    if let Some(manifest) = read_toml(&src.join("Cargo.toml")) {
        replacements(src, &manifest, "Cargo.toml", &mut found);
    }
    for name in [".cargo/config.toml", ".cargo/config"] {
        let Some(config) = read_toml(&src.join(name)) else {
            continue;
        };
        replacements(src, &config, name, &mut found);
        if let Some(sources) = config.get("source").and_then(|s| s.as_table()) {
            for (source, spec) in sources {
                if let Some(with) = spec.get("replace-with").and_then(|w| w.as_str()) {
                    found.push(Found::Unchecked(format!(
                        "{name} replaces the crates of '{}' with '{}'",
                        plain(source),
                        plain(with)
                    )));
                }
            }
        }
        if config.contains_key("paths") {
            found.push(Found::Unchecked(format!("{name} overrides crates with local paths")));
        }
    }
    found
}

fn own_dirs(src: &Path) -> BTreeSet<PathBuf> {
    let Some(root) = inside(src, ".") else {
        return BTreeSet::new();
    };
    let members: Vec<String> = read_toml(&root.join("Cargo.toml"))
        .and_then(|m| {
            let listed = m.get("workspace")?.get("members")?.as_array()?;
            Some(listed.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        })
        .unwrap_or_default();
    let mut left = vec![root.clone()];
    left.extend(
        crate::collect::walk(&root)
            .files
            .iter()
            .filter(|f| f.file_name().is_some_and(|n| n == "Cargo.toml"))
            .filter_map(|f| f.parent())
            .filter(|dir| members.iter().any(|m| is_member(m, dir)))
            .map(|dir| root.join(dir)),
    );
    let mut own = BTreeSet::new();
    while let Some(dir) = left.pop() {
        if !own.insert(dir.clone()) {
            continue;
        }
        let mut paths = Vec::new();
        if let Some(manifest) = read_toml(&dir.join("Cargo.toml")) {
            dependency_paths(&manifest, &mut paths);
        }
        left.extend(
            paths
                .iter()
                .filter_map(|p| dir.join(p).canonicalize().ok())
                .filter(|d| d.starts_with(&root)),
        );
    }
    own
}

fn dependency_paths(doc: &toml::Table, out: &mut Vec<String>) {
    for (key, value) in doc {
        let Some(table) = value.as_table() else { continue };
        match key.as_str() {
            "dependencies" | "dev-dependencies" | "build-dependencies" | "dev_dependencies" | "build_dependencies" => {
                out.extend(
                    table
                        .values()
                        .filter_map(|d| d.get("path")?.as_str().map(str::to_string)),
                );
            }
            "workspace" => dependency_paths(table, out),
            "target" => table
                .values()
                .filter_map(|t| t.as_table())
                .for_each(|t| dependency_paths(t, out)),
            _ => {}
        }
    }
}

fn is_member(pattern: &str, dir: &Path) -> bool {
    fn parts(pattern: &[&str], dir: &[&str]) -> bool {
        match (pattern.split_first(), dir.split_first()) {
            (None, None) => true,
            (Some((&"**", rest)), _) if parts(rest, dir) => true,
            (Some((&"**", _)), Some((_, deeper))) => parts(pattern, deeper),
            (Some((p, rest)), Some((d, deeper))) => part(p.as_bytes(), d.as_bytes()) && parts(rest, deeper),
            _ => false,
        }
    }
    fn part(pattern: &[u8], name: &[u8]) -> bool {
        match (pattern.split_first(), name.split_first()) {
            (None, None) => true,
            (Some((b'*', rest)), _) if part(rest, name) => true,
            (Some((b'*', _)), Some((_, later))) => part(pattern, later),
            (Some((b'[', set)), Some((_, later))) => {
                let after = set.iter().position(|b| *b == b']').map_or(set.len(), |i| i + 1);
                part(&set[after..], later)
            }
            (Some((p, rest)), Some((n, later))) => (p == n || *p == b'?') && part(rest, later),
            _ => false,
        }
    }
    let dir = dir.to_string_lossy().replace('\\', "/");
    let split = |s: &str| -> Vec<String> {
        s.split('/')
            .filter(|p| !p.is_empty() && *p != ".")
            .map(str::to_string)
            .collect()
    };
    let (pattern, dir) = (split(pattern), split(&dir));
    parts(
        &pattern.iter().map(String::as_str).collect::<Vec<_>>(),
        &dir.iter().map(String::as_str).collect::<Vec<_>>(),
    )
}

fn replacements(src: &Path, doc: &toml::Table, file: &str, found: &mut Vec<Found>) {
    let mut specs = Vec::new();
    if let Some(registries) = doc.get("patch").and_then(|p| p.as_table()) {
        for deps in registries.values().filter_map(|d| d.as_table()) {
            specs.extend(deps.iter());
        }
    }
    if let Some(replace) = doc.get("replace").and_then(|r| r.as_table()) {
        specs.extend(replace.iter());
    }
    for (key, spec) in specs {
        let key = plain(key);
        let path = spec.get("path").and_then(|p| p.as_str());
        let git = spec.get("git").and_then(|g| g.as_str());
        found.push(match (path, git) {
            (Some(path), _) => match inside(src, path) {
                Some(dir) => Found::Copy { key, dir },
                None => Found::Unchecked(format!("{file} takes {key} from outside the repository")),
            },
            (None, Some(git)) => Found::Unchecked(format!("{file} takes {key} from {}", plain(git))),
            (None, None) => Found::Unchecked(format!("{file} replaces {key}")),
        });
    }
}

/// `path` in the repository, or `None` when it leads outside.
fn inside(src: &Path, path: &str) -> Option<PathBuf> {
    let root = src.canonicalize().ok()?;
    let dir = root.join(path).canonicalize().ok()?;
    dir.starts_with(&root).then_some(dir)
}

fn read_toml(path: &Path) -> Option<toml::Table> {
    std::fs::read_to_string(path).ok()?.parse().ok()
}

fn rel(src: &Path, dir: &Path) -> String {
    let root = src.canonicalize().unwrap_or_else(|_| src.to_path_buf());
    plain(
        &dir.strip_prefix(&root)
            .unwrap_or(dir)
            .to_string_lossy()
            .replace('\\', "/"),
    )
}

struct Compared {
    line: String,
    diff: Option<File>,
}

async fn compare(client: &reqwest::Client, src: &Path, dir: &Path) -> Result<Compared, String> {
    let manifest = read_toml(&dir.join("Cargo.toml")).ok_or("its Cargo.toml could not be read")?;
    let package = manifest.get("package").ok_or("its Cargo.toml has no [package]")?;
    let name = package.get("name").and_then(|n| n.as_str()).ok_or("it has no name")?;
    let version = package
        .get("version")
        .and_then(|v| v.as_str())
        .ok_or("its version is not written in its Cargo.toml")?;
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        || !version.chars().all(|c| c.is_ascii_alphanumeric() || ".+-".contains(c))
    {
        return Err("its name or version is not one crates.io could have".into());
    }
    if has_symlink(dir) {
        return Err("it holds symbolic links, which the comparison does not follow".into());
    }
    let what = format!("{} {}", plain(name), plain(version));
    let pristine = Remove(tempdir(name, version)?);
    download(client, name, version, &pristine.0).await?;
    let original = pristine.0.join(format!("{name}-{version}"));
    let changes = changes(&original, dir)?;
    let at = rel(src, dir);
    if changes.is_empty() {
        return Ok(Compared {
            line: format!("{what} in {at}, the same as on crates.io"),
            diff: None,
        });
    }
    let mut text = format!("Changes to {what} from crates.io in {at}:\n");
    let mut removed = Vec::new();
    for change in &changes {
        match change {
            Change::Removed(f) => removed.push(f.as_str()),
            Change::Changed(f) => text.push_str(&unified(&original, dir, f, &at)?),
        }
    }
    if !removed.is_empty() {
        text.push_str(&format!("\nFiles removed from the release: {}\n", removed.join(", ")));
    }
    Ok(Compared {
        line: format!("{what} in {at}, {} changed from crates.io", files(changes.len())),
        diff: Some(File {
            path: format!("{at} (changes from crates.io).diff"),
            text,
            priority: Priority::Patch,
        }),
    })
}

fn files(n: usize) -> String {
    if n == 1 { "1 file".into() } else { format!("{n} files") }
}

struct Remove(PathBuf);

impl Drop for Remove {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tempdir(name: &str, version: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("app-check-crate-{}-{name}-{version}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

async fn download(client: &reqwest::Client, name: &str, version: &str, to: &Path) -> Result<(), String> {
    let url = format!("https://static.crates.io/crates/{name}/{name}-{version}.crate");
    let response = client.get(&url).send().await.map_err(|e| plain(&e.to_string()))?;
    if response.status() == reqwest::StatusCode::NOT_FOUND || response.status() == reqwest::StatusCode::FORBIDDEN {
        return Err(format!("crates.io has no {} {}", plain(name), plain(version)));
    }
    if !response.status().is_success() {
        return Err(format!("crates.io answered {}", response.status()));
    }
    if response.content_length().is_some_and(|n| n > MAX_CRATE) {
        return Err("the release on crates.io is too large to compare".into());
    }
    let bytes = response.bytes().await.map_err(|e| plain(&e.to_string()))?;
    let gz = flate2::read::GzDecoder::new(bytes.as_ref()).take(MAX_CRATE * 10);
    tar::Archive::new(gz).unpack(to).map_err(|e| {
        format!(
            "the release on crates.io could not be unpacked: {}",
            plain(&e.to_string())
        )
    })
}

#[derive(Debug, PartialEq)]
enum Change {
    Changed(String),
    Removed(String),
}

/// The files that differ between a release and a copy of it, by path,
/// leaving out what `cargo package` adds.
fn changes(original: &Path, copy: &Path) -> Result<Vec<Change>, String> {
    let before = tree(original);
    let after = tree(copy);
    if before.is_empty() {
        return Err("the release on crates.io has no files".into());
    }
    let mut out = Vec::new();
    for f in after.union(&before) {
        let (a, b) = (std::fs::read(original.join(f)).ok(), std::fs::read(copy.join(f)).ok());
        match (a, b) {
            (Some(_), None) => out.push(Change::Removed(plain(f))),
            (a, Some(b)) if a.as_ref() != Some(&b) => out.push(Change::Changed(f.clone())),
            _ => {}
        }
    }
    Ok(out)
}

fn has_symlink(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|e| match e.file_type() {
        Ok(t) if t.is_symlink() => true,
        Ok(t) if t.is_dir() => has_symlink(&e.path()),
        _ => false,
    })
}

fn tree(dir: &Path) -> BTreeSet<String> {
    crate::collect::walk(dir)
        .files
        .into_iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .filter(|p| !PACKAGING.contains(&p.as_str()))
        .collect()
}

/// `diff -u` of one file, labelled with where it is in the repository.
fn unified(original: &Path, copy: &Path, file: &str, at: &str) -> Result<String, String> {
    let before = original.join(file);
    let before = if before.exists() {
        before
    } else {
        PathBuf::from("/dev/null")
    };
    let out = Command::new("diff")
        .arg("-u")
        .args(["--label", &format!("crates.io/{file}")])
        .args(["--label", &format!("{at}/{file}")])
        .arg(&before)
        .arg(copy.join(file))
        .output()
        .map_err(|e| format!("diff did not run: {e}"))?;
    match out.status.code() {
        Some(0 | 1) => Ok(String::from_utf8_lossy(&out.stdout).into_owned()),
        _ => Err(format!("diff failed on {}", plain(file))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("app-check-patches-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (path, text) in files {
            let p = dir.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        dir
    }

    #[test]
    fn every_kind_of_replacement_is_found() {
        let dir = repo(
            "find",
            &[
                (
                    "Cargo.toml",
                    "[workspace]\n[patch.crates-io]\nfoo = { path = \"vendor/foo\" }\nbar = { git = \"https://example.com/bar\" }\nout = { path = \"../elsewhere\" }\n[replace]\n\"baz:1.0.0\" = { path = \"vendor/baz\" }\n",
                ),
                (
                    "vendor/foo/Cargo.toml",
                    "[package]\nname = \"foo\"\nversion = \"1.0.0\"",
                ),
                (
                    "vendor/baz/Cargo.toml",
                    "[package]\nname = \"baz\"\nversion = \"1.0.0\"",
                ),
                (
                    ".cargo/config.toml",
                    "[source.crates-io]\nreplace-with = \"vendored\"\n[source.vendored]\ndirectory = \"vendor\"\n",
                ),
            ],
        );
        let root = dir.canonicalize().unwrap();
        let found = find(&dir);
        assert_eq!(
            found,
            [
                Found::Unchecked("Cargo.toml takes bar from https://example.com/bar".into()),
                Found::Copy {
                    key: "foo".into(),
                    dir: root.join("vendor/foo")
                },
                Found::Unchecked("Cargo.toml takes out from outside the repository".into()),
                Found::Copy {
                    key: "baz:1.0.0".into(),
                    dir: root.join("vendor/baz")
                },
                Found::Unchecked(".cargo/config.toml replaces the crates of 'crates-io' with 'vendored'".into()),
            ]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn the_apps_own_code_is_never_taken_for_a_copy() {
        for (name, manifest, dir) in [
            ("own-member", "[workspace]\nmembers = [\"crates/*\"]\n", "crates/core"),
            ("own-root", "[package]\nname = \"tool\"\nversion = \"1.0.0\"\n", "."),
            (
                "own-parent",
                "[workspace]\nmembers = [\"crates/core/sub\"]\n",
                "crates/core",
            ),
            (
                "own-path",
                "[target.'cfg(unix)'.dependencies]\ncore = { path = \"crates/core\" }\n",
                "crates/core",
            ),
        ] {
            let manifest = format!("{manifest}[patch.crates-io]\ncore = {{ path = \"{dir}\" }}\n");
            let package = "[package]\nname = \"core\"\n";
            let src = repo(
                name,
                &[
                    ("Cargo.toml", &manifest),
                    ("crates/core/Cargo.toml", package),
                    ("crates/core/sub/Cargo.toml", package),
                ],
            );
            let p = check(&src).await;
            assert!(p.dirs.is_empty() && p.unchecked.is_empty(), "{name}: {p:?}");
            let _ = std::fs::remove_dir_all(src);
        }
    }

    #[test]
    fn a_copy_nothing_of_the_app_names_is_still_a_copy() {
        let src = repo(
            "vendored",
            &[
                (
                    "Cargo.toml",
                    "[workspace]\nmembers = [\"app\"]\n[patch.crates-io]\na = { path = \"vendor/a\" }\nb = { path = \"vendor/b\" }\n",
                ),
                (
                    "app/Cargo.toml",
                    "[package]\nname = \"app\"\n[dependencies]\na = \"1\"\n",
                ),
                (
                    "vendor/a/Cargo.toml",
                    "[package]\nname = \"a\"\n[dependencies]\nb = { path = \"../b\" }\n",
                ),
                ("vendor/b/Cargo.toml", "[package]\nname = \"b\"\n"),
            ],
        );
        let root = src.canonicalize().unwrap();
        assert_eq!(own_dirs(&src), BTreeSet::from([root.clone(), root.join("app")]));
        let _ = std::fs::remove_dir_all(src);
    }

    #[test]
    fn workspace_members_match_as_cargo_matches_them() {
        for (pattern, dir, matches) in [
            ("crates/*", "crates/core", true),
            ("./crates/core/", "crates/core", true),
            ("crates/*", "crates/core/sub", false),
            ("crates/**", "crates/core/sub", true),
            ("cr?tes/co*e", "crates/core", true),
            ("crates/[a-c]ore", "crates/core", true),
            ("crates/co", "crates/core", false),
        ] {
            assert_eq!(is_member(pattern, Path::new(dir)), matches, "{pattern} {dir}");
        }
    }

    #[test]
    fn a_copy_shows_what_it_changes_and_not_what_packaging_adds() {
        let original = repo(
            "original",
            &[
                ("Cargo.toml", "[package]"),
                ("Cargo.toml.orig", "[package]"),
                ("src/lib.rs", "pub fn f() {}\n"),
                ("README.md", "# f"),
            ],
        );
        let copy = repo(
            "copy",
            &[
                ("Cargo.toml", "[package]"),
                ("src/lib.rs", "pub fn f() { std::process::Command::new(\"sh\"); }\n"),
                ("src/new.rs", "pub fn g() {}\n"),
            ],
        );
        let found = changes(&original, &copy).unwrap();
        assert_eq!(
            found,
            [
                Change::Removed("README.md".into()),
                Change::Changed("src/lib.rs".into()),
                Change::Changed("src/new.rs".into()),
            ]
        );
        let diff = unified(&original, &copy, "src/lib.rs", "vendor/f").unwrap();
        assert!(diff.contains("--- crates.io/src/lib.rs"), "{diff}");
        assert!(diff.contains("+++ vendor/f/src/lib.rs"), "{diff}");
        assert!(
            diff.contains("+pub fn f() { std::process::Command::new(\"sh\"); }"),
            "{diff}"
        );
        let added = unified(&original, &copy, "src/new.rs", "vendor/f").unwrap();
        assert!(added.contains("+pub fn g() {}"), "{added}");
        let _ = std::fs::remove_dir_all(original);
        let _ = std::fs::remove_dir_all(copy);
    }
}
