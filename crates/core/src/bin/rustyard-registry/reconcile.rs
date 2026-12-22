//! Chooses between an application's fresh entry and its previous one, and
//! collects the holds a maintainer must decide on.

use super::resolve::Resolved;
use rustyard_core::assets;
use rustyard_core::policy::Policy;
use rustyard_core::registry::App;
use rustyard_core::version;
use std::collections::BTreeMap;

/// Changes since the previous index that a maintainer must check.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Verdict {
    /// Keep the previous entry until a maintainer accepts or blocks.
    pub(super) hold: Vec<String>,
    /// Publish, and say so in the log.
    pub(super) warn: Vec<String>,
}

pub(super) fn compare(prev: &App, fresh: &App, policy: &Policy) -> Verdict {
    let id = fresh.manifest.id.as_str();
    let (p, f) = (&prev.meta, &fresh.meta);
    let mut v = Verdict::default();
    if let (Some(a), Some(b)) = (p.repo_id, f.repo_id)
        && a != b
        && !policy.accepts_repo(id, b)
    {
        v.hold.push(format!(
            "the repository's GitHub id changed from {a} to {b}: it was deleted and re-created, \
             or the manifest now points to another repository. If that is expected, add \
             `[[accept]] app = \"{id}\" repo_id = {b}` to security.toml"
        ));
    }
    if let (Some(a), Some(b)) = (p.owner_id, f.owner_id)
        && a != b
        && !policy.accepts_owner(id, b)
    {
        v.hold.push(format!(
            "the repository moved to another owner (GitHub owner id {a} to {b}). If that is expected, \
             add `[[accept]] app = \"{id}\" owner_id = {b}` to security.toml"
        ));
    }
    let version = f.latest_version.as_deref().unwrap_or("the release");
    if p.latest_version.is_some() && p.latest_version == f.latest_version {
        for fa in &f.assets {
            if let Some(pa) = p.assets.iter().find(|pa| pa.name == fa.name)
                && let (Some(x), Some(y)) = (&pa.digest, &fa.digest)
                && x != y
            {
                let hex = y.strip_prefix("sha256:").unwrap_or(y);
                if policy.accepts_sha256(id, hex) {
                    continue;
                }
                v.hold.push(format!(
                    "{version}: the file {} was replaced after it was released ({x} became {y}). \
                     If the new file is the publisher's own, add \
                     `[[accept]] app = \"{id}\" sha256 = [\"{hex}\"]` to security.toml",
                    fa.name
                ));
            }
        }
    }
    if has_checksums(&p.assets) && !has_checksums(&f.assets) {
        v.warn.push(format!(
            "{version} has no checksum files; {} had them",
            p.latest_version.as_deref().unwrap_or("the previous release")
        ));
    }
    if has_portable(&p.assets) && !has_portable(&f.assets) && f.assets.iter().any(|a| installable(&a.name)) {
        v.warn.push(format!(
            "{version} has only installers; the previous release had downloads Rustyard places itself"
        ));
    }
    v
}

fn installable(name: &str) -> bool {
    let t = assets::classify(name);
    !t.excluded && t.format.is_some()
}

fn has_checksums(list: &[assets::Asset]) -> bool {
    list.iter()
        .any(|a| installable(&a.name) && !assets::checksum_candidates(list, &a.name).is_empty())
}

fn has_portable(list: &[assets::Asset]) -> bool {
    list.iter().any(|a| {
        let t = assets::classify(&a.name);
        !t.excluded && t.format.is_some_and(|f| f.is_managed())
    })
}

/// The previous entry, with its release, but with what was just learnt
/// about the repository itself, so a kept entry is labelled like a fresh one.
pub(super) fn with_repo_facts(prev: &App, fresh: &App) -> App {
    let mut kept = prev.clone();
    kept.meta.stars = fresh.meta.stars;
    kept.meta.created_at.clone_from(&fresh.meta.created_at);
    kept.meta.new_project = fresh.meta.new_project;
    kept.meta.large_repo = fresh.meta.large_repo;
    kept.meta.funding.clone_from(&fresh.meta.funding);
    kept
}

pub(super) fn release_blocked(app: &App, policy: &Policy) -> bool {
    app.meta
        .latest_version
        .as_deref()
        .is_some_and(|v| policy.blocks_version(app.id(), v).is_some())
}

/// Holds per application, for `alerts.md`: the changes that may mean a
/// hijacked repository or release, which a maintainer must decide on.
#[derive(Debug, Default)]
pub(super) struct Alerts(pub(super) BTreeMap<String, Vec<String>>);

