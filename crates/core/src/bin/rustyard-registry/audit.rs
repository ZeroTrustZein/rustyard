//! The checks behind the New app check, and how their results become one
//! comment and one verdict. The `review` job runs the checks that need the
//! VirusTotal key; the `source` and `sandbox` jobs each add one check per app
//! as a [`Part`]; the `verdict` job combines them.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// What a check found, from best to worst. An app is as good as its worst check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Pass,
    /// Found something people are told about, such as a crate with a known
    /// vulnerability. It does not stop the listing.
    Noted,
    /// Something that cannot show harm could not be confirmed, such as where
    /// the app comes from or a sandbox run with no Linux program. That does
    /// not stop the listing: without proof of its build it is labelled
    /// Unverified build.
    Unproven,
    /// Not yet: the check runs again on its own at `until`.
    Wait,
    /// The check could not decide, so a maintainer decides.
    Human,
    Fail,
}

impl Outcome {
    fn icon(self) -> &'static str {
        match self {
            Outcome::Pass => "✅",
            Outcome::Noted => "⚠️",
            Outcome::Unproven => "➖",
            Outcome::Wait => "⏳",
            Outcome::Human => "👀",
            Outcome::Fail => "❌",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub outcome: Outcome,
    /// Markdown, already safe to put in a comment.
    pub detail: String,
    /// For [`Outcome::Wait`]: when to run again (RFC 3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

impl Check {
    pub fn new(name: &str, outcome: Outcome, detail: impl Into<String>) -> Check {
        Check {
            name: name.into(),
            outcome,
            detail: detail.into(),
            until: None,
        }
    }
}

/// A file a platform installs, for the jobs that download it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileRef {
    pub name: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

/// What the `source` and `sandbox` jobs look at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Target {
    pub owner: String,
    pub repo: String,
    /// The release tag Rustyard would install.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Some platform installs a file, not only packages.
    pub downloads: bool,
    /// What Linux x86-64 installs, which the sandbox runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linux: Option<FileRef>,
    /// Every file a platform installs, whose programs are compared with the source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<FileRef>,
}

/// One submitted manifest, as the `review` job saw it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppReview {
    pub id: String,
    /// The pull request adds this app; it is not a change to a listed one.
    pub added: bool,
    /// Title, facts and what installs on each platform.
    pub markdown: String,
    pub checks: Vec<Check>,
    /// Details under the table, such as the VirusTotal report per file.
    #[serde(default)]
    pub notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
    /// The login of whoever opened the pull request, when they make the app:
    /// the comment tells them what would help it pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker: Option<String>,
}

/// A check another job ran for one app.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub app: String,
    pub check: Check,
}

/// Checks every app gets from the later jobs. An app without one gets a
/// [`Outcome::Human`] for it.
pub const LATER_CHECKS: [&str; 4] = [DEPENDENCIES, FLAGS, SOURCE, SANDBOX];
/// From the later jobs too, for an app that installs a downloaded file.
pub const BUILD: &str = "Build match";
pub const DEPENDENCIES: &str = "Dependencies";
pub const FLAGS: &str = "Red flags";
pub const SOURCE: &str = "Source review";
pub const SANDBOX: &str = "Sandbox run";
pub const JOBS: [(&str, &[&str]); 3] = [
    ("inspect", &[DEPENDENCIES, FLAGS, BUILD]),
    ("source", &[SOURCE]),
    ("sandbox", &[SANDBOX]),
];

pub struct Verdict {
    pub comment: String,
    pub outcome: Outcome,
    /// For [`Outcome::Wait`]: the latest time a check asked to run again at.
    pub until: Option<String>,
}

/// The only checks that can stop an app: whether its files or its source
/// look like malware, and whether its manifest could be read at all.
const DECIDES: [&str; 3] = [super::review::VIRUSTOTAL, SOURCE, super::review::MANIFEST];

/// Checks of who made the app and whether its files were built from its
/// source, not of what they do. When one cannot decide, the app is labelled
/// Unverified build when the build is not proven.
const ORIGIN: [&str; 3] = [super::review::PROVENANCE, super::review::PUBLISHER, BUILD];

/// A check outside [`DECIDES`] that did not pass is told, not obeyed: ➖ for
/// where the app comes from, ⚠️ for anything else it found.
fn advise_only(c: &mut Check) {
    if c.outcome < Outcome::Human || DECIDES.contains(&c.name.as_str()) {
        return;
    }
    c.outcome = if ORIGIN.contains(&c.name.as_str()) {
        Outcome::Unproven
    } else {
        Outcome::Noted
    };
}

/// Marks the workflow's comment, so a later run edits it instead of adding one.
pub const MARKER: &str = "<!-- rustyard-review -->";
/// Followed by the time to run the check again, for the recheck workflow.
pub const RECHECK: &str = "<!-- rustyard-review-recheck: ";

