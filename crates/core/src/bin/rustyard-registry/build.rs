//! Writes the index: reuses unchanged entries, looks up the rest and applies
//! the holds.

use super::BuildOptions;
use super::json::write_json;
use super::new_projects::{
    GitHubReleases, SCAN_BUDGET, check_attestations, hold_unscanned_releases, hold_weaker_releases,
};
use super::reconcile::{Alerts, keep_failed, reconcile, release_blocked};
use super::resolve::resolve_each;
use super::validate::{features, validate, without_blocked};
use super::{advisories, review, verified};
use rustyard_core::manifest::Manifest;
use rustyard_core::policy::{Policy, established, large, now_secs, rfc3339};
use rustyard_core::registry::{App, Index, SCHEMA};
use rustyard_core::{assets, compat, github, self_update};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Split off the applications that `previous` already has with the same
/// manifest and a release that is not blocked. The rest must be looked up.
fn reuse(manifests: Vec<Manifest>, previous: Vec<App>, policy: &Policy) -> (Vec<App>, Vec<Manifest>) {
    let mut known: BTreeMap<String, App> = previous.into_iter().map(|a| (a.manifest.id.clone(), a)).collect();
    let (mut same, mut changed) = (Vec::new(), Vec::new());
    for m in manifests {
        match known.remove(&m.id) {
            Some(mut a) if same_manifest(&a, &m) && !release_blocked(&a, policy) => {
                relabel(&mut a, now_secs());
                same.push(a)
            }
            _ => changed.push(m),
        }
    }
    (same, changed)
}

/// The index's copy of a manifest leaves out what it carries in `meta`.
fn same_manifest(previous: &App, m: &Manifest) -> bool {
    let mut known = previous.manifest.clone();
    known.unofficial.clone_from(&previous.meta.unofficial);
    known.keywords.clone_from(&previous.meta.keywords);
    known == *m
}

/// A reused entry gets its New project and Large repo labels from what it
/// already knows, so they change without a full build when a project comes of age.
fn relabel(app: &mut App, now: u64) {
    if let Some(created) = app.meta.created_at.as_deref() {
        app.meta.new_project = !established(app.meta.stars, Some(created), now);
        app.meta.large_repo = large(app.meta.stars, Some(created), now);
    }
}

/// `n` application ids spread evenly over the registry, the same ones for
/// the same registry.
fn sample(manifests: &[Manifest], n: usize) -> BTreeSet<String> {
    let mut ids: Vec<&str> = manifests.iter().map(|m| m.id.as_str()).collect();
    ids.sort_unstable();
    if n == 0 || ids.is_empty() {
        return BTreeSet::new();
    }
    let step = (ids.len() / n).max(1);
    ids.into_iter().step_by(step).take(n).map(str::to_string).collect()
}

/// `index` with the features and claims of the registry in `dir` in place
/// of its own, offline. CI uses it to test feature search on a real index.
pub(super) fn attach(dir: &Path, index: &Path, out: &Path) -> Result<(), Vec<String>> {
    let (manifests, incumbents, _) = validate(dir)?;
    let (features, mut claims) = features(dir, &manifests, &incumbents)?;
    let at = |e: String| vec![format!("{}: {e}", index.display())];
    let bytes = std::fs::read(index).map_err(|e| at(e.to_string()))?;
    let mut index = Index::parse(&bytes).map_err(|e| at(e.to_string()))?;
    for app in &mut index.apps {
        app.meta.features = claims.remove(app.id()).unwrap_or_default();
    }
    index.features = features;
    index.validate().map_err(|e| vec![e.to_string()])?;
    write_json(out, &index)
}

