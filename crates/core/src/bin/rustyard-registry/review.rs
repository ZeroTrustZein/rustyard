//! `review`: for a pull request that adds an application, or points one at
//! another repository, what it would install and the checks that need
//! GitHub or VirusTotal: where its files came from, who publishes it, how old
//! the release is and, for a new project, VirusTotal's verdict. The workflow
//! adds the source review and the sandbox run (see `audit`) and posts the
//! result as a comment, so contributors never upload anything themselves.

use super::audit::{AppReview, Check, FileRef, Outcome, Target, plain};
use super::release_files::{linux_file, offered_files};
use super::resolve::enrich;
use rustyard_core::github;
use rustyard_core::manifest::{Manifest, Source};
use rustyard_core::net;
use rustyard_core::policy::{Policy, rfc3339};
use rustyard_core::registry;
use rustyard_core::virustotal::{self, Lookup, Scan};
use std::path::Path;
use std::time::{Duration, Instant};

/// The free API allows 4 requests a minute.
const PACE: Duration = Duration::from_secs(15);
/// How long to wait between lookups of a file VirusTotal is still analysing.
const WAIT: Duration = Duration::from_secs(30);
/// Lookups of one file before it counts as still being analysed.
const POLLS: u32 = 12;

/// A file a platform installs.
#[derive(Debug, Clone, PartialEq)]
pub struct File {
    pub name: String,
    pub url: String,
    /// Lowercase hex, when GitHub or the manifest gives it.
    pub sha256: Option<String>,
}

pub trait Scanner {
    fn lookup(&mut self, sha256: &str) -> Result<Lookup, String>;
    fn download(&mut self, url: &str) -> Result<Vec<u8>, String>;
    fn upload(&mut self, name: &str, bytes: &[u8]) -> Result<(), String>;
    /// Before asking again about a file still being analysed.
    fn wait(&mut self);
}

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Done(Scan),
    Pending,
    Failed(String),
}

/// Look `file` up, upload it when VirusTotal does not know it, and wait up
/// to `polls` more lookups for the analysis.
pub fn scan_file(file: &File, vt: &mut dyn Scanner, polls: u32) -> (Option<String>, Verdict) {
    let mut bytes = None;
    let sha = match &file.sha256 {
        Some(s) => s.to_ascii_lowercase(),
        None => match vt.download(&file.url) {
            Ok(b) => {
                let sha = net::hex(&<sha2::Sha256 as sha2::Digest>::digest(&b));
                bytes = Some(b);
                sha
            }
            Err(e) => return (None, Verdict::Failed(e)),
        },
    };
    let mut uploaded = false;
    for i in 0..=polls {
        match vt.lookup(&sha) {
            Ok(Lookup::Done(scan)) => return (Some(sha), Verdict::Done(scan)),
            Ok(Lookup::Unknown) if !uploaded => {
                let b = match bytes.take() {
                    Some(b) => b,
                    None => match vt.download(&file.url) {
                        Ok(b) => b,
                        Err(e) => return (Some(sha), Verdict::Failed(e)),
                    },
                };
                if let Err(e) = vt.upload(&file.name, &b) {
                    return (Some(sha), Verdict::Failed(e));
                }
                uploaded = true;
            }
            Ok(_) => {}
            Err(e) => return (Some(sha), Verdict::Failed(e)),
        }
        if i < polls {
            vt.wait();
        }
    }
    (Some(sha), Verdict::Pending)
}

/// Why a submitted manifest needs a review: it is new, it now points at
/// another repository, or a maintainer asked to check a listed app again
/// (`recheck`). `None` for any other change.
pub fn reason(submitted: &Manifest, base: Option<&Manifest>, recheck: bool) -> Option<String> {
    let canon = |u: &str| u.trim_end_matches('/').trim_end_matches(".git").to_lowercase();
    match base {
        None => Some("New app".into()),
        Some(b) if canon(&b.repository) != canon(&submitted.repository) => Some(format!(
            "Repository changed from {} to {}",
            plain(&b.repository),
            plain(&submitted.repository)
        )),
        Some(_) if recheck => Some("Listed app, checked again".into()),
        Some(_) => None,
    }
}

/// The files the platforms install: release files and fixed URLs.
pub fn files(m: &Manifest, assets: &[rustyard_core::assets::Asset]) -> Vec<File> {
    let mut out: Vec<File> = offered_files(m, assets)
        .into_iter()
        .map(|a| File {
            sha256: a
                .digest
                .as_deref()
                .and_then(virustotal::sha256_of)
                .map(str::to_ascii_lowercase),
            name: a.name,
            url: a.url,
        })
        .collect();
    for o in m.install.values() {
        if let (Ok(Source::Url(_)), Some(url)) = (o.source(), &o.url)
            && !out.iter().any(|f| &f.url == url)
        {
            out.push(File {
                name: url.rsplit('/').next().unwrap_or(url).to_string(),
                sha256: o.sha256.as_deref().map(str::to_ascii_lowercase),
                url: url.clone(),
            });
        }
    }
    out
}