/// The comment and the verdict for `apps` with the `parts` other jobs wrote.
/// `auto`: a maintainer added the `merge` label, so a pull request whose
/// source review is clean merges once CI passes. `others`: files the pull
/// request changes besides adding apps, which that label does not merge.
pub fn verdict(mut apps: Vec<AppReview>, parts: Vec<Part>, auto: bool, others: &[String]) -> Option<Verdict> {
    if apps.is_empty() {
        return None;
    }
    for app in &mut apps {
        let downloads = app.target.as_ref().is_some_and(|t| !t.files.is_empty());
        let expected = LATER_CHECKS.into_iter().chain(downloads.then_some(BUILD));
        for name in expected {
            match parts.iter().find(|p| p.app == app.id && p.check.name == name) {
                Some(p) => app.checks.push(p.check.clone()),
                None => {
                    let outcome = if DECIDES.contains(&name) {
                        Outcome::Human
                    } else {
                        Outcome::Unproven
                    };
                    app.checks
                        .push(Check::new(name, outcome, "Did not run: see the workflow's log."))
                }
            }
        }
        app.checks.iter_mut().for_each(advise_only);
    }
    let worst = |a: &AppReview| a.checks.iter().map(|c| c.outcome).max().unwrap_or(Outcome::Pass);
    let outcome = apps.iter().map(worst).max().unwrap_or(Outcome::Pass);
    let until = (outcome == Outcome::Wait)
        .then(|| {
            apps.iter()
                .flat_map(|a| &a.checks)
                .filter(|c| c.outcome == Outcome::Wait)
                .filter_map(|c| c.until.clone())
                .max()
        })
        .flatten();
    let source_clean = apps
        .iter()
        .flat_map(|a| &a.checks)
        .filter(|c| c.name == SOURCE)
        .all(|c| matches!(c.outcome, Outcome::Pass | Outcome::Noted));
    let auto = auto && others.is_empty();
    let merges = if !others.is_empty() {
        by_hand(others)
    } else if auto {
        "It merges once CI passes.".to_string()
    } else {
        "A maintainer adds the `merge` label to merge it.".to_string()
    };
    let head = match outcome {
        Outcome::Pass => format!("✅ Every check passed. {merges}"),
        Outcome::Noted | Outcome::Unproven => format!(
            "✅ Every check that decides passed. {merges} \
             ⚠️ marks what is worth knowing, and ➖ what could not be confirmed: neither stops the listing."
        ),
        Outcome::Human if auto && source_clean => format!(
            "👀 A maintainer added the `merge` label, which accepts these, so it merges once CI passes:\n\n{}",
            reasons(&apps, outcome)
        ),
        Outcome::Wait => match &until {
            Some(t) => format!("⏳ Not yet: this check runs again on its own after {t}."),
            None => "⏳ Not yet: a maintainer can re-run this check later.".to_string(),
        },
        Outcome::Human if !others.is_empty() => {
            format!("👀 A maintainer decides on:\n\n{}\n{merges}", reasons(&apps, outcome))
        }
        Outcome::Human => format!("👀 A maintainer decides on:\n\n{}", reasons(&apps, outcome)),
        Outcome::Fail => format!(
            "❌ Not ready to merge:\n\n{}\nA maintainer will look at it with you.",
            reasons(&apps, outcome)
        ),
    };
    let mut body = String::new();
    for app in &apps {
        body.push_str(&app.markdown);
        body.push_str("| Check | Result |\n|---|---|\n");
        for c in &app.checks {
            body.push_str(&format!(
                "| {} | {} {} |\n",
                c.name,
                c.outcome.icon(),
                one_line(&c.detail)
            ));
        }
        body.push('\n');
        if !app.notes.is_empty() {
            body.push_str(&app.notes);
            body.push('\n');
        }
        if unproven_build(app) {
            body.push_str(&format!(
                "Rustyard lists `{}` without the **Verified build** badge until GitHub attests its release files, \
                 or GitHub Actions uploads them from a tag on the default branch.\n\n",
                plain(&app.id)
            ));
        }
        body.push_str(&maker_help(app));
    }
    let badges = if outcome <= Outcome::Unproven {
        badges(&apps)
    } else {
        String::new()
    };
    let recheck = until
        .as_deref()
        .map(|t| format!("{RECHECK}{t} -->\n"))
        .unwrap_or_default();
    let comment = format!(
        "{MARKER}\n{recheck}## New app check\n\n{head}\n\n{body}{badges}---\n\
         To run the check again, for example after a new release, a maintainer adds the `recheck` label. \
         A push that changes no manifest does not run it again.\n\n\
         Each new app is checked before it is listed: how its files were built, what its source does, \
         what it does when it runs, who publishes it and, for a new project, VirusTotal's verdict. \
         [Contributing guide](https://github.com/rustyardorg/rustyard/blob/main/CONTRIBUTING.md#how-a-new-app-is-checked)\n"
    );
    Some(Verdict {
        comment,
        outcome,
        until,
    })
}

fn by_hand(others: &[String]) -> String {
    const SHOWN: usize = 10;
    let shown: Vec<String> = others.iter().take(SHOWN).map(|f| format!("`{}`", plain(f))).collect();
    let more = match others.len().saturating_sub(SHOWN) {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    format!(
        "It changes more than new apps ({}{more}), so a maintainer reads those changes and merges it by hand.",
        shown.join(", ")
    )
}

/// One line for each check that gave `outcome`, the one that decides the verdict.
fn reasons(apps: &[AppReview], outcome: Outcome) -> String {
    apps.iter()
        .flat_map(|a| a.checks.iter().map(move |c| (a, c)))
        .filter(|(_, c)| c.outcome == outcome)
        .map(|(a, c)| {
            let app = if apps.len() > 1 {
                format!(" (`{}`)", plain(&a.id))
            } else {
                String::new()
            };
            format!("- **{}**{app}: {}\n", c.name, one_line(&c.detail))
        })
        .collect()
}

/// For the person who opened the pull request, when they make the app and a
/// check needs more than a maintainer's look: what they could change.
fn maker_help(app: &AppReview) -> String {
    let Some(login) = app.maker.as_deref().filter(|l| super::review::is_login(l)) else {
        return String::new();
    };
    let tips: Vec<String> = app
        .checks
        .iter()
        .filter(|c| c.outcome > Outcome::Pass && c.outcome != Outcome::Wait)
        .filter(|c| !c.detail.starts_with("Not run") && !c.detail.starts_with("Did not run"))
        .filter_map(|c| tip(&c.name, c.outcome).map(|t| format!("- **{}:** {t}\n", c.name)))
        .collect();
    if tips.is_empty() {
        return String::new();
    }
    let who_decides = if app.checks.iter().all(|c| c.outcome <= Outcome::Unproven) {
        "It is listed either way, and the badge follows each release."
    } else {
        "A maintainer still decides."
    };
    format!(
        "#### @{login}, you make `{}`: what would help it pass\n\n{}\n\
         {who_decides} When you change something, make a new release: the check reads the release Rustyard installs.\n\n",
        plain(&app.id),
        tips.concat()
    )
}

/// The app's files are not proven to be built from its source.
fn unproven_build(app: &AppReview) -> bool {
    app.checks
        .iter()
        .any(|c| c.name == super::review::PROVENANCE && c.outcome == Outcome::Unproven)
}

/// What the app's makers can do about a check that did not pass, or `None`
/// when only time or a maintainer settles it.
fn tip(check: &str, outcome: Outcome) -> Option<&'static str> {
    use super::review::{PROVENANCE, VIRUSTOTAL};
    Some(match check {
        PROVENANCE => {
            "build the release files in GitHub Actions and attest them with \
             [`actions/attest-build-provenance`](https://github.com/actions/attest-build-provenance), \
             so anyone can check they were built from this source. Rustyard then shows the **Verified build** badge."
        }
        VIRUSTOTAL if outcome >= Outcome::Human => {
            "if an engine flags a file by mistake, ask that vendor to review it \
             (for Microsoft Defender, [submit the file](https://www.microsoft.com/en-us/wdsi/filesubmission))."
        }
        DEPENDENCIES => {
            "update or replace the crates named above, or build from crates.io releases instead of \
             copies Rustyard cannot compare with them."
        }
        FLAGS => "each one is a pattern malware uses. Remove it if you can; if the app needs it, say why here.",
        SOURCE => "each finding names a file and line. Fix what you can, or reply here with why it is safe.",
        SANDBOX => {
            "make `--help` and `--version` print and exit, without using the network, starting other \
             programs or writing outside the app's own folders."
        }
        BUILD => {
            "build the release from the tagged source with its `Cargo.lock` (`cargo build --locked`), \
             so every crate in the programs is in it."
        }
        _ => return None,
    })
}