pub(super) fn build(dir: &Path, out: &Path, options: &BuildOptions) -> Result<(), Vec<String>> {
    let BuildOptions {
        previous,
        full,
        sample: sample_size,
        compat,
    } = *options;
    let (manifests, incumbents, policy) = validate(dir)?;
    let (features, mut claims) = features(dir, &manifests, &incumbents)?;
    let compat = match compat {
        Some(p) => {
            let at = |e: String| vec![format!("{}: {e}", p.display())];
            let bytes = std::fs::read(p).map_err(|e| at(e.to_string()))?;
            Some(compat::Results::parse(&bytes).map_err(|e| at(e.to_string()))?)
        }
        None => None,
    };
    let previous = match previous {
        Some(p) => {
            let at = |e: String| vec![format!("{}: {e}", p.display())];
            let bytes = std::fs::read(p).map_err(|e| at(e.to_string()))?;
            Index::parse(&bytes).map_err(|e| at(e.to_string()))?.apps
        }
        None => Vec::new(),
    };
    let before: BTreeMap<String, App> = previous.iter().map(|a| (a.manifest.id.clone(), a.clone())).collect();
    let manifests = without_blocked(manifests, &policy);
    let (mut apps, changed) = if full {
        (Vec::new(), manifests)
    } else {
        let sampled = sample(&manifests, sample_size);
        let (fresh, rest): (Vec<_>, Vec<_>) = manifests.into_iter().partition(|m| sampled.contains(&m.id));
        let (apps, mut changed) = reuse(rest, previous, &policy);
        changed.extend(fresh);
        (apps, changed)
    };
    println!("{} applications unchanged, {} to look up", apps.len(), changed.len());
    let mut alerts = Alerts::default();
    let (mut resolved, failed) = resolve_each(changed, &policy);
    apps.extend(keep_failed(failed, &before, &policy, &mut alerts)?);
    let mut budget = verified::BUDGET;
    verified::mark(&mut resolved, &before, &mut verified::GitHub, &mut budget);
    let db = if resolved.is_empty() {
        None
    } else {
        advisories::Db::download()
            .inspect_err(|e| println!("advisory database not read, so apps keep their advisories: {e}"))
            .ok()
    };
    advisories::mark(
        &mut resolved,
        &before,
        db.as_ref(),
        &mut advisories::GitHub,
        &mut advisories::CratesIo::default(),
    );
    apps.extend(reconcile(resolved, &before, &policy, &mut alerts));
    if let Some(a) = apps.iter().find(|a| release_blocked(a, &policy)) {
        return Err(vec![format!("{}: the index would offer a blocked release", a.id())]);
    }
    check_attestations(&mut apps, &before, &mut |owner, repo, sha| {
        github::attested(owner, repo, sha).map_err(|e| e.to_string())
    });
    hold_weaker_releases(&mut apps, &before, &policy, &mut alerts);
    match review::VirusTotal::from_env() {
        Some(mut vt) => {
            let mut budget = SCAN_BUDGET;
            hold_unscanned_releases(
                &mut apps,
                &before,
                &policy,
                &mut alerts,
                &mut vt,
                &mut budget,
                &mut GitHubReleases,
            );
        }
        None => println!("VIRUSTOTAL_API_KEY is not set: new releases are offered without a scan"),
    }
    let rustyard = github::latest_release(self_update::OWNER, self_update::REPO)
        .map_err(|e| vec![format!("Rustyard's own release: {e}")])?
        .map(|r| self_update::Release {
            version: r.tag_name.clone(),
            assets: r.assets(),
        });
    // After `reconcile`, so changes are compared with every file of the fresh release.
    for a in &mut apps {
        assets::prune(&a.manifest, &mut a.meta.assets);
        a.meta.tested = tests_of(a, compat.as_ref());
        a.meta.features = claims.remove(a.id()).unwrap_or_default();
    }
    apps.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    let index = Index {
        schema: SCHEMA,
        generated_at: rfc3339(now_secs()),
        apps,
        incumbents,
        rustyard,
        blocked: policy.block.clone(),
        features,
    };
    index.validate().map_err(|e| vec![e.to_string()])?;
    let json = serde_json::to_string(&index).map_err(|e| vec![e.to_string()])?;
    std::fs::write(out, json + "\n").map_err(|e| vec![format!("{}: {e}", out.display())])?;
    println!("wrote {} applications to {}", index.apps.len(), out.display());
    let alerts_file = out.with_file_name("alerts.md");
    if alerts.0.is_empty() {
        let _ = std::fs::remove_file(&alerts_file);
    } else {
        std::fs::write(&alerts_file, alerts.markdown()).map_err(|e| vec![format!("{}: {e}", alerts_file.display())])?;
        println!(
            "{} applications need a maintainer: see {}",
            alerts.0.len(),
            alerts_file.display()
        );
    }
    Ok(())
}

