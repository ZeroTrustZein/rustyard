//! Maintainer decisions about releases, from `registry/security.toml`:
//! releases and applications that must not be installed (`[[block]]`), and
//! upstream changes a maintainer has checked (`[[accept]]`).
//!
//! Blocks also travel in the index, so clients can refuse them and warn
//! about copies already installed. In the index they are read leniently;
//! the file is read strictly.

use crate::manifest::is_valid_id;
use crate::version;
use serde::{Deserialize, Serialize};

/// Stars and age that make a repository established: enough people use it
/// to notice a bad release. Others are labelled New project.
/// A repository this popular is established at any age.
pub const POPULAR_STARS: u64 = 1_000;
pub const ESTABLISHED_STARS: u64 = 100;
pub const ESTABLISHED_DAYS: u64 = 183;

/// `created_at` is GitHub's RFC 3339 creation time of the repository.
pub fn established(stars: u64, created_at: Option<&str>, now: u64) -> bool {
    let cutoff = rfc3339(now.saturating_sub(ESTABLISHED_DAYS * 86_400));
    stars >= POPULAR_STARS || stars >= ESTABLISHED_STARS && created_at.is_some_and(|c| c <= cutoff.as_str())
}

/// Stars and age that make a repository large: so many people use it that a
/// bad release would be noticed quickly. Its release files without proof of
/// their build are labelled Large repo rather than Unverified build.
pub const LARGE_STARS: u64 = 10_000;
pub const LARGE_DAYS: u64 = 365;

/// `created_at` is GitHub's RFC 3339 creation time of the repository.
pub fn large(stars: u64, created_at: Option<&str>, now: u64) -> bool {
    let cutoff = rfc3339(now.saturating_sub(LARGE_DAYS * 86_400));
    stars >= LARGE_STARS && created_at.is_some_and(|c| c <= cutoff.as_str())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub app: String,
    /// Release tags. With `sha256` also empty, the whole application is blocked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub versions: Vec<String>,
    /// SHA-256 of exact downloads, lowercase hex.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sha256: Vec<String>,
    /// Shown to people who have it installed.
    pub reason: String,
    /// `YYYY-MM-DD`.
    pub date: String,
}

impl Block {
    pub fn whole_app(&self) -> bool {
        self.versions.is_empty() && self.sha256.is_empty()
    }

    /// Whether this block covers the application `id` at `version`, or the
    /// download with this SHA-256. A whole-application block covers every version.
    pub fn covers(&self, id: &str, version: Option<&str>, sha256: Option<&str>) -> bool {
        self.app == id
            && (self.whole_app()
                || version.is_some_and(|v| self.versions.iter().any(|b| same_version(b, v)))
                || sha256.is_some_and(|s| self.sha256.iter().any(|b| b.eq_ignore_ascii_case(s))))
    }

    pub fn covers_version(&self, id: &str, version: &str) -> bool {
        self.app == id && (self.whole_app() || self.versions.iter().any(|b| same_version(b, version)))
    }
}

/// `v1.2.0` and `1.2.0` are the same release; `1.2` and `1.2.0` are not.
fn same_version(a: &str, b: &str) -> bool {
    version::display(a) == version::display(b)
}

/// A checked change of repository, owner, release or file: the registry
/// follows it instead of holding the application at its previous release.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Accept {
    pub app: String,
    #[serde(default)]
    pub repo_id: Option<u64>,
    #[serde(default)]
    pub owner_id: Option<u64>,
    /// A release whose files were made less verifiably than the one before.
    #[serde(default)]
    pub version: Option<String>,
    /// Files replaced after their release, as their new SHA-256, lowercase hex.
    #[serde(default)]
    pub sha256: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Policy {
    pub block: Vec<Block>,
    pub accept: Vec<Accept>,
}

/// The file's form of [`Block`], which refuses unknown fields.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BlockEntry {
    app: String,
    #[serde(default)]
    versions: Vec<String>,
    #[serde(default)]
    sha256: Vec<String>,
    reason: String,
    date: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyFile {
    #[serde(default)]
    block: Vec<BlockEntry>,
    #[serde(default)]
    accept: Vec<Accept>,
}

