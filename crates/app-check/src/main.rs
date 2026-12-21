//! The New app check's look at a submitted app's source, at the release tag
//! Rustyard would install. Each command is its own job, so that the one with
//! the Anthropic key touches nothing of the app but text already collected:
//!
//! - `collect` picks the files Claude reads.
//! - `inspect` runs the free checks: cargo-deny, the fixed rules and the build.
//! - `source` has Claude read what `collect` picked. With `SOURCE_REVIEWS` set
//!   to a folder, it keeps each review Claude finishes there and reuses it for
//!   the same release instead of paying for it again.
//!
//! All read the apps from the `review` job's `review.json` and find each one's
//! clone in `<src-root>/<id>`. `inspect` and `source` write one part per app
//! and check for the `verdict` job. None builds or runs the app's code.

mod build;
mod collect;
mod deny;
mod flags;
mod kept;
mod patches;
mod review;

use collect::Collected;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::ExitCode;

/// The fields of the `review` job's `AppReview` this needs.
#[derive(Deserialize)]
struct App {
    id: String,
    target: Option<Target>,
    #[serde(default)]
    checks: Vec<Prior>,
}

/// A check the `review` job already ran.
#[derive(Deserialize)]
struct Prior {
    outcome: String,
}

#[derive(Deserialize)]
struct Target {
    owner: String,
    repo: String,
    tag: Option<String>,
    #[serde(default)]
    files: Vec<serde_json::Value>,
}

/// The `verdict` job's `Part`.
#[derive(Serialize)]
struct Part {
    app: String,
    check: Check,
}

#[derive(Debug, Serialize)]
pub struct Check {
    name: &'static str,
    outcome: Outcome,
    detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Pass,
    /// Told to people who install the app, such as a crate with a known
    /// vulnerability. It does not stop the listing.
    Noted,
    /// Runs again with the check it waits for.
    Wait,
    Human,
    Fail,
}

pub const SOURCE: &str = "Source review";
pub const DEPENDENCIES: &str = "Dependencies";
pub const BUILD: &str = "Build match";
pub const FLAGS: &str = "Red flags";

const USAGE: &str = "usage: rustyard-app-check collect <review.json> <src-root> <files.json> \
| inspect <review.json> <src-root> <crates-dir> <deny.toml> <out.json> \
| source <review.json> <files.json> <out.json>";

#[derive(Serialize, Deserialize)]
struct Material {
    app: String,
    commit: Option<String>,
    collected: Collected,
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args.as_slice() {
        ["collect", review, root, out] => collect_all(review, Path::new(root), out).await,
        ["inspect", review, root, crates, deny_toml, out] => {
            inspect_all(review, Path::new(root), Path::new(crates), Path::new(deny_toml), out).await
        }
        ["source", review, files, out] => review_all(review, files, out).await,
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))
}

fn write_json(path: &str, value: &impl Serialize) -> Result<(), String> {
    let json = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| format!("{path}: {e}"))
}

fn add(parts: &mut Vec<Part>, app: &str, checks: Vec<Check>) {
    for check in checks {
        println!("{app}: {}: {:?}: {}", check.name, check.outcome, check.detail);
        parts.push(Part {
            app: app.to_string(),
            check,
        });
    }
}

fn no_source(target: &Target) -> &'static str {
    match target.tag {
        None => "No release tag to read the source at.",
        Some(_) => "The source at the release tag could not be fetched.",
    }
}

async fn collect_all(review: &str, root: &Path, out: &str) -> Result<(), String> {
    let mut found = Vec::new();
    for app in read_json::<Vec<App>>(review)? {
        let src = root.join(&app.id);
        if app.target.is_none() || !src.join(".git").exists() {
            continue;
        }
        let patches = patches::check(&src).await;
        let collected = collect::collect(&src, &patches);
        println!("{}: {} files to read", app.id, collected.files().count());
        found.push(Material {
            commit: kept::commit(&src),
            collected,
            app: app.id,
        });
    }
    write_json(out, &found)
}

async fn inspect_all(review: &str, root: &Path, crates: &Path, deny_toml: &Path, out: &str) -> Result<(), String> {
    let mut parts = Vec::new();
    for app in read_json::<Vec<App>>(review)? {
        let Some(target) = app.target else { continue };
        let src = root.join(&app.id);
        let checks = if src.join(".git").exists() {
            let patches = patches::check(&src).await;
            let mut checks = vec![flags::check(&src)];
            if !target.files.is_empty() {
                checks.push(build::check(&src, &crates.join(&app.id)));
            }
            checks.push(deny::check(&src, deny_toml, &patches));
            checks
        } else {
            [DEPENDENCIES, FLAGS, BUILD]
                .map(|name| Check::new(name, Outcome::Human, no_source(&target)))
                .into()
        };
        add(&mut parts, &app.id, checks);
    }
    write_json(out, &parts)
}