/// GitHub, for where the files came from and who publishes them.
pub trait Lookups {
    fn attested(&mut self, owner: &str, repo: &str, sha256: &str) -> Result<bool, String>;
    fn release(&mut self, owner: &str, repo: &str, tag: &str) -> Result<Option<github::Release>, String>;
    /// The tag's commit is on the repository's default branch.
    fn tag_on_default_branch(&mut self, owner: &str, repo: &str, tag: &str) -> Result<bool, String>;
    fn account(&mut self, login: &str) -> Result<Option<github::Account>, String>;
    fn owned_repos(&mut self, login: &str) -> Result<Vec<github::OwnedRepo>, String>;
    /// The organisations `login` is a public member of.
    fn public_orgs(&mut self, login: &str) -> Result<Vec<String>, String>;
}

pub struct GitHub;

impl Lookups for GitHub {
    fn attested(&mut self, owner: &str, repo: &str, sha256: &str) -> Result<bool, String> {
        github::attested(owner, repo, sha256).map_err(|e| e.to_string())
    }
    fn release(&mut self, owner: &str, repo: &str, tag: &str) -> Result<Option<github::Release>, String> {
        github::release_by_tag(owner, repo, tag).map_err(|e| e.to_string())
    }
    fn tag_on_default_branch(&mut self, owner: &str, repo: &str, tag: &str) -> Result<bool, String> {
        let info = github::repo(owner, repo)
            .map_err(|e| e.to_string())?
            .ok_or("repository not found")?;
        github::tag_on_branch(owner, repo, &info.default_branch, tag).map_err(|e| e.to_string())
    }
    fn account(&mut self, login: &str) -> Result<Option<github::Account>, String> {
        github::account(login).map_err(|e| e.to_string())
    }

    fn owned_repos(&mut self, login: &str) -> Result<Vec<github::OwnedRepo>, String> {
        github::owned_repos(login).map_err(|e| e.to_string())
    }

    fn public_orgs(&mut self, login: &str) -> Result<Vec<String>, String> {
        Ok(github::public_orgs(login)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|o| o.login)
            .collect())
    }
}

/// Whether `user` makes the app in `owner/repo`: they own the repository,
/// are a public member of the organisation that does, or uploaded a file of
/// the release Rustyard installs.
pub fn made_by(user: &str, owner: &str, repo: &str, tag: Option<&str>, gh: &mut dyn Lookups) -> bool {
    let same = |login: &str| login.eq_ignore_ascii_case(user);
    if same(owner) {
        return true;
    }
    if gh
        .public_orgs(user)
        .is_ok_and(|orgs| orgs.iter().any(|o| o.eq_ignore_ascii_case(owner)))
    {
        return true;
    }
    tag.and_then(|t| gh.release(owner, repo, t).ok().flatten())
        .is_some_and(|r| {
            r.assets
                .iter()
                .any(|a| a.uploader.as_ref().is_some_and(|u| same(&u.login)))
        })
}

