//! The few GitHub REST calls Rustyard makes. Clients normally need none of
//! them: the registry index already carries release data. They are used by
//! the registry builder in CI, and by the client only when an index entry
//! has no release data. `GITHUB_TOKEN` / `GH_TOKEN` raise the rate limit
//! but are never required.

use crate::assets::Asset;
use crate::{Result, net};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
#[cfg(feature = "net")]
use {crate::bail, std::time::Duration};

const API: &str = "https://api.github.com";

#[derive(Debug, Clone, Deserialize)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub digest: Option<String>,
    #[serde(default)]
    pub uploader: Option<Account>,
}

/// A user, organisation or bot account.
#[derive(Debug, Clone, Deserialize)]
pub struct Account {
    pub login: String,
    /// `User`, `Organization` or `Bot`.
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub public_repos: Option<u64>,
    #[serde(default)]
    pub followers: Option<u64>,
}

/// An organisation an account shows publicly as a member of.
#[derive(Debug, Clone, Deserialize)]
pub struct Org {
    pub login: String,
}

/// The organisations `login` is a public member of.
pub fn public_orgs(login: &str) -> Result<Vec<Org>> {
    Ok(api(&format!("/users/{}/orgs?per_page=100", path_segment(login)))?.unwrap_or_default())
}

/// One of an account's own public repositories.
#[derive(Debug, Clone, Deserialize)]
pub struct OwnedRepo {
    pub name: String,
    #[serde(default)]
    pub fork: bool,
    #[serde(default)]
    pub created_at: Option<String>,
}

impl Release {
    pub fn assets(&self) -> Vec<Asset> {
        self.assets
            .iter()
            .map(|a| Asset {
                name: a.name.clone(),
                url: a.browser_download_url.clone(),
                size: a.size,
                digest: a.digest.clone(),
            })
            .collect()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Repo {
    /// Stays the same through renames and transfers; a re-created repository gets a new one.
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub stargazers_count: u64,
    #[serde(default)]
    pub license: Option<License>,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub fork: bool,
    #[serde(default)]
    pub pushed_at: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    pub default_branch: String,
    #[serde(default)]
    pub homepage: Option<String>,
    pub html_url: String,
    pub owner: Owner,
    #[serde(default)]
    pub topics: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Owner {
    pub id: u64,
    /// `User` or `Organization`.
    #[serde(rename = "type", default)]
    pub kind: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct License {
    #[serde(default)]
    pub spdx_id: Option<String>,
}

/// The token to send, and the variable it came from.
#[cfg(feature = "net")]
fn token() -> Option<(&'static str, String)> {
    ["GITHUB_TOKEN", "GH_TOKEN"]
        .into_iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()).map(|v| (k, v)))
}

/// Which hourly limit ran out: the token's own, or the shared one for
/// unauthenticated requests from this address.
#[cfg(feature = "net")]
fn rate_limit_message(token_var: Option<&str>) -> String {
    match token_var {
        Some(var) => format!("GitHub's rate limit for the token in {var} is used up; try again later"),
        None => "GitHub's rate limit for anonymous requests is used up; set GITHUB_TOKEN or try again later".into(),
    }
}

/// `Ok(None)` for 404.
#[cfg(not(feature = "net"))]
fn api<T: DeserializeOwned>(path: &str) -> Result<Option<T>> {
    net::get_text(&format!("{API}{path}")).map(|_| None)
}

/// `Ok(None)` for 404.
#[cfg(feature = "net")]
fn api<T: DeserializeOwned>(path: &str) -> Result<Option<T>> {
    let mut req = net::client()?
        .get(format!("{API}{path}"))
        .timeout(Duration::from_secs(30))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    let token = token();
    if let Some((_, t)) = &token {
        req = req.bearer_auth(t);
    }
    let resp = req.send()?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        let remaining = resp
            .headers()
            .get("x-ratelimit-remaining")
            .and_then(|v| v.to_str().ok());
        if remaining == Some("0") {
            bail!("{}", rate_limit_message(token.as_ref().map(|(var, _)| *var)));
        }
    }
    if !status.is_success() {
        bail!("GitHub API {path}: HTTP {status}");
    }
    Ok(Some(serde_json::from_slice(&resp.bytes()?)?))
}

#[derive(Deserialize)]
struct Attestations {
    #[serde(default)]
    attestations: Vec<serde_json::Value>,
}

/// GitHub has a build attestation for the file with this SHA-256 (hex) in
/// the repository: GitHub Actions built it there.
pub fn attested(owner: &str, name: &str, sha256: &str) -> Result<bool> {
    let found: Option<Attestations> = api(&format!("/repos/{owner}/{name}/attestations/sha256:{sha256}"))?;
    Ok(found.is_some_and(|a| !a.attestations.is_empty()))
}

#[derive(Deserialize)]
struct Entry {
    name: String,
}

/// Names of the files and folders at the top of the default branch.
pub fn root_names(owner: &str, name: &str) -> Result<Vec<String>> {
    let entries: Option<Vec<Entry>> = api(&format!("/repos/{owner}/{name}/contents"))?;
    Ok(entries.unwrap_or_default().into_iter().map(|e| e.name).collect())
}

#[derive(Deserialize)]
struct Tree {
    #[serde(default)]
    tree: Vec<TreeEntry>,
}

#[derive(Deserialize)]
struct TreeEntry {
    path: String,
    #[serde(rename = "type")]
    kind: String,
}

/// Paths of the files on `branch`, as many as GitHub lists in one answer
/// (it stops at 100,000).
pub fn file_paths(owner: &str, name: &str, branch: &str) -> Result<Vec<String>> {
    let tree: Option<Tree> = api(&format!("/repos/{owner}/{name}/git/trees/{branch}?recursive=1"))?;
    Ok(tree
        .map(|t| t.tree)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.kind == "blob")
        .map(|e| e.path)
        .collect())
}