impl Alerts {
    pub(super) fn add(&mut self, id: &str, line: String) {
        println!("{id}: {line}");
        self.0.entry(id.to_string()).or_default().push(line);
    }

    /// One `### id` section per application. The workflow opens or updates an issue for each.
    pub(super) fn markdown(&self) -> String {
        self.0
            .iter()
            .map(|(id, lines)| {
                let items: String = lines.iter().map(|l| format!("- {l}\n")).collect();
                format!("### {id}\n\n{items}\n")
            })
            .collect()
    }
}

/// Choose each looked-up application's entry: the fresh one, or the previous
/// one while a change waits for a maintainer, or when the fresh one is older.
pub(super) fn reconcile(
    resolved: Vec<Resolved>,
    before: &BTreeMap<String, App>,
    policy: &Policy,
    alerts: &mut Alerts,
) -> Vec<App> {
    let mut apps = Vec::new();
    for mut r in resolved {
        let id = r.app.manifest.id.clone();
        if r.funding_unknown
            && let Some(prev) = before.get(&id)
        {
            r.app.meta.funding.clone_from(&prev.meta.funding);
        }
        for w in &r.warn {
            println!("{id}: warning: {w}");
        }
        let Some(prev) = before.get(&id) else {
            apps.push(r.app);
            continue;
        };
        let prev_ok = !release_blocked(prev, policy);
        let verdict = compare(prev, &r.app, policy);
        for w in verdict.warn {
            println!("{id}: warning: {w}");
        }
        let prev_version = prev.meta.latest_version.as_deref().unwrap_or("its previous entry");
        if !verdict.hold.is_empty() {
            for h in verdict.hold {
                alerts.add(&id, format!("Held: {h}"));
            }
            if prev_ok {
                alerts.add(
                    &id,
                    format!("Rustyard keeps offering {prev_version} until this is resolved."),
                );
                apps.push(with_repo_facts(prev, &r.app));
            } else {
                alerts.add(
                    &id,
                    format!("Left out: {prev_version} is blocked, so there is nothing safe to offer."),
                );
            }
            continue;
        }
        let fresh_version = r.app.meta.latest_version.as_deref();
        // Never go back to an older release than the index already offered.
        let older = matches!(
            (prev.meta.latest_version.as_deref(), fresh_version),
            (Some(p), Some(f)) if version::compare(f, p) == std::cmp::Ordering::Less
        );
        if older
            && prev_ok
            && prev.meta.latest_version.is_some()
            && prev.meta.latest_version.as_deref() != fresh_version
        {
            println!(
                "{id}: keeping {prev_version} rather than {}",
                fresh_version.unwrap_or("the new release")
            );
            // The ids passed the comparison, so record them for the next one.
            let mut kept = with_repo_facts(prev, &r.app);
            kept.meta.repo_id = r.app.meta.repo_id;
            kept.meta.owner_id = r.app.meta.owner_id;
            apps.push(kept);
            continue;
        }
        apps.push(r.app);
    }
    apps
}

/// More applications than this failing at once is not about them, but
/// about GitHub or the build (an exhausted rate limit): the build fails.
const MAX_FAILED: usize = 10;