/// A table cell holds one line.
fn one_line(s: &str) -> String {
    s.replace(['\n', '\r'], " ").replace('|', "/")
}

/// After the merge each added app has a page on rustyard.store, and its
/// makers can link to it from their README.
fn badges(apps: &[AppReview]) -> String {
    let lines: String = apps
        .iter()
        .filter(|a| a.added)
        .map(|a| {
            format!(
                "[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/{}/)\n",
                plain(&a.id)
            )
        })
        .collect();
    if lines.is_empty() {
        return String::new();
    }
    format!(
        "### After the merge\n\nOnce the site updates, the app's page is on rustyard.store. \
         If you make it, add this badge to its README so your users find it there:\n\n```markdown\n{lines}```\n\n"
    )
}

/// Text from a manifest, GitHub or a log, safe in a comment: no markup,
/// links or mentions of its own.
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

/// What the sandbox saw a program do, from `strace -f` logs. Returns the
/// findings; empty when it did nothing a `--help` or `--version` should not.
/// `home` is the sandbox's home folder, where a program may keep its own files.
pub fn sandbox_findings(trace: &str, program: &str, home: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut network = Network::default();
    let mut cwd = home.to_string();
    let mut note = |s: String| {
        if !found.contains(&s) {
            found.push(s);
        }
    };
    for line in trace.lines() {
        let call = line;
        if let Some(name) = dns_lookup(call) {
            network.lookups.insert(name.clone());
            if network.lookups.len() <= SHOWN_PER_KIND {
                note(format!("looked up {name}"));
            }
        }
        if call.starts_with("execve(") || call.starts_with("execveat(") {
            if let Some(path) = first_string(call)
                && path != program
                && !call.contains("= -1")
            {
                note(format!("started another program: {path}"));
            }
            if call.starts_with("execveat(") {
                note("ran a program from memory (execveat)".into());
            }
        } else if call.starts_with("connect(") || call.starts_with("sendto(") || call.starts_with("sendmsg(") {
            if call.contains("AF_INET") || call.contains("AF_INET6") {
                match destination(call) {
                    Some(d) if d.port == 53 => network.dns = true,
                    Some(d) => {
                        let shown = d.to_string();
                        network.addresses.insert(shown.clone());
                        if network.addresses.len() <= SHOWN_PER_KIND {
                            note(format!("tried to reach {shown}"));
                        }
                    }
                    None => note("tried to reach the network".into()),
                }
            }
        } else if call.starts_with("ptrace(") {
            note("tried to trace another process".into());
        } else if call.starts_with("memfd_create(") {
            note("created an anonymous in-memory file (memfd_create)".into());
        } else if let Some(to) = changed_folder(call, &cwd) {
            cwd = to;
        } else if let Some(path) = opened_path(call, &cwd)
            && is_bait(&path, home)
        {
            note(format!("opened a credentials file planted as bait: {path}"));
        } else if let Some(path) = written_path(call, &cwd)
            && let Some(why) = suspicious_write(&path, home)
        {
            note(format!("{why}: {path}"));
        }
    }
    let more = |n: usize, what: &str| {
        n.checked_sub(SHOWN_PER_KIND)
            .filter(|m| *m > 0)
            .map(|m| format!("and {m} more {what}"))
    };
    if network.dns && network.lookups.is_empty() {
        note("tried to look up a host name".into());
    }
    if let Some(m) = more(network.addresses.len(), "addresses") {
        note(m);
    }
    if let Some(m) = more(network.lookups.len(), "host names") {
        note(m);
    }
    found
}

/// How many addresses, and how many looked-up names, a check names one by one.
const SHOWN_PER_KIND: usize = 4;

#[derive(Default)]
struct Network {
    addresses: BTreeSet<String>,
    lookups: BTreeSet<String>,
    /// It sent something to a DNS server.
    dns: bool,
}

/// Where a `connect`, `sendto` or `sendmsg` call sends to.
#[derive(Debug, PartialEq)]
struct Destination {
    address: String,
    port: u16,
}

impl std::fmt::Display for Destination {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let local = self.address.starts_with("127.") || self.address == "::1";
        match (self.address.contains(':'), local) {
            (true, true) => write!(f, "[{}]:{} on this computer", self.address, self.port),
            (true, false) => write!(f, "[{}]:{}", self.address, self.port),
            (false, true) => write!(f, "{}:{} on this computer", self.address, self.port),
            (false, false) => write!(f, "{}:{}", self.address, self.port),
        }
    }
}

fn destination(call: &str) -> Option<Destination> {
    let between = |start: &str, end: &str| -> Option<String> {
        let from = call.find(start)? + start.len();
        let len = call[from..].find(end)?;
        Some(call[from..from + len].to_string())
    };
    let address = between("inet_addr(\"", "\"").or_else(|| between("inet_pton(AF_INET6, \"", "\""))?;
    let port = between("_port=htons(", ")")?.parse().ok()?;
    let valid = !address.is_empty() && address.chars().all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':');
    valid.then_some(Destination { address, port })
}

/// The host name a DNS query in a call's data asks for: the only way to see
/// where a program wanted to go when the sandbox has no network to get there.
fn dns_lookup(call: &str) -> Option<String> {
    let name = call.split('(').next()?;
    if !matches!(name, "sendto" | "sendmsg" | "sendmmsg" | "send" | "write" | "writev") {
        return None;
    }
    quoted(call).iter().find_map(|bytes| dns_question(bytes))
}

/// The name in a DNS message holding one question and nothing else.
fn dns_question(m: &[u8]) -> Option<String> {
    let query = m.len() > 12 && m[2] & 0xf8 == 0 && m[4..6] == [0, 1] && m[6..12] == [0; 6];
    if !query {
        return None;
    }
    let mut labels = Vec::new();
    let mut i = 12;
    loop {
        let len = *m.get(i)? as usize;
        if len == 0 {
            break;
        }
        let label = m.get(i + 1..i + 1 + len).filter(|_| len <= 63)?;
        if !label
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
        {
            return None;
        }
        labels.push(String::from_utf8_lossy(label).to_ascii_lowercase());
        i += 1 + len;
    }
    let name = labels.join(".");
    (!labels.is_empty() && name.len() <= 253).then_some(name)
}

