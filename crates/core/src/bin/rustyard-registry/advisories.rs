//! Serious known vulnerabilities in the crates each app's offered release
//! uses: its `Cargo.lock` at the release tag, against the RustSec advisory
//! database that cargo-deny and cargo-audit read.
//!
//! Most apps use some crate with a recent advisory (in December 2026, 405 of
//! 489), so that alone tells people nothing. An advisory counts only when it
//! is serious (CVSS: reachable over the network, with high impact on
//! confidentiality or integrity), and both the advisory and a fixed version
//! of the crate on crates.io came out at least [`GRACE_DAYS`] before the
//! release: the project shipped it after it had time to update. A crate
//! only the workspace's other members (a server, a test tool) depend on is
//! left out.

use super::resolve::Resolved;
use rustyard_core::pkgmgr::Manager;
use rustyard_core::registry::{Advisory, App};
use semver::{Version, VersionReq};
use std::collections::{BTreeMap, HashMap};
use std::io::Read;

const DB_URL: &str = "https://github.com/rustsec/advisory-db/archive/refs/heads/main.tar.gz";
const DB_MAX_BYTES: u64 = 64 * 1024 * 1024;
pub const GRACE_DAYS: i64 = 90;

struct Entry {
    id: String,
    /// Days since the Unix epoch.
    published: i64,
    patched: Vec<VersionReq>,
    unaffected: Vec<VersionReq>,
}

#[derive(Default)]
pub struct Db {
    by_crate: HashMap<String, Vec<Entry>>,
}

impl Db {
    pub fn download() -> Result<Db, String> {
        let bytes = rustyard_core::net::get_bytes(DB_URL, DB_MAX_BYTES).map_err(|e| e.to_string())?;
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes.as_slice()));
        let mut files = Vec::new();
        for entry in archive.entries().map_err(|e| e.to_string())? {
            let mut entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path().map_err(|e| e.to_string())?.to_string_lossy().into_owned();
            if !path.contains("/crates/") || !path.ends_with(".md") {
                continue;
            }
            let mut text = String::new();
            if entry.read_to_string(&mut text).is_ok() {
                files.push(text);
            }
        }
        let db = Db::parse(files.iter().map(String::as_str));
        if db.by_crate.is_empty() {
            return Err("the advisory database has no advisories".into());
        }
        Ok(db)
    }

    /// Advisory files: Markdown that starts with a TOML block.
    pub fn parse<'a>(files: impl Iterator<Item = &'a str>) -> Db {
        let mut db = Db::default();
        for text in files {
            let Some(front) = text
                .strip_prefix("```toml")
                .and_then(|rest| rest.split_once("\n```"))
                .map(|(toml, _)| toml)
            else {
                continue;
            };
            let Ok(v) = toml::from_str::<toml::Table>(front) else {
                continue;
            };
            let Some(adv) = v.get("advisory").and_then(|a| a.as_table()) else {
                continue;
            };
            let reqs = |key: &str| -> Vec<VersionReq> {
                v.get("versions")
                    .and_then(|vs| vs.get(key))
                    .and_then(|l| l.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|r| r.as_str())
                    .filter_map(|r| VersionReq::parse(r).ok())
                    .collect()
            };
            if adv.contains_key("informational") || adv.contains_key("withdrawn") {
                continue;
            }
            let patched = reqs("patched");
            if patched.is_empty() {
                continue;
            }
            let serious = adv.get("cvss").and_then(|c| c.as_str()).is_some_and(serious);
            let published = adv.get("date").and_then(|d| d.as_str()).and_then(days);
            let Some(published) = published.filter(|_| serious) else {
                continue;
            };
            let (Some(id), Some(krate)) = (
                adv.get("id").and_then(|i| i.as_str()),
                adv.get("package").and_then(|p| p.as_str()),
            ) else {
                continue;
            };
            db.by_crate.entry(krate.to_string()).or_default().push(Entry {
                id: id.to_string(),
                published,
                patched,
                unaffected: reqs("unaffected"),
            });
        }
        db
    }

    /// The advisories for each crates.io package the app's own package in
    /// `lock` depends on, a `Cargo.lock` of a release that came out on
    /// `released` (`YYYY-MM-DD…`). `names` are what the app's package may be
    /// called, most likely first.
    pub fn check(&self, lock: &str, released: &str, names: &[String], versions: &mut dyn Versions) -> Vec<Advisory> {
        let Some(released) = days(released) else {
            return Vec::new();
        };
        let Some(packages) = Package::all(lock) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for p in used(&packages, names) {
            let Ok(parsed) = Version::parse(&p.version) else {
                continue;
            };
            if !p.from_crates_io {
                continue;
            }
            let known = |e: &&Entry| e.published + GRACE_DAYS <= released;
            for e in self.by_crate.get(&p.name).into_iter().flatten().filter(known) {
                let safe = e.patched.iter().chain(&e.unaffected).any(|r| r.matches(&parsed));
                if safe {
                    continue;
                }
                let fixed = match versions.released(&p.name) {
                    Some(all) => all
                        .iter()
                        .filter(|(v, _)| e.patched.iter().any(|r| r.matches(v)))
                        .map(|(_, day)| *day)
                        .min(),
                    None => Some(e.published),
                };
                if fixed.is_none_or(|day| day + GRACE_DAYS > released) {
                    continue;
                }
                let advisory = Advisory {
                    id: e.id.clone(),
                    krate: p.name.clone(),
                    version: p.version.clone(),
                };
                if !found.contains(&advisory) {
                    found.push(advisory);
                }
            }
        }
        found.sort_by(|a, b| (&a.krate, &a.id).cmp(&(&b.krate, &b.id)));
        found
    }
}