/// An application that could not be looked up keeps its previous entry, and
/// a maintainer is told, so one app cannot stop the index for every other.
pub(super) fn keep_failed(
    failed: Vec<(String, String)>,
    before: &BTreeMap<String, App>,
    policy: &Policy,
    alerts: &mut Alerts,
) -> Result<Vec<App>, Vec<String>> {
    if failed.len() > MAX_FAILED {
        return Err(failed.into_iter().map(|(_, why)| why).collect());
    }
    let mut kept = Vec::new();
    for (id, why) in failed {
        alerts.add(&id, format!("Not looked up: {why}"));
        match before.get(&id).filter(|prev| !release_blocked(prev, policy)) {
            Some(prev) => {
                let version = prev.meta.latest_version.as_deref().unwrap_or("its previous entry");
                alerts.add(
                    &id,
                    format!("Rustyard keeps offering {version} until this is resolved."),
                );
                kept.push(prev.clone());
            }
            None => alerts.add(&id, "Left out: there is no previous entry to keep.".into()),
        }
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TAR, app};
    use rustyard_core::funding;

    #[test]
    fn a_recreated_repository_is_held_unless_accepted() {
        let prev = app("v1", Some(1), Some(9), &[]);
        let fresh = app("v2", Some(2), Some(9), &[]);
        let v = compare(&prev, &fresh, &Policy::default());
        assert_eq!(v.hold.len(), 1, "{v:?}");
        assert!(v.hold[0].contains("repo_id = 2"), "{v:?}");
        let accepted = Policy::parse("[[accept]]\napp = \"tool\"\nrepo_id = 2\n").unwrap();
        assert_eq!(compare(&prev, &fresh, &accepted), Verdict::default());
    }

    #[test]
    fn a_new_owner_is_held_unless_accepted() {
        let prev = app("v1", Some(1), Some(9), &[]);
        let fresh = app("v1", Some(1), Some(10), &[]);
        assert_eq!(compare(&prev, &fresh, &Policy::default()).hold.len(), 1);
        let accepted = Policy::parse("[[accept]]\napp = \"tool\"\nowner_id = 10\n").unwrap();
        assert!(compare(&prev, &fresh, &accepted).hold.is_empty());
    }

    #[test]
    fn a_file_replaced_under_the_same_version_is_held_unless_accepted() {
        let new = "b".repeat(64);
        let prev = app("v1", Some(1), Some(9), &[(TAR, "sha256:aa")]);
        let same = app("v1", Some(1), Some(9), &[(TAR, "sha256:aa")]);
        let swapped = app("v1", Some(1), Some(9), &[(TAR, &format!("sha256:{new}"))]);
        let next = app("v2", Some(1), Some(9), &[(TAR, &format!("sha256:{new}"))]);
        assert_eq!(compare(&prev, &same, &Policy::default()), Verdict::default());
        let held = compare(&prev, &swapped, &Policy::default()).hold;
        assert_eq!(held.len(), 1);
        assert!(held[0].contains(&format!("sha256 = [\"{new}\"]")), "{held:?}");
        assert_eq!(compare(&prev, &next, &Policy::default()), Verdict::default());
        let accepted = Policy::parse(&format!("[[accept]]\napp = \"tool\"\nsha256 = [\"{new}\"]\n")).unwrap();
        assert_eq!(compare(&prev, &swapped, &accepted), Verdict::default());
        let other = Policy::parse(&format!(
            "[[accept]]\napp = \"tool\"\nsha256 = [\"{}\"]\n",
            "c".repeat(64)
        ))
        .unwrap();
        assert_eq!(compare(&prev, &swapped, &other).hold.len(), 1);
    }

    #[test]
    fn the_first_run_with_ids_has_nothing_to_compare() {
        let prev = app("v1", None, None, &[]);
        let fresh = app("v1", Some(1), Some(9), &[]);
        assert_eq!(compare(&prev, &fresh, &Policy::default()), Verdict::default());
    }

    #[test]
    fn lost_checksums_and_a_switch_to_installers_are_warnings() {
        let prev = app(
            "v1",
            None,
            None,
            &[(TAR, "x"), ("tool-x86_64-unknown-linux-gnu.tar.gz.sha256", "y")],
        );
        let fresh = app("v2", None, None, &[("tool-x86_64-pc-windows-msvc.msi", "z")]);
        let v = compare(&prev, &fresh, &Policy::default());
        assert!(v.hold.is_empty());
        assert_eq!(v.warn.len(), 2, "{v:?}");
    }

    #[test]
    fn warnings_raise_no_alert() {
        let prev = app(
            "v1",
            Some(1),
            Some(9),
            &[(TAR, "x"), ("tool-x86_64-unknown-linux-gnu.tar.gz.sha256", "y")],
        );
        let fresh = app("v2", Some(1), Some(9), &[(TAR, "z")]);
        let before = BTreeMap::from([("tool".to_string(), prev)]);
        let mut r = resolved(fresh.clone());
        r.warn.push("the repository is now https://github.com/b/tool".into());
        let mut alerts = Alerts::default();
        let apps = reconcile(vec![r], &before, &Policy::default(), &mut alerts);
        assert_eq!(apps, [fresh]);
        assert!(alerts.0.is_empty(), "{}", alerts.markdown());
    }

    fn resolved(app: App) -> Resolved {
        Resolved {
            app,
            report: vec![],
            warn: vec![],
            funding_unknown: false,
            by_actions: vec![],
            default_branch: "main".into(),
        }
    }

    #[test]
    fn a_hold_keeps_the_previous_entry_and_raises_an_alert() {
        let prev = app("v1", Some(1), Some(9), &[]);
        let before = BTreeMap::from([("tool".to_string(), prev.clone())]);
        let mut alerts = Alerts::default();
        let apps = reconcile(
            vec![resolved(app("v2", Some(2), Some(9), &[]))],
            &before,
            &Policy::default(),
            &mut alerts,
        );
        assert_eq!(apps, [prev]);
        assert!(
            alerts.markdown().starts_with("### tool\n\n- Held: "),
            "{}",
            alerts.markdown()
        );
    }

    #[test]
    fn an_app_that_fails_keeps_its_entry_without_stopping_the_build() {
        let prev = app("v1", Some(1), Some(9), &[]);
        let before = BTreeMap::from([("tool".to_string(), prev.clone())]);
        let mut alerts = Alerts::default();
        let failed = vec![
            ("tool".to_string(), "tool: not mainly Rust".to_string()),
            ("fresh".to_string(), "fresh: repository not found".to_string()),
        ];
        let kept = keep_failed(failed, &before, &Policy::default(), &mut alerts).unwrap();
        assert_eq!(kept, [prev]);
        let md = alerts.markdown();
        assert!(
            md.contains("### tool\n\n- Not looked up: tool: not mainly Rust\n- Rustyard keeps offering v1"),
            "{md}"
        );
        assert!(
            md.contains("### fresh\n\n- Not looked up: fresh: repository not found\n- Left out"),
            "{md}"
        );

        let many: Vec<_> = (0..=MAX_FAILED)
            .map(|i| (format!("a{i}"), "rate limited".to_string()))
            .collect();
        assert!(keep_failed(many, &before, &Policy::default(), &mut Alerts::default()).is_err());
    }

    #[test]
    fn a_hold_on_a_blocked_release_leaves_the_app_out() {
        let policy =
            Policy::parse("[[block]]\napp = \"tool\"\nversions = [\"v1\"]\nreason = \"x\"\ndate = \"2026-12-17\"\n")
                .unwrap();
        let before = BTreeMap::from([("tool".to_string(), app("v1", Some(1), Some(9), &[]))]);
        let mut alerts = Alerts::default();
        let apps = reconcile(
            vec![resolved(app("v2", Some(2), Some(9), &[]))],
            &before,
            &policy,
            &mut alerts,
        );
        assert!(apps.is_empty());
        assert!(alerts.markdown().contains("Left out"));
    }

    #[test]
    fn a_kept_release_is_labelled_like_a_fresh_one() {
        let before = BTreeMap::from([("tool".to_string(), app("v2", Some(1), Some(9), &[]))]);
        let mut fresh = app("v1", Some(1), Some(9), &[]);
        fresh.meta.new_project = true;
        fresh.meta.stars = 3;
        fresh.meta.created_at = Some("2026-12-01T00:00:00Z".into());
        fresh.meta.funding = funding::parse("liberapay: tool\n");
        let kept = reconcile(
            vec![resolved(fresh)],
            &before,
            &Policy::default(),
            &mut Alerts::default(),
        );
        assert_eq!(kept[0].meta.latest_version.as_deref(), Some("v2"));
        assert!(kept[0].meta.new_project);
        assert_eq!(kept[0].meta.stars, 3);
        assert_eq!(kept[0].meta.created_at.as_deref(), Some("2026-12-01T00:00:00Z"));
        assert_eq!(kept[0].meta.funding[0].url, "https://liberapay.com/tool");
    }

    #[test]
    fn unread_funding_keeps_the_previous_links() {
        let mut prev = app("v1", Some(1), Some(9), &[]);
        prev.meta.funding = funding::parse("liberapay: tool\n");
        let before = BTreeMap::from([("tool".to_string(), prev)]);
        let mut unread = resolved(app("v2", Some(1), Some(9), &[]));
        unread.funding_unknown = true;
        let kept = reconcile(vec![unread], &before, &Policy::default(), &mut Alerts::default());
        assert_eq!(kept[0].meta.latest_version.as_deref(), Some("v2"));
        assert_eq!(kept[0].meta.funding[0].url, "https://liberapay.com/tool");

        let gone = reconcile(
            vec![resolved(app("v2", Some(1), Some(9), &[]))],
            &before,
            &Policy::default(),
            &mut Alerts::default(),
        );
        assert!(gone[0].meta.funding.is_empty());
    }

    #[test]
    fn a_newer_release_replaces_the_previous_one_but_an_older_never_does() {
        let prev = app("v1", Some(1), Some(9), &[]);
        let before = BTreeMap::from([("tool".to_string(), prev.clone())]);
        let mut alerts = Alerts::default();
        let fresh = app("v2", Some(1), Some(9), &[]);
        assert_eq!(
            reconcile(vec![resolved(fresh.clone())], &before, &Policy::default(), &mut alerts),
            std::slice::from_ref(&fresh)
        );
        let older = app("v0.9", Some(1), Some(9), &[]);
        assert_eq!(
            reconcile(vec![resolved(older)], &before, &Policy::default(), &mut alerts),
            [prev]
        );
        assert!(alerts.0.is_empty());
    }
}
