//! cargo-deny on the app's dependencies: serious known vulnerabilities and
//! crates from outside crates.io.

use crate::patches::Patches;
use crate::{Check, DEPENDENCIES, Outcome, plain};
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn check(src: &Path, config: &Path, patches: &Patches) -> Check {
    with_patches(deny(src, config), patches)
}

fn deny(src: &Path, config: &Path) -> Check {
    let manifest = src.join("Cargo.toml");
    if !manifest.exists() {
        return Check::new(
            DEPENDENCIES,
            Outcome::Human,
            "No Cargo.toml at the repository's root to check.",
        );
    }
    let deny = std::env::var("CARGO_DENY").unwrap_or_else(|_| "cargo-deny".into());
    let ran = toolchain().and_then(|bin| {
        let _aside = SetAside::new(src)?;
        command(&deny, &manifest, config, &bin).output()
    });
    match ran {
        Ok(out) => judge(&String::from_utf8_lossy(&out.stderr), out.status.success()),
        Err(e) => Check::new(
            DEPENDENCIES,
            Outcome::Human,
            format!("cargo-deny did not run: {}", plain(&e.to_string())),
        ),
    }
}

fn toolchain() -> std::io::Result<PathBuf> {
    let out = Command::new("rustc")
        .current_dir(std::env::temp_dir())
        .args(["--print", "sysroot"])
        .output()?;
    let bin = Path::new(String::from_utf8_lossy(&out.stdout).trim()).join("bin");
    if !out.status.success() || !bin.is_absolute() {
        return Err(std::io::Error::other("the Rust toolchain was not found"));
    }
    Ok(bin)
}

struct SetAside {
    held: PathBuf,
    moved: Vec<(PathBuf, PathBuf)>,
}

const SETTINGS: [&str; 3] = [".cargo", "rust-toolchain", "rust-toolchain.toml"];

impl SetAside {
    fn new(src: &Path) -> std::io::Result<SetAside> {
        let mut held = src.as_os_str().to_owned();
        held.push(".aside");
        let held = PathBuf::from(held);
        std::fs::create_dir(&held)?;
        let mut aside = SetAside {
            held,
            moved: Vec::new(),
        };
        for name in SETTINGS {
            let (from, to) = (src.join(name), aside.held.join(name));
            if from.symlink_metadata().is_ok() {
                std::fs::rename(&from, &to)?;
                aside.moved.push((from, to));
            }
        }
        Ok(aside)
    }
}

impl Drop for SetAside {
    fn drop(&mut self) {
        for (from, to) in &self.moved {
            let _ = std::fs::rename(to, from);
        }
        let _ = std::fs::remove_dir(&self.held);
    }
}

/// cargo-deny runs `cargo metadata` in the app's folder, so the app's own
/// settings must not apply: only these variables are passed on, and they name
/// the real `cargo` and `rustc`.
fn command(deny: &str, manifest: &Path, config: &Path, bin: &Path) -> Command {
    let mut c = Command::new(deny);
    c.current_dir(std::env::temp_dir());
    own_tools(&mut c, bin);
    c.arg("--manifest-path")
        .arg(manifest)
        .args(["--format", "json", "--log-level", "error", "--config"])
        .arg(config)
        .args(["check", "advisories", "sources"]);
    c
}

fn own_tools(c: &mut Command, bin: &Path) {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::iter::once(bin.to_path_buf()).chain(std::env::split_paths(&path));
    c.env_clear()
        .envs(PASSED_ON.iter().filter_map(|v| Some((v, std::env::var_os(v)?))))
        .envs(NO_RUSTC_WRAPPER.map(|v| (v, "")))
        .env("CARGO", bin.join(format!("cargo{}", std::env::consts::EXE_SUFFIX)))
        .env("RUSTC", bin.join(format!("rustc{}", std::env::consts::EXE_SUFFIX)))
        .env("PATH", std::env::join_paths(dirs).unwrap_or(path));
}

const PASSED_ON: [&str; 9] = [
    "HOME",
    "USERPROFILE",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "TMPDIR",
    "TEMP",
    "TMP",
    "SYSTEMROOT",
    "LANG",
];