pub trait Versions {
    /// Each version of `krate` on crates.io that is not yanked, with the day
    /// it came out (days since the Unix epoch). `None` when it cannot be read.
    fn released(&mut self, krate: &str) -> Option<Vec<(Version, i64)>>;
}

/// The crates.io API, asked once a crate.
#[derive(Default)]
pub struct CratesIo(HashMap<String, Option<Vec<(Version, i64)>>>);

impl Versions for CratesIo {
    fn released(&mut self, krate: &str) -> Option<Vec<(Version, i64)>> {
        self.0
            .entry(krate.to_string())
            .or_insert_with(|| crates_io_versions(krate))
            .clone()
    }
}

fn crates_io_versions(krate: &str) -> Option<Vec<(Version, i64)>> {
    let mut all = Vec::new();
    let mut page = "?per_page=100".to_string();
    loop {
        let url = format!("https://crates.io/api/v1/crates/{krate}/versions{page}");
        let reply = rustyard_core::net::get_text(&url);
        // crates.io allows one request a second.
        std::thread::sleep(std::time::Duration::from_secs(1));
        let v: serde_json::Value = serde_json::from_str(&reply.ok()?).ok()?;
        all.extend(read_versions(&v));
        match v["meta"]["next_page"].as_str() {
            Some(next) => page = next.to_string(),
            None => return Some(all),
        }
    }
}

fn read_versions(page: &serde_json::Value) -> Vec<(Version, i64)> {
    page["versions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v["yanked"] != true)
        .filter_map(|v| {
            let num = Version::parse(v["num"].as_str()?).ok()?;
            Some((num, days(v["created_at"].as_str()?)?))
        })
        .collect()
}

struct Package {
    name: String,
    version: String,
    from_crates_io: bool,
    /// In the workspace or at a path: not from a registry or git.
    local: bool,
    /// `name`, `name version` or `name version (source)`.
    dependencies: Vec<String>,
}

impl Package {
    fn all(lock: &str) -> Option<Vec<Package>> {
        let v = toml::from_str::<toml::Table>(lock).ok()?;
        let packages = v.get("package").and_then(|p| p.as_array()).into_iter().flatten();
        Some(packages.filter_map(Package::read).collect())
    }

    fn read(p: &toml::Value) -> Option<Package> {
        let text = |key: &str| p.get(key).and_then(|v| v.as_str());
        let source = text("source");
        Some(Package {
            name: text("name")?.to_string(),
            version: text("version")?.to_string(),
            from_crates_io: source.is_some_and(|s| s.contains("crates.io-index") || s.contains("index.crates.io")),
            local: source.is_none(),
            dependencies: p
                .get("dependencies")
                .and_then(|d| d.as_array())
                .into_iter()
                .flatten()
                .filter_map(|d| d.as_str())
                .map(str::to_string)
                .collect(),
        })
    }

    fn is(&self, dependency: &str) -> bool {
        let mut parts = dependency.split_whitespace();
        parts.next() == Some(self.name.as_str()) && parts.next().is_none_or(|v| v == self.version)
    }
}

/// The packages the app's own package depends on, itself included: a lock
/// also holds the workspace's other members (servers, test tools) and
/// their dependencies. Every package when no local package has one of
/// `names`.
fn used<'a>(packages: &'a [Package], names: &[String]) -> Vec<&'a Package> {
    let same = |a: &str, b: &str| a.replace('_', "-").eq_ignore_ascii_case(&b.replace('_', "-"));
    let root = names
        .iter()
        .find_map(|n| packages.iter().position(|p| p.local && same(&p.name, n)));
    let Some(root) = root else {
        return packages.iter().collect();
    };
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, p) in packages.iter().enumerate() {
        by_name.entry(p.name.as_str()).or_default().push(i);
    }
    let mut seen = vec![false; packages.len()];
    seen[root] = true;
    let mut todo = vec![root];
    while let Some(i) = todo.pop() {
        for d in &packages[i].dependencies {
            let name = d.split_whitespace().next().unwrap_or_default();
            for &j in by_name.get(name).into_iter().flatten() {
                if !seen[j] && packages[j].is(d) {
                    seen[j] = true;
                    todo.push(j);
                }
            }
        }
    }
    packages.iter().zip(seen).filter(|(_, s)| *s).map(|(p, _)| p).collect()
}

