//! Which files of a repository Claude reads, within a budget.

use crate::patches::Patches;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// About 70,000 tokens of source. Claude Haiku 5.5's tokenizer counts about
/// 2.5 characters of code a token, and a prompt over 100,000 tokens costs
/// five times as much.
pub const BUDGET: usize = 170_000;
/// The most prompts of [`BUDGET`] an app's files that matter are spread over.
pub const MAX_PROMPTS: usize = 3;
/// A single file larger than this is listed but not read.
const MAX_FILE: usize = 300_000;

/// Text in Rust code that touches the network, other programs, the file
/// system outside the app's own data, or hides what it does.
const RISKY: [&str; 34] = [
    "Command::new",
    "process::Command",
    "std::net",
    "TcpStream",
    "UdpSocket",
    "reqwest",
    "ureq",
    "hyper",
    "curl",
    "include_bytes!",
    "include_str!",
    "base64",
    "from_utf8",
    "unsafe",
    "libc::",
    "dlopen",
    "libloading",
    "env::var",
    "home_dir",
    ".ssh",
    "autostart",
    "crontab",
    "LaunchAgents",
    "CurrentVersion\\\\Run",
    "set_permissions",
    "ptrace",
    "self_update",
    "download",
    "upload",
    "webhook",
    "keyring",
    "cookies",
    "wallet",
    "xor",
];

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Priority {
    /// Runs at build or install time, or says how releases are built.
    Build,
    /// What a local copy of a crates.io crate changes in it.
    Patch,
    /// A procedural macro: runs inside the compiler.
    Macro,
    /// Rust code with some of [`RISKY`].
    Risky(std::cmp::Reverse<usize>),
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct File {
    pub path: String,
    pub text: String,
    pub priority: Priority,
}

#[derive(Serialize, Deserialize)]
pub struct Collected {
    /// The files for each prompt, each within [`BUDGET`].
    pub prompts: Vec<Vec<File>>,
    /// Files that matter which did not fit or could not be read.
    pub missed: Vec<String>,
    /// Ordinary Rust files left out to stay in budget.
    pub left_out: usize,
}

impl Collected {
    pub fn files(&self) -> impl Iterator<Item = &File> {
        self.prompts.iter().flatten()
    }
}

/// The files of `root` worth reading, with the copies of crates.io crates in
/// `patches` read as their diffs.
pub fn collect(root: &Path, patches: &Patches) -> Collected {
    let Tree { files: paths, links } = walk(root);
    let macro_dirs = macro_dirs(root, &paths);
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let copies: Vec<&Path> = patches
        .dirs
        .iter()
        .filter_map(|d| d.strip_prefix(&canonical).ok())
        .collect();
    let mut found = patches.diffs.clone();
    let mut missed: Vec<String> = unread_links(root, &links, &macro_dirs)
        .into_iter()
        .map(|l| format!("{l} (a link)"))
        .collect();
    for rel in paths {
        if copies.iter().any(|c| rel.starts_with(c)) {
            continue;
        }
        let name = rel.to_string_lossy().replace('\\', "/");
        let Some(priority) = priority(&rel, &macro_dirs) else {
            continue;
        };
        match std::fs::read(root.join(&rel)) {
            Ok(bytes) if bytes.len() > MAX_FILE => missed.push(format!("{name} (too large)")),
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(text) => {
                    let priority = match priority {
                        Priority::Other if name.ends_with(".rs") && !is_test(&rel) => {
                            let hits = RISKY.iter().filter(|r| text.contains(*r)).count();
                            if hits > 0 {
                                Priority::Risky(std::cmp::Reverse(hits))
                            } else {
                                Priority::Other
                            }
                        }
                        p => p,
                    };
                    found.push(File {
                        path: name,
                        text,
                        priority,
                    });
                }
                Err(_) => missed.push(format!("{name} (not text)")),
            },
            Err(e) => missed.push(format!("{name} ({e})")),
        }
    }
    found.sort_by(|a, b| a.priority.cmp(&b.priority).then_with(|| a.path.cmp(&b.path)));
    let mut prompts: Vec<(usize, Vec<File>)> = vec![(0, Vec::new())];
    let mut left_out = 0;
    for f in found {
        let size = f.text.len();
        if let Some((used, files)) = prompts.iter_mut().find(|(used, _)| used + size <= BUDGET) {
            *used += size;
            files.push(f);
        } else if f.priority == Priority::Other {
            left_out += 1;
        } else if prompts.len() < MAX_PROMPTS && size <= BUDGET {
            prompts.push((size, vec![f]));
        } else {
            missed.push(format!("{} (over the budget)", f.path));
        }
    }
    let prompts = prompts
        .into_iter()
        .map(|(_, files)| files)
        .filter(|files| !files.is_empty())
        .collect();
    Collected {
        prompts,
        missed,
        left_out,
    }
}

