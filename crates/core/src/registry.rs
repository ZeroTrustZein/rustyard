//! The compact registry index: every manifest plus the repository and
//! release data CI gathered for it. Clients download this one file (with
//! `If-None-Match`, so an unchanged index costs one empty response) instead
//! of calling the GitHub API per application. A snapshot is compiled into
//! the binary, so Rustyard is browsable on first start without a network.

use crate::assets::Asset;
use crate::manifest::{Alternative, Manifest, Relation};
use crate::paths::Paths;
use crate::platform::Os;
use crate::policy::Block;
use crate::{Error, Result, bail, funding, net, receipts, self_update};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;

pub const SCHEMA: u32 = 1;

/// Published by the registry workflow as a release asset of the registry
/// repository. Gzipped: GitHub serves release assets uncompressed whatever
/// the client asks for, and gzip makes the index about a quarter the size.
pub const DEFAULT_URL: &str = "https://github.com/rustyardorg/rustyard/releases/download/registry/index.json.gz";

/// The uncompressed index, the default before [`DEFAULT_URL`]. Still
/// published for released clients that fetch it. Settings files saved
/// [`Config::registry_url`](crate::config::Config::registry_url) even when
/// the user never changed it, so they read this as [`DEFAULT_URL`].
pub const LEGACY_URL: &str = "https://github.com/rustyardorg/rustyard/releases/download/registry/index.json";

/// The largest index accepted, after decompression.
const MAX_INDEX: u64 = 64 * 1024 * 1024;

/// Snapshot of the index at build time, chosen and deflated by `build.rs`:
/// it would otherwise be over half a megabyte of the binary.
const BUNDLED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/index.json.deflate"));

/// The snapshot's `generated_at`, kept apart so that a newer cached
/// download is chosen without inflating the snapshot.
const BUNDLED_GENERATED_AT: &str = include_str!(concat!(env!("OUT_DIR"), "/generated_at"));

/// The snapshot compiled into the binary: the newest published index in a
/// release, `registry/index.json` in any other build.
pub fn bundled() -> String {
    use std::io::Read;
    let mut json = String::new();
    flate2::read::DeflateDecoder::new(BUNDLED)
        .read_to_string(&mut json)
        .expect("bundled registry index inflates");
    json
}

/// Popular swaps the app and the website show first, by incumbent id. Each
/// shows only if the registry still lists an alternative for it.
pub const FEATURED: [&str; 4] = ["vscode", "grep", "tmux", "bash"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub schema: u32,
    /// RFC 3339 UTC timestamp. Used to refuse rollbacks to older indexes.
    pub generated_at: String,
    pub apps: Vec<App>,
    #[serde(default)]
    pub incumbents: Vec<Incumbent>,
    /// Rustyard's own newest release, so it can update itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rustyard: Option<self_update::Release>,
    /// Applications and releases maintainers pulled (`registry/security.toml`).
    /// The builder already leaves them out; clients use the list to refuse
    /// them and to warn about copies already installed. Older clients ignore it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked: Vec<Block>,
    /// Features apps can have (`registry/features.toml`). Older clients
    /// ignore it.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "crate::features::lenient"
    )]
    pub features: Vec<crate::features::Feature>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct App {
    pub manifest: Manifest,
    #[serde(default)]
    pub meta: Meta,
}

/// A label on an app that its makers can clear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    pub label: &'static str,
    /// What the label means, as [`App::unverified_build_note`] and the
    /// other notes say it.
    pub note: String,
    /// GitHub's form for a new issue in the app's repository, filled in.
    pub issue: String,
}

const CONTRIBUTING: &str = "https://github.com/rustyardorg/rustyard/blob/main/CONTRIBUTING.md";

/// GitHub's form for a new issue, with its title and body filled in.
fn new_issue(owner: &str, repo: &str, title: &str, body: &str) -> String {
    use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
    format!(
        "https://github.com/{owner}/{repo}/issues/new?title={}&body={}",
        utf8_percent_encode(title, NON_ALPHANUMERIC),
        utf8_percent_encode(body, NON_ALPHANUMERIC)
    )
}

/// A RustSec advisory for a crate an app uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Advisory {
    /// `RUSTSEC-YYYY-NNNN`.
    pub id: String,
    #[serde(rename = "crate")]
    pub krate: String,
    pub version: String,
}

/// Data derived from GitHub by the registry builder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub description: String,
    pub stars: u64,
    pub license: Option<String>,
    pub homepage: Option<String>,
    pub archived: bool,
    pub pushed_at: Option<String>,
    /// Share of the repository's code that is Rust, 0–100.
    pub rust_percent: u8,
    pub crate_name: Option<String>,
    pub latest_version: Option<String>,
    pub released_at: Option<String>,
    /// Installable assets of the latest release, plus checksum and signature files.
    pub assets: Vec<Asset>,
    /// Operating systems with a resolvable installation method.
    pub platforms: Vec<Os>,
    /// Logo: the manifest's `icon`, else the owning organisation's avatar,
    /// else a square icon found among the repository's files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The manifest's `unofficial`: the service this is an unofficial
    /// client for. Here rather than in the manifest so older clients, which
    /// ignore unknown fields in `meta`, still accept the index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unofficial: Option<String>,
    /// The manifest's `keywords`, here for the same reason as `unofficial`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    /// GitHub's ids for the repository and its owner. They survive renames;
    /// the registry builder holds an application whose ids change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<u64>,
    /// Rust is the repository's second largest language, not its largest.
    /// Such apps are listed and labelled, but Oxidize never suggests them
    /// as replacements. Derived from GitHub, never set in a manifest.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial_rust: bool,
    /// When GitHub created the repository (RFC 3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    /// The repository is not established (`policy::established`): few
    /// people use it yet, so a bad release is less likely to be noticed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub new_project: bool,
    /// The repository is large (`policy::large`): many stars and over a
    /// year old. A build without proof is labelled Large repo rather than
    /// Unverified build. Older clients ignore it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub large_repo: bool,
    /// SHA-256 (hex) of offered files that GitHub has a build attestation
    /// for: built by GitHub Actions in the application's repository.
    /// Looked up for new projects only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attested: Vec<String>,
    /// For a new project: the sha256 of each kept file that GitHub Actions
    /// uploaded, rather than a person.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uploaded_by_actions: Vec<String>,
    /// Every file Rustyard downloads for the offered release is attested by
    /// GitHub, or GitHub Actions uploaded it from a tag on the default
    /// branch: the Verified build badge. `None` when nothing is downloaded,
    /// or GitHub has not been asked yet. Older clients ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_build: Option<bool>,
    /// Crates the app's own package depends on in the offered release's
    /// `Cargo.lock` with a serious RustSec vulnerability, when the advisory and
    /// a fixed version of the crate both came out at least 90 days before the
    /// release. Older clients ignore it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub advisories: Vec<Advisory>,
    /// Where to give money to the project, from its GitHub funding file
    /// (`FUNDING.yml`). Rustyard only links to them. Older clients ignore it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub funding: Vec<funding::Link>,
    /// Compatibility tests of the offered release, one per platform tested
    /// (`compat`). A failed test is a label only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tested: Vec<crate::compat::Report>,
    /// What the app is known to have or lack, from
    /// `registry/claims/<id>.toml`, in the order of [`Index::features`].
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "crate::features::lenient"
    )]
    pub features: Vec<crate::features::Claim>,
}