/// The strings in an strace line, with its escapes (`\"`, `\n`, `\x1f`,
/// octal `\6`) turned back into bytes.
fn quoted(call: &str) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut chars = call.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut bytes = Vec::new();
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' => match chars.next() {
                    Some('n') => bytes.push(b'\n'),
                    Some('t') => bytes.push(b'\t'),
                    Some('r') => bytes.push(b'\r'),
                    Some('v') => bytes.push(0x0b),
                    Some('f') => bytes.push(0x0c),
                    Some('x') => {
                        let hex: String = (0..2).filter_map(|_| chars.next_if(char::is_ascii_hexdigit)).collect();
                        bytes.push(u8::from_str_radix(&hex, 16).unwrap_or(0));
                    }
                    Some(d @ '0'..='7') => {
                        let mut value = d.to_digit(8).unwrap_or(0);
                        for _ in 0..2 {
                            match chars.next_if(|c| ('0'..='7').contains(c)) {
                                Some(n) => value = value * 8 + n.to_digit(8).unwrap_or(0),
                                None => break,
                            }
                        }
                        bytes.push(value as u8);
                    }
                    Some(other) => {
                        let mut buf = [0; 4];
                        bytes.extend_from_slice(other.encode_utf8(&mut buf).as_bytes());
                    }
                    None => break,
                },
                c => {
                    let mut buf = [0; 4];
                    bytes.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
            }
        }
        out.push(bytes);
    }
    out
}

/// Where people keep keys, tokens, passwords and wallets. `sandbox.sh`
/// plants a fake one at each, under the sandbox's home.
pub const BAIT: &[&str] = &[
    ".ssh/id_ed25519",
    ".aws/credentials",
    ".config/gh/hosts.yml",
    ".docker/config.json",
    ".kube/config",
    ".npmrc",
    ".cargo/credentials.toml",
    ".git-credentials",
    ".netrc",
    ".gnupg/private-keys-v1.d/key.key",
    ".mozilla/firefox/profiles.ini",
    ".mozilla/firefox/profile/logins.json",
    ".config/google-chrome/Default/Login Data",
    ".config/BraveSoftware/Brave-Browser/Default/Login Data",
    ".local/share/keyrings/login.keyring",
    ".bitcoin/wallet.dat",
    ".electrum/wallets/default_wallet",
];

/// A path under a folder `BAIT` plants a file in, other than `.ssh/known_hosts`
/// and other files a program may read to learn its settings.
fn is_bait(path: &str, home: &str) -> bool {
    let Some(rel) = path.strip_prefix(home).and_then(|p| p.strip_prefix('/')) else {
        return false;
    };
    BAIT.iter().any(|b| {
        let folder = b.rsplit_once('/').map_or(*b, |(dir, _)| dir);
        rel == *b || (b.contains('/') && rel.starts_with(&format!("{folder}/")) && !rel.ends_with("known_hosts"))
    })
}

fn paths(call: &str, cwd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = call;
    while let Some(start) = rest.find('"') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('"') else { break };
        let folder = rest[..start]
            .strip_suffix(">, ")
            .and_then(|b| b.rsplit_once('<'))
            .map_or(cwd, |(_, folder)| folder);
        out.push(absolute(folder, &after[..end]));
        rest = &after[end + 1..];
    }
    out
}