/// A CVSS vector for a flaw reachable over the network that can expose or
/// change data.
fn serious(vector: &str) -> bool {
    let part = |key: &str| vector.split('/').find_map(|p| p.strip_prefix(key));
    let high = |keys: [&str; 4]| keys.iter().any(|k| part(k) == Some("H"));
    part("AV:") == Some("N") && high(["C:", "I:", "VC:", "VI:"])
}

/// Days since the Unix epoch for a date that starts `YYYY-MM-DD`.
fn days(date: &str) -> Option<i64> {
    let date = date.get(..10)?;
    let mut parts = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
    // Days-from-civil (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

pub trait Locks {
    /// The repository's root `Cargo.lock` at `tag`; `None` when it has none.
    fn cargo_lock(&mut self, owner: &str, repo: &str, tag: &str) -> Result<Option<String>, String>;
}

pub struct GitHub;

impl Locks for GitHub {
    fn cargo_lock(&mut self, owner: &str, repo: &str, tag: &str) -> Result<Option<String>, String> {
        rustyard_core::github::raw_file(owner, repo, tag, "Cargo.lock").map_err(|e| e.to_string())
    }
}

/// Set `advisories` on each looked-up app. Without the database, or when
/// its `Cargo.lock` cannot be read, an app keeps what it had for the same
/// release.
pub fn mark(
    resolved: &mut [Resolved],
    before: &BTreeMap<String, App>,
    db: Option<&Db>,
    locks: &mut dyn Locks,
    versions: &mut dyn Versions,
) {
    for r in resolved {
        let app = &mut r.app;
        let kept = || {
            before
                .get(app.id())
                .filter(|prev| prev.meta.latest_version == app.meta.latest_version)
                .map(|prev| prev.meta.advisories.clone())
                .unwrap_or_default()
        };
        let lock = match (db, app.manifest.github(), app.meta.latest_version.as_deref()) {
            (Some(_), Some((owner, repo)), Some(tag)) => locks.cargo_lock(owner, repo, tag),
            _ => Ok(None),
        };
        let today = rustyard_core::policy::rfc3339(rustyard_core::policy::now_secs());
        let released = app.meta.released_at.clone().unwrap_or(today);
        app.meta.advisories = match (db, lock) {
            (Some(db), Ok(Some(lock))) => db.check(&lock, &released, &package_names(app), versions),
            (Some(_), Ok(None)) => Vec::new(),
            _ => kept(),
        };
    }
}

/// What the app's own package in its `Cargo.lock` may be called, most
/// likely first.
fn package_names(app: &App) -> Vec<String> {
    let m = &app.manifest;
    let repo = m.github().map(|(_, repo)| repo);
    m.package(Manager::Cargo)
        .into_iter()
        .chain(m.binaries.iter().map(String::as_str))
        .chain([app.id()])
        .chain(repo)
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustyard_core::manifest::Manifest;
    use rustyard_core::registry::Meta;

    const RINGBUF: &str = "```toml
[advisory]
id = \"RUSTSEC-2026-0293\"
package = \"ringbuf\"
date = \"2026-08-01\"
cvss = \"CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:N/A:N\"

[versions]
patched = [\">= 0.5.2\"]
unaffected = [\"< 0.3.0\"]
```

# Out-of-bounds write
";
    const UNMAINTAINED: &str = "```toml
[advisory]
id = \"RUSTSEC-2024-0375\"
package = \"atty\"
informational = \"unmaintained\"

[versions]
patched = []
```
";
    const WITHDRAWN: &str = "```toml
[advisory]
id = \"RUSTSEC-2020-0001\"
package = \"ringbuf\"
withdrawn = \"2020-02-01\"

[versions]
patched = []
```
";

    fn lock(packages: &[(&str, &str, bool)]) -> String {
        let mut s = String::from("version = 4\n");
        for (name, version, crates_io) in packages {
            s.push_str(&format!("\n[[package]]\nname = \"{name}\"\nversion = \"{version}\"\n"));
            if *crates_io {
                s.push_str("source = \"registry+https://github.com/rust-lang/crates.io-index\"\n");
            }
        }
        s
    }

    const LOCAL_ONLY: &str = "```toml
[advisory]
id = \"RUSTSEC-2026-0001\"
package = \"ringbuf\"
date = \"2026-01-01\"
cvss = \"CVSS:3.1/AV:L/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H\"

[versions]
patched = [\">= 1.0.0\"]
```
";
    const NO_FIX: &str = "```toml
[advisory]
id = \"RUSTSEC-2023-0071\"
package = \"rsa\"
date = \"2023-11-22\"
cvss = \"CVSS:3.1/AV:N/AC:H/PR:N/UI:N/S:U/C:H/I:N/A:N\"

[versions]
patched = []
```
";
    const LATER: &str = "2026-11-01";

    struct Unknown;

    impl Versions for Unknown {
        fn released(&mut self, _: &str) -> Option<Vec<(Version, i64)>> {
            None
        }
    }

    struct Released(Vec<(&'static str, &'static str)>);

    impl Versions for Released {
        fn released(&mut self, _: &str) -> Option<Vec<(Version, i64)>> {
            Some(
                self.0
                    .iter()
                    .map(|(v, day)| (Version::parse(v).unwrap(), days(day).unwrap()))
                    .collect(),
            )
        }
    }

    #[test]
    fn the_three_months_count_from_the_first_fixed_version() {
        let db = db();
        let vulnerable = lock(&[("ringbuf", "0.4.8", true)]);
        let check = |versions: Vec<(&'static str, &'static str)>| {
            db.check(&vulnerable, LATER, &[], &mut Released(versions)).len()
        };
        assert_eq!(check(vec![("0.4.8", "2026-01-01"), ("0.5.2", "2026-08-02")]), 1);
        assert_eq!(check(vec![("0.5.2", "2026-09-01"), ("0.6.0", "2026-08-02")]), 1);
        assert_eq!(check(vec![("0.5.2", "2026-09-01")]), 0);
        assert_eq!(check(vec![("0.4.8", "2026-01-01")]), 0);
    }

    #[test]
    fn crates_io_versions_leave_out_yanked_ones() {
        let page = serde_json::json!({"versions": [
            {"num": "0.5.2", "created_at": "2026-08-02T10:00:00.1Z", "yanked": false},
            {"num": "0.5.1", "created_at": "2026-08-01T10:00:00.1Z", "yanked": true},
        ]});
        assert_eq!(
            read_versions(&page),
            [(Version::new(0, 5, 2), days("2026-08-02").unwrap())]
        );
    }

    fn db() -> Db {
        Db::parse([RINGBUF, UNMAINTAINED, WITHDRAWN, LOCAL_ONLY, NO_FIX].into_iter())
    }

    #[test]
    fn an_affected_version_from_crates_io_is_found() {
        let found = db().check(
            &lock(&[("ringbuf", "0.4.8", true), ("atty", "0.2.14", true)]),
            LATER,
            &[],
            &mut Unknown,
        );
        assert_eq!(
            found,
            [Advisory {
                id: "RUSTSEC-2026-0293".into(),
                krate: "ringbuf".into(),
                version: "0.4.8".into()
            }]
        );
    }

    #[test]
    fn a_release_soon_after_the_advisory_is_not_counted() {
        let vulnerable = lock(&[("ringbuf", "0.4.8", true)]);
        assert!(
            db().check(&vulnerable, "2026-10-29T10:00:00Z", &[], &mut Unknown)
                .is_empty()
        );
        assert_eq!(
            db().check(&vulnerable, "2026-10-30T10:00:00Z", &[], &mut Unknown).len(),
            1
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
    }

    #[test]
    fn days_count_from_the_epoch() {
        assert_eq!(days("1970-01-01"), Some(0));
        assert_eq!(days("2026-12-20T09:00:00Z"), Some(20_807));
        assert_eq!(days("2026-13"), None);
    }

    #[test]
    fn patched_unaffected_and_local_crates_are_not() {
        let db = db();
        assert!(
            db.check(&lock(&[("ringbuf", "0.5.2", true)]), LATER, &[], &mut Unknown)
                .is_empty()
        );
        assert!(
            db.check(&lock(&[("ringbuf", "0.2.9", true)]), LATER, &[], &mut Unknown)
                .is_empty()
        );
        assert!(
            db.check(&lock(&[("ringbuf", "0.4.8", false)]), LATER, &[], &mut Unknown)
                .is_empty()
        );
        assert!(db.check("not toml [", LATER, &[], &mut Unknown).is_empty());
    }

    #[test]
    fn an_advisory_no_update_fixes_is_not() {
        assert!(
            db().check(&lock(&[("rsa", "0.9.10", true)]), LATER, &[], &mut Unknown)
                .is_empty()
        );
    }

    const WORKSPACE: &str = r#"version = 4

[[package]]
name = "my_tool"
version = "1.0.0"
dependencies = ["middle", "ringbuf 0.5.2"]

[[package]]
name = "server"
version = "1.0.0"
dependencies = ["ringbuf 0.4.8 (registry+https://github.com/rust-lang/crates.io-index)"]

[[package]]
name = "middle"
version = "0.1.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
dependencies = ["ringbuf 0.4.8 (registry+https://github.com/rust-lang/crates.io-index)"]

[[package]]
name = "ringbuf"
version = "0.4.8"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "ringbuf"
version = "0.5.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn only_crates_the_apps_own_package_depends_on_count() {
        let db = db();
        let found = db.check(WORKSPACE, LATER, &names(&["tool", "My-Tool"]), &mut Unknown);
        assert_eq!(found.len(), 1);
        let without_middle = WORKSPACE.replace(r#"["middle", "ringbuf 0.5.2"]"#, r#"["ringbuf 0.5.2"]"#);
        assert!(
            db.check(&without_middle, LATER, &names(&["my-tool"]), &mut Unknown)
                .is_empty()
        );
        assert_eq!(
            db.check(&without_middle, LATER, &names(&["server"]), &mut Unknown)
                .len(),
            1
        );
        assert_eq!(
            db.check(&without_middle, LATER, &names(&["elsewhere"]), &mut Unknown)
                .len(),
            1
        );
    }

    struct Fake(Result<Option<String>, String>);

    impl Locks for Fake {
        fn cargo_lock(&mut self, _: &str, _: &str, _: &str) -> Result<Option<String>, String> {
            self.0.clone()
        }
    }

    fn resolved(version: &str) -> Resolved {
        let manifest = Manifest::parse(
            "name = \"tool\"\nrepository = \"https://github.com/a/tool\"\nalternatives_to = [\"grep\"]\ncategory = \"terminal\"\n",
            "tool",
        )
        .unwrap();
        Resolved {
            app: App {
                manifest,
                meta: Meta {
                    latest_version: Some(version.into()),
                    released_at: Some(LATER.into()),
                    ..Meta::default()
                },
            },
            report: Vec::new(),
            warn: Vec::new(),
            funding_unknown: false,
            by_actions: Vec::new(),
            default_branch: "main".into(),
        }
    }

    fn run(version: &str, before: &[App], db: Option<&Db>, lock: Result<Option<String>, String>) -> Vec<Advisory> {
        let before = before.iter().map(|a| (a.id().to_string(), a.clone())).collect();
        let mut r = resolved(version);
        mark(std::slice::from_mut(&mut r), &before, db, &mut Fake(lock), &mut Unknown);
        r.app.meta.advisories
    }

    #[test]
    fn a_release_is_checked_and_keeps_its_answer_when_it_cannot_be() {
        let db = db();
        let vulnerable = Ok(Some(lock(&[("ringbuf", "0.4.8", true)])));
        let found = run("v1", &[], Some(&db), vulnerable);
        assert_eq!(found.len(), 1);
        let mut prev = resolved("v1").app;
        prev.meta.advisories = found.clone();
        assert_eq!(run("v1", &[prev.clone()], None, Ok(None)), found);
        assert_eq!(run("v1", &[prev.clone()], Some(&db), Err("HTTP 500".into())), found);
        assert!(run("v2", &[prev.clone()], None, Ok(None)).is_empty());
        assert!(run("v1", &[prev], Some(&db), Ok(None)).is_empty());
    }
}
