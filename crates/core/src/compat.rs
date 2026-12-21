//! Compatibility tests: whether the file Rustyard offers for an application
//! installs and starts on each platform it supports. The Compat workflow runs
//! `rustyard-compat` on a machine of each platform, which installs every
//! application due a test the way `rustyard install` would and starts each of
//! its programs once; the results are published as `compat.json` on the
//! `registry` release, and the registry builder copies those that describe the
//! offered release into the index. A result only labels an application: a
//! failed test never stops anyone from installing it.

use crate::platform::{Os, Platform};
use crate::registry::App;
use crate::{Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SCHEMA: u32 = 1;

/// The longest `detail` kept, in characters.
pub const DETAIL_MAX: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    /// It installed, and every program it placed started.
    Starts,
    /// It did not install, or a program it placed did not start.
    Fails,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub platform: Platform,
    pub version: String,
    /// SHA-256 (hex) of the file that was installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub outcome: Outcome,
    /// RFC 3339 UTC.
    pub tested_at: String,
    /// Why it failed, as the installer or the program said it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Report {
    /// Whether this report is about the release `app` offers now: the same
    /// version, and the same file where the index knows the files' digests.
    pub fn describes(&self, app: &App) -> bool {
        if app.meta.latest_version.as_deref() != Some(self.version.as_str()) {
            return false;
        }
        let digests: Vec<&str> = app
            .meta
            .assets
            .iter()
            .filter_map(|a| a.digest.as_deref()?.strip_prefix("sha256:"))
            .collect();
        match &self.sha256 {
            Some(sha) if !digests.is_empty() => digests.iter().any(|d| d.eq_ignore_ascii_case(sha)),
            _ => true,
        }
    }

    /// One line for people about to install, or reading about, the app.
    pub fn note(&self) -> String {
        let date = self.tested_at.get(..10).unwrap_or(&self.tested_at);
        match self.outcome {
            Outcome::Starts => format!(
                "Installed and started in Rustyard's install check on {} ({date}).",
                self.platform
            ),
            Outcome::Fails => format!(
                "Did not install or start in Rustyard's install check on {} ({date}){}. It may still work on your computer.",
                self.platform,
                self.detail.as_deref().map(|d| format!(": {d}")).unwrap_or_default()
            ),
        }
    }
}

/// `compat.json`: the newest report per application and platform.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Results {
    pub schema: u32,
    pub apps: BTreeMap<String, Vec<Report>>,
}

impl Results {
    pub fn new() -> Results {
        Results {
            schema: SCHEMA,
            apps: BTreeMap::new(),
        }
    }

    /// Parse and check a results file. The files come from machines that ran
    /// other people's programs, so anything odd is refused, not repaired.
    pub fn parse(bytes: &[u8]) -> Result<Results> {
        let results: Results = serde_json::from_slice(bytes)?;
        if results.schema != SCHEMA {
            bail!("compat results schema {} is not supported", results.schema);
        }
        for (id, reports) in &results.apps {
            let id_ok = !id.is_empty()
                && id.len() <= 64
                && id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b));
            if !id_ok {
                bail!("compat results: `{id}` is not an application id");
            }
            for (i, r) in reports.iter().enumerate() {
                if reports[..i].iter().any(|o| o.platform == r.platform) {
                    bail!("compat results: {id} has two reports for {}", r.platform);
                }
                if r.version.is_empty() || r.version.len() > 128 {
                    bail!("compat results: {id} has a bad version");
                }
                if r.sha256
                    .as_deref()
                    .is_some_and(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    bail!("compat results: {id} has a bad SHA-256");
                }
                if !is_timestamp(&r.tested_at) {
                    bail!("compat results: {id} has a bad test time");
                }
                if r.detail.as_deref().is_some_and(|d| d.chars().count() > DETAIL_MAX) {
                    bail!("compat results: {id} has a detail over {DETAIL_MAX} characters");
                }
            }
        }
        Ok(results)
    }

    pub fn get(&self, app: &str, platform: Platform) -> Option<&Report> {
        self.apps.get(app)?.iter().find(|r| r.platform == platform)
    }

    /// Keep `report` as the one for its application and platform.
    pub fn record(&mut self, app: &str, report: Report) {
        let reports = self.apps.entry(app.to_string()).or_default();
        reports.retain(|r| r.platform != report.platform);
        reports.push(report);
        reports.sort_by_key(|r| (r.platform.os, r.platform.arch));
    }

    /// Take the reports in `new` that `accept` allows, and the number taken.
    pub fn merge(&mut self, new: Results, accept: &dyn Fn(&str, Platform) -> bool) -> usize {
        let mut taken = 0;
        for (app, reports) in new.apps {
            for r in reports {
                if accept(&app, r.platform) {
                    self.record(&app, r);
                    taken += 1;
                }
            }
        }
        taken
    }

    /// The reports that describe what `app` offers now.
    pub fn current(&self, app: &App) -> Vec<Report> {
        self.apps
            .get(app.id())
            .into_iter()
            .flatten()
            .filter(|r| r.describes(app))
            .cloned()
            .collect()
    }

    /// Whether `app` needs a test on `platform`: no report describes what it
    /// offers there now.
    pub fn due(&self, app: &App, platform: Platform) -> bool {
        self.get(app.id(), platform).is_none_or(|r| !r.describes(app))
    }
}