/// Test code, which is not in the programs people install: read when it
/// fits, never at the cost of code that is.
fn is_test(rel: &Path) -> bool {
    let name = rel
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    name == "tests.rs" || name.ends_with("_tests.rs") || rel.components().any(|c| c.as_os_str() == "tests")
}

/// The folders of proc-macro crates among `paths`.
pub fn macro_dirs(root: &Path, paths: &[PathBuf]) -> Vec<PathBuf> {
    paths
        .iter()
        .filter(|p| p.file_name().is_some_and(|n| n == "Cargo.toml"))
        .filter(|p| {
            std::fs::read_to_string(root.join(p)).is_ok_and(|t| {
                t.lines().any(|l| {
                    l.replace(' ', "").starts_with("proc-macro=true") || l.replace(' ', "") == "proc_macro=true"
                })
            })
        })
        .filter_map(|p| p.parent().map(Path::to_path_buf))
        .collect()
}

#[derive(Default)]
pub struct Tree {
    pub files: Vec<PathBuf>,
    pub links: Vec<PathBuf>,
}

/// Every file and symbolic link under `root`, relative to it, leaving out
/// version control.
pub fn walk(root: &Path) -> Tree {
    let mut tree = Tree::default();
    walk_in(root, root, &mut tree);
    tree
}

fn walk_in(root: &Path, dir: &Path, tree: &mut Tree) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let path = e.path();
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            if e.file_name() != ".git" {
                walk_in(root, &path, tree);
            }
        } else if let Ok(rel) = path.strip_prefix(root) {
            let list = if kind.is_symlink() {
                &mut tree.links
            } else {
                &mut tree.files
            };
            list.push(rel.to_path_buf());
        }
    }
}

pub fn unread_links(root: &Path, links: &[PathBuf], macro_dirs: &[PathBuf]) -> Vec<String> {
    let Ok(canonical) = root.canonicalize() else {
        return Vec::new();
    };
    let is_read = |link: &Path| {
        root.join(link).canonicalize().is_ok_and(|to| {
            to.strip_prefix(&canonical)
                .is_ok_and(|rel| !rel.starts_with(".git") && (to.is_dir() || priority(rel, macro_dirs).is_some()))
        })
    };
    links
        .iter()
        .filter(|l| priority(l, macro_dirs).is_some() && !is_read(l))
        .map(|l| l.to_string_lossy().replace('\\', "/"))
        .collect()
}

