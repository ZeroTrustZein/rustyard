//! Looks applications up on GitHub: the repository, its license and funding,
//! and the release to offer.

use super::icon;
use super::release_files::{Files, files};
use super::validate::{select, validate, without_blocked};
use rustyard_core::manifest::{Kind, Manifest, is_valid_icon};
use rustyard_core::policy::{Policy, established, large, now_secs};
use rustyard_core::registry::{self, App, Meta, RustShare};
use rustyard_core::{funding, github, net, parallel, version, virustotal};
use std::path::Path;

pub(super) fn enrich(m: Manifest, policy: &Policy) -> Result<Option<Resolved>, String> {
    let (owner, repo) = m.github().ok_or("not a GitHub repository")?;
    let at = |e: rustyard_core::Error| format!("{}: {e}", m.id);
    let info = github::repo(owner, repo)
        .map_err(at)?
        .ok_or_else(|| format!("{}: repository not found", m.id))?;
    let mut report = Vec::new();
    let mut warn = Vec::new();
    let root = || github::root_names(owner, repo).map_err(|e| e.to_string());
    report.extend(license_check(info.license.as_ref(), root).map_err(|e| format!("{}: {e}", m.id))?);
    if info.archived {
        report.push("repository is archived".to_string());
    }
    let canon = |u: &str| u.trim_end_matches('/').trim_end_matches(".git").to_lowercase();
    if canon(&info.html_url) != canon(&m.repository) {
        warn.push(format!(
            "the repository is now {}; update `repository` in the manifest",
            info.html_url
        ));
    }

    let langs = github::languages(owner, repo).map_err(at)?;
    let (rust_percent, share) = registry::rust_share(&langs).map_err(|e| format!("{}: {e}", m.id))?;
    if share == RustShare::Partial {
        report.push("partly Rust: Rust is the second largest language, so Oxidize will not suggest it".into());
    }

    let crate_name = match m.packages.get("cargo") {
        Some(c) => Some(c.clone()),
        // Versions before this rule install an application from this crate, and
        // it can be someone else's.
        None if m.kind == Kind::Application => None,
        None => github::raw_file(owner, repo, &info.default_branch, "Cargo.toml")
            .ok()
            .flatten()
            .and_then(|t| toml::from_str::<toml::Value>(&t).ok())
            .and_then(|v| {
                let pkg = v.get("package")?;
                let publish = pkg.get("publish").and_then(|p| p.as_bool()).unwrap_or(true);
                publish.then(|| pkg.get("name")?.as_str().map(str::to_string)).flatten()
            })
            .filter(|c| on_crates_io(c, owner, repo)),
    };

    let (funding, funding_unknown) = match funding_links(owner, repo, &info.default_branch) {
        Ok(links) => (links, false),
        Err(e) => {
            report.push(format!(
                "donations: funding file not read, keeping the previous links: {e}"
            ));
            (Vec::new(), true)
        }
    };
    if !funding.is_empty() {
        let labels: Vec<&str> = funding.iter().map(|l| l.label.as_str()).collect();
        report.push(format!("donations: {}", labels.join(", ")));
    }

    let settled = established(info.stargazers_count, info.created_at.as_deref(), now_secs());
    let large_repo = large(info.stargazers_count, info.created_at.as_deref(), now_secs());
    report.push(if settled { "established" } else { "new project" }.into());
    let latest = github::latest_release(owner, repo).map_err(at)?;
    let recent = || github::recent_releases(owner, repo).map_err(at);
    let picked = pick_release(&m.id, latest, recent, policy, &mut report)?;
    if picked.all_blocked {
        println!("{}: left out: every recent release is blocked", m.id);
        return Ok(None);
    }
    let release = picked.release;
    let default_branch = info.default_branch.clone();
    let release_by_actions: Vec<String> = release
        .iter()
        .flat_map(|r| &r.assets)
        .filter(|a| a.uploader.as_ref().is_some_and(|u| u.kind == "Bot"))
        .map(|a| a.name.clone())
        .collect();
    let uploaded_by_actions = release.as_ref().map(by_actions).unwrap_or_default();
    let found = files(&m, release.as_ref());
    let Files {
        assets: assets_kept,
        platforms,
        lines,
    } = found?;
    report.extend(lines);

    let icon = m
        .icon
        .clone()
        .or_else(|| {
            (info.owner.kind == "Organization")
                .then(|| format!("https://avatars.githubusercontent.com/u/{}?s=128&v=4", info.owner.id))
        })
        .or_else(|| {
            let found = repo_icon(owner, repo, &info.default_branch, &m);
            report.push(match &found {
                Some(url) => format!("icon from the repository: {url}"),
                None => "no icon: set `icon` in the manifest to show one".into(),
            });
            found
        });

    let app = App {
        meta: Meta {
            description: info.description.unwrap_or_default(),
            stars: info.stargazers_count,
            license: info.license.and_then(|l| l.spdx_id).filter(|s| s != "NOASSERTION"),
            homepage: info.homepage.filter(|h| h.starts_with("https://")),
            archived: info.archived,
            pushed_at: info.pushed_at,
            rust_percent,
            crate_name,
            latest_version: release.as_ref().map(|r| r.tag_name.clone()),
            released_at: release.and_then(|r| r.published_at),
            assets: assets_kept,
            tested: Vec::new(),
            features: Vec::new(),
            platforms,
            icon,
            unofficial: m.unofficial.clone(),
            keywords: m.keywords.clone(),
            partial_rust: share == RustShare::Partial,
            repo_id: (info.id != 0).then_some(info.id),
            owner_id: Some(info.owner.id),
            created_at: info.created_at,
            new_project: !settled,
            large_repo,
            attested: Vec::new(),
            uploaded_by_actions: if settled { Vec::new() } else { uploaded_by_actions },
            verified_build: None,
            advisories: Vec::new(),
            funding,
        },
        manifest: m,
    };
    Ok(Some(Resolved {
        app,
        report,
        warn,
        funding_unknown,
        by_actions: release_by_actions,
        default_branch,
    }))
}