pub fn repo(owner: &str, name: &str) -> Result<Option<Repo>> {
    api(&format!("/repos/{owner}/{name}"))
}

/// Latest stable (non-draft, non-prerelease) release. Projects often publish
/// a release minutes before its files are uploaded, so one without files
/// gives way to the newest stable release that has some.
pub fn latest_release(owner: &str, name: &str) -> Result<Option<Release>> {
    let latest: Option<Release> = api(&format!("/repos/{owner}/{name}/releases/latest"))?;
    if latest.as_ref().is_none_or(|r| !r.assets.is_empty()) {
        return Ok(latest);
    }
    Ok(recent_releases(owner, name)?.into_iter().next().or(latest))
}

#[derive(Deserialize)]
struct Commit {
    sha: String,
}

/// The commit `branch` points at.
pub fn head_commit(owner: &str, name: &str, branch: &str) -> Result<Option<String>> {
    let commit: Option<Commit> = api(&format!("/repos/{owner}/{name}/commits/{}", path_segment(branch)))?;
    Ok(commit.map(|c| c.sha))
}

#[derive(Deserialize)]
struct ReadmeFile {
    path: String,
}

/// The path of the README GitHub shows on the repository's page, at
/// `reference`.
pub fn readme_path(owner: &str, name: &str, reference: &str) -> Result<Option<String>> {
    let file: Option<ReadmeFile> = api(&format!("/repos/{owner}/{name}/readme?ref={}", path_segment(reference)))?;
    Ok(file.map(|f| f.path))
}

/// The newest stable releases that have files, newest first.
pub fn recent_releases(owner: &str, name: &str) -> Result<Vec<Release>> {
    let recent: Vec<Release> = api(&format!("/repos/{owner}/{name}/releases?per_page=20"))?.unwrap_or_default();
    Ok(stable_with_files(recent))
}

fn stable_with_files(releases: Vec<Release>) -> Vec<Release> {
    releases
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease && !r.assets.is_empty())
        .collect()
}

pub fn release_by_tag(owner: &str, name: &str, tag: &str) -> Result<Option<Release>> {
    api(&format!("/repos/{owner}/{name}/releases/tags/{}", path_segment(tag)))
}