pub const MIN_RUST_PERCENT: u8 = 30;

/// How much of a repository is Rust, judged from GitHub's bytes per language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RustShare {
    /// Rust is the largest language.
    Main,
    /// Rust is the second largest language: listed as "Partly Rust".
    Partial,
}

/// Rust's share of the code in percent and whether it qualifies: Rust must
/// be at least [`MIN_RUST_PERCENT`] and the largest or second largest
/// language. Otherwise the reason it does not.
pub fn rust_share(languages: &BTreeMap<String, u64>) -> std::result::Result<(u8, RustShare), String> {
    let total: u64 = languages.values().sum();
    let rust = languages.get("Rust").copied().unwrap_or(0);
    let percent = (rust * 100).checked_div(total).unwrap_or(0) as u8;
    let mut larger: Vec<(&str, u64)> = languages
        .iter()
        .filter(|(_, b)| **b > rust)
        .map(|(l, b)| (l.as_str(), *b))
        .collect();
    larger.sort_by_key(|a| std::cmp::Reverse(a.1));
    let share = match larger.len() {
        _ if rust == 0 => None,
        0 => Some(RustShare::Main),
        1 => Some(RustShare::Partial),
        _ => None,
    };
    match share {
        Some(s) if percent >= MIN_RUST_PERCENT => Ok((percent, s)),
        _ => Err(format!(
            "not mainly Rust (Rust is {percent}% of the code; it must be at least {MIN_RUST_PERCENT}% and the largest or second largest language{})",
            match larger.as_slice() {
                [] => String::new(),
                l => format!(
                    "; larger: {}",
                    l.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ")
                ),
            }
        )),
    }
}

/// Well-known existing software that Rust applications can replace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Incumbent {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Executable names that reveal it is installed.
    #[serde(default)]
    pub commands: Vec<String>,
    /// Names it has in the Start menu, /Applications or a Linux app menu.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<String>,
    /// Limit detection to these systems (a `find.exe` on Windows is not GNU find).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub os: Vec<Os>,
    /// The company behind it when its name does not say (`"JetBrains"` for
    /// IntelliJ IDEA), so searching for the company finds what replaces it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker: Option<String>,
}

impl App {
    /// How this app's manifest relates it to `inc`, when it names it.
    pub fn alternative_to(&self, inc: &Incumbent) -> Option<&Alternative> {
        self.manifest.alternatives_to.iter().find(|alt| inc.matches(alt.name()))
    }