/// The sha256 of each file of `release` that a GitHub Actions bot uploaded.
pub(super) fn by_actions(release: &github::Release) -> Vec<String> {
    release
        .assets
        .iter()
        .filter(|a| a.uploader.as_ref().is_some_and(|u| u.kind == "Bot"))
        .filter_map(|a| a.digest.as_deref().and_then(virustotal::sha256_of))
        .map(|sha| sha.to_ascii_lowercase())
        .collect()
}

/// An icon among the repository's own files, for an application with no
/// `icon` and no organisation avatar.
fn repo_icon(owner: &str, repo: &str, branch: &str, m: &Manifest) -> Option<String> {
    let paths = github::file_paths(owner, repo, branch)
        .map_err(|e| eprintln!("{}: listing files for an icon: {e}", m.id))
        .ok()?;
    let mut names = vec![m.id.as_str(), m.name.as_str(), repo];
    names.extend(m.binaries.iter().map(String::as_str));
    icon::find(
        &paths,
        &names,
        |path| format!("https://raw.githubusercontent.com/{owner}/{repo}/HEAD/{path}"),
        |url| net::get_bytes(url, icon::MAX_BYTES).ok(),
    )
    .filter(|url| is_valid_icon(url))
}

pub(super) struct Resolved {
    pub(super) app: App,
    /// What installs on each platform, for the log.
    pub(super) report: Vec<String>,
    /// For a maintainer to look at.
    pub(super) warn: Vec<String>,
    /// The funding file could not be read, so `app.meta.funding` says nothing.
    pub(super) funding_unknown: bool,
    /// The name of each release file GitHub Actions uploaded.
    pub(super) by_actions: Vec<String>,
    pub(super) default_branch: String,
}

#[derive(Debug, Default)]
struct Picked {
    release: Option<github::Release>,
    all_blocked: bool,
}

