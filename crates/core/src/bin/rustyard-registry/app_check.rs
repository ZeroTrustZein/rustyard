//! The New app check's commands: `review`, `sandbox` and `verdict`.

use super::json::{read_json, write_json};
use super::{audit, review};
use rustyard_core::policy::{Policy, now_secs};
use std::collections::BTreeMap;
use std::path::Path;

/// Review manifests submitted in a pull request (see `review`), writing the
/// comment to `out`, or an empty file when none needs it. Fails when one is
/// not ready to merge. With `RUSTYARD_RECHECK=true`, set by the workflow for
/// a pull request with the `recheck` label, listed apps are reviewed too.
pub(super) fn review_files(dir: &Path, out: &Path, files: &[&str]) -> Result<(), Vec<String>> {
    let author = std::env::var("PR_AUTHOR").ok().filter(|a| !a.is_empty());
    let pr = review::PullRequest {
        recheck: std::env::var("RUSTYARD_RECHECK").is_ok_and(|v| v == "true"),
        author: author.as_deref(),
    };
    let policy = match std::fs::read_to_string(dir.join("security.toml")) {
        Ok(t) => Policy::parse(&t).map_err(|e| vec![format!("security.toml: {e}")])?,
        Err(_) => Policy::default(),
    };
    let mut vt = review::VirusTotal::from_env();
    let now = now_secs();
    let apps: Vec<audit::AppReview> = files
        .iter()
        .filter_map(|f| {
            review::review_one(
                dir,
                Path::new(f),
                &policy,
                vt.as_mut().map(|v| v as &mut dyn review::Scanner),
                &mut review::GitHub,
                now,
                pr,
            )
        })
        .collect();
    for a in &apps {
        for c in &a.checks {
            println!("{}: {}: {:?}: {}", a.id, c.name, c.outcome, c.detail);
        }
    }
    write_json(out, &apps)
}

/// The sandbox's check for each reviewed app, from the runs the workflow
/// made: `<runs>/<app>/<n>/program` names what ran, and `trace/trace.<pid>`
/// is what `strace -ff` saw.
pub(super) fn sandbox_report(review: &Path, runs: &Path, out: &Path) -> Result<(), Vec<String>> {
    let apps: Vec<audit::AppReview> = read_json(review)?;
    let mut parts = Vec::new();
    for app in &apps {
        let Some(target) = &app.target else { continue };
        let check = |o, d: String| audit::Check::new(audit::SANDBOX, o, d);
        let c = if target.linux.is_none() {
            if target.downloads {
                check(audit::Outcome::Unproven, "No Linux x86-64 build to run.".into())
            } else {
                check(
                    audit::Outcome::Pass,
                    "Nothing to run: it installs through package managers.".into(),
                )
            }
        } else {
            sandbox_check(&runs.join(&app.id))
        };
        println!("{}: {:?}: {}", app.id, c.outcome, c.detail);
        parts.push(audit::Part {
            app: app.id.clone(),
            check: c,
        });
    }
    write_json(out, &parts)
}

fn sandbox_check(dir: &Path) -> audit::Check {
    use audit::Outcome;
    const HOME: &str = "/home/sandbox";
    let check = |o, d: String| audit::Check::new(audit::SANDBOX, o, d);
    let mut started = Vec::new();
    let mut findings: Vec<String> = Vec::new();
    let runs = std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect::<Vec<_>>());
    for run in runs.unwrap_or_default() {
        let Ok(program) = std::fs::read_to_string(run.join("program")) else {
            continue;
        };
        let program = program.trim().to_string();
        let mut traces = BTreeMap::new();
        for f in std::fs::read_dir(run.join("trace")).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().to_string();
            if let Some(pid) = name.strip_prefix("trace.").and_then(|p| p.parse::<u32>().ok()) {
                traces.insert(pid, std::fs::read_to_string(f.path()).unwrap_or_default());
            }
        }
        let trace = audit::program_trace(&traces, &program);
        if audit::sandbox_started(&trace, &program) {
            started.push(program.clone());
        }
        for f in audit::sandbox_findings(&trace, &program, HOME) {
            if !findings.contains(&f) {
                findings.push(f);
            }
        }
    }
    let name = |p: &str| audit::plain(p.rsplit('/').next().unwrap_or(p));
    if !findings.is_empty() {
        let shown: Vec<String> = findings.iter().take(8).map(|f| audit::plain(f)).collect();
        return check(
            Outcome::Human,
            format!(
                "With no network, run with `--help`, `--version` or no arguments, it did more than print: {}.",
                shown.join("; ")
            ),
        );
    }
    if started.is_empty() {
        return check(Outcome::Unproven, "None of its programs started in the sandbox.".into());
    }
    started.sort();
    started.dedup();
    let names: Vec<String> = started.iter().map(|p| format!("'{}'", name(p))).collect();
    check(
        Outcome::Pass,
        format!(
            "Ran {} with `--help`, `--version` and no arguments, with no network and fake credentials in its home: it did nothing a maintainer needs to see.",
            names.join(", ")
        ),
    )
}

/// Combine the review with the other jobs' parts (every `*.json` in
/// `parts`) into the comment. Prints `outcome=` and `until=` lines for
/// `$GITHUB_OUTPUT`.
pub(super) fn verdict(review: &Path, parts: &Path, out: &Path, auto: bool) -> Result<(), Vec<String>> {
    let apps: Vec<audit::AppReview> = read_json(review)?;
    let mut all = Vec::new();
    for f in std::fs::read_dir(parts).into_iter().flatten().flatten() {
        if f.path().extension().is_some_and(|e| e == "json") {
            all.extend(read_json::<Vec<audit::Part>>(&f.path())?);
        }
    }
    let Some(v) = audit::verdict(apps, all, auto) else {
        println!("outcome=none");
        return Ok(());
    };
    std::fs::write(out, &v.comment).map_err(|e| vec![format!("{}: {e}", out.display())])?;
    let outcome = match v.outcome {
        audit::Outcome::Pass | audit::Outcome::Noted | audit::Outcome::Unproven => "pass",
        audit::Outcome::Wait => "wait",
        audit::Outcome::Human => "human",
        audit::Outcome::Fail => "fail",
    };
    println!("outcome={outcome}");
    println!("until={}", v.until.unwrap_or_default());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sandbox_that_started_nothing_does_not_stop_the_listing() {
        let c = sandbox_check(Path::new("/nonexistent/rustyard-sandbox-runs"));
        assert_eq!(c.outcome, audit::Outcome::Unproven);
        assert_eq!(c.detail, "None of its programs started in the sandbox.");
    }
}