    pub fn id(&self) -> &str {
        &self.manifest.id
    }
    pub fn description(&self) -> &str {
        self.manifest.description.as_deref().unwrap_or(&self.meta.description)
    }
    pub fn supports(&self, os: Os) -> bool {
        self.meta.platforms.contains(&os)
    }
    pub fn keywords(&self) -> &[String] {
        if self.meta.keywords.is_empty() {
            &self.manifest.keywords
        } else {
            &self.meta.keywords
        }
    }
    pub fn unofficial(&self) -> Option<&str> {
        self.meta.unofficial.as_deref().or(self.manifest.unofficial.as_deref())
    }
    pub fn unofficial_note(&self) -> Option<String> {
        self.unofficial()
            .map(|s| format!("Unofficial {s} client: not made or approved by {s}."))
    }
    pub fn partial_rust(&self) -> bool {
        self.meta.partial_rust
    }
    pub fn new_project(&self) -> bool {
        self.meta.new_project
    }
    /// Shown as the Verified build badge.
    pub fn verified_build(&self) -> bool {
        self.meta.verified_build == Some(true)
    }
    pub fn verified_build_note(&self) -> Option<String> {
        let (owner, repo) = self.manifest.github()?;
        self.verified_build()
            .then(|| format!("Verified build: every file Rustyard downloads came from GitHub Actions in {owner}/{repo}, not from someone's own computer."))
    }
    fn unproven_build(&self) -> bool {
        self.meta.verified_build == Some(false)
    }
    /// Shown as the Unverified build label: the registry looked, and at
    /// least one downloaded file has no proof of where it was built. A large
    /// repository gets the Large repo label instead.
    pub fn unverified_build_note(&self) -> Option<String> {
        let (owner, repo) = self.manifest.github()?;
        (self.unproven_build() && !self.meta.large_repo).then(|| {
            format!(
                "Unverified build: nothing shows that the files Rustyard downloads were built from the source in {owner}/{repo}. \
                 They may have been built and uploaded from someone's own computer."
            )
        })
    }
    /// Shown as the Large repo label, in place of Unverified build.
    pub fn large_repo_note(&self) -> Option<String> {
        let (owner, repo) = self.manifest.github()?;
        (self.unproven_build() && self.meta.large_repo).then(|| {
            format!(
                "Large repo: {owner}/{repo} has at least 10,000 stars and is more than a year old. \
                 Nothing shows where its release files were built, but so many people use it that a bad release would be noticed quickly."
            )
        })
    }
    /// Shown as the Vulnerable dependencies label.
    pub fn advisories_note(&self) -> Option<String> {
        if self.meta.advisories.is_empty() {
            return None;
        }
        let mut crates: Vec<(String, Vec<&str>)> = Vec::new();
        for a in &self.meta.advisories {
            let name = format!("{} {}", a.krate, a.version);
            match crates.iter_mut().find(|(n, _)| *n == name) {
                Some((_, ids)) => ids.push(&a.id),
                None => crates.push((name, vec![&a.id])),
            }
        }
        let list = crates
            .iter()
            .map(|(name, ids)| format!("{name} ({})", ids.join(", ")))
            .collect::<Vec<_>>()
            .join("; ");
        let release = self
            .meta
            .latest_version
            .as_deref()
            .map(|v| format!("{} came", crate::version::display(v)))
            .unwrap_or_else(|| "This release came".to_string());
        Some(format!(
            "Vulnerable dependencies: {release} out with crates that had a serious known vulnerability, \
             with a fixed version out for at least 3 months by then: {list}. The app is not always affected; updating the crates fixes it."
        ))
    }
    /// The labels the app's makers can clear, each with an issue to open in
    /// their repository that says how.
    pub fn fixes(&self) -> Vec<Fix> {
        let Some((owner, repo)) = self.manifest.github() else {
            return Vec::new();
        };
        let page = format!("{}/apps/{}/", crate::api::SITE, self.id());
        let release = self
            .meta
            .latest_version
            .as_deref()
            .map_or("the latest release", crate::version::display)
            .to_string();
        let mut fixes = Vec::new();
        if let Some(note) = self.unverified_build_note() {
            let body = format!(
                "[Rustyard]({page}) labels {name} **Unverified build**: nothing shows that the files of {release} were built from the source in this repository.\n\n\
                 Building the release files in GitHub Actions and attesting them with \
                 [`actions/attest-build-provenance`](https://github.com/actions/attest-build-provenance) fixes it. \
                 GitHub then records which workflow run built each file, and anyone can check it with `gh attestation verify`. \
                 Rustyard checks each new release and shows a **Verified build** badge instead.\n\n\
                 More: {CONTRIBUTING}#verified-build",
                name = self.manifest.name,
            );
            fixes.push(Fix {
                label: "Unverified build",
                note,
                issue: new_issue(owner, repo, "Attest the release files' build provenance", &body),
            });
        }
        if let Some(note) = self.advisories_note() {
            let list: String = self
                .meta
                .advisories
                .iter()
                .map(|a| {
                    format!(
                        "- `{} {}`: [{id}](https://rustsec.org/advisories/{id}.html)\n",
                        a.krate,
                        a.version,
                        id = a.id
                    )
                })
                .collect();
            let body = format!(
                "[Rustyard]({page}) labels {name} **Vulnerable dependencies**: {release} uses crates with a serious known vulnerability \
                 (reachable over the network, with high impact on the data the app handles), with a fixed version out for at least 3 months before the release:\n\n\
                 {list}\n\
                 The app is not always affected. Updating the crates (`cargo update`, or a newer version in `Cargo.toml`) and making a new release removes the label. \
                 `cargo audit` lists them too.\n\n\
                 More: {CONTRIBUTING}#vulnerable-dependencies",
                name = self.manifest.name,
            );
            fixes.push(Fix {
                label: "Vulnerable dependencies",
                note,
                issue: new_issue(owner, repo, "Update crates with known vulnerabilities", &body),
            });
        }
        fixes
    }
    pub fn new_project_note(&self) -> Option<String> {
        self.new_project_detail().map(|d| format!("New project: {d}"))
    }
    /// The new project note without its label, for a page that shows the
    /// label itself.
    pub fn new_project_detail(&self) -> Option<String> {
        self.new_project().then(|| {
            format!(
                "{}{}. Few people use it yet, so a bad release may go unnoticed for a while.",
                stars(self.meta.stars),
                self.meta
                    .created_at
                    .as_deref()
                    .and_then(month_year)
                    .map(|m| format!(", on GitHub since {m}"))
                    .unwrap_or_default()
            )
        })
    }
    /// What to tell someone about to install a new project's file
    /// (`sha256`, when it is known) at `now` (Unix seconds). Empty for
    /// other apps.
    pub fn new_project_warning(&self, sha256: Option<&str>, now: u64) -> Vec<String> {
        let Some(note) = self.new_project_note() else {
            return Vec::new();
        };
        let mut lines = vec![note];
        if let Some(line) = self.fresh_release_note(now) {
            lines.push(line);
        }
        let source = self.manifest.github().map(|(owner, repo)| format!("{owner}/{repo}"));
        if let Some(source) = &source {
            lines.push(format!(
                "Published by {} on GitHub: {}",
                source, self.manifest.repository
            ));
        }
        if let Some(sha) = sha256 {
            let attested = self.meta.attested.iter().any(|a| a.eq_ignore_ascii_case(sha));
            lines.push(match (attested, &source) {
                (true, Some(source)) => format!("GitHub confirms this file was built by GitHub Actions in {source}."),
                _ => "GitHub has no build record for this file, so it may have been built on the publisher's own computer."
                    .to_string(),
            });
        }
        lines
    }
    /// The project's donation links that are safe to open: https only.
    pub fn funding(&self) -> impl Iterator<Item = &funding::Link> {
        self.meta.funding.iter().filter(|l| l.is_valid())
    }
    /// The compatibility test of the offered release on `platform`.
    pub fn tested_on(&self, platform: crate::platform::Platform) -> Option<&crate::compat::Report> {
        self.meta
            .tested
            .iter()
            .find(|r| r.platform == platform && r.describes(self))
    }
    /// "Installs and starts on Linux x86-64 and macOS ARM64; failed on Windows
    /// ARM64", from the install checks of the offered release. None when it was
    /// not checked.
    pub fn tested_summary(&self) -> Option<String> {
        use crate::compat::Outcome;
        let on = |outcome: Outcome| -> Vec<String> {
            let mut list: Vec<_> = self
                .meta
                .tested
                .iter()
                .filter(|r| r.outcome == outcome && r.describes(self))
                .map(|r| r.platform)
                .collect();
            list.sort_by_key(|p| (p.os, p.arch));
            list.iter().map(ToString::to_string).collect()
        };
        let and = |l: Vec<String>| match l.split_last() {
            Some((last, [])) => last.clone(),
            Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
            None => String::new(),
        };
        let parts: Vec<String> = [
            (on(Outcome::Starts), "Installs and starts on"),
            (on(Outcome::Fails), "Failed on"),
        ]
        .into_iter()
        .filter(|(l, _)| !l.is_empty())
        .map(|(l, what)| format!("{what} {}", and(l)))
        .collect();
        (!parts.is_empty()).then(|| {
            let mut s = parts.join("; ");
            if parts.len() == 2 {
                s = s.replacen("; Failed", "; failed", 1);
            }
            s
        })
    }
    pub fn partial_rust_note(&self) -> Option<String> {
        self.partial_rust().then(|| {
            format!(
                "Partly written in Rust: Rust is {}% of the code, and another language makes up more.",
                self.meta.rust_percent
            )
        })
    }
}

impl App {
    /// Said of a new project's release published within `FRESH_DAYS`.
    fn fresh_release_note(&self, now: u64) -> Option<String> {
        let published = self.meta.released_at.as_deref()?;
        let days = (0..FRESH_DAYS)
            .find(|d| published >= crate::policy::rfc3339(now.saturating_sub((d + 1) * 86_400)).as_str())?;
        let when = match days {
            0 => "today".to_string(),
            1 => "yesterday".to_string(),
            d => format!("{d} days ago"),
        };
        let version = self
            .meta
            .latest_version
            .as_deref()
            .map(crate::version::display)
            .unwrap_or("This release");
        Some(format!(
            "New release: {version} came out {when}, so few people have tried it yet."
        ))
    }
}

/// How long a new project's release counts as just published.
pub const FRESH_DAYS: u64 = 7;

/// "1 star", "12 stars".
pub fn stars(n: u64) -> String {
    if n == 1 { "1 star".into() } else { format!("{n} stars") }
}

/// "November 2026" for an RFC 3339 timestamp.
pub fn month_year(rfc3339: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let year = rfc3339.get(0..4)?;
    let month: usize = rfc3339.get(5..7)?.parse().ok()?;
    Some(format!("{} {year}", MONTHS.get(month.checked_sub(1)?)?))
}

fn normalized(s: &str) -> impl Iterator<Item = char> {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase)
}

fn normalized_ascii(s: &str) -> impl Iterator<Item = u8> {
    s.bytes()
        .filter(u8::is_ascii_alphanumeric)
        .map(|b| b.to_ascii_lowercase())
}

/// Lowercase alphanumerics only: "VS Code" and "vscode" compare equal.
pub fn normalize(s: &str) -> String {
    if !s.is_ascii() {
        return normalized(s).collect();
    }
    let mut out = String::with_capacity(s.len());
    out.extend(normalized_ascii(s).map(char::from));
    out
}

/// [`normalize`] without a copy of text that is normalized already, as most
/// ids and words are.
pub(crate) fn normal_form(s: &str) -> Cow<'_, str> {
    if s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) {
        s.into()
    } else {
        normalize(s).into()
    }
}