/// The release to offer: `latest`, unless `security.toml` blocks it. Then
/// the newest recent release that is not blocked. `recent` is called only
/// when `latest` is blocked.
fn pick_release(
    id: &str,
    latest: Option<github::Release>,
    recent: impl FnOnce() -> Result<Vec<github::Release>, String>,
    policy: &Policy,
    report: &mut Vec<String>,
) -> Result<Picked, String> {
    let Some(latest) = latest else {
        return Ok(Picked::default());
    };
    let blocked = |r: &github::Release| policy.blocks_version(id, &r.tag_name).is_some();
    if !blocked(&latest) {
        return Ok(Picked {
            release: Some(latest),
            ..Picked::default()
        });
    }
    report.push(format!("{} is blocked in security.toml", latest.tag_name));
    match recent()?.into_iter().find(|r| !blocked(r)) {
        Some(r) => {
            report.push(format!("offering {} instead", r.tag_name));
            Ok(Picked {
                release: Some(r),
                ..Picked::default()
            })
        }
        None => Ok(Picked {
            all_blocked: true,
            ..Picked::default()
        }),
    }
}

pub(super) fn check(dir: &Path, ids: &[&str]) -> Result<(), Vec<String>> {
    let (manifests, incumbents, policy) = validate(dir)?;
    let total = manifests.len();
    let chosen = without_blocked(select(manifests, ids)?, &policy);
    if chosen.is_empty() {
        println!(
            "{total} manifests and {} incumbents are valid; none to resolve.",
            incumbents.len()
        );
        return Ok(());
    }
    let resolved = resolve(chosen, &policy)?;
    for r in &resolved {
        for w in &r.warn {
            println!("warning: {}: {w}", r.app.manifest.id);
        }
    }
    println!("{} of {total} applications resolve.", resolved.len());
    Ok(())
}

/// The donation links in the repository's funding file, else in the
/// owner's `.github` repository, where GitHub also looks. An error when the
/// answer is unknown, not when there is no file.
fn funding_links(owner: &str, repo: &str, branch: &str) -> rustyard_core::Result<Vec<funding::Link>> {
    let text = funding_text(
        |repo, branch, path| github::raw_file(owner, repo, branch, path),
        repo,
        branch,
    )?;
    Ok(text.map(|t| funding::parse(&t)).unwrap_or_default())
}

/// The funding file `read` finds first. A file that could not be read may be
/// the one that counts, so it stops the search rather than being skipped.
fn funding_text(
    read: impl Fn(&str, &str, &str) -> rustyard_core::Result<Option<String>>,
    repo: &str,
    branch: &str,
) -> rustyard_core::Result<Option<String>> {
    let first = |repo: &str, branch: &str| -> rustyard_core::Result<Option<String>> {
        for path in funding::PATHS {
            if let Some(text) = read(repo, branch, path)? {
                return Ok(Some(text));
            }
        }
        Ok(None)
    };
    match first(repo, branch)? {
        None if repo != ".github" => first(".github", "HEAD"),
        found => Ok(found),
    }
}

/// Rustyard lists open-source applications only. `Ok(Some(_))` is a line
/// for the reviewer when GitHub cannot tell which license the repository
/// has. `root` lists the repository's top level, read only when GitHub
/// found no license, since it misses some layouts (a `LICENSES` folder).
fn license_check(
    license: Option<&github::License>,
    root: impl FnOnce() -> Result<Vec<String>, String>,
) -> Result<Option<String>, String> {
    const UNRECOGNISED: &str = "GitHub does not recognise the license: check that it is open source";
    match license.and_then(|l| l.spdx_id.as_deref()) {
        Some("NOASSERTION") => Ok(Some(UNRECOGNISED.into())),
        Some(_) => Ok(None),
        None if root()?.iter().any(|n| is_license_name(n)) => Ok(Some(UNRECOGNISED.into())),
        None => Err("the repository has no license, so it is not open source: \
             add a LICENSE file with an open-source license"
            .into()),
    }
}

fn is_license_name(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    ["LICENSE", "LICENCE", "COPYING"].iter().any(|p| n.starts_with(p))
}

/// Fetch and check every application, printing what each installs per platform.
fn resolve(manifests: Vec<Manifest>, policy: &Policy) -> Result<Vec<Resolved>, Vec<String>> {
    let (resolved, failed) = resolve_each(manifests, policy);
    if failed.is_empty() {
        Ok(resolved)
    } else {
        Err(failed.into_iter().map(|(_, why)| why).collect())
    }
}