impl Policy {
    pub fn parse(text: &str) -> Result<Policy, String> {
        let file: PolicyFile = toml::from_str(text).map_err(|e| e.to_string())?;
        Ok(Policy {
            block: file
                .block
                .into_iter()
                .map(|b| Block {
                    app: b.app,
                    versions: b.versions,
                    sha256: b.sha256.into_iter().map(|s| s.to_lowercase()).collect(),
                    reason: b.reason,
                    date: b.date,
                })
                .collect(),
            accept: file
                .accept
                .into_iter()
                .map(|a| Accept {
                    sha256: a.sha256.into_iter().map(|s| s.to_lowercase()).collect(),
                    ..a
                })
                .collect(),
        })
    }

    /// Problems with the entries. `apps` are the ids in the registry:
    /// accepts must name one; a block may outlive its manifest.
    pub fn validate(&self, apps: &[&str]) -> Vec<String> {
        let mut problems = Vec::new();
        let known = |id: &str| apps.contains(&id);
        for b in &self.block {
            if !is_valid_id(&b.app) {
                problems.push(format!("block: invalid app id `{}`", b.app));
            }
            if b.reason.trim().is_empty() {
                problems.push(format!("block `{}`: `reason` is empty", b.app));
            }
            if !is_date(&b.date) {
                problems.push(format!(
                    "block `{}`: `date` must be YYYY-MM-DD, not `{}`",
                    b.app, b.date
                ));
            }
            if b.versions.iter().any(|v| v.trim().is_empty()) {
                problems.push(format!("block `{}`: empty version", b.app));
            }
            for s in b.sha256.iter().filter(|s| !is_sha256(s)) {
                problems.push(format!("block `{}`: `{s}` is not a SHA-256", b.app));
            }
        }
        for a in &self.accept {
            if !known(&a.app) {
                problems.push(format!("accept: no application `{}`", a.app));
            }
            if a.repo_id.is_none() && a.owner_id.is_none() && a.version.is_none() && a.sha256.is_empty() {
                problems.push(format!(
                    "accept `{}`: name `repo_id`, `owner_id`, `version` or `sha256`",
                    a.app
                ));
            }
            for s in a.sha256.iter().filter(|s| !is_sha256(s)) {
                problems.push(format!("accept `{}`: `{s}` is not a SHA-256", a.app));
            }
        }
        problems
    }

    pub fn blocks_version(&self, id: &str, version: &str) -> Option<&Block> {
        self.block.iter().find(|b| b.covers_version(id, version))
    }

    pub fn blocks_app(&self, id: &str) -> Option<&Block> {
        self.block.iter().find(|b| b.app == id && b.whole_app())
    }

    pub fn accepts_repo(&self, id: &str, repo_id: u64) -> bool {
        self.accept.iter().any(|a| a.app == id && a.repo_id == Some(repo_id))
    }

    pub fn accepts_owner(&self, id: &str, owner_id: u64) -> bool {
        self.accept.iter().any(|a| a.app == id && a.owner_id == Some(owner_id))
    }

    pub fn accepts_version(&self, id: &str, version: &str) -> bool {
        self.accept
            .iter()
            .any(|a| a.app == id && a.version.as_deref() == Some(version))
    }

    pub fn accepts_sha256(&self, id: &str, sha256: &str) -> bool {
        self.accept
            .iter()
            .any(|a| a.app == id && a.sha256.iter().any(|s| s.eq_ignore_ascii_case(sha256)))
    }
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
}

pub(crate) fn is_date(s: &str) -> bool {
    crate::features::is_day(s)
}