/// Whether `s` normalizes to `n`. Builds no strings and stops at the first
/// character that differs.
pub(crate) fn normalizes_to(s: &str, n: &str) -> bool {
    if s.is_ascii() {
        normalized_ascii(s).eq(n.bytes())
    } else {
        normalized(s).eq(n.chars())
    }
}

/// Whether `s` normalizes to something that starts with `n`, compared like
/// [`normalizes_to`].
pub(crate) fn normalizes_to_start(s: &str, n: &str) -> bool {
    let mut chars = normalized(s);
    n.chars().all(|c| chars.next() == Some(c))
}

impl Incumbent {
    pub fn matches(&self, name: &str) -> bool {
        self.matches_normalized(&normal_form(name))
    }

    pub(crate) fn matches_normalized(&self, n: &str) -> bool {
        let same = |s: &str| normalizes_to(s, n);
        !n.is_empty() && (same(&self.id) || same(&self.name) || self.aliases.iter().any(|a| same(a)))
    }
}

impl Index {
    pub fn parse(bytes: &[u8]) -> Result<Index> {
        let index: Index = serde_json::from_slice(bytes)?;
        index.validate()?;
        Ok(index)
    }

    /// Client-side checks on a downloaded index: supported schema, and
    /// every manifest passes the same validation CI applies.
    pub fn validate(&self) -> Result<()> {
        if self.schema != SCHEMA {
            bail!(
                "registry schema {} is not supported by this version of Rustyard; please update",
                self.schema
            );
        }
        for app in &self.apps {
            let problems = app.manifest.validate();
            if !problems.is_empty() {
                bail!(
                    "registry entry `{}` is invalid: {}",
                    app.manifest.id,
                    problems.join("; ")
                );
            }
            for a in &app.meta.assets {
                if !a.url.starts_with("https://") {
                    bail!("registry entry `{}` has a non-HTTPS asset URL", app.manifest.id);
                }
            }
        }
        Ok(())
    }

    /// The block covering application `id` at `version`, or the download with this SHA-256.
    pub fn block(&self, id: &str, version: Option<&str>, sha256: Option<&str>) -> Option<&Block> {
        self.blocked.iter().find(|b| b.covers(id, version, sha256))
    }

    pub fn blocked_installs<'a>(
        &'a self,
        installed: &'a [receipts::Receipt],
    ) -> Vec<(&'a receipts::Receipt, &'a Block)> {
        installed
            .iter()
            .filter_map(|r| Some((r, self.block(&r.id, Some(&r.version), r.sha256.as_deref())?)))
            .collect()
    }

    pub fn app(&self, id: &str) -> Option<&App> {
        self.apps.iter().find(|a| a.manifest.id == id)
    }

    pub fn incumbent(&self, name: &str) -> Option<&Incumbent> {
        let n = normal_form(name);
        self.incumbents.iter().find(|i| i.matches_normalized(&n))
    }

    pub fn incumbent_name<'a>(&'a self, alt: &'a str) -> &'a str {
        self.incumbent(alt).map(|i| i.name.as_str()).unwrap_or(alt)
    }

    pub fn feature(&self, id: &str) -> Option<&crate::features::Feature> {
        self.features.iter().find(|f| f.id == id)
    }

    /// The feature's name, or its id when the index does not list it.
    pub fn feature_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.feature(id).map(|f| f.name.as_str()).unwrap_or(id)
    }

    pub fn alternatives_for(&self, inc: &Incumbent) -> Vec<(&App, Relation, Option<&str>)> {
        let mut out: Vec<_> = self
            .apps
            .iter()
            .filter_map(|app| app.alternative_to(inc).map(|alt| (app, alt.relation(), alt.notes())))
            .collect();
        out.sort_by(|a, b| {
            (a.0.partial_rust().cmp(&b.0.partial_rust()))
                .then(a.1.cmp(&b.1))
                .then(b.0.meta.stars.cmp(&a.0.meta.stars))
        });
        out
    }
}

/// Load the newest index of the registry at `url` available locally: the
/// cached download, or the snapshot compiled into the binary. The snapshot is
/// the official registry's, so another registry's download is used whatever
/// its date.
///
/// Full parsing and validation is most of the start-up time, so the
/// snapshot is only inflated and parsed when it is the one used: the cache,
/// which is nearly always the newer one, is compared with its timestamp.
pub fn load(paths: &Paths, url: &str) -> Index {
    if !is_official(url)
        && let Some(own) = cached(paths, url)
    {
        return own;
    }
    match cached(paths, DEFAULT_URL) {
        Some(c) if c.generated_at.as_str() >= BUNDLED_GENERATED_AT => c,
        _ => Index::parse(bundled().as_bytes()).expect("bundled registry index is valid"),
    }
}

fn cached(paths: &Paths, url: &str) -> Option<Index> {
    Index::parse(&std::fs::read(cache_file(paths, url)).ok()?).ok()
}

/// Whether `url` is [`DEFAULT_URL`] or [`LEGACY_URL`], in any letter case and
/// with any query.
fn is_official(url: &str) -> bool {
    let plain = url.trim().split(['?', '#']).next().unwrap_or_default();
    [DEFAULT_URL, LEGACY_URL].iter().any(|u| u.eq_ignore_ascii_case(plain))
}

/// Each registry has its own files, so dates are only compared within one.
fn cache_name(url: &str) -> String {
    if is_official(url) {
        "index".into()
    } else {
        format!("index-{}", &net::sha256(url.as_bytes())[..16])
    }
}

fn cache_file(paths: &Paths, url: &str) -> std::path::PathBuf {
    paths.cache.join(cache_name(url) + ".json")
}

/// Not `index.etag`, which older versions keep with the ETag alone in it and
/// send as it is.
fn synced_file(paths: &Paths, url: &str) -> std::path::PathBuf {
    paths.cache.join(cache_name(url) + ".synced")
}

/// The ETag of the last index downloaded and that index's `generated_at`.
struct Synced {
    etag: String,
    generated_at: String,
}

impl Synced {
    fn read(paths: &Paths, url: &str) -> Option<Synced> {
        let text = std::fs::read_to_string(synced_file(paths, url)).ok()?;
        let (etag, generated_at) = text.split_once('\n')?;
        Some(Synced {
            etag: etag.into(),
            generated_at: generated_at.into(),
        })
    }

    fn write(&self, paths: &Paths, url: &str) -> Result<()> {
        let text = format!("{}\n{}", self.etag, self.generated_at);
        receipts::write_atomic(&synced_file(paths, url), text.as_bytes())
    }

    /// Whether a server that still has this index has nothing newer than
    /// `current`. It may: a damaged cache leaves the snapshot in use, and
    /// another Rustyard may have synced since this one started.
    fn is_covered_by(&self, current: &Index) -> bool {
        self.generated_at <= current.generated_at
    }
}

pub enum SyncOutcome {
    Unchanged,
    Updated(Index),
}

/// Download the index if it changed. Refuses indexes that fail validation
/// or that are older than the one already held from `url` (rollback
/// protection).
pub fn sync(paths: &Paths, url: &str, current: &Index) -> Result<SyncOutcome> {
    sync_with(paths, url, current, &|url, etag| net::get_if_changed(url, etag))
}