/// `2026-12-18T10:00:00Z`, the form `policy::rfc3339` writes.
fn is_timestamp(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 20
        && s.get(..10).is_some_and(crate::policy::is_date)
        && b[10] == b'T'
        && b[19] == b'Z'
        && b[11..19]
            .iter()
            .enumerate()
            .all(|(i, c)| if i % 3 == 2 { *c == b':' } else { c.is_ascii_digit() })
}

/// How one start of a program ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exit {
    Code(i32),
    /// Killed by this Unix signal.
    Signal(i32),
    /// Still running when the test stopped it: it started.
    TimedOut,
    /// The operating system could not start it at all.
    NotStarted(String),
}

/// Exit codes of Windows programs the loader could not start, or that
/// crashed: STATUS_ACCESS_VIOLATION, STATUS_ILLEGAL_INSTRUCTION,
/// STATUS_DLL_NOT_FOUND, STATUS_ORDINAL_NOT_FOUND,
/// STATUS_ENTRYPOINT_NOT_FOUND, STATUS_INVALID_IMAGE_FORMAT,
/// STATUS_DLL_INIT_FAILED and STATUS_STACK_BUFFER_OVERRUN.
const WINDOWS_CRASHES: [u32; 8] = [
    0xC000_0005,
    0xC000_001D,
    0xC000_0135,
    0xC000_0138,
    0xC000_0139,
    0xC000_007B,
    0xC000_0142,
    0xC000_0409,
];

/// What the dynamic loaders print when a library or symbol is missing.
const LOADER_ERRORS: [&str; 5] = [
    "error while loading shared libraries",
    "version `GLIBC_",
    "dyld: Library not loaded",
    "dyld[",
    "cannot execute binary file",
];

/// Whether a program started on `os`, judged by how it ended and what it
/// wrote to stderr. Any exit code counts as a start, including errors such as
/// "no display" from a windowed app on a machine without a screen. Only the
/// loader refusing it, a crash or the shell finding no program does not.
pub fn started(exit: &Exit, stderr: &str, os: Os) -> bool {
    if LOADER_ERRORS.iter().any(|e| stderr.contains(e)) {
        return false;
    }
    match exit {
        Exit::TimedOut => true,
        Exit::NotStarted(_) | Exit::Signal(_) => false,
        Exit::Code(code) if os == Os::Windows => !WINDOWS_CRASHES.contains(&(*code as u32)),
        Exit::Code(code) => !matches!(code, 126 | 127),
    }
}