/// RFC 3339 UTC timestamp (`2026-12-17T08:30:00Z`) for seconds since the Unix epoch.
/// GitHub writes its timestamps in this form, so they compare as strings.
pub fn rfc3339(secs: u64) -> String {
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"
[[block]]
app = "foo"
versions = ["v1.4.0"]
reason = "Uploaded from a compromised account."
date = "2026-12-17"

[[block]]
app = "gone"
reason = "Malware."
date = "2026-12-17"

[[block]]
app = "bar"
sha256 = ["ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789"]
reason = "Swapped file."
date = "2026-12-17"

[[accept]]
app = "foo"
repo_id = 42

[[accept]]
app = "bar"
sha256 = ["E034F8994ECCCA1069D13658EE51D899A9280AD0B2C4DB1416A69BB025390BE1"]
"#;

    #[test]
    fn a_valid_file() {
        let p = Policy::parse(FILE).unwrap();
        assert_eq!(p.validate(&["foo", "bar"]), Vec::<String>::new());
        assert!(p.blocks_version("foo", "1.4.0").is_some());
        assert!(p.blocks_version("foo", "v1.4.1").is_none());
        assert!(p.blocks_app("gone").is_some());
        assert!(p.blocks_app("foo").is_none());
        assert!(p.blocks_version("gone", "anything").is_some());
        assert!(p.accepts_repo("foo", 42));
        assert!(!p.accepts_owner("foo", 42));
        assert!(p.accepts_sha256(
            "bar",
            "e034f8994eccca1069d13658ee51d899a9280ad0b2c4db1416a69bb025390be1"
        ));
        assert!(!p.accepts_sha256(
            "foo",
            "e034f8994eccca1069d13658ee51d899a9280ad0b2c4db1416a69bb025390be1"
        ));
        assert_eq!(
            p.block[2].sha256[0],
            "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789"
        );
        assert!(p.block[2].covers(
            "bar",
            Some("v9"),
            Some("ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789")
        ));
        assert!(!p.block[2].covers("bar", Some("v9"), None));
    }

    #[test]
    fn an_empty_file_is_valid() {
        let p = Policy::parse("# nothing blocked\n").unwrap();
        assert_eq!(p, Policy::default());
        assert!(p.validate(&[]).is_empty());
    }

    #[test]
    fn an_impossible_date_is_refused() {
        let p = Policy::parse(
            r#"
[[block]]
app = "foo"
reason = "Malware."
date = "2026-02-30"
"#,
        )
        .unwrap();
        assert_eq!(
            p.validate(&["foo"]),
            ["block `foo`: `date` must be YYYY-MM-DD, not `2026-02-30`"]
        );
    }

    #[test]
    fn unknown_fields_are_refused() {
        let err = Policy::parse("[[block]]\napp = \"foo\"\nreason = \"x\"\ndate = \"2026-12-17\"\nversion = \"v1\"\n")
            .unwrap_err();
        assert!(err.contains("unknown field `version`"), "{err}");
        assert!(Policy::parse("[[blocks]]\napp = \"foo\"\n").is_err());
    }

    #[test]
    fn problems_are_named() {
        let p = Policy::parse(
            r#"
[[block]]
app = "Foo"
reason = " "
date = "17.12.2026"
sha256 = ["abc"]

[[accept]]
app = "foo"

[[accept]]
app = "foo"
sha256 = ["abc"]

[[accept]]
app = "foo"
version = "v2"
"#,
        )
        .unwrap();
        assert_eq!(
            p.validate(&["foo"]),
            [
                "block: invalid app id `Foo`",
                "block `Foo`: `reason` is empty",
                "block `Foo`: `date` must be YYYY-MM-DD, not `17.12.2026`",
                "block `Foo`: `abc` is not a SHA-256",
                "accept `foo`: name `repo_id`, `owner_id`, `version` or `sha256`",
                "accept `foo`: `abc` is not a SHA-256",
            ]
        );
    }

    #[test]
    fn a_block_may_outlive_its_manifest() {
        let p = Policy::parse(FILE).unwrap();
        assert!(!p.validate(&["foo", "bar"]).iter().any(|e| e.contains("gone")));
    }

    #[test]
    fn index_blocks_ignore_fields_added_later() {
        let b: Block =
            serde_json::from_str(r#"{"app":"foo","reason":"x","date":"2026-12-17","severity":"high"}"#).unwrap();
        assert!(b.whole_app());
    }

    #[test]
    fn timestamps() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(1_797_500_000), "2026-12-17T09:33:20Z");
    }

    #[test]
    fn established_needs_many_stars_or_some_stars_and_age() {
        let now = 1_797_500_000;
        let old = Some("2025-01-01T00:00:00Z");
        let new = Some("2026-11-20T18:22:30Z");
        assert!(established(100, old, now));
        assert!(!established(99, old, now));
        assert!(established(66_000, new, now));
        assert!(established(1_000, None, now));
        assert!(!established(999, new, now));
        assert!(!established(500, None, now));
    }

    #[test]
    fn large_needs_many_stars_and_a_year() {
        let now = 1_797_500_000;
        let old = Some("2025-12-01T00:00:00Z");
        let young = Some("2026-01-01T00:00:00Z");
        assert!(large(10_000, old, now));
        assert!(!large(9_999, old, now));
        assert!(!large(66_000, young, now));
        assert!(!large(66_000, None, now));
    }
}