/// A GitHub login: what a mention may hold.
pub fn is_login(s: &str) -> bool {
    (1..=39).contains(&s.len()) && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// A publisher's account younger than this needs a maintainer's look.
const ACCOUNT_DAYS: u64 = 90;
/// Followers that show an account is used, not only old.
const FOLLOWERS: u64 = 10;
/// A new project's release must be this old, so a bad one has time to be noticed.
/// When VirusTotal is still analysing a file, look again after this long.
const VT_RETRY_SECS: u64 = 3600;

pub const PROVENANCE: &str = "Provenance";
pub const PUBLISHER: &str = "Publisher";
pub const VIRUSTOTAL: &str = "VirusTotal";
pub const MANIFEST: &str = "Manifest";

/// Whether each file was built from the repository's source: GitHub attests
/// the build, or GitHub Actions uploaded it from a tag on the default branch.
pub fn provenance(files: &[File], owner: &str, repo: &str, tag: Option<&str>, gh: &mut dyn Lookups) -> Check {
    if files.is_empty() {
        return Check::new(
            PROVENANCE,
            Outcome::Pass,
            "Nothing to download: it installs through package managers.",
        );
    }
    let prefix = format!("https://github.com/{owner}/{repo}/releases/download/").to_ascii_lowercase();
    let mut release: Option<Result<Option<github::Release>, String>> = None;
    let mut on_branch: Option<Result<bool, String>> = None;
    let mut found: Vec<(Outcome, String, Vec<String>)> = Vec::new();
    for f in files {
        let (outcome, why) = if !f.url.to_ascii_lowercase().starts_with(&prefix) {
            (
                Outcome::Human,
                "not a release file of the repository, so how it was built is unknown".to_string(),
            )
        } else {
            match f.sha256.as_deref().map(|sha| gh.attested(owner, repo, sha)) {
                Some(Ok(true)) => (
                    Outcome::Pass,
                    "GitHub attests that GitHub Actions built it in the repository".to_string(),
                ),
                Some(Err(e)) => (Outcome::Human, format!("attestation not looked up: {}", plain(&e))),
                _ => match tag {
                    None => (Outcome::Human, "no release tag to check".to_string()),
                    Some(tag) => {
                        let rel = release.get_or_insert_with(|| gh.release(owner, repo, tag));
                        let uploader = match rel {
                            Ok(r) => r
                                .as_ref()
                                .and_then(|r| r.assets.iter().find(|a| a.name == f.name))
                                .and_then(|a| a.uploader.clone()),
                            Err(_) => None,
                        };
                        match uploader {
                            Some(u) if u.kind == "Bot" => {
                                let who = match u.login.as_str() {
                                    "github-actions[bot]" => "GitHub Actions".to_string(),
                                    login => plain(login),
                                };
                                match on_branch.get_or_insert_with(|| gh.tag_on_default_branch(owner, repo, tag)) {
                                    Ok(true) => (
                                        Outcome::Pass,
                                        format!(
                                            "{who} uploaded it from {}, which is on the default branch",
                                            plain(tag)
                                        ),
                                    ),
                                    Ok(false) => (
                                        Outcome::Human,
                                        format!("{who} uploaded it, but {} is not on the default branch", plain(tag)),
                                    ),
                                    Err(e) => (Outcome::Human, format!("tag not checked: {}", plain(e))),
                                }
                            }
                            Some(u) => (
                                Outcome::Human,
                                format!(
                                    "uploaded by hand by {}, with no proof it was built from the source",
                                    plain(&u.login)
                                ),
                            ),
                            None => (Outcome::Human, "who uploaded it is unknown".to_string()),
                        }
                    }
                },
            }
        };
        match found.iter_mut().find(|(o, w, _)| *o == outcome && *w == why) {
            Some((_, _, names)) => names.push(plain(&f.name)),
            None => found.push((outcome, why, vec![plain(&f.name)])),
        }
    }
    let outcome = found.iter().map(|(o, _, _)| *o).max().unwrap_or(Outcome::Pass);
    let detail = if found.len() == 1 {
        let (_, why, _) = &found[0];
        format!("{}: {why}.", if files.len() == 1 { "Its file" } else { "Every file" })
    } else {
        found
            .iter()
            .map(|(_, why, names)| format!("{}: {why}.", names.join(", ")))
            .collect::<Vec<_>>()
            .join(" ")
    };
    Check::new(PROVENANCE, outcome, detail)
}

/// How long the account behind the repository has existed.
/// An account older than [`ACCOUNT_DAYS`] with a track record: another
/// repository of its own, not a fork, at least that old, or [`FOLLOWERS`]
/// followers. An old account bought to look trustworthy usually has neither.
pub fn publisher(owner: &str, repo: &str, now: u64, gh: &mut dyn Lookups) -> Check {
    let account = match gh.account(owner) {
        Ok(Some(a)) => a,
        Ok(None) => return Check::new(PUBLISHER, Outcome::Human, "The account was not found."),
        Err(e) => return Check::new(PUBLISHER, Outcome::Human, format!("Not looked up: {}", plain(&e))),
    };
    let since = account.created_at.as_deref().and_then(registry::month_year);
    let repos = account
        .public_repos
        .map(|n| format!(", {n} public repositories"))
        .unwrap_or_default();
    let about = format!(
        "{} since {}{repos}",
        plain(&account.login),
        since.as_deref().unwrap_or("an unknown date")
    );
    let cutoff = rfc3339(now.saturating_sub(ACCOUNT_DAYS * 86_400));
    if !account.created_at.as_deref().is_some_and(|c| c <= cutoff.as_str()) {
        return Check::new(
            PUBLISHER,
            Outcome::Human,
            format!("{about}: the account is younger than {ACCOUNT_DAYS} days."),
        );
    }
    let followers = account.followers.unwrap_or(0);
    if followers >= FOLLOWERS {
        return Check::new(PUBLISHER, Outcome::Pass, format!("{about}, {followers} followers."));
    }
    let older = match gh.owned_repos(owner) {
        Ok(repos) => repos.into_iter().find(|r| {
            !r.fork
                && !r.name.eq_ignore_ascii_case(repo)
                && r.created_at.as_deref().is_some_and(|c| c <= cutoff.as_str())
        }),
        Err(e) => {
            return Check::new(
                PUBLISHER,
                Outcome::Human,
                format!("{about}: repositories not looked up: {}", plain(&e)),
            );
        }
    };
    match older {
        Some(r) => Check::new(
            PUBLISHER,
            Outcome::Pass,
            format!(
                "{about}; it made {} in {}.",
                plain(&r.name),
                r.created_at
                    .as_deref()
                    .and_then(registry::month_year)
                    .unwrap_or_default()
            ),
        ),
        None => Check::new(
            PUBLISHER,
            Outcome::Human,
            format!(
                "{about}: no other repository of its own older than {ACCOUNT_DAYS} days, and \
                 {followers} followers. An old account with no track record may have been bought."
            ),
        ),
    }
}

/// VirusTotal's verdict on each file, and the table of reports for the comment.
fn virustotal_check(files: &[File], vt: Option<&mut dyn Scanner>, now: u64) -> (Check, String) {
    if files.is_empty() {
        return (
            Check::new(
                VIRUSTOTAL,
                Outcome::Pass,
                "Nothing to scan: it installs only through package managers.",
            ),
            String::new(),
        );
    }
    let Some(vt) = vt else {
        return (
            Check::new(
                VIRUSTOTAL,
                Outcome::Human,
                "Not scanned: `VIRUSTOTAL_API_KEY` is not set.",
            ),
            String::new(),
        );
    };
    let mut table = String::from("| File | VirusTotal |\n|---|---|\n");
    let mut outcome = Outcome::Pass;
    let mut flagged = Vec::new();
    let mut only_defender = Vec::new();
    for f in files {
        let (sha, verdict) = scan_file(f, vt, POLLS);
        let link = sha
            .as_deref()
            .map(|s| format!(" · [report]({})", virustotal::report_url(s)))
            .unwrap_or_default();
        let name = format!("`{}`", plain(&f.name));
        let (o, result) = match &verdict {
            Verdict::Done(s) if s.defender && s.flagged == 1 => {
                only_defender.push(name.clone());
                (Outcome::Human, "👀 Only Microsoft Defender flags it".to_string())
            }
            Verdict::Done(s) if !s.clean() => {
                let by = engine_list(&s.flagged_by);
                flagged.push(format!("{by} flag {name}"));
                (
                    Outcome::Fail,
                    format!("❌ {} of {} engines flag it: {by}", s.flagged, s.engines),
                )
            }
            Verdict::Done(s) if s.flagged > 0 => (
                Outcome::Pass,
                format!(
                    "✅ {} of {} engines flag it: {}",
                    s.flagged,
                    s.engines,
                    engine_list(&s.flagged_by)
                ),
            ),
            Verdict::Done(s) => (Outcome::Pass, format!("✅ 0 of {} engines flag it", s.engines)),
            Verdict::Pending => (Outcome::Wait, "⏳ VirusTotal is still analysing it".into()),
            Verdict::Failed(e) => (Outcome::Human, format!("👀 Not scanned: {}", plain(e))),
        };
        outcome = outcome.max(o);
        table.push_str(&format!("| {name} | {result}{link} |\n"));
    }
    let n = files.len();
    let detail = match outcome {
        Outcome::Pass | Outcome::Noted | Outcome::Unproven => format!("No engine flags any of its {n} files."),
        Outcome::Fail => format!("{}.", flagged.join("; ")),
        Outcome::Wait => "Still analysing: see the table below.".to_string(),
        Outcome::Human if !only_defender.is_empty() => format!(
            "Only Microsoft Defender flags {} ({} of {n} files). One engine alone is often wrong, \
             so a maintainer decides.",
            only_defender.join(", "),
            only_defender.len()
        ),
        Outcome::Human => "Some files were not scanned: see the table below.".to_string(),
    };
    let mut check = Check::new(VIRUSTOTAL, outcome, detail);
    if outcome == Outcome::Wait {
        check.until = Some(rfc3339(now + VT_RETRY_SECS));
    }
    (check, table)
}

/// "A, B and C", or the first five and how many more.
fn engine_list(names: &[String]) -> String {
    const SHOWN: usize = 5;
    let mut shown: Vec<String> = names.iter().take(SHOWN).map(|n| plain(n)).collect();
    if names.len() > SHOWN {
        shown.push(format!("{} more", names.len() - SHOWN));
    }
    match shown.split_last() {
        None => "unnamed engines".to_string(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// What the pull request that submits a manifest tells the review.
#[derive(Debug, Clone, Copy, Default)]
pub struct PullRequest<'a> {
    /// A maintainer added the `recheck` label: review listed apps too.
    pub recheck: bool,
    /// The login of whoever opened it.
    pub author: Option<&'a str>,
}

pub fn review_one(
    dir: &Path,
    submitted: &Path,
    policy: &Policy,
    vt: Option<&mut dyn Scanner>,
    gh: &mut dyn Lookups,
    now: u64,
    pr: PullRequest<'_>,
) -> Option<AppReview> {
    let stem = submitted.file_stem()?.to_str()?;
    let failed = |what: String| AppReview {
        id: stem.to_string(),
        added: false,
        markdown: format!("### `{}`\n\n", plain(stem)),
        checks: vec![Check::new(MANIFEST, Outcome::Fail, plain(&what))],
        notes: String::new(),
        target: None,
        maker: None,
    };
    let manifest = match std::fs::read_to_string(submitted).map_err(|e| e.to_string()) {
        Ok(text) => match Manifest::parse(&text, stem) {
            Ok(m) => m,
            Err(e) => return Some(failed(format!("The manifest does not parse: {e}"))),
        },
        Err(e) => return Some(failed(e)),
    };
    let base = std::fs::read_to_string(dir.join("apps").join(format!("{stem}.toml")))
        .ok()
        .and_then(|t| Manifest::parse(&t, stem).ok());
    let why = reason(&manifest, base.as_ref(), pr.recheck)?;
    let added = base.is_none();
    let title = format!("### `{}`\n\n", plain(&manifest.name));
    let resolved = match enrich(manifest, policy) {
        Ok(Some(r)) => r,
        Ok(None) => return Some(failed("Every recent release is blocked.".into())),
        Err(e) => return Some(failed(e)),
    };
    let app = &resolved.app;
    let mut md = title;
    let since = app
        .meta
        .created_at
        .as_deref()
        .and_then(registry::month_year)
        .map(|m| format!(" · on GitHub since {m}"))
        .unwrap_or_default();
    md.push_str(&format!("{why} · {}{since}", registry::stars(app.meta.stars)));
    md.push_str(if app.new_project() {
        " · **New project**\n\n"
    } else {
        " · established\n\n"
    });
    md.push_str("<details><summary>What installs on each platform</summary>\n\n```text\n");
    let status = |l: &&String| !matches!(l.as_str(), "new project" | "established");
    for line in resolved.report.iter().filter(status).chain(&resolved.warn) {
        md.push_str(&plain(line));
        md.push('\n');
    }
    md.push_str("```\n\n</details>\n\n");

    let files = files(&app.manifest, &app.meta.assets);
    let (owner, repo) = app.manifest.github()?;
    let tag = app.meta.latest_version.as_deref();
    let mut checks = vec![provenance(&files, owner, repo, tag, gh)];
    let mut notes = String::new();
    if app.new_project() {
        checks.push(publisher(owner, repo, now, gh));
        let (check, table) = virustotal_check(&files, vt, now);
        checks.push(check);
        notes = table;
    } else {
        checks.push(Check::new(
            VIRUSTOTAL,
            Outcome::Pass,
            "Enough people use it to notice a bad release: no scan needed.",
        ));
    }
    let linux = linux_file(&app.manifest, &app.meta.assets).map(|a| FileRef {
        sha256: a
            .digest
            .as_deref()
            .and_then(virustotal::sha256_of)
            .map(str::to_ascii_lowercase),
        name: a.name,
        url: a.url,
    });
    let maker = pr
        .author
        .filter(|a| is_login(a) && made_by(a, owner, repo, tag, gh))
        .map(str::to_string);
    Some(AppReview {
        id: app.manifest.id.clone(),
        added,
        markdown: md,
        checks,
        notes,
        maker,
        target: Some(Target {
            owner: owner.to_string(),
            repo: repo.to_string(),
            tag: tag.map(str::to_string),
            downloads: !files.is_empty(),
            linux,
            files: files
                .iter()
                .filter(|f| f.url.starts_with("https://"))
                .map(|f| FileRef {
                    name: f.name.clone(),
                    url: f.url.clone(),
                    sha256: f.sha256.clone(),
                })
                .collect(),
        }),
    })
}

/// VirusTotal's API, paced to its free limit.
pub struct VirusTotal {
    key: String,
    last: Option<Instant>,
}

impl VirusTotal {
    pub fn from_env() -> Option<VirusTotal> {
        std::env::var("VIRUSTOTAL_API_KEY")
            .ok()
            .filter(|k| !k.is_empty())
            .map(|key| VirusTotal { key, last: None })
    }

    fn pace(&mut self) {
        if let Some(wait) = self.last.and_then(|t| PACE.checked_sub(t.elapsed())) {
            std::thread::sleep(wait);
        }
        self.last = Some(Instant::now());
    }
}

impl Scanner for VirusTotal {
    fn lookup(&mut self, sha256: &str) -> Result<Lookup, String> {
        self.pace();
        virustotal::lookup(&self.key, sha256).map_err(|e| e.to_string())
    }
    fn download(&mut self, url: &str) -> Result<Vec<u8>, String> {
        virustotal::download(url).map_err(|e| e.to_string())
    }
    fn upload(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.pace();
        virustotal::upload(&self.key, name, bytes).map_err(|e| e.to_string())
    }
    fn wait(&mut self) {
        std::thread::sleep(WAIT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[derive(Default)]
    struct FakeVt {
        answers: Vec<Lookup>,
        lookups: u32,
        uploads: u32,
        downloads: u32,
    }

    impl Scanner for FakeVt {
        fn lookup(&mut self, _sha256: &str) -> Result<Lookup, String> {
            self.lookups += 1;
            Ok(if self.answers.is_empty() {
                Lookup::Pending
            } else {
                self.answers.remove(0)
            })
        }
        fn download(&mut self, _url: &str) -> Result<Vec<u8>, String> {
            self.downloads += 1;
            Ok(b"file".to_vec())
        }
        fn upload(&mut self, _name: &str, _bytes: &[u8]) -> Result<(), String> {
            self.uploads += 1;
            Ok(())
        }
        fn wait(&mut self) {}
    }

    fn scan(defender: bool) -> Scan {
        Scan {
            sha256: SHA.into(),
            flagged: u32::from(defender),
            engines: 60,
            defender,
            flagged_by: if defender {
                vec!["Microsoft Defender".into()]
            } else {
                Vec::new()
            },
        }
    }

    fn file(sha256: Option<&str>) -> File {
        File {
            name: "tool.zip".into(),
            url: "https://example.com/tool.zip".into(),
            sha256: sha256.map(str::to_string),
        }
    }

    #[test]
    fn a_known_file_is_only_looked_up() {
        let mut vt = FakeVt {
            answers: vec![Lookup::Done(scan(false))],
            ..FakeVt::default()
        };
        let (sha, v) = scan_file(&file(Some(SHA)), &mut vt, 3);
        assert_eq!((sha.as_deref(), v), (Some(SHA), Verdict::Done(scan(false))));
        assert_eq!((vt.lookups, vt.downloads, vt.uploads), (1, 0, 0));
    }

    #[test]
    fn an_unknown_file_is_uploaded_and_waited_for() {
        let mut vt = FakeVt {
            answers: vec![Lookup::Unknown, Lookup::Pending, Lookup::Done(scan(true))],
            ..FakeVt::default()
        };
        let (_, v) = scan_file(&file(Some(SHA)), &mut vt, 5);
        assert_eq!(v, Verdict::Done(scan(true)));
        assert_eq!((vt.lookups, vt.downloads, vt.uploads), (3, 1, 1));
    }

    #[test]
    fn defender_alone_goes_to_a_maintainer_and_more_engines_fail() {
        let flagged = |defender: bool, by: &[&str]| {
            Lookup::Done(Scan {
                flagged: by.len() as u32,
                defender,
                flagged_by: by.iter().map(|s| s.to_string()).collect(),
                ..scan(false)
            })
        };
        let run = |answer: Lookup| {
            let mut vt = FakeVt {
                answers: vec![answer],
                ..FakeVt::default()
            };
            virustotal_check(&[file(Some(SHA))], Some(&mut vt), 0)
        };
        let (alone, _) = run(flagged(true, &["Microsoft Defender"]));
        assert_eq!(alone.outcome, Outcome::Human);
        assert!(
            alone
                .detail
                .starts_with("Only Microsoft Defender flags `tool.zip` (1 of 1 files)"),
            "{}",
            alone.detail
        );
        let (both, table) = run(flagged(true, &["Kaspersky", "Microsoft Defender"]));
        assert_eq!(both.outcome, Outcome::Fail);
        assert_eq!(both.detail, "Kaspersky and Microsoft Defender flag `tool.zip`.");
        assert!(
            table.contains("❌ 2 of 60 engines flag it: Kaspersky and Microsoft Defender"),
            "{table}"
        );
        assert_eq!(run(flagged(false, &["A", "B", "C"])).0.outcome, Outcome::Fail);
        assert_eq!(run(flagged(false, &["A", "B"])).0.outcome, Outcome::Pass);
    }

    #[test]
    fn a_long_list_of_engines_is_cut_short() {
        let names: Vec<String> = ["A", "B", "C", "D", "E", "F", "G"].map(String::from).to_vec();
        assert_eq!(engine_list(&names), "A, B, C, D, E and 2 more");
        assert_eq!(engine_list(&names[..1]), "A");
    }

    #[test]
    fn a_file_without_a_hash_is_downloaded_once() {
        let mut vt = FakeVt {
            answers: vec![Lookup::Unknown],
            ..FakeVt::default()
        };
        let (sha, v) = scan_file(&file(None), &mut vt, 2);
        assert_eq!(v, Verdict::Pending);
        assert_eq!(sha.unwrap().len(), 64);
        assert_eq!((vt.lookups, vt.downloads, vt.uploads), (3, 1, 1));
    }

    fn manifest(repository: &str) -> Manifest {
        Manifest::parse(
            &format!("name = \"tool\"\nrepository = \"{repository}\"\nalternatives_to = [\"grep\"]\ncategory = \"terminal\"\n"),
            "tool",
        )
        .unwrap()
    }

    #[test]
    fn only_new_apps_and_moved_repositories_are_reviewed() {
        let a = manifest("https://github.com/a/tool");
        assert_eq!(reason(&a, None, false).as_deref(), Some("New app"));
        assert_eq!(reason(&a, Some(&manifest("https://github.com/A/tool/")), false), None);
        assert!(
            reason(&a, Some(&manifest("https://github.com/b/tool")), false)
                .unwrap()
                .starts_with("Repository changed")
        );
    }

    #[test]
    fn a_recheck_reviews_a_listed_app_again() {
        let a = manifest("https://github.com/a/tool");
        assert_eq!(
            reason(&a, Some(&manifest("https://github.com/a/tool")), true).as_deref(),
            Some("Listed app, checked again")
        );
        assert_eq!(reason(&a, None, true).as_deref(), Some("New app"));
    }

    #[derive(Default)]
    struct FakeGitHub {
        attested: bool,
        uploader: Option<(&'static str, &'static str)>,
        on_default: bool,
        account_created: Option<&'static str>,
        followers: u64,
        orgs: Vec<&'static str>,
        other_repo: Option<(&'static str, &'static str)>,
        releases: u32,
        compares: u32,
    }

    impl Lookups for FakeGitHub {
        fn attested(&mut self, _: &str, _: &str, _: &str) -> Result<bool, String> {
            Ok(self.attested)
        }
        fn release(&mut self, _: &str, _: &str, tag: &str) -> Result<Option<github::Release>, String> {
            self.releases += 1;
            let uploader = self.uploader.map(|(login, kind)| github::Account {
                login: login.into(),
                kind: kind.into(),
                created_at: None,
                public_repos: None,
                followers: None,
            });
            Ok(Some(github::Release {
                tag_name: tag.into(),
                published_at: None,
                draft: false,
                prerelease: false,
                assets: ["tool.tar.gz", "tool.zip"]
                    .into_iter()
                    .map(|name| github::ReleaseAsset {
                        name: name.into(),
                        browser_download_url: String::new(),
                        size: 1,
                        digest: None,
                        uploader: uploader.clone(),
                    })
                    .collect(),
            }))
        }
        fn tag_on_default_branch(&mut self, _: &str, _: &str, _: &str) -> Result<bool, String> {
            self.compares += 1;
            Ok(self.on_default)
        }
        fn account(&mut self, login: &str) -> Result<Option<github::Account>, String> {
            Ok(self.account_created.map(|c| github::Account {
                login: login.into(),
                kind: "User".into(),
                created_at: Some(c.into()),
                public_repos: Some(12),
                followers: Some(self.followers),
            }))
        }

        fn public_orgs(&mut self, _: &str) -> Result<Vec<String>, String> {
            Ok(self.orgs.iter().map(|o| o.to_string()).collect())
        }

        fn owned_repos(&mut self, _: &str) -> Result<Vec<github::OwnedRepo>, String> {
            Ok(self
                .other_repo
                .iter()
                .map(|(name, created)| github::OwnedRepo {
                    name: (*name).into(),
                    fork: false,
                    created_at: Some((*created).into()),
                })
                .collect())
        }
    }

    fn release_file(name: &str) -> File {
        File {
            name: name.into(),
            url: format!("https://github.com/a/tool/releases/download/v1/{name}"),
            sha256: Some(SHA.into()),
        }
    }

    #[test]
    fn an_attested_file_passes_provenance() {
        let mut gh = FakeGitHub {
            attested: true,
            ..FakeGitHub::default()
        };
        let c = provenance(&[release_file("tool.tar.gz")], "a", "tool", Some("v1"), &mut gh);
        assert_eq!(c.outcome, Outcome::Pass);
        assert!(c.detail.contains("attests"), "{}", c.detail);
        assert_eq!(gh.releases, 0);
    }

    #[test]
    fn files_uploaded_by_actions_from_the_default_branch_pass() {
        let mut gh = FakeGitHub {
            uploader: Some(("github-actions[bot]", "Bot")),
            on_default: true,
            ..FakeGitHub::default()
        };
        let files = [release_file("tool.tar.gz"), release_file("tool.zip")];
        let c = provenance(&files, "a", "tool", Some("v1"), &mut gh);
        assert_eq!(c.outcome, Outcome::Pass, "{}", c.detail);
        assert!(
            c.detail.starts_with("Every file: GitHub Actions uploaded it from v1"),
            "{}",
            c.detail
        );
        assert_eq!((gh.releases, gh.compares), (1, 1));
        gh.on_default = false;
        gh.compares = 0;
        let c = provenance(&files, "a", "tool", Some("v1"), &mut gh);
        assert_eq!(c.outcome, Outcome::Human);
    }

    #[test]
    fn a_file_uploaded_by_hand_or_from_elsewhere_needs_a_maintainer() {
        let mut gh = FakeGitHub {
            uploader: Some(("someone", "User")),
            ..FakeGitHub::default()
        };
        let c = provenance(&[release_file("tool.zip")], "a", "tool", Some("v1"), &mut gh);
        assert_eq!(c.outcome, Outcome::Human);
        assert!(c.detail.contains("by hand by someone"), "{}", c.detail);
        let elsewhere = File {
            name: "tool.zip".into(),
            url: "https://example.com/tool.zip".into(),
            sha256: None,
        };
        let c = provenance(&[elsewhere], "a", "tool", Some("v1"), &mut FakeGitHub::default());
        assert_eq!(c.outcome, Outcome::Human);
        assert!(provenance(&[], "a", "tool", None, &mut gh).outcome == Outcome::Pass);
    }

    /// 2026-12-19T12:00:00Z.
    const NOW: u64 = 1_797_681_600;

    #[test]
    fn a_young_account_needs_a_maintainer() {
        let now = NOW;
        let mut gh = FakeGitHub {
            account_created: Some("2019-03-01T00:00:00Z"),
            other_repo: Some(("dotfiles", "2020-05-01T00:00:00Z")),
            ..FakeGitHub::default()
        };
        let c = publisher("a", "tool", now, &mut gh);
        assert_eq!(c.outcome, Outcome::Pass);
        assert_eq!(
            c.detail,
            "a since March 2019, 12 public repositories; it made dotfiles in May 2020."
        );
        gh.account_created = Some("2026-12-01T00:00:00Z");
        assert_eq!(publisher("a", "tool", now, &mut gh).outcome, Outcome::Human);
        assert_eq!(
            publisher("a", "tool", now, &mut FakeGitHub::default()).outcome,
            Outcome::Human
        );
    }

    #[test]
    fn an_old_account_with_no_track_record_needs_a_maintainer() {
        let mut gh = FakeGitHub {
            account_created: Some("2019-03-01T00:00:00Z"),
            other_repo: Some(("tool", "2019-04-01T00:00:00Z")),
            ..FakeGitHub::default()
        };
        let c = publisher("a", "tool", NOW, &mut gh);
        assert_eq!(c.outcome, Outcome::Human);
        assert!(c.detail.contains("may have been bought"));
        gh.followers = 25;
        assert_eq!(publisher("a", "tool", NOW, &mut gh).outcome, Outcome::Pass);
    }

    #[test]
    fn the_owner_an_org_member_or_the_uploader_makes_the_app() {
        let mut gh = FakeGitHub::default();
        assert!(made_by("Acme", "acme", "tool", None, &mut gh));
        assert!(!made_by("someone", "acme", "tool", Some("v1"), &mut gh));
        gh.orgs = vec!["ACME"];
        assert!(made_by("someone", "acme", "tool", None, &mut gh));
        let mut gh = FakeGitHub {
            uploader: Some(("someone", "User")),
            ..FakeGitHub::default()
        };
        assert!(made_by("someone", "acme", "tool", Some("v1"), &mut gh));
        assert!(!made_by("someone", "acme", "tool", None, &mut gh));
    }

    #[test]
    fn only_a_github_login_can_be_mentioned() {
        assert!(is_login("bw-front") && is_login("A1"));
        assert!(!is_login("") && !is_login("-x") && !is_login("a b") && !is_login("a@b") && !is_login(&"a".repeat(40)));
    }
}