type Get<'a> = &'a dyn Fn(&str, Option<&str>) -> Result<net::Fetched>;

fn sync_with(paths: &Paths, url: &str, current: &Index, get: Get) -> Result<SyncOutcome> {
    // Until another registry's first download, `current` is the official one.
    let held = if is_official(url) {
        Some(current.generated_at.clone())
    } else {
        cached(paths, url)
            .map(|i| i.generated_at)
            .or_else(|| Synced::read(paths, url).map(|s| s.generated_at))
    };
    let synced =
        Synced::read(paths, url).filter(|s| held.as_ref() == Some(&current.generated_at) && s.is_covered_by(current));
    let etag = synced.as_ref().map(|s| s.etag.as_str());
    let mut fetched = get(url, etag)?;
    // A registry release from before index.json.gz was published, or a
    // mirror that has only the uncompressed file. The ETag then belongs to
    // that file, so it is sent there too.
    if let (net::Fetched::NotFound, Some(plain)) = (&fetched, url.strip_suffix(".gz")) {
        fetched = get(plain, etag)?;
    }
    match fetched {
        net::Fetched::NotModified => Ok(SyncOutcome::Unchanged),
        net::Fetched::NotFound => bail!("{url}: HTTP 404 Not Found"),
        net::Fetched::Body { bytes, etag } => {
            let bytes = gunzip(&bytes, MAX_INDEX).map_err(|e| Error::new(format!("registry rejected: {e}")))?;
            let index = Index::parse(&bytes).map_err(|e| Error::new(format!("registry rejected: {e}")))?;
            if held.is_some_and(|h| index.generated_at < h) {
                bail!("registry rejected: it is older than the registry already in use");
            }
            receipts::write_atomic(&cache_file(paths, url), &bytes)?;
            if let Some(etag) = etag {
                let generated_at = index.generated_at.clone();
                Synced { etag, generated_at }.write(paths, url)?;
            }
            if index.generated_at == current.generated_at && index == *current {
                return Ok(SyncOutcome::Unchanged);
            }
            Ok(SyncOutcome::Updated(index))
        }
    }
}