const NO_RUSTC_WRAPPER: [&str; 4] = [
    "RUSTC_WRAPPER",
    "CARGO_BUILD_RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
];

/// cargo-deny's codes for a crate with an advisory or a yanked release.
/// Only a serious vulnerability is told; the rest do not concern the
/// listing. A crate from outside crates.io still needs a look.
const ADVISORY_CODES: [&str; 5] = ["vulnerability", "unmaintained", "unsound", "notice", "yanked"];

/// A CVSS vector for a flaw reachable over the network that can expose or
/// change data: the registry's rule for Vulnerable dependencies.
fn serious(vector: &str) -> bool {
    let part = |key: &str| vector.split('/').find_map(|p| p.strip_prefix(key));
    let high = |keys: [&str; 4]| keys.iter().any(|k| part(k) == Some("H"));
    part("AV:") == Some("N") && high(["C:", "I:", "VC:", "VI:"])
}

/// The check for cargo-deny's JSON lines on stderr and whether it succeeded.
fn judge(stderr: &str, success: bool) -> Check {
    let mut errors = Vec::new();
    let mut only_advisories = true;
    let mut summary = false;
    let mut passed_over = false;
    for line in stderr.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        match v["type"].as_str() {
            Some("summary") => summary = true,
            Some("diagnostic") if v["fields"]["severity"] == "error" => {
                let f = &v["fields"];
                let code = f["code"].as_str().unwrap_or_default();
                if ADVISORY_CODES.contains(&code) {
                    let vector = f["advisory"]["cvss"].as_str().unwrap_or_default();
                    if code != "vulnerability" || !serious(vector) {
                        passed_over = true;
                        continue;
                    }
                } else {
                    only_advisories = false;
                }
                let message = f["message"].as_str().unwrap_or("an error");
                let text = match f["advisory"]["id"].as_str() {
                    Some(id) => format!("{id}: {message}"),
                    None => message.to_string(),
                };
                if !errors.contains(&text) {
                    errors.push(text);
                }
            }
            _ => {}
        }
    }
    if !errors.is_empty() {
        let shown: Vec<String> = errors.iter().take(6).map(|e| plain(e)).collect();
        let more = errors.len().saturating_sub(shown.len());
        let more = if more > 0 {
            format!("; and {more} more")
        } else {
            String::new()
        };
        return if only_advisories {
            Check::new(
                DEPENDENCIES,
                Outcome::Noted,
                format!(
                    "cargo-deny found {}: {}{more}. This does not stop the listing. A release that still has one 3 months after a fixed version of the crate came out is labelled Vulnerable dependencies.",
                    serious_count(errors.len()),
                    shown.join("; ")
                ),
            )
        } else {
            Check::new(
                DEPENDENCIES,
                Outcome::Human,
                format!("cargo-deny found {}: {}{more}.", count(errors.len()), shown.join("; ")),
            )
        };
    }
    if !summary || !(success || passed_over) {
        let last = stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("no output");
        return Check::new(
            DEPENDENCIES,
            Outcome::Human,
            format!("cargo-deny could not check them: {}", plain(last)),
        );
    }
    Check::new(
        DEPENDENCIES,
        Outcome::Pass,
        "cargo-deny: no serious known vulnerabilities, and every crate is from crates.io.",
    )
}

/// The cargo-deny check with what cargo-deny cannot see: crates the app
/// builds from copies in its own repository.
fn with_patches(check: Check, p: &Patches) -> Check {
    if p.copies.is_empty() && p.unchecked.is_empty() {
        return check;
    }
    let mut detail = if check.outcome == Outcome::Pass {
        "cargo-deny: no serious known vulnerabilities.".to_string()
    } else {
        check.detail
    };
    if !p.copies.is_empty() {
        detail.push_str(&format!(
            " It builds {} from copies in its repository instead of from crates.io, and the source review reads what they change: {}.",
            crates(p.copies.len()),
            list(&p.copies)
        ));
    }
    let mut outcome = check.outcome;
    if !p.unchecked.is_empty() {
        detail.push_str(&format!(" Not compared with crates.io: {}.", list(&p.unchecked)));
        outcome = outcome.max(Outcome::Human);
    }
    Check::new(DEPENDENCIES, outcome, detail)
}