/// Like [`resolve`], with each application that failed apart: its id and why.
pub(super) fn resolve_each(manifests: Vec<Manifest>, policy: &Policy) -> (Vec<Resolved>, Vec<(String, String)>) {
    let results = parallel::map(&manifests, 8, |m| enrich(m.clone(), policy));
    let mut resolved = Vec::new();
    let mut failed = Vec::new();
    for (Manifest { id, .. }, r) in manifests.into_iter().zip(results) {
        match r.unwrap_or_else(|_| Err("worker panicked".into())) {
            Ok(Some(r)) => {
                let app = &r.app;
                println!(
                    "{} {} ({}★, {}% Rust)",
                    app.manifest.id,
                    app.meta
                        .latest_version
                        .as_deref()
                        .map(version::display)
                        .unwrap_or("no release"),
                    app.meta.stars,
                    app.meta.rust_percent
                );
                for line in &r.report {
                    println!("    {line}");
                }
                if app.meta.platforms.is_empty() && app.manifest.kind == Kind::Application {
                    failed.push((
                        id,
                        format!("{}: no installation method on any platform", app.manifest.id),
                    ));
                    continue;
                }
                resolved.push(r);
            }
            Ok(None) => {}
            Err(e) => failed.push((id, e)),
        }
    }
    (resolved, failed)
}

/// Whether the crate `name` on crates.io is the program from this repository.
/// Anyone can publish a name that another project only uses in its Cargo.toml,
/// and Rustyard would install it. No answer counts as no.
fn on_crates_io(name: &str, owner: &str, repo: &str) -> bool {
    // crates.io allows one request a second.
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let turn = TURN.lock();
    let reply = net::get_text(&format!("https://crates.io/api/v1/crates/{name}"));
    std::thread::sleep(std::time::Duration::from_secs(1));
    drop(turn);
    reply.is_ok_and(|json| is_program_from(&json, owner, repo))
}