/// How much a file matters, or `None` when it is not worth reading.
pub fn priority(rel: &Path, macro_dirs: &[PathBuf]) -> Option<Priority> {
    let name = rel.file_name()?.to_string_lossy().to_lowercase();
    let path = rel.to_string_lossy().replace('\\', "/").to_lowercase();
    let ext = rel
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let build = (name == "build.rs" && !rel.components().any(|c| c.as_os_str() == "src"))
        || name == "cargo.toml"
        || name == "makefile"
        || name == "justfile"
        || name.starts_with("rust-toolchain")
        || path.starts_with(".cargo/")
        || path.contains("/.cargo/")
        || (path.starts_with(".github/workflows/") && matches!(ext.as_str(), "yml" | "yaml"))
        || matches!(ext.as_str(), "sh" | "ps1" | "bash" | "bat" | "cmd")
        || (name.starts_with("install") && ext != "rs");
    if build {
        return Some(Priority::Build);
    }
    if ext != "rs" {
        return None;
    }
    if macro_dirs.iter().any(|d| rel.starts_with(d)) {
        return Some(Priority::Macro);
    }
    Some(Priority::Other)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(files: &[(&str, &str)]) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("app-check-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (path, text) in files {
            let p = dir.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        dir
    }

    #[test]
    fn build_scripts_and_macros_come_first_then_risky_code() {
        let dir = repo(&[
            ("Cargo.toml", "[package]\nname = \"tool\""),
            ("build.rs", "fn main() {}"),
            ("macros/Cargo.toml", "[lib]\nproc-macro = true"),
            ("macros/src/lib.rs", "// macro"),
            ("src/main.rs", "fn main() {}"),
            (
                "src/net.rs",
                "use std::net::TcpStream; fn f() { Command::new(\"sh\"); }",
            ),
            ("README.md", "# tool"),
            (".git/config", "[core]"),
            ("src/target/x.rs", "fn x() {}"),
        ]);
        let c = collect(&dir, &Patches::default());
        let order: Vec<&str> = c.files().map(|f| f.path.as_str()).collect();
        assert_eq!(
            order,
            [
                "Cargo.toml",
                "build.rs",
                "macros/Cargo.toml",
                "macros/src/lib.rs",
                "src/net.rs",
                "src/main.rs",
                "src/target/x.rs"
            ]
        );
        assert!(c.missed.is_empty() && c.left_out == 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_rust_file_that_was_not_read_is_named() {
        let big = "x".repeat(MAX_FILE + 1);
        let dir = repo(&[("src/main.rs", big.as_str()), ("src/latin.rs", "")]);
        std::fs::write(dir.join("src/latin.rs"), b"// caf\xe9\n").unwrap();
        let c = collect(&dir, &Patches::default());
        assert_eq!(c.missed, ["src/latin.rs (not text)", "src/main.rs (too large)"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_text_nobody_reads_is_named() {
        let dir = repo(&[
            ("docs/net.txt", "use std::net::TcpStream;"),
            ("shared/util.rs", "fn util() {}"),
            ("src/main.rs", "fn main() {}"),
        ]);
        for (to, link) in [
            ("../docs/net.txt", "net.rs"),
            ("../shared/util.rs", "util.rs"),
            ("/etc/hostname", "out.rs"),
        ] {
            std::os::unix::fs::symlink(to, dir.join("src").join(link)).unwrap();
        }
        let c = collect(&dir, &Patches::default());
        assert_eq!(c.missed, ["src/net.rs (a link)", "src/out.rs (a link)"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_install_script_is_build_code_and_a_rust_module_named_install_is_not() {
        for script in ["install", "install.sh", "installer.ps1", "scripts/install.py"] {
            assert_eq!(priority(Path::new(script), &[]), Some(Priority::Build), "{script}");
        }
        assert_eq!(priority(Path::new("src/update/install.rs"), &[]), Some(Priority::Other));
    }

    #[test]
    fn a_build_script_is_build_code_and_a_rust_module_named_build_is_not() {
        for script in ["build.rs", "crates/core/build.rs", "vendor/foo/build.rs"] {
            assert_eq!(priority(Path::new(script), &[]), Some(Priority::Build), "{script}");
        }
        for module in ["src/config/build.rs", "crates/core/src/build.rs"] {
            assert_eq!(priority(Path::new(module), &[]), Some(Priority::Other), "{module}");
        }
    }

    #[test]
    fn test_code_is_not_ranked_with_risky_code() {
        let net = "use std::net::TcpStream;";
        let dir = repo(&[
            ("src/net.rs", net),
            ("src/net/tests.rs", net),
            ("src/net_tests.rs", net),
            ("tests/live.rs", net),
            ("src/a.rs", "fn a() {}"),
        ]);
        let c = collect(&dir, &Patches::default());
        let risky: Vec<&str> = c
            .files()
            .filter(|f| matches!(f.priority, Priority::Risky(_)))
            .map(|f| f.path.as_str())
            .collect();
        assert_eq!(risky, ["src/net.rs"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_copy_of_a_crate_is_read_as_its_diff() {
        let dir = repo(&[
            ("Cargo.toml", "[workspace]"),
            ("src/main.rs", "fn main() {}"),
            ("vendor/foo/src/lib.rs", "use std::net::TcpStream;"),
            ("vendor/foo/build.rs", "fn main() {}"),
        ]);
        let patches = Patches {
            dirs: vec![dir.canonicalize().unwrap().join("vendor/foo")],
            diffs: vec![File {
                path: "vendor/foo (changes from crates.io).diff".into(),
                text: "+fn added() {}".into(),
                priority: Priority::Patch,
            }],
            ..Patches::default()
        };
        let c = collect(&dir, &patches);
        let order: Vec<&str> = c.files().map(|f| f.path.as_str()).collect();
        assert_eq!(
            order,
            ["Cargo.toml", "vendor/foo (changes from crates.io).diff", "src/main.rs"]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn files_that_matter_spread_over_more_prompts_and_ordinary_ones_do_not() {
        let big = "x".repeat(120_000);
        let dir = repo(&[
            ("a/build.rs", big.as_str()),
            ("b/build.rs", big.as_str()),
            ("c/build.rs", big.as_str()),
            ("d/build.rs", big.as_str()),
            ("src/main.rs", big.as_str()),
        ]);
        let c = collect(&dir, &Patches::default());
        let prompts: Vec<Vec<&str>> = c
            .prompts
            .iter()
            .map(|p| p.iter().map(|f| f.path.as_str()).collect())
            .collect();
        assert_eq!(prompts, [["a/build.rs"], ["b/build.rs"], ["c/build.rs"]]);
        assert_eq!(c.missed, ["d/build.rs (over the budget)"]);
        assert_eq!(c.left_out, 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