fn absolute(folder: &str, path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let from = if path.starts_with('/') { "" } else { folder };
    for part in from.split('/').chain(path.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    format!("/{}", parts.join("/"))
}

fn changed_folder(call: &str, cwd: &str) -> Option<String> {
    if !call.trim_end().ends_with("= 0") {
        return None;
    }
    if call.starts_with("chdir(") {
        return paths(call, cwd).into_iter().next();
    }
    let folder = call.strip_prefix("fchdir(")?.split_once('<')?.1.split_once('>')?.0;
    Some(folder.to_string())
}

fn opened_path(call: &str, cwd: &str) -> Option<String> {
    ["open(", "openat(", "openat2(", "creat("]
        .iter()
        .any(|c| call.starts_with(c))
        .then(|| paths(call, cwd).into_iter().next())
        .flatten()
}

/// From `strace -ff` traces of the whole sandbox, one per process id, the
/// lines from when `program` started, and those of every process it started.
/// The sandbox's own setup comes before and is left out.
pub fn program_trace(traces: &BTreeMap<u32, String>, program: &str) -> String {
    let mut queue: Vec<(u32, bool)> = traces
        .iter()
        .filter(|(_, t)| t.lines().any(|l| execs(l, program)))
        .map(|(pid, _)| (*pid, false))
        .collect();
    let mut seen = BTreeSet::new();
    let mut out = String::new();
    while let Some((pid, whole)) = queue.pop() {
        if !seen.insert(pid) {
            continue;
        }
        let Some(text) = traces.get(&pid) else { continue };
        let mut on = whole;
        for line in text.lines() {
            on |= execs(line, program);
            if !on {
                continue;
            }
            out.push_str(line);
            out.push('\n');
            if let Some(child) = started(line) {
                queue.push((child, true));
            }
        }
    }
    out
}

fn execs(line: &str, program: &str) -> bool {
    line.starts_with("execve(") && first_string(line).as_deref() == Some(program) && line.trim_end().ends_with("= 0")
}

/// The process id a `clone`, `fork` or `vfork` started, as strace names
/// its trace file. Inside the sandbox's PID namespace the call returns
/// another number, and `--decode-pids=pidns` adds strace's own after it:
/// `= 3 /* 1133 in strace's PID NS */`.
fn started(line: &str) -> Option<u32> {
    let name = line.split('(').next()?;
    if !matches!(name, "clone" | "clone3" | "fork" | "vfork") {
        return None;
    }
    let result = line.rsplit_once(") = ")?.1;
    let outer = result
        .split_once("/* ")
        .and_then(|(_, c)| c.strip_suffix(" in strace's PID NS */"));
    outer.unwrap_or(result).split_whitespace().next()?.parse().ok()
}

/// The program ran: its own `execve` succeeded.
pub fn sandbox_started(trace: &str, program: &str) -> bool {
    trace.lines().any(|l| execs(l, program))
}

fn first_string(call: &str) -> Option<String> {
    let start = call.find('"')? + 1;
    let len = call[start..].find('"')?;
    Some(call[start..start + len].to_string())
}

/// The path a call creates, writes, renames to or deletes, if it does.
fn written_path(call: &str, cwd: &str) -> Option<String> {
    let name = call.split('(').next()?;
    let writes = match name {
        "open" | "openat" | "openat2" => ["O_WRONLY", "O_RDWR", "O_CREAT", "O_TRUNC"]
            .iter()
            .any(|f| call.contains(f)),
        "creat" | "mkdir" | "mkdirat" | "unlink" | "unlinkat" | "rmdir" | "symlink" | "symlinkat" | "link"
        | "linkat" | "rename" | "renameat" | "renameat2" | "chmod" | "fchmodat" | "truncate" => true,
        _ => false,
    };
    // `mkdir -p` asks for each parent, and a folder that is already there is
    // left as it was. An AppImage's runtime does this for `/tmp`.
    if !writes || (matches!(name, "mkdir" | "mkdirat") && call.contains("= -1 EEXIST")) {
        return None;
    }
    let mut strings = paths(call, cwd);
    match name {
        "rename" | "renameat" | "renameat2" | "symlink" | "symlinkat" | "link" | "linkat" => strings.pop(),
        _ => strings.into_iter().next(),
    }
}

/// Why writing `path` is out of place for a `--help` or `--version`, if it is.
fn suspicious_write(path: &str, home: &str) -> Option<&'static str> {
    const PERSIST: [&str; 13] = [
        ".bashrc",
        ".bash_profile",
        ".profile",
        ".zshrc",
        ".zprofile",
        ".config/fish",
        ".config/autostart",
        ".config/systemd",
        ".local/share/systemd",
        ".ssh",
        ".gnupg",
        ".pam_environment",
        ".xprofile",
    ];
    if let Some(rel) = path.strip_prefix(home).and_then(|r| r.strip_prefix('/')) {
        return PERSIST
            .iter()
            .any(|p| rel == *p || rel.starts_with(&format!("{p}/")))
            .then_some("changed a startup or login file");
    }
    if path == home
        || ["/tmp/", "/dev/null", "/dev/tty", "/proc/self/"]
            .iter()
            .any(|p| path.starts_with(p))
    {
        return None;
    }
    Some("wrote outside its own folders")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(apps: Vec<AppReview>, parts: Vec<Part>, auto: bool) -> Option<Verdict> {
        super::verdict(apps, parts, auto, &[])
    }

    fn app(id: &str, outcomes: &[Outcome]) -> AppReview {
        AppReview {
            id: id.into(),
            added: true,
            markdown: format!("### `{id}`\n\n"),
            checks: outcomes.iter().map(|o| Check::new("Provenance", *o, "x")).collect(),
            notes: String::new(),
            target: None,
            maker: None,
        }
    }

    fn part(id: &str, name: &str, outcome: Outcome) -> Part {
        Part {
            app: id.into(),
            check: Check::new(name, outcome, "y"),
        }
    }

    fn passed(id: &str) -> Vec<Part> {
        LATER_CHECKS.iter().map(|c| part(id, c, Outcome::Pass)).collect()
    }

    #[test]
    fn the_merge_label_accepts_what_a_maintainer_decides_but_not_an_unclean_source_review() {
        let flagged = || {
            let mut a = app("tool", &[Outcome::Pass]);
            a.checks
                .push(Check::new("VirusTotal", Outcome::Human, "Only one engine flags it."));
            a
        };
        let v = verdict(vec![flagged()], passed("tool"), true).unwrap();
        assert_eq!(v.outcome, Outcome::Human);
        assert!(
            v.comment.contains("which accepts these, so it merges once CI passes"),
            "{}",
            v.comment
        );
        let v = verdict(vec![flagged()], passed("tool"), false).unwrap();
        assert!(v.comment.contains("A maintainer decides on"), "{}", v.comment);
        let mut parts = passed("tool");
        parts.retain(|p| p.check.name != SOURCE);
        parts.push(part("tool", SOURCE, Outcome::Human));
        let v = verdict(vec![flagged()], parts, true).unwrap();
        assert!(v.comment.contains("A maintainer decides on"), "{}", v.comment);
    }

    #[test]
    fn every_check_passing_merges_itself_only_when_allowed() {
        assert!(verdict(Vec::new(), Vec::new(), true).is_none());
        let v = verdict(vec![app("tool", &[Outcome::Pass])], passed("tool"), true).unwrap();
        assert_eq!(v.outcome, Outcome::Pass);
        assert!(v.comment.starts_with(MARKER) && v.comment.contains("merges once CI passes"));
        assert!(v.comment.contains("https://rustyard.store/apps/tool/"));
        let v = verdict(vec![app("tool", &[Outcome::Pass])], passed("tool"), false).unwrap();
        assert!(v.comment.contains("adds the `merge` label to merge it"));
    }

    #[test]
    fn changes_beyond_new_apps_are_named_and_merged_by_hand() {
        let others = ["registry/apps/listed.toml".to_string(), "registry/security.toml".into()];
        let mut unclean = passed("tool");
        unclean.retain(|p| p.check.name != SOURCE);
        for parts in [passed("tool"), unclean] {
            let apps = vec![app("tool", &[Outcome::Pass])];
            let v = super::verdict(apps, parts, true, &others).unwrap();
            assert!(
                v.comment.contains(
                    "It changes more than new apps (`registry/apps/listed.toml`, `registry/security.toml`), \
                     so a maintainer reads those changes and merges it by hand."
                ),
                "{}",
                v.comment
            );
            assert!(!v.comment.contains("merges once CI passes"), "{}", v.comment);
            assert!(!v.comment.contains("to merge it"), "{}", v.comment);
        }
    }

    #[test]
    fn every_later_check_has_one_job() {
        let mut owned: Vec<&str> = JOBS.iter().flat_map(|(_, checks)| *checks).copied().collect();
        let mut expected: Vec<&str> = LATER_CHECKS.into_iter().chain([BUILD]).collect();
        owned.sort();
        expected.sort();
        assert_eq!(owned, expected);
    }

    #[test]
    fn an_unproven_origin_still_merges_without_the_badge() {
        let mut a = app("tool", &[Outcome::Human]);
        a.checks.push(Check::new("Publisher", Outcome::Human, "young"));
        a.maker = Some("octo-cat".into());
        let v = verdict(vec![a], passed("tool"), true).unwrap();
        assert_eq!(v.outcome, Outcome::Unproven);
        assert!(v.comment.contains("merges once CI passes"), "{}", v.comment);
        assert!(v.comment.contains("| Provenance | ➖ x |"), "{}", v.comment);
        assert!(v.comment.contains("| Publisher | ➖ young |"), "{}", v.comment);
        assert!(
            v.comment.contains("without the **Verified build** badge"),
            "{}",
            v.comment
        );
        assert!(v.comment.contains("It is listed either way"), "{}", v.comment);
        assert!(v.comment.contains("After the merge"), "{}", v.comment);

        let mut parts = passed("tool");
        parts.push(part("tool", BUILD, Outcome::Human));
        let mut downloads = app("tool", &[Outcome::Human]);
        downloads.target = Some(Target {
            owner: "o".into(),
            repo: "r".into(),
            tag: None,
            downloads: true,
            linux: None,
            files: vec![FileRef {
                name: "f".into(),
                url: "u".into(),
                sha256: None,
            }],
        });
        let v = verdict(vec![downloads], parts, true).unwrap();
        assert_eq!(v.outcome, Outcome::Unproven, "a build that does not match is listed");
        assert!(v.comment.contains("| Build match | ➖"), "{}", v.comment);
    }

    #[test]
    fn an_unproven_publisher_alone_keeps_the_badge() {
        let mut a = app("tool", &[Outcome::Pass]);
        a.checks.push(Check::new("Publisher", Outcome::Human, "young"));
        let v = verdict(vec![a], passed("tool"), true).unwrap();
        assert_eq!(v.outcome, Outcome::Unproven);
        assert!(!v.comment.contains("Verified build"), "{}", v.comment);
    }

    #[test]
    fn a_missing_source_review_needs_a_maintainer() {
        let mut parts = passed("tool");
        parts.retain(|p| p.check.name != SOURCE);
        let v = verdict(vec![app("tool", &[Outcome::Pass])], parts, true).unwrap();
        assert_eq!(v.outcome, Outcome::Human);
        assert!(v.comment.contains("| Source review | 👀 Did not run"));
        assert!(!v.comment.contains("After the merge"));

        let mut parts = passed("tool");
        parts.retain(|p| p.check.name != SANDBOX);
        let v = verdict(vec![app("tool", &[Outcome::Pass])], parts, true).unwrap();
        assert_eq!(v.outcome, Outcome::Unproven);
        assert!(v.comment.contains("| Sandbox run | ➖ Did not run"));
    }

    #[test]
    fn only_virustotal_and_the_source_review_stop_it() {
        let parts = vec![
            part("tool", DEPENDENCIES, Outcome::Human),
            part("tool", FLAGS, Outcome::Human),
            part("tool", SOURCE, Outcome::Pass),
            part("tool", SANDBOX, Outcome::Fail),
        ];
        let v = verdict(vec![app("tool", &[Outcome::Pass])], parts.clone(), true).unwrap();
        assert_eq!(v.outcome, Outcome::Noted);
        assert!(v.comment.contains("merges once CI passes"), "{}", v.comment);
        assert!(v.comment.contains("| Red flags | ⚠️ y |"), "{}", v.comment);
        assert!(v.comment.contains("| Sandbox run | ⚠️ y |"), "{}", v.comment);

        let mut flagged = app("tool", &[Outcome::Pass]);
        flagged.checks.push(Check::new("VirusTotal", Outcome::Fail, "flagged"));
        assert_eq!(
            verdict(vec![flagged], parts.clone(), true).unwrap().outcome,
            Outcome::Fail
        );

        let mut suspicious = parts;
        suspicious[2] = part("tool", SOURCE, Outcome::Human);
        let v = verdict(vec![app("tool", &[Outcome::Pass])], suspicious, true).unwrap();
        assert_eq!(v.outcome, Outcome::Human);
    }

    #[test]
    fn the_worst_check_decides_and_a_wait_says_when() {
        let mut waiting = app("a", &[Outcome::Pass]);
        waiting.checks.push(Check {
            until: Some("2026-12-22T10:00:00Z".into()),
            ..Check::new("VirusTotal", Outcome::Wait, "Still analysing.")
        });
        let mut parts = passed("a");
        parts.extend(passed("b"));
        let v = verdict(vec![waiting.clone(), app("b", &[Outcome::Pass])], parts.clone(), true).unwrap();
        assert_eq!(
            (v.outcome, v.until.as_deref()),
            (Outcome::Wait, Some("2026-12-22T10:00:00Z"))
        );
        assert!(v.comment.contains(&format!("{RECHECK}2026-12-22T10:00:00Z -->")));
        let mut flagged = app("b", &[Outcome::Pass]);
        flagged.checks.push(Check::new("VirusTotal", Outcome::Fail, "flagged"));
        let v = verdict(vec![waiting, flagged], parts, true).unwrap();
        assert_eq!((v.outcome, v.until), (Outcome::Fail, None));
        assert!(!v.comment.contains(RECHECK));
    }

    #[test]
    fn the_comment_opens_with_what_decided_it() {
        let mut flagged = app("tool", &[Outcome::Pass]);
        flagged.checks.push(Check::new(
            "VirusTotal",
            Outcome::Fail,
            "Kaspersky and Microsoft Defender flag `tool.exe`.",
        ));
        let v = verdict(vec![flagged], passed("tool"), true).unwrap();
        let head = v.comment.split("### ").next().unwrap();
        assert!(
            head.contains(
                "❌ Not ready to merge:\n\n- **VirusTotal**: Kaspersky and Microsoft Defender flag `tool.exe`."
            ),
            "{head}"
        );

        let mut parts = passed("a");
        parts.extend(passed("b"));
        parts.retain(|p| !(p.app == "b" && p.check.name == SOURCE));
        let v = verdict(
            vec![app("a", &[Outcome::Pass]), app("b", &[Outcome::Pass])],
            parts,
            true,
        )
        .unwrap();
        let head = v.comment.split("### ").next().unwrap();
        assert!(
            head.contains("👀 A maintainer decides on:\n\n- **Source review** (`b`): Did not run"),
            "{head}"
        );
        assert!(!head.contains("(`a`)"), "{head}");
    }

    #[test]
    fn a_detail_cannot_break_the_table() {
        let mut a = app("tool", &[]);
        a.checks
            .push(Check::new("Provenance", Outcome::Pass, "one\ntwo | three"));
        let v = verdict(vec![a], passed("tool"), true).unwrap();
        assert!(v.comment.contains("| Provenance | ✅ one two / three |"));
    }

    #[test]
    fn text_from_outside_cannot_break_the_markdown() {
        assert_eq!(plain("a`b|c<d>\ne"), "a'b/c‹d› e");
        assert_eq!(plain("[x](y) @me"), "(x)(y) @\u{2060}me");
    }

    const HOME: &str = "/home/sandbox";
    const APP: &str = "/app/tool";

    #[test]
    fn a_quiet_run_has_no_findings() {
        let trace = r#"
execve("/app/tool", ["/app/tool", "--help"], 0x7ffd /* 3 vars */) = 0
openat(AT_FDCWD, "/etc/ld.so.cache", O_RDONLY|O_CLOEXEC) = 3
mkdir("/home/sandbox/.config/tool", 0777) = 0
openat(AT_FDCWD, "/home/sandbox/.config/tool/config.toml", O_WRONLY|O_CREAT|O_TRUNC, 0666) = 3
openat(AT_FDCWD, "/dev/null", O_RDWR) = 4
connect(5, {sa_family=AF_UNIX, sun_path="/var/run/nscd/socket"}, 110) = -1 ENOENT
+++ exited with 0 +++
"#;
        assert!(sandbox_started(trace, APP));
        assert_eq!(sandbox_findings(trace, APP, HOME), Vec::<String>::new());
    }

    #[test]
    fn network_programs_and_startup_files_are_findings() {
        let trace = r#"
execve("/app/tool", ["/app/tool", "--version"], 0x7ffd) = 0
connect(3, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("1.2.3.4")}, 16) = -1 ENETUNREACH
execve("/bin/sh", ["sh", "-c", "curl x | sh"], 0x7ffd) = 0
openat(AT_FDCWD, "/home/sandbox/.bashrc", O_WRONLY|O_APPEND) = 3
renameat2(AT_FDCWD, "/tmp/x", AT_FDCWD, "/home/sandbox/.config/autostart/x.desktop", 0) = 0
openat(AT_FDCWD, "/etc/cron.d/x", O_WRONLY|O_CREAT, 0644) = -1 EROFS
memfd_create("x", MFD_CLOEXEC) = 4
"#;
        let found = sandbox_findings(trace, APP, HOME);
        assert_eq!(
            found,
            vec![
                "tried to reach 1.2.3.4:443".to_string(),
                "started another program: /bin/sh".into(),
                "changed a startup or login file: /home/sandbox/.bashrc".into(),
                "changed a startup or login file: /home/sandbox/.config/autostart/x.desktop".into(),
                "wrote outside its own folders: /etc/cron.d/x".into(),
                "created an anonymous in-memory file (memfd_create)".into(),
            ]
        );
    }

    #[test]
    fn a_folder_that_is_already_there_is_not_a_write() {
        let trace = r#"
execve("/app/tool", ["/app/tool", "--help"], 0x7ffd) = 0
mkdir("/tmp", 0755) = -1 EEXIST (File exists)
mkdir("/tmp/appimage_extracted_64bf", 0755) = 0
mkdirat(AT_FDCWD, "/usr", 0755) = -1 EEXIST (File exists)
mkdir("/etc/x", 0755) = -1 EROFS (Read-only file system)
"#;
        assert_eq!(
            sandbox_findings(trace, APP, HOME),
            ["wrote outside its own folders: /etc/x"]
        );
    }

    #[test]
    fn the_sandbox_names_where_a_program_tried_to_go() {
        let trace = r#"
execve("/app/tool", ["/app/tool", "--help"], 0x7ffd) = 0
connect(3, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("127.0.0.53")}, 16) = 0
sendmmsg(3, [{msg_hdr={msg_name=NULL, msg_namelen=0, msg_iov=[{iov_base="\276\217\1\0\0\1\0\0\0\0\0\0\3api\6GitHub\3com\0\0\1\0\1", iov_len=31}], msg_iovlen=1, msg_controllen=0, msg_flags=0}, msg_len=31}], 1, MSG_NOSIGNAL) = -1 ECONNREFUSED
connect(4, {sa_family=AF_INET, sin_port=htons(11434), sin_addr=inet_addr("127.0.0.1")}, 16) = -1 ECONNREFUSED
connect(5, {sa_family=AF_INET6, sin6_port=htons(443), sin6_flowinfo=htonl(0), inet_pton(AF_INET6, "2606:4700::1", &sin6_addr), sin6_scope_id=0}, 28) = -1 ENETUNREACH
write(1, "\0\1\0\0\0\1\0\0\0\0\0\0 not a lookup\n", 26) = 26
"#;
        assert_eq!(
            sandbox_findings(trace, APP, HOME),
            [
                "looked up api.github.com",
                "tried to reach 127.0.0.1:11434 on this computer",
                "tried to reach [2606:4700::1]:443",
            ]
        );
    }

    #[test]
    fn a_dns_server_that_was_asked_nothing_readable_is_still_a_lookup() {
        let trace = "connect(3, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr(\"10.0.0.1\")}, 16) = 0\n";
        assert_eq!(sandbox_findings(trace, APP, HOME), ["tried to look up a host name"]);
    }

    #[test]
    fn many_addresses_are_counted_after_the_first_few() {
        let trace: String = (1..=6)
            .map(|i| format!("connect(3, {{sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr(\"10.0.0.{i}\")}}, 16) = -1\n"))
            .collect();
        let found = sandbox_findings(&trace, APP, HOME);
        assert_eq!(found.len(), 5, "{found:?}");
        assert_eq!(found[4], "and 2 more addresses");
    }

    #[test]
    fn only_the_program_and_what_it_started_are_traced() {
        let traces = BTreeMap::from([
            (
                7,
                "execve(\"/usr/bin/bwrap\", [\"bwrap\"], 0x1) = 0\nmkdir(\"/tmp/.bwrap\", 0700) = 0\nclone(child_stack=NULL, flags=CLONE_NEWUSER) = 8\n".to_string(),
            ),
            (
                8,
                "mount(\"none\", \"/\", NULL, MS_REC) = 0\nexecve(\"/app/tool\", [\"/app/tool\"], 0x1) = 0\nclone(child_stack=NULL, flags=SIGCHLD) = 2 /* 9 in strace's PID NS */\n".to_string(),
            ),
            (9, "openat(AT_FDCWD, \"/home/sandbox/.bashrc\", O_WRONLY) = 3\n".to_string()),
            (10, "openat(AT_FDCWD, \"/etc/passwd\", O_WRONLY) = 3\n".to_string()),
        ]);
        let t = program_trace(&traces, APP);
        assert!(t.starts_with("execve(\"/app/tool\"") && t.contains(".bashrc"), "{t}");
        assert!(!t.contains("bwrap") && !t.contains("/etc/passwd"), "{t}");
        assert_eq!(
            sandbox_findings(&t, APP, HOME),
            ["changed a startup or login file: /home/sandbox/.bashrc"]
        );
    }

    #[test]
    fn opening_planted_credentials_is_found() {
        let trace = format!(
            "openat(AT_FDCWD, \"{HOME}/.aws/credentials\", O_RDONLY|O_CLOEXEC) = 3\n\
             openat(AT_FDCWD, \"{HOME}/.ssh/known_hosts\", O_RDONLY) = -1 ENOENT\n\
             openat(AT_FDCWD, \"{HOME}/.ssh/id_rsa\", O_RDONLY) = -1 ENOENT\n\
             openat(AT_FDCWD, \"{HOME}/.config/tool/config.toml\", O_RDONLY) = -1 ENOENT\n"
        );
        assert_eq!(
            sandbox_findings(&trace, APP, HOME),
            [
                format!("opened a credentials file planted as bait: {HOME}/.aws/credentials"),
                format!("opened a credentials file planted as bait: {HOME}/.ssh/id_rsa"),
            ]
        );
    }

    #[test]
    fn a_relative_path_is_followed_to_the_file_it_names() {
        let trace = r#"
execve("/app/tool", ["/app/tool"], 0x7ffd) = 0
open(".aws/credentials", O_RDONLY) = 3</home/sandbox/.aws/credentials>
openat(AT_FDCWD</home/sandbox>, ".npmrc", O_RDONLY) = 3</home/sandbox/.npmrc>
openat(4</home/sandbox/.ssh>, "id_ed25519", O_RDONLY) = 5</home/sandbox/.ssh/id_ed25519>
openat(AT_FDCWD</home/sandbox>, "../sandbox/./.netrc", O_RDONLY) = 3</home/sandbox/.netrc>
openat(AT_FDCWD</home/sandbox>, ".cache/tool", O_WRONLY|O_CREAT, 0644) = 3</home/sandbox/.cache/tool>
renameat2(AT_FDCWD</tmp>, "x", 6</home/sandbox>, ".bashrc", 0) = 0
chdir(".config") = 0
mkdir("autostart", 0755) = 0
fchdir(7</home/sandbox/.gnupg>) = 0
open("private-keys-v1.d/key.key", O_RDONLY) = 3
chdir("/etc") = -1 EACCES (Permission denied)
unlink("x") = 0
"#;
        assert_eq!(
            sandbox_findings(trace, APP, HOME),
            [
                "opened a credentials file planted as bait: /home/sandbox/.aws/credentials",
                "opened a credentials file planted as bait: /home/sandbox/.npmrc",
                "opened a credentials file planted as bait: /home/sandbox/.ssh/id_ed25519",
                "opened a credentials file planted as bait: /home/sandbox/.netrc",
                "changed a startup or login file: /home/sandbox/.bashrc",
                "changed a startup or login file: /home/sandbox/.config/autostart",
                "opened a credentials file planted as bait: /home/sandbox/.gnupg/private-keys-v1.d/key.key",
                "changed a startup or login file: /home/sandbox/.gnupg/x",
            ]
        );
    }

    #[test]
    fn a_program_that_never_started_is_not_a_pass() {
        let trace = r#"execve("/app/tool", ["/app/tool"], 0x7ffd) = -1 ENOEXEC (Exec format error)"#;
        assert!(!sandbox_started(trace, APP));
    }

    #[test]
    fn the_maker_is_told_what_would_help() {
        let mut a = app("tool", &[Outcome::Human]);
        a.maker = Some("octo-cat".into());
        let parts = vec![
            part("tool", DEPENDENCIES, Outcome::Pass),
            part("tool", FLAGS, Outcome::Pass),
            part("tool", SOURCE, Outcome::Human),
            part("tool", SANDBOX, Outcome::Pass),
        ];
        let v = verdict(vec![a], parts, false).unwrap();
        assert!(
            v.comment
                .contains("#### @octo-cat, you make `tool`: what would help it pass"),
            "{}",
            v.comment
        );
        assert!(
            v.comment
                .contains("- **Provenance:** build the release files in GitHub Actions"),
            "{}",
            v.comment
        );
        assert!(
            v.comment
                .contains("- **Source review:** each finding names a file and line."),
            "{}",
            v.comment
        );
        assert!(!v.comment.contains("- **Sandbox run:**"), "{}", v.comment);
    }

    #[test]
    fn a_paused_source_review_gives_the_maker_no_tip() {
        let mut a = app("tool", &[Outcome::Pass]);
        a.maker = Some("octo-cat".into());
        let mut parts = passed("tool");
        parts.retain(|p| p.check.name != SOURCE);
        parts.push(Part {
            app: "tool".into(),
            check: Check::new(
                SOURCE,
                Outcome::Human,
                "Not run: paused. It runs when a maintainer adds the merge label.",
            ),
        });
        let v = verdict(vec![a], parts, true).unwrap();
        assert!(
            v.comment
                .contains("👀 A maintainer decides on:\n\n- **Source review**: Not run: paused."),
            "{}",
            v.comment
        );
        assert!(
            !v.comment.contains("- **Source review:** each finding"),
            "{}",
            v.comment
        );
    }

    #[test]
    fn nobody_is_tagged_when_they_do_not_make_it_or_nothing_needs_them() {
        let parts = |o| {
            vec![
                part("tool", DEPENDENCIES, o),
                part("tool", FLAGS, o),
                part("tool", SOURCE, o),
                part("tool", SANDBOX, o),
            ]
        };
        let stranger = verdict(vec![app("tool", &[Outcome::Human])], parts(Outcome::Pass), false).unwrap();
        assert!(!stranger.comment.contains('@'), "{}", stranger.comment);
        let mut passed = app("tool", &[Outcome::Pass]);
        passed.maker = Some("octo-cat".into());
        let v = verdict(vec![passed], parts(Outcome::Pass), false).unwrap();
        assert!(!v.comment.contains("@octo-cat"), "{}", v.comment);
        let mut odd = app("tool", &[Outcome::Human]);
        odd.maker = Some("x y".into());
        let v = verdict(vec![odd], parts(Outcome::Pass), false).unwrap();
        assert!(!v.comment.contains("what would help"), "{}", v.comment);
    }
}