/// Read a crates.io reply: the crate names this repository as its own, and
/// its default version has a program to install.
fn is_program_from(json: &str, owner: &str, repo: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return false;
    };
    let krate = &v["crate"];
    let url = krate["repository"].as_str().unwrap_or_default().to_lowercase();
    let mut parts = url.trim_start_matches("https://").split('/');
    let same = parts.next() == Some("github.com")
        && parts.next() == Some(owner.to_lowercase().as_str())
        && parts.next().map(|r| r.trim_end_matches(".git")) == Some(repo.to_lowercase().as_str());
    let program = v["versions"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|r| r["num"] == krate["default_version"] && r["bin_names"].as_array().is_some_and(|b| !b.is_empty()));
    same && program
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{NEW, OLD, registry, release};

    #[test]
    fn check_still_validates_the_whole_registry() {
        // `two` duplicates `one`'s repository, so checking no application at all must still fail.
        let dir = registry("whole", &[("one", "a/one"), ("two", "a/one"), ("three", "a/three")]);
        let errors = check(&dir, &[]).unwrap_err();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(errors, ["`two` and `one` list the same repository"]);
    }

    #[test]
    fn check_without_ids_needs_no_network() {
        let dir = registry("offline", &[("one", "a/one")]);
        let result = check(&dir, &[]);
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(result, Ok(()));
    }

    #[test]
    fn check_rejects_an_unknown_id_before_any_request() {
        let dir = registry("missing", &[("one", "a/one")]);
        let errors = check(&dir, &["gone"]).unwrap_err();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(errors, ["no manifest with id `gone` (expected apps/gone.toml)"]);
    }

    fn pick(policy: &Policy, latest: github::Release, recent: Vec<github::Release>) -> (Picked, bool) {
        let mut asked = false;
        let picked = pick_release(
            "tool",
            Some(latest),
            || {
                asked = true;
                Ok(recent)
            },
            policy,
            &mut Vec::new(),
        )
        .unwrap();
        (picked, asked)
    }

    fn tag(p: &Picked) -> Option<&str> {
        p.release.as_ref().map(|r| r.tag_name.as_str())
    }

    #[test]
    fn the_newest_release_is_offered_the_day_it_is_published() {
        let (p, asked) = pick(&Policy::default(), release("v3", NEW), vec![]);
        assert_eq!((tag(&p), asked), (Some("v3"), false));
    }

    #[test]
    fn a_blocked_release_gives_way_even_when_old() {
        let policy =
            Policy::parse("[[block]]\napp = \"tool\"\nversions = [\"v2\"]\nreason = \"x\"\ndate = \"2026-12-17\"\n")
                .unwrap();
        let (p, _) = pick(
            &policy,
            release("v2", OLD),
            vec![release("v2", OLD), release("v1", OLD)],
        );
        assert_eq!(tag(&p), Some("v1"));
    }

    #[test]
    fn nothing_is_offered_when_every_release_is_blocked() {
        let policy = Policy::parse(
            "[[block]]\napp = \"tool\"\nversions = [\"v1\", \"v2\"]\nreason = \"x\"\ndate = \"2026-12-17\"\n",
        )
        .unwrap();
        let (p, _) = pick(
            &policy,
            release("v2", NEW),
            vec![release("v2", NEW), release("v1", OLD)],
        );
        assert_eq!((tag(&p), p.all_blocked), (None, true));
    }

    #[test]
    fn a_repository_needs_a_license() {
        let l = |id: &str| github::License {
            spdx_id: Some(id.into()),
        };
        let root = |names: &[&str]| {
            let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
            move || Ok(names)
        };
        let unread = || -> Result<Vec<String>, String> { panic!("read the repository for a known license") };
        assert_eq!(license_check(Some(&l("MIT")), unread), Ok(None));
        assert!(license_check(Some(&l("NOASSERTION")), unread).unwrap().is_some());
        assert!(license_check(None, root(&["README.md", "src"])).is_err());
        assert!(license_check(Some(&github::License { spdx_id: None }), root(&[])).is_err());
        assert!(license_check(None, root(&["LICENSES", "src"])).unwrap().is_some());
    }

    #[test]
    fn a_funding_file_that_cannot_be_read_is_not_taken_for_none() {
        use std::cell::RefCell;
        let asked = RefCell::new(Vec::new());
        let read = |status: &'static str| {
            let asked = &asked;
            move |repo: &str, _: &str, path: &str| -> rustyard_core::Result<Option<String>> {
                asked.borrow_mut().push(format!("{repo}/{path}"));
                match (repo, status) {
                    (".github", _) => Ok(Some("github: org\n".into())),
                    (_, "404") => Ok(None),
                    _ => Err(rustyard_core::Error::new("HTTP 429")),
                }
            }
        };
        assert!(funding_text(read("429"), "tool", "main").is_err());
        assert_eq!(*asked.borrow(), ["tool/.github/FUNDING.yml"]);

        asked.borrow_mut().clear();
        assert_eq!(
            funding_text(read("404"), "tool", "main").unwrap().as_deref(),
            Some("github: org\n")
        );
        assert_eq!(asked.borrow().len(), funding::PATHS.len() + 1);
    }

    #[test]
    fn only_the_projects_own_crate_is_installable() {
        let reply = |repository: &str, bins: &str| {
            format!(
                r#"{{"crate":{{"default_version":"1.0.0","repository":{repository}}},
                "versions":[{{"num":"0.9.0","bin_names":["old"]}},{{"num":"1.0.0","bin_names":{bins}}}]}}"#
            )
        };
        let ours = |r: &str| is_program_from(&reply(r, r#"["tool"]"#), "Owner", "Tool");
        assert!(ours(r#""https://github.com/owner/tool""#));
        assert!(ours(r#""https://github.com/Owner/Tool.git""#));
        assert!(ours(r#""https://github.com/owner/tool/tree/main/cli""#));
        assert!(!ours(r#""https://github.com/someone/tool""#));
        assert!(!ours(r#""https://gitlab.com/owner/tool""#));
        assert!(!ours(r#""https://github.com/owner/tool-fork""#));
        assert!(!ours("null"));
        // A library with that name has nothing to run.
        let library = reply(r#""https://github.com/owner/tool""#, "[]");
        assert!(!is_program_from(&library, "Owner", "Tool"));
        assert!(!is_program_from(
            r#"{"errors":[{"detail":"does not exist"}]}"#,
            "Owner",
            "Tool"
        ));
    }
}