async fn review_all(review: &str, files: &str, out: &str) -> Result<(), String> {
    let found: Vec<Material> = read_json(files)?;
    let client = std::env::var("ANTHROPIC_API_KEY")
        .is_ok_and(|k| !k.is_empty())
        .then(anthropic::Client::from_env)
        .and_then(Result::ok);
    let limit = std::env::var("CLAUDE_LIMIT").ok().filter(|l| !l.is_empty());
    let reviews = std::env::var_os("SOURCE_REVIEWS")
        .filter(|d| !d.is_empty())
        .map(std::path::PathBuf::from);
    let mut parts = Vec::new();
    for app in read_json::<Vec<App>>(review)? {
        let Some(target) = app.target else { continue };
        let check = match found.iter().find(|m| m.app == app.id) {
            None => Check::new(SOURCE, Outcome::Human, no_source(&target)),
            Some(m) => {
                let repo = format!("{}/{}", target.owner, target.repo);
                let release = reviews.as_deref().zip(m.commit.as_deref());
                let earlier = release.and_then(|(dir, commit)| kept::read(dir, &repo, commit));
                match (gate(&app.checks, limit.as_deref(), earlier), &client) {
                    (Some(held), _) => held,
                    (None, Some(c)) => {
                        let check = review::review(c, &repo, &m.collected).await;
                        if let Some((dir, commit)) = release {
                            kept::write(dir, &repo, commit, &check);
                        }
                        check
                    }
                    (None, None) => Check::new(SOURCE, Outcome::Human, "Not reviewed: `ANTHROPIC_API_KEY` is not set."),
                }
            }
        };
        add(&mut parts, &app.id, vec![check]);
    }
    write_json(out, &parts)
}

/// Why Claude does not review an app now, if it does not. Claude is paid
/// for, so it does not read an app that a check the `review` job ran already
/// failed, and it reads only within the workflow's limits (`limit`: why not). An `earlier` review of
/// the same release stands in for it, asked or not. A check that
/// needs a maintainer does not hold it back: the maintainer decides with the
/// review.
fn gate(prior: &[Prior], limit: Option<&str>, earlier: Option<Check>) -> Option<Check> {
    let any = |o: &str| prior.iter().any(|p| p.outcome == o);
    if any("fail") {
        return Some(Check::new(SOURCE, Outcome::Human, "Not run: another check failed."));
    }
    if any("wait") {
        return Some(Check::new(SOURCE, Outcome::Wait, "Runs once the other checks pass."));
    }
    if earlier.is_some() {
        return earlier;
    }
    limit.map(|why| Check::new(SOURCE, Outcome::Human, format!("Not run: {}", plain(why))))
}

impl Check {
    pub fn new(name: &'static str, outcome: Outcome, detail: impl Into<String>) -> Check {
        Check {
            name,
            outcome,
            detail: detail.into(),
        }
    }
}

/// Text from the source or a tool, safe in a comment: no markup, links or
/// mentions of its own.
pub fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '`' => out.push('\''),
            '|' => out.push('/'),
            '<' => out.push('‹'),
            '>' => out.push('›'),
            '[' => out.push('('),
            ']' => out.push(')'),
            '@' => out.push_str("@\u{2060}"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prior(outcomes: &[&str]) -> Vec<Prior> {
        outcomes.iter().map(|o| Prior { outcome: o.to_string() }).collect()
    }

    #[test]
    fn claude_reads_what_no_other_check_failed() {
        assert!(gate(&prior(&["pass", "pass"]), None, None).is_none());
        assert!(gate(&prior(&["pass", "human"]), None, None).is_none());
        assert_eq!(
            gate(&prior(&["pass", "wait"]), None, None).unwrap().outcome,
            Outcome::Wait
        );
        assert_eq!(
            gate(&prior(&["wait", "fail"]), None, None).unwrap().outcome,
            Outcome::Human
        );
    }

    #[test]
    fn the_workflow_limit_stops_a_review() {
        let held = gate(&prior(&["pass"]), Some("too many checks today."), None).unwrap();
        assert_eq!(
            (held.outcome, held.detail.as_str()),
            (Outcome::Human, "Not run: too many checks today.")
        );
    }

    #[test]
    fn an_earlier_review_of_the_release_stands_in_asked_or_not() {
        let earlier = || {
            Some(Check::new(
                SOURCE,
                Outcome::Pass,
                "From the last review of this release: clean.",
            ))
        };
        let kept = gate(&prior(&["pass"]), Some("paused."), earlier()).unwrap();
        assert_eq!(kept.outcome, Outcome::Pass);
        assert_eq!(gate(&prior(&["pass"]), None, earlier()).unwrap().outcome, Outcome::Pass);
        assert!(gate(&prior(&["pass"]), None, None).is_none());
        assert_eq!(
            gate(&prior(&["fail"]), Some("paused."), earlier()).unwrap().outcome,
            Outcome::Human
        );
        assert_eq!(
            gate(&prior(&["wait"]), Some("paused."), earlier()).unwrap().outcome,
            Outcome::Wait
        );
    }
}