fn list(items: &[String]) -> String {
    let shown = items.iter().take(6).cloned().collect::<Vec<_>>().join("; ");
    match items.len().saturating_sub(6) {
        0 => shown,
        more => format!("{shown}; and {more} more"),
    }
}

fn crates(n: usize) -> String {
    if n == 1 {
        "1 crate".into()
    } else {
        format!("{n} crates")
    }
}

fn serious_count(n: usize) -> String {
    if n == 1 {
        "1 serious vulnerability".into()
    } else {
        format!("{n} serious vulnerabilities")
    }
}

fn count(n: usize) -> String {
    if n == 1 {
        "1 problem".into()
    } else {
        format!("{n} problems")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUMMARY: &str = r#"{"fields":{"advisories":{"errors":0}},"type":"summary"}"#;

    fn app(name: &str, settings: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("app-check-deny-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["src", ".cargo", "tool"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"tool\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n",
        )
        .unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(
            dir.join(".cargo/config.toml"),
            settings.replace("TOOL", if cfg!(windows) { "tool/t.cmd" } else { "tool/t.sh" }),
        )
        .unwrap();
        std::fs::write(dir.join("tool/t.cmd"), "@echo ran> \"%~dp0ran.txt\"\r\n@exit 1\r\n").unwrap();
        let script = dir.join("tool/t.sh");
        std::fs::write(&script, "#!/bin/sh\necho ran > \"$(dirname \"$0\")/ran.txt\"\nexit 1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        dir
    }

    fn metadata(dir: &Path, prepare: impl FnOnce(&mut Command)) -> bool {
        let mut c = Command::new(toolchain().unwrap().join("cargo"));
        prepare(&mut c);
        c.current_dir(dir)
            .args(["metadata", "--offline", "--format-version", "1"])
            .output()
            .unwrap();
        dir.join("tool/ran.txt").exists()
    }

    const NAMES_A_TOOL: [(&str, &str); 3] = [
        ("rustc", "[build]\nrustc = \"TOOL\"\n"),
        ("wrapper", "[build]\nrustc-wrapper = \"TOOL\"\n"),
        ("workspace-wrapper", "[build]\nrustc-workspace-wrapper = \"TOOL\"\n"),
    ];

    #[test]
    fn only_our_own_tools_run_with_our_environment() {
        let bin = toolchain().unwrap();
        for (name, settings) in NAMES_A_TOOL {
            let dir = app(name, settings);
            let ran = metadata(&dir, |c| own_tools(c, &bin));
            let _ = std::fs::remove_dir_all(&dir);
            assert!(!ran, "{name}");
        }
    }

    #[test]
    fn the_apps_settings_are_set_aside_and_put_back() {
        let dir = app("aside", NAMES_A_TOOL[0].1);
        std::fs::write(dir.join("rust-toolchain.toml"), "[toolchain]\n").unwrap();
        let aside = SetAside::new(&dir).unwrap();
        assert!(SETTINGS.iter().all(|s| !dir.join(s).exists()));
        assert!(!metadata(&dir, |_| {}), "nothing names a tool now");
        drop(aside);
        assert!(dir.join(".cargo/config.toml").exists() && dir.join("rust-toolchain.toml").exists());
        assert!(metadata(&dir, |_| {}), "the test's settings do name a tool");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_other_variable_is_passed_on() {
        let c = command(
            "cargo-deny",
            Path::new("/app/Cargo.toml"),
            Path::new("/deny.toml"),
            Path::new("/bin"),
        );
        for (name, _) in c.get_envs() {
            let name = name.to_str().unwrap();
            assert!(
                PASSED_ON.contains(&name)
                    || NO_RUSTC_WRAPPER.contains(&name)
                    || ["CARGO", "RUSTC", "PATH"].contains(&name),
                "{name}"
            );
        }
    }

    #[test]
    fn a_clean_graph_passes() {
        assert_eq!(judge(SUMMARY, true).outcome, Outcome::Pass);
    }

    const VULN: &str = r#"{"fields":{"severity":"error","code":"vulnerability","message":"Buffer overflow in SmallVec::insert_many","advisory":{"id":"RUSTSEC-2021-0003","cvss":"CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H"}},"type":"diagnostic"}"#;
    const LOCAL: &str = r#"{"fields":{"severity":"error","code":"vulnerability","message":"Potential segfault in the time crate","advisory":{"id":"RUSTSEC-2020-0071","cvss":"CVSS:3.1/AV:L/AC:L/PR:N/UI:N/S:U/C:N/I:N/A:H"}},"type":"diagnostic"}"#;
    const YANKED: &str = r#"{"fields":{"severity":"error","code":"yanked","message":"detected yanked crate (try `cargo update -p foo`)","advisory":null},"type":"diagnostic"}"#;

    #[test]
    fn a_serious_vulnerability_is_noted_without_stopping_the_listing() {
        let c = judge(&format!("{VULN}\n{LOCAL}\n{YANKED}\n{SUMMARY}"), false);
        assert_eq!(c.outcome, Outcome::Noted);
        assert!(
            c.detail.starts_with(
                "cargo-deny found 1 serious vulnerability: RUSTSEC-2021-0003: Buffer overflow in SmallVec::insert_many. "
            ),
            "{}",
            c.detail
        );
    }

    #[test]
    fn other_advisories_and_yanked_crates_pass() {
        let c = judge(&format!("{LOCAL}\n{YANKED}\n{SUMMARY}"), false);
        assert_eq!(c.outcome, Outcome::Pass);
        assert_eq!(
            c.detail,
            "cargo-deny: no serious known vulnerabilities, and every crate is from crates.io."
        );
    }

    #[test]
    fn only_a_network_flaw_with_high_impact_on_data_is_serious() {
        assert!(serious("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:N/I:H/A:N"));
        assert!(serious(
            "CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:H/VI:N/VA:N/SC:N/SI:N/SA:N"
        ));
        assert!(!serious("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:L/I:L/A:H"));
        assert!(!serious("CVSS:3.1/AV:L/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H"));
        assert!(!serious(""));
    }

    #[test]
    fn a_crate_from_elsewhere_needs_a_maintainer() {
        let git = r#"{"fields":{"severity":"error","code":"source-not-allowed","message":"detected 'git' source"},"type":"diagnostic"}"#;
        let c = judge(&format!("{VULN}\n{git}\n{SUMMARY}"), false);
        assert_eq!(c.outcome, Outcome::Human);
        assert_eq!(
            c.detail,
            "cargo-deny found 2 problems: RUSTSEC-2021-0003: Buffer overflow in SmallVec::insert_many; detected 'git' source."
        );
    }

    #[test]
    fn a_failed_run_is_not_a_pass() {
        let c = judge("error: failed to load manifest", false);
        assert_eq!(c.outcome, Outcome::Human);
        assert!(c.detail.ends_with("error: failed to load manifest"), "{}", c.detail);
    }

    #[test]
    fn copies_of_crates_are_named_instead_of_claiming_crates_io() {
        let copied = Patches {
            copies: vec!["gpui-base 1.0.0 in vendor/gpui-base, 30 files changed from crates.io".into()],
            ..Patches::default()
        };
        let c = with_patches(judge(SUMMARY, true), &copied);
        assert_eq!(c.outcome, Outcome::Pass);
        assert!(!c.detail.contains("every crate is from crates.io"), "{}", c.detail);
        assert!(
            c.detail.ends_with(
                "It builds 1 crate from copies in its repository instead of from crates.io, and the source review reads what they change: gpui-base 1.0.0 in vendor/gpui-base, 30 files changed from crates.io."
            ),
            "{}",
            c.detail
        );
    }

    #[test]
    fn a_replacement_that_cannot_be_compared_needs_a_maintainer() {
        let unchecked = Patches {
            unchecked: vec!["Cargo.toml takes foo from https://example.com/foo".into()],
            ..Patches::default()
        };
        let c = with_patches(judge(SUMMARY, true), &unchecked);
        assert_eq!(c.outcome, Outcome::Human);
        assert!(
            c.detail
                .ends_with("Not compared with crates.io: Cargo.toml takes foo from https://example.com/foo."),
            "{}",
            c.detail
        );
    }
}