pub fn account(login: &str) -> Result<Option<Account>> {
    api(&format!("/users/{}", path_segment(login)))
}

/// The account's oldest 100 public repositories of its own.
pub fn owned_repos(login: &str) -> Result<Vec<OwnedRepo>> {
    Ok(api(&format!(
        "/users/{}/repos?type=owner&sort=created&direction=asc&per_page=100",
        path_segment(login)
    ))?
    .unwrap_or_default())
}

#[derive(Deserialize)]
struct Comparison {
    status: String,
}

/// The commit `tag` points at is on `branch`: the branch has it, or is it.
pub fn tag_on_branch(owner: &str, name: &str, branch: &str, tag: &str) -> Result<bool> {
    let found: Option<Comparison> = api(&format!(
        "/repos/{owner}/{name}/compare/{}...{}",
        path_segment(branch),
        path_segment(tag)
    ))?;
    Ok(found.is_some_and(|c| matches!(c.status.as_str(), "behind" | "identical")))
}

/// `s` as one segment of an API path.
fn path_segment(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Bytes of code per language.
pub fn languages(owner: &str, name: &str) -> Result<BTreeMap<String, u64>> {
    Ok(api(&format!("/repos/{owner}/{name}/languages"))?.unwrap_or_default())
}

/// The text of an evidence page, on GitHub or anywhere else, or `None` when
/// the page is gone (HTTP 404 or 410).
#[cfg(not(feature = "net"))]
pub fn page(url: &str) -> Result<Option<String>> {
    net::get_text(url).map(Some)
}

/// The text of an evidence page, on GitHub or anywhere else, or `None` when
/// the page is gone (HTTP 404 or 410).
#[cfg(feature = "net")]
pub fn page(url: &str) -> Result<Option<String>> {
    let resp = net::client()?.get(url).timeout(Duration::from_secs(60)).send()?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::GONE {
        return Ok(None);
    }
    if !status.is_success() {
        bail!("{url}: HTTP {status}");
    }
    net::read_text(resp, url).map(Some)
}

/// `None` if the file does not exist.
#[cfg(not(feature = "net"))]
pub fn raw_file(owner: &str, name: &str, branch: &str, path: &str) -> Result<Option<String>> {
    net::get_text(&format!(
        "https://raw.githubusercontent.com/{owner}/{name}/{branch}/{path}"
    ))
    .map(Some)
}

/// `None` if the file does not exist.
#[cfg(feature = "net")]
pub fn raw_file(owner: &str, name: &str, branch: &str, path: &str) -> Result<Option<String>> {
    let url = format!("https://raw.githubusercontent.com/{owner}/{name}/{branch}/{path}");
    let resp = net::client()?.get(&url).timeout(Duration::from_secs(30)).send()?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !resp.status().is_success() {
        bail!("{url}: HTTP {}", resp.status());
    }
    Ok(Some(resp.text()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_without_files_gives_way_to_the_previous_one() {
        let file = r#"[{"name":"a.zip","browser_download_url":"https://example.com/a.zip"}]"#;
        let json = format!(
            r#"[{{"tag_name":"v3","assets":[]}},
                {{"tag_name":"v3-rc","prerelease":true,"assets":{file}}},
                {{"tag_name":"v2","assets":{file}}}]"#
        );
        let releases = serde_json::from_str(&json).unwrap();
        assert_eq!(stable_with_files(releases)[0].tag_name, "v2");
    }

    #[test]
    #[cfg(feature = "net")]
    fn the_rate_limit_message_names_the_limit_that_ran_out() {
        let with_token = rate_limit_message(Some("GITHUB_TOKEN"));
        assert!(with_token.contains("token in GITHUB_TOKEN"), "{with_token}");
        assert!(!with_token.contains("anonymous"), "{with_token}");
        let anonymous = rate_limit_message(None);
        assert!(anonymous.contains("anonymous requests"), "{anonymous}");
    }
}