/// `text` on one line, without control characters, at most [`DETAIL_MAX`]
/// characters.
pub fn detail(text: &str) -> String {
    let one_line: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    if one_line.chars().count() <= DETAIL_MAX {
        return one_line;
    }
    let mut cut: String = one_line.chars().take(DETAIL_MAX - 1).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::Asset;
    use crate::platform::Arch;
    use crate::registry::{Index, bundled};

    const LINUX: Platform = Platform {
        os: Os::Linux,
        arch: Arch::X86_64,
    };
    const MAC: Platform = Platform {
        os: Os::Macos,
        arch: Arch::Aarch64,
    };

    fn app() -> App {
        let mut app = Index::parse(bundled().as_bytes()).unwrap().apps.remove(0);
        app.meta.latest_version = Some("v1.2.0".into());
        app.meta.assets = vec![Asset {
            name: "tool-x86_64-unknown-linux-gnu.tar.gz".into(),
            url: "https://example.com/tool.tar.gz".into(),
            size: 1,
            digest: Some(format!("sha256:{}", "ab".repeat(32))),
        }];
        app
    }

    fn report(platform: Platform, version: &str, outcome: Outcome) -> Report {
        Report {
            platform,
            version: version.into(),
            sha256: Some("ab".repeat(32)),
            outcome,
            tested_at: "2026-12-18T10:00:00Z".into(),
            detail: None,
        }
    }

    #[test]
    fn a_report_describes_only_the_offered_release() {
        let app = app();
        assert!(report(LINUX, "v1.2.0", Outcome::Starts).describes(&app));
        assert!(!report(LINUX, "v1.1.0", Outcome::Starts).describes(&app));
        let mut replaced = report(LINUX, "v1.2.0", Outcome::Starts);
        replaced.sha256 = Some("cd".repeat(32));
        assert!(
            !replaced.describes(&app),
            "a file replaced under the same version is not the tested one"
        );
        let mut no_digests = app.clone();
        no_digests.meta.assets[0].digest = None;
        assert!(replaced.describes(&no_digests), "without digests the version decides");
    }

    #[test]
    fn an_app_is_due_until_its_offered_release_was_tested() {
        let app = app();
        let mut results = Results::new();
        assert!(results.due(&app, LINUX));
        results.record(app.id(), report(LINUX, "v1.1.0", Outcome::Starts));
        assert!(results.due(&app, LINUX), "an older release's test does not count");
        results.record(app.id(), report(LINUX, "v1.2.0", Outcome::Fails));
        assert!(!results.due(&app, LINUX));
        assert!(results.due(&app, MAC));
        assert_eq!(results.apps[app.id()].len(), 1, "one report per platform");
        assert_eq!(results.current(&app).len(), 1);
    }

    #[test]
    fn merge_takes_only_what_is_accepted() {
        let mut new = Results::new();
        new.record("tool", report(LINUX, "v1", Outcome::Starts));
        new.record("other", report(LINUX, "v1", Outcome::Fails));
        let mut results = Results::new();
        assert_eq!(results.merge(new, &|app, _| app == "tool"), 1);
        assert!(results.get("tool", LINUX).is_some());
        assert!(results.get("other", LINUX).is_none());
    }

    #[test]
    fn parse_refuses_odd_results() {
        let mut ok = Results::new();
        ok.record("tool", report(LINUX, "v1", Outcome::Starts));
        let json = serde_json::to_string(&ok).unwrap();
        assert_eq!(Results::parse(json.as_bytes()).unwrap(), ok);

        let mut bad = ok.clone();
        bad.apps.get_mut("tool").unwrap()[0].detail = Some("x".repeat(DETAIL_MAX + 1));
        assert!(Results::parse(serde_json::to_string(&bad).unwrap().as_bytes()).is_err());

        let mut bad = ok.clone();
        bad.apps.get_mut("tool").unwrap()[0].sha256 = Some("not hex".into());
        assert!(Results::parse(serde_json::to_string(&bad).unwrap().as_bytes()).is_err());

        let mut bad = ok.clone();
        let twice = bad.apps["tool"][0].clone();
        bad.apps.get_mut("tool").unwrap().push(twice);
        assert!(Results::parse(serde_json::to_string(&bad).unwrap().as_bytes()).is_err());

        let mut bad = ok.clone();
        let r = bad.apps.remove("tool").unwrap();
        bad.apps.insert("../tool".into(), r);
        assert!(Results::parse(serde_json::to_string(&bad).unwrap().as_bytes()).is_err());
    }

    #[test]
    fn a_test_time_with_a_split_multibyte_character_is_rejected() {
        let mut ok = Results::new();
        ok.record("tool", report(LINUX, "v1", Outcome::Starts));
        let json = serde_json::to_string(&ok)
            .unwrap()
            .replace("2026-12-18T10:00:00Z", "2026-12-1é10:00:00Z");
        assert!(
            Results::parse(json.as_bytes()).is_err(),
            "a malformed test time is refused, not a panic"
        );
    }

    #[test]
    fn any_exit_is_a_start_but_loader_errors_and_crashes_are_not() {
        assert!(started(&Exit::Code(0), "", Os::Linux));
        assert!(started(&Exit::Code(1), "error: no display", Os::Linux));
        assert!(started(&Exit::TimedOut, "", Os::Macos));
        assert!(!started(&Exit::Code(127), "", Os::Linux));
        assert!(!started(
            &Exit::Code(1),
            "rg: /lib/x86_64-linux-gnu/libc.so.6: version `GLIBC_2.39' not found",
            Os::Linux
        ));
        assert!(!started(&Exit::Signal(6), "", Os::Macos));
        assert!(!started(&Exit::Code(0xC000_0135_u32 as i32), "", Os::Windows));
        assert!(started(&Exit::Code(127), "", Os::Windows));
        assert!(!started(&Exit::NotStarted("Exec format error".into()), "", Os::Linux));
    }

    #[test]
    fn platform_keys_name_each_target() {
        for p in Platform::TARGETS {
            assert_eq!(Platform::from_key(&p.key()), Some(p));
        }
        assert_eq!(LINUX.key(), "linux-x86_64");
        assert_eq!(Platform::from_key("linux-sparc"), None);
    }

    #[test]
    fn detail_is_one_short_line() {
        assert_eq!(detail("a\n  b\tc\u{7}"), "a b c");
        let long = detail(&"x".repeat(1000));
        assert_eq!(long.chars().count(), DETAIL_MAX);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn notes_say_where_and_when() {
        let starts = report(MAC, "v1", Outcome::Starts).note();
        assert_eq!(
            starts,
            "Installed and started in Rustyard's install check on macOS ARM64 (2026-12-18)."
        );
        let mut fails = report(MAC, "v1", Outcome::Fails);
        fails.detail = Some("Library not loaded".into());
        assert!(
            fails
                .note()
                .contains("(2026-12-18): Library not loaded. It may still work")
        );
    }
}