/// The compatibility tests that describe what `app` offers: from `compat`
/// when the build has the results file, else those it already carries.
fn tests_of(app: &App, compat: Option<&compat::Results>) -> Vec<compat::Report> {
    match compat {
        Some(results) => results.current(app),
        None => app.meta.tested.iter().filter(|r| r.describes(app)).cloned().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{SHA, TAR, app, new_project};
    use rustyard_core::platform::{Os, Platform};
    use rustyard_core::registry::bundled;

    #[test]
    fn only_changed_manifests_are_looked_up() {
        let previous = Index::parse(bundled().as_bytes()).unwrap().apps;
        let mut manifests: Vec<_> = previous.iter().map(|a| a.manifest.clone()).collect();
        manifests[0].name.push('!');
        manifests[1].id = "new-app".into();
        let (same, changed) = reuse(manifests, previous.clone(), &Policy::default());
        assert_eq!(same, previous[2..]);
        assert_eq!(changed.len(), 2);
    }

    #[test]
    fn an_entry_with_unofficial_and_keywords_is_reused_until_they_change() {
        let mut m = app("v1", Some(1), Some(9), &[]).manifest;
        m.unofficial = Some("Discord".into());
        m.keywords = vec!["chat".into()];
        let mut prev = app("v1", Some(1), Some(9), &[]);
        prev.meta.unofficial.clone_from(&m.unofficial);
        prev.meta.keywords.clone_from(&m.keywords);
        assert!(same_manifest(&prev, &m));
        m.keywords.push("voice".into());
        assert!(!same_manifest(&prev, &m));
    }

    #[test]
    fn reused_entries_are_relabelled() {
        let mut a = new_project(&[TAR]);
        a.meta.new_project = false;
        a.meta.stars = 5;
        a.meta.created_at = Some("2026-12-01T00:00:00Z".into());
        relabel(&mut a, 1_797_500_000);
        assert!(a.meta.new_project);
        a.meta.stars = 500;
        a.meta.created_at = Some("2024-01-01T00:00:00Z".into());
        relabel(&mut a, 1_797_500_000);
        assert!(!a.meta.new_project);
        assert!(!a.meta.large_repo);
        a.meta.stars = 12_000;
        relabel(&mut a, 1_797_500_000);
        assert!(a.meta.large_repo);
        a.meta.created_at = None;
        a.meta.new_project = true;
        relabel(&mut a, 1_797_500_000);
        assert!(a.meta.new_project);
    }

    #[test]
    fn a_newly_blocked_release_is_looked_up_again() {
        let previous = vec![app("v1", None, None, &[])];
        let manifests = vec![previous[0].manifest.clone()];
        let policy =
            Policy::parse("[[block]]\napp = \"tool\"\nversions = [\"v1\"]\nreason = \"x\"\ndate = \"2026-12-17\"\n")
                .unwrap();
        let (same, changed) = reuse(manifests.clone(), previous.clone(), &policy);
        assert!(same.is_empty());
        assert_eq!(changed.len(), 1);
        assert_eq!(reuse(manifests, previous, &Policy::default()).0.len(), 1);
    }

    #[test]
    fn a_sample_is_spread_over_the_registry_and_the_same_each_time() {
        let manifests: Vec<Manifest> = Index::parse(bundled().as_bytes())
            .unwrap()
            .apps
            .into_iter()
            .map(|a| a.manifest)
            .collect();
        let picked = sample(&manifests, 10);
        assert_eq!(picked.len(), 10);
        assert_eq!(picked, sample(&manifests, 10));
        let mut ids: Vec<&str> = manifests.iter().map(|m| m.id.as_str()).collect();
        ids.sort_unstable();
        let last = ids.iter().rposition(|id| picked.contains(*id)).unwrap();
        assert!(last >= ids.len() * 8 / 10, "the sample reaches the end of the alphabet");
        assert!(sample(&manifests, 0).is_empty());
        assert_eq!(sample(&manifests, 10_000).len(), manifests.len());
    }

    #[test]
    fn the_index_carries_only_tests_of_the_offered_release() {
        use rustyard_core::platform::Arch;
        let linux = Platform {
            os: Os::Linux,
            arch: Arch::X86_64,
        };
        let test = |version: &str| compat::Report {
            platform: linux,
            version: version.into(),
            sha256: Some(SHA.into()),
            outcome: compat::Outcome::Starts,
            tested_at: "2026-12-18T10:00:00Z".into(),
            detail: None,
        };
        let digest = format!("sha256:{SHA}");
        let mut a = app("v2", None, None, &[(TAR, &digest)]);
        let mut results = compat::Results::new();
        results.record("tool", test("v1"));
        assert!(tests_of(&a, Some(&results)).is_empty());
        results.record("tool", test("v2"));
        assert_eq!(tests_of(&a, Some(&results)), vec![test("v2")]);

        a.meta.tested = vec![test("v2")];
        assert_eq!(tests_of(&a, None), vec![test("v2")], "kept without a results file");
        a.meta.latest_version = Some("v3".into());
        assert!(tests_of(&a, None).is_empty(), "dropped once a newer release is offered");
    }
}