/// Decompress a gzipped index, at most `max` bytes of it. Told
/// apart by gzip's magic number rather than the URL, so plain JSON (from
/// [`LEGACY_URL`], a mirror, or a server that already decoded it) passes through.
fn gunzip(bytes: &[u8], max: u64) -> Result<Cow<'_, [u8]>> {
    use std::io::Read;
    if !bytes.starts_with(&[0x1f, 0x8b]) {
        return Ok(bytes.into());
    }
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(bytes)
        .take(max + 1)
        .read_to_end(&mut out)
        .map_err(|e| Error::new(format!("not a valid gzip file: {e}")))?;
    if out.len() as u64 > max {
        bail!("larger than {max} bytes uncompressed");
    }
    Ok(out.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_project() -> App {
        let mut app = Index::parse(bundled().as_bytes()).unwrap().apps.remove(0);
        app.manifest.repository = "https://github.com/someone/tool".into();
        app.meta.new_project = true;
        app.meta.stars = 1;
        app.meta.created_at = Some("2026-02-11T08:00:00Z".into());
        app
    }

    #[test]
    fn each_label_its_makers_can_clear_opens_an_issue_in_their_repository() {
        let mut app = new_project();
        assert!(app.fixes().is_empty());
        app.meta.latest_version = Some("v1.2.0".into());
        app.meta.verified_build = Some(false);
        app.meta.advisories = vec![Advisory {
            id: "RUSTSEC-2024-0001".into(),
            krate: "url".into(),
            version: "2.1.0".into(),
        }];
        let fixes = app.fixes();
        assert_eq!(
            fixes.iter().map(|f| f.label).collect::<Vec<_>>(),
            ["Unverified build", "Vulnerable dependencies"]
        );
        assert_eq!(Some(fixes[1].note.clone()), app.advisories_note());
        let issue = &fixes[1].issue;
        let (form, query) = issue.split_once('?').unwrap();
        assert_eq!(form, "https://github.com/someone/tool/issues/new");
        let field = |key: &str| {
            let value = query.split('&').find_map(|p| p.strip_prefix(key)).unwrap();
            percent_encoding::percent_decode_str(value)
                .decode_utf8()
                .unwrap()
                .into_owned()
        };
        assert_eq!(field("title="), "Update crates with known vulnerabilities");
        let body = field("body=");
        assert!(
            body.contains(
                "- `url 2.1.0`: [RUSTSEC-2024-0001](https://rustsec.org/advisories/RUSTSEC-2024-0001.html)\n"
            ),
            "{body}"
        );
        assert!(
            body.starts_with(&format!("[Rustyard](https://rustyard.store/apps/{}/)", app.id())),
            "{body}"
        );
        assert!(body.contains("1.2.0 uses crates"), "{body}");
        assert!(!query.contains(' ') && !query.contains('\n'));

        app.manifest.repository = "https://codeberg.org/someone/tool".into();
        assert!(app.fixes().is_empty());
    }

    #[test]
    fn the_test_summary_lists_platforms_by_outcome() {
        use crate::compat::{Outcome, Report};
        use crate::platform::{Arch, Platform};
        let mut app = new_project();
        assert_eq!(app.tested_summary(), None);
        let version = app.meta.latest_version.clone().unwrap_or_default();
        app.meta.latest_version = Some(version.clone());
        let test = |os, arch, outcome| Report {
            platform: Platform { os, arch },
            version: version.clone(),
            sha256: None,
            outcome,
            tested_at: "2026-12-18T10:00:00Z".into(),
            detail: None,
        };
        app.meta.tested = vec![
            test(Os::Windows, Arch::Aarch64, Outcome::Fails),
            test(Os::Linux, Arch::X86_64, Outcome::Starts),
            test(Os::Macos, Arch::Aarch64, Outcome::Starts),
            test(Os::Linux, Arch::Aarch64, Outcome::Starts),
        ];
        assert_eq!(
            app.tested_summary().unwrap(),
            "Installs and starts on macOS ARM64, Linux x86-64 and Linux ARM64; failed on Windows ARM64"
        );
        app.meta.tested.truncate(1);
        assert_eq!(app.tested_summary().unwrap(), "Failed on Windows ARM64");
    }

    #[test]
    fn a_new_project_says_what_is_known_about_its_file() {
        let sha = "ab".repeat(32);
        let mut app = new_project();
        let warning = app.new_project_warning(Some(&sha), NOW);
        assert!(
            warning[0].starts_with("New project: 1 star, on GitHub since February 2026."),
            "{warning:?}"
        );
        assert_eq!(
            warning[1],
            "Published by someone/tool on GitHub: https://github.com/someone/tool"
        );
        assert!(warning[2].starts_with("GitHub has no build record"), "{warning:?}");

        app.meta.attested = vec![sha.clone()];
        let warning = app.new_project_warning(Some(&sha), NOW);
        assert_eq!(
            warning[2],
            "GitHub confirms this file was built by GitHub Actions in someone/tool."
        );
        assert_eq!(app.new_project_warning(None, NOW).len(), 2);
    }

    const NOW: u64 = 1_797_500_000;

    #[test]
    fn funding_links_round_trip_and_are_left_out_when_empty() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let json = serde_json::to_string(&index).unwrap();
        assert!(!json.contains("\"funding\""), "an index without links writes no field");

        index.apps[0].meta.funding = vec![
            funding::Link {
                label: "Liberapay".into(),
                url: "https://liberapay.com/a".into(),
            },
            funding::Link {
                label: "Bad".into(),
                url: "http://example.com".into(),
            },
        ];
        let json = serde_json::to_string(&index).unwrap();
        let back = Index::parse(json.as_bytes()).unwrap();
        assert_eq!(back, index);
        let shown: Vec<&str> = back.apps[0].funding().map(|l| l.url.as_str()).collect();
        assert_eq!(shown, ["https://liberapay.com/a"]);

        // What a client without the field sees: the index still parses.
        #[derive(Deserialize)]
        struct OldMeta {
            #[allow(dead_code)]
            stars: u64,
        }
        #[derive(Deserialize)]
        struct OldApp {
            #[allow(dead_code)]
            meta: OldMeta,
        }
        #[derive(Deserialize)]
        struct OldIndex {
            apps: Vec<OldApp>,
        }
        let old: OldIndex = serde_json::from_str(&json).unwrap();
        assert_eq!(old.apps.len(), index.apps.len());
    }

    #[test]
    fn a_fresh_release_of_a_new_project_is_called_out() {
        let mut app = new_project();
        app.meta.latest_version = Some("v0.4.0".into());
        let at = |secs_ago: u64| Some(crate::policy::rfc3339(NOW - secs_ago));
        app.meta.released_at = at(3_600);
        assert_eq!(
            app.new_project_warning(None, NOW)[1],
            "New release: 0.4.0 came out today, so few people have tried it yet."
        );
        app.meta.released_at = at(86_400 + 60);
        assert!(app.new_project_warning(None, NOW)[1].contains("came out yesterday"));
        app.meta.released_at = at(3 * 86_400 + 60);
        assert!(app.new_project_warning(None, NOW)[1].contains("came out 3 days ago"));
        app.meta.released_at = at(8 * 86_400);
        assert!(
            !app.new_project_warning(None, NOW)
                .iter()
                .any(|l| l.starts_with("New release"))
        );
    }

    #[test]
    fn established_projects_have_no_warning() {
        let mut app = new_project();
        app.meta.new_project = false;
        assert!(app.new_project_note().is_none());
        assert!(app.new_project_warning(Some(&"ab".repeat(32)), NOW).is_empty());
    }

    #[test]
    fn bundled_index_is_valid() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        assert_eq!(index.generated_at, BUNDLED_GENERATED_AT);
        assert!(!index.apps.is_empty());
        let mut ids: Vec<_> = index.apps.iter().map(|a| a.id()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), index.apps.len(), "duplicate ids");
    }

    #[test]
    fn normalize_names() {
        assert_eq!(normalize("VS Code"), "vscode");
        assert_eq!(normalize("Visual-Studio Code"), "visualstudiocode");
    }

    #[test]
    fn every_way_to_compare_normalized_names_agrees() {
        let names = [
            "",
            "-",
            "grep",
            "VS Code",
            "7-Zip",
            "Größe",
            "İstanbul",
            "ΣΑΣ",
            "K8s",
            "\u{212a}8s",
            "日本語 IME",
            "e\u{301}t",
        ];
        for s in names {
            let slow: String = normalized(s).collect();
            assert_eq!(normalize(s), slow);
            assert_eq!(normal_form(s), slow);
            for n in names.map(normalize) {
                assert_eq!(normalizes_to(s, &n), slow == n, "{s} {n}");
                assert_eq!(normalizes_to_start(s, &n), slow.starts_with(&n), "{s} {n}");
            }
        }
    }

    #[test]
    fn unofficial_reaches_clients_through_meta() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let app = &mut index.apps[0];
        app.manifest.unofficial = Some("Instagram".into());
        app.meta.unofficial = Some("Instagram".into());
        let json = serde_json::to_string(&index).unwrap();
        let parsed = Index::parse(json.as_bytes()).unwrap();
        let app = &parsed.apps[0];
        assert_eq!(app.unofficial(), Some("Instagram"));
        assert_eq!(
            app.unofficial_note().as_deref(),
            Some("Unofficial Instagram client: not made or approved by Instagram.")
        );
        // Older clients read `manifest` with unknown fields refused and
        // ignore unknown fields in `meta`.
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(value["apps"][0]["manifest"].get("unofficial").is_none());
        assert_eq!(value["apps"][0]["meta"]["unofficial"], "Instagram");
        assert_eq!(parsed.apps[1].unofficial(), None);
    }

    #[test]
    fn blocks_reach_new_clients_and_older_ones_still_accept_the_index() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        index.blocked.push(Block {
            app: "foo".into(),
            versions: vec!["v1.4.0".into()],
            sha256: vec![],
            reason: "Compromised.".into(),
            date: "2026-12-17".into(),
        });
        let json = serde_json::to_string(&index).unwrap();
        let parsed = Index::parse(json.as_bytes()).unwrap();
        assert_eq!(parsed.block("foo", Some("1.4.0"), None).unwrap().reason, "Compromised.");
        assert!(parsed.block("foo", Some("1.4.1"), None).is_none());
        assert!(parsed.block("bar", Some("1.4.0"), None).is_none());

        // The index as clients before 0.6 read it: no `blocked`, unknown fields ignored.
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct OldIndex {
            schema: u32,
            generated_at: String,
            apps: Vec<App>,
            #[serde(default)]
            incumbents: Vec<Incumbent>,
            #[serde(default)]
            rustyard: Option<self_update::Release>,
        }
        let old: OldIndex = serde_json::from_str(&json).unwrap();
        assert_eq!(old.apps.len(), index.apps.len());
        let receipt = |version: &str, sha256: Option<&str>| receipts::Receipt {
            id: "foo".into(),
            name: "Foo".into(),
            version: version.into(),
            method: receipts::Method::Managed {
                format: crate::assets::Format::Zip,
            },
            source: String::new(),
            verification: receipts::Verification::Unverified,
            installed_at: 0,
            files: vec![],
            executables: vec![],
            launch: None,
            gui: false,
            replaces: vec![],
            copies: Default::default(),
            sha256: sha256.map(str::to_string),
        };
        let mut parsed = parsed;
        parsed.blocked[0].sha256.push("ab".repeat(32));
        let installed = [
            receipt("v1.4.0", None),
            receipt("v1.3.0", Some(&"AB".repeat(32))),
            receipt("v1.3.0", None),
        ];
        let hits = parsed.blocked_installs(&installed);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[1].0.version, "v1.3.0");
        index.blocked.clear();
        assert!(!serde_json::to_string(&index).unwrap().contains("\"blocked\""));
    }

    #[test]
    fn rust_must_be_largest_or_second_largest() {
        let langs = |l: &[(&str, u64)]| l.iter().map(|(n, b)| (n.to_string(), *b)).collect();
        assert_eq!(
            rust_share(&langs(&[("Rust", 90), ("C", 10)])),
            Ok((90, RustShare::Main))
        );
        // OpenIDEA on 17 December 2026: TypeScript 45.7 MB, Rust 35.8 MB.
        let openidea = langs(&[("TypeScript", 45_686_542), ("Rust", 35_759_825), ("CSS", 1_294_385)]);
        assert_eq!(rust_share(&openidea), Ok((43, RustShare::Partial)));
        let third = rust_share(&langs(&[("Go", 40), ("TypeScript", 31), ("Rust", 30)])).unwrap_err();
        assert!(third.contains("larger: Go, TypeScript"), "{third}");
        assert!(rust_share(&langs(&[("TypeScript", 75), ("Rust", 25)])).is_err());
        assert!(
            rust_share(&langs(&[
                ("Rust", 20),
                ("C", 10),
                ("Go", 10),
                ("Zig", 10),
                ("Lua", 10),
                ("Nix", 10)
            ]))
            .is_err()
        );
        assert!(rust_share(&langs(&[("C", 10)])).is_err());
        assert!(rust_share(&BTreeMap::new()).is_err());
    }

    #[test]
    fn partial_rust_comes_last_and_is_left_out_of_old_indexes() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let grep = index.incumbent("grep").unwrap().clone();
        let first = index.alternatives_for(&grep)[0].0.id().to_string();
        index
            .apps
            .iter_mut()
            .find(|a| a.id() == first)
            .unwrap()
            .meta
            .partial_rust = true;
        let after = index.alternatives_for(&grep);
        assert_eq!(after.last().unwrap().0.id(), first);
        let json = serde_json::to_value(&index).unwrap();
        let apps = json["apps"].as_array().unwrap();
        assert_eq!(
            apps.iter().filter(|a| a["meta"].get("partial_rust").is_some()).count(),
            1
        );
        let app = index.app(&first).unwrap();
        assert!(
            app.partial_rust_note()
                .unwrap()
                .contains(&format!("{}%", app.meta.rust_percent))
        );
    }

    fn gzip(bytes: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        e.write_all(bytes).unwrap();
        e.finish().unwrap()
    }

    fn respond(status: &'static str, etag: &'static str, body: Vec<u8>) -> net::tests::Reply {
        Box::new(move |s| {
            use std::io::Write;
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nETag: {etag}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            s.write_all(head.as_bytes()).unwrap();
            s.write_all(&body).unwrap();
        })
    }

    /// The bundled index, made newer so a sync takes it.
    fn newer() -> (Index, Vec<u8>) {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        index.generated_at = "2999-01-01T00:00:00Z".into();
        let json = serde_json::to_vec(&index).unwrap();
        (index, json)
    }

    /// Syncs [`DEFAULT_URL`], served by the test server at `served`.
    fn sync_from(paths: &Paths, served: &str, current: &Index) -> Result<SyncOutcome> {
        let client = net::tests::test_client();
        sync_with(paths, DEFAULT_URL, current, &|url, etag| {
            let url = if url == DEFAULT_URL {
                served
            } else {
                served.trim_end_matches(".gz")
            };
            net::get_if_changed_with(&client, url, etag)
        })
    }

    const OWN: &str = "https://example.org/index.json";

    fn sync_offline(paths: &Paths, url: &str, index: &Index, etag: &str) -> (Result<SyncOutcome>, Option<String>) {
        let sent = std::cell::RefCell::new(None);
        let outcome = sync_with(paths, url, &load(paths, url), &|_, tag| {
            *sent.borrow_mut() = tag.map(str::to_owned);
            Ok(net::Fetched::Body {
                bytes: serde_json::to_vec(index).unwrap(),
                etag: Some(etag.into()),
            })
        });
        (outcome, sent.into_inner())
    }

    fn dated(generated_at: &str) -> Index {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        index.apps.truncate(1);
        index.generated_at = generated_at.into();
        index
    }

    fn accepted(outcome: Result<SyncOutcome>, index: &Index) -> bool {
        matches!(outcome, Ok(SyncOutcome::Updated(ref i)) if i == index)
    }

    fn rejected_as_older(outcome: Result<SyncOutcome>) -> bool {
        outcome.is_err_and(|e| e.to_string().contains("older than the registry"))
    }

    #[test]
    fn another_registry_is_used_though_its_index_is_older_than_the_snapshot() {
        let dir = crate::archive::tests::temp_dir("registry-own");
        let paths = Paths::under(dir.clone());
        let snapshot = Index::parse(bundled().as_bytes()).unwrap();
        let own = dated("2000-01-02T00:00:00Z");

        let (outcome, sent) = sync_offline(&paths, OWN, &own, "own");
        assert!(accepted(outcome, &own));
        assert_eq!(sent, None);
        assert_eq!(load(&paths, OWN), own);
        assert_eq!(load(&paths, DEFAULT_URL), snapshot);

        let (outcome, sent) = sync_offline(&paths, OWN, &dated("2000-01-01T00:00:00Z"), "old");
        assert!(rejected_as_older(outcome));
        assert_eq!(sent.as_deref(), Some("own"));

        std::fs::write(cache_file(&paths, OWN), "damaged").unwrap();
        assert_eq!(load(&paths, OWN), snapshot);
        let older = dated("2000-01-01T00:00:00Z");
        assert!(rejected_as_older(sync_offline(&paths, OWN, &older, "old").0));
        let (outcome, sent) = sync_offline(&paths, OWN, &own, "own");
        assert!(accepted(outcome, &own));
        assert_eq!(sent, None);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_older_official_index_is_refused_after_using_another_registry() {
        let dir = crate::archive::tests::temp_dir("registry-rollback");
        let paths = Paths::under(dir.clone());
        let newest = dated("2999-01-01T00:00:00Z");
        assert!(accepted(sync_offline(&paths, DEFAULT_URL, &newest, "a").0, &newest));
        let own = dated("2000-01-01T00:00:00Z");
        assert!(accepted(sync_offline(&paths, OWN, &own, "b").0, &own));
        let older = dated("2998-01-01T00:00:00Z");
        for url in [DEFAULT_URL, LEGACY_URL, &DEFAULT_URL.replace("github", "GitHub")] {
            assert!(rejected_as_older(sync_offline(&paths, url, &older, "c").0), "{url}");
            assert_eq!(load(&paths, url), newest);
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_older_index_is_refused_when_the_record_lags_behind_the_cache() {
        let dir = crate::archive::tests::temp_dir("registry-lag");
        let paths = Paths::under(dir.clone());
        for url in [DEFAULT_URL, OWN] {
            let first = dated("2997-01-01T00:00:00Z");
            assert!(accepted(sync_offline(&paths, url, &first, "a").0, &first));
            let newest = serde_json::to_vec(&dated("2999-01-01T00:00:00Z")).unwrap();
            std::fs::write(cache_file(&paths, url), newest).unwrap();
            let older = dated("2998-01-01T00:00:00Z");
            assert!(rejected_as_older(sync_offline(&paths, url, &older, "b").0), "{url}");
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn syncs_the_gzipped_index_and_its_etag() {
        let dir = crate::archive::tests::temp_dir("registry-gz");
        let paths = Paths::under(dir.clone());
        let current = Index::parse(bundled().as_bytes()).unwrap();
        let (index, json) = newer();
        let (url, server) = net::tests::serve(vec![
            respond("200 OK", "\"gz1\"", gzip(&json)),
            respond("304 Not Modified", "\"gz1\"", Vec::new()),
        ]);
        let url = format!("{url}.json.gz");
        let SyncOutcome::Updated(got) = sync_from(&paths, &url, &current).unwrap() else {
            panic!("expected an update");
        };
        assert_eq!(got, index);
        // The cache holds plain JSON, as load() expects.
        assert_eq!(std::fs::read(cache_file(&paths, DEFAULT_URL)).unwrap(), json);
        assert!(matches!(sync_from(&paths, &url, &got).unwrap(), SyncOutcome::Unchanged));
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("get /file.json.gz "), "{}", requests[0]);
        assert!(!requests[0].contains("if-none-match"));
        assert!(requests[1].contains("if-none-match: \"gz1\"\r\n"), "{}", requests[1]);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn falls_back_to_the_uncompressed_index() {
        let dir = crate::archive::tests::temp_dir("registry-gz-404");
        let paths = Paths::under(dir.clone());
        let current = Index::parse(bundled().as_bytes()).unwrap();
        let (index, json) = newer();
        let (url, server) = net::tests::serve(vec![
            respond("404 Not Found", "\"x\"", Vec::new()),
            respond("200 OK", "\"plain\"", json.clone()),
            respond("404 Not Found", "\"x\"", Vec::new()),
            respond("304 Not Modified", "\"plain\"", Vec::new()),
        ]);
        let url = format!("{url}.json.gz");
        assert!(matches!(sync_from(&paths, &url, &current).unwrap(), SyncOutcome::Updated(ref i) if *i == index));
        assert!(matches!(
            sync_from(&paths, &url, &index).unwrap(),
            SyncOutcome::Unchanged
        ));
        let requests = server.join().unwrap();
        assert!(requests[1].starts_with("get /file.json "), "{}", requests[1]);
        // The uncompressed file's ETag is offered to both.
        for r in &requests[2..] {
            assert!(r.contains("if-none-match: \"plain\"\r\n"), "{r}");
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_damaged_cache_is_downloaded_again() {
        for damaged in ["{\"generated_at\": \"2999", "", "not json"] {
            let dir = crate::archive::tests::temp_dir("registry-damaged");
            let paths = Paths::under(dir.clone());
            let (index, json) = newer();
            let (url, server) = net::tests::serve(vec![
                respond("200 OK", "\"e1\"", json.clone()),
                respond("200 OK", "\"e1\"", json),
                respond("304 Not Modified", "\"e1\"", Vec::new()),
            ]);
            sync_from(&paths, &url, &load(&paths, DEFAULT_URL)).unwrap();
            std::fs::write(cache_file(&paths, DEFAULT_URL), damaged).unwrap();
            let outcome = sync_from(&paths, &url, &load(&paths, DEFAULT_URL)).unwrap();
            assert!(
                matches!(outcome, SyncOutcome::Updated(ref i) if *i == index),
                "{damaged}"
            );
            assert_eq!(load(&paths, DEFAULT_URL), index);
            let outcome = sync_from(&paths, &url, &index).unwrap();
            assert!(matches!(outcome, SyncOutcome::Unchanged));
            let requests = server.join().unwrap();
            assert!(!requests[1].contains("if-none-match"), "{}", requests[1]);
            assert!(requests[2].contains("if-none-match: \"e1\"\r\n"), "{}", requests[2]);
            std::fs::remove_dir_all(dir).ok();
        }
    }

    #[test]
    fn an_etag_is_sent_only_for_an_index_not_newer_than_the_one_in_use() {
        let current = Index::parse(bundled().as_bytes()).unwrap();
        let recorded = |generated_at: &str| format!("\"e1\"\n{generated_at}");
        for (record, sent) in [
            (recorded("2000-01-01T00:00:00Z"), true),
            (recorded(&current.generated_at), true),
            (recorded("2999-01-01T00:00:00Z"), false),
            ("\"e1\"".into(), false),
        ] {
            let dir = crate::archive::tests::temp_dir("registry-synced");
            let paths = Paths::under(dir.clone());
            receipts::write_atomic(&synced_file(&paths, DEFAULT_URL), record.as_bytes()).unwrap();
            let (url, server) = net::tests::serve(vec![respond("304 Not Modified", "\"e1\"", Vec::new())]);
            let outcome = sync_from(&paths, &url, &current).unwrap();
            assert!(matches!(outcome, SyncOutcome::Unchanged));
            let requests = server.join().unwrap();
            assert_eq!(requests[0].contains("if-none-match: \"e1\"\r\n"), sent, "{record}");
            std::fs::remove_dir_all(dir).ok();
        }
    }

    #[test]
    fn gunzip_is_capped() {
        let json = br#"{"schema": 1}"#;
        assert_eq!(&*gunzip(json, 4).unwrap(), json, "plain JSON passes through");
        assert_eq!(&*gunzip(&gzip(json), 100).unwrap(), json);
        let bomb = gzip(&vec![b' '; 10_000]);
        assert!(bomb.len() < 100);
        let e = gunzip(&bomb, 9_999).unwrap_err().to_string();
        assert!(e.contains("larger than 9999 bytes"), "{e}");
        assert!(gunzip(&gzip(json)[..10], 100).is_err(), "truncated");
    }

    #[test]
    fn load_uses_the_cache_only_when_it_is_valid_and_not_older() {
        let dir = crate::archive::tests::temp_dir("registry-load");
        let paths = Paths::under(dir.clone());
        std::fs::create_dir_all(&paths.cache).unwrap();
        let bundled = Index::parse(bundled().as_bytes()).unwrap();
        assert_eq!(load(&paths, DEFAULT_URL), bundled, "no cache");
        let cached = |generated_at: &str| {
            let mut i = bundled.clone();
            i.generated_at = generated_at.into();
            i.apps.truncate(1);
            std::fs::write(cache_file(&paths, DEFAULT_URL), serde_json::to_vec(&i).unwrap()).unwrap();
            i
        };
        let newer = cached("2999-01-01T00:00:00Z");
        assert_eq!(load(&paths, DEFAULT_URL), newer);
        cached("2000-01-01T00:00:00Z");
        assert_eq!(load(&paths, DEFAULT_URL), bundled, "older than the snapshot");
        let mut invalid = serde_json::to_value(&newer).unwrap();
        invalid["schema"] = 99.into();
        std::fs::write(cache_file(&paths, DEFAULT_URL), invalid.to_string()).unwrap();
        assert_eq!(load(&paths, DEFAULT_URL), bundled, "newer but invalid");
        std::fs::write(cache_file(&paths, DEFAULT_URL), "{\"generated_at\": \"2999").unwrap();
        assert_eq!(load(&paths, DEFAULT_URL), bundled, "truncated");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_bad_schema() {
        let bad = r#"{"schema": 99, "generated_at": "2030-01-01T00:00:00Z", "apps": []}"#;
        assert!(Index::parse(bad.as_bytes()).is_err());
    }
}
