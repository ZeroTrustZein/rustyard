//! The Verified build badge. An app has it when every file Rustyard
//! downloads for its offered release passes the New app check's Provenance
//! rule: GitHub attests its build, or GitHub Actions uploaded it from a tag
//! on the repository's default branch. Every release is checked again, so
//! the badge follows the app rather than the day it was listed.

use super::release_files::offered_files;
use super::resolve::Resolved;
use rustyard_core::github;
use rustyard_core::manifest::Source;
use rustyard_core::registry::App;
use rustyard_core::virustotal;
use std::collections::BTreeMap;

/// GitHub requests one build may spend on the badge. A full build already
/// uses about half of the 1,000 an hour GitHub allows; apps past the budget
/// are looked up by a later build.
pub const BUDGET: u32 = 250;

pub trait Proof {
    fn attested(&mut self, owner: &str, repo: &str, sha256: &str) -> Result<bool, String>;
    fn tag_on_branch(&mut self, owner: &str, repo: &str, branch: &str, tag: &str) -> Result<bool, String>;
}

pub struct GitHub;

impl Proof for GitHub {
    fn attested(&mut self, owner: &str, repo: &str, sha256: &str) -> Result<bool, String> {
        github::attested(owner, repo, sha256).map_err(|e| e.to_string())
    }
    fn tag_on_branch(&mut self, owner: &str, repo: &str, branch: &str, tag: &str) -> Result<bool, String> {
        github::tag_on_branch(owner, repo, branch, tag).map_err(|e| e.to_string())
    }
}

/// Set `verified_build` on each looked-up app. An app whose offered files
/// are the same as in `before` keeps the answer it had.
pub fn mark(resolved: &mut [Resolved], before: &BTreeMap<String, App>, proof: &mut dyn Proof, budget: &mut u32) {
    for r in resolved {
        let known = before
            .get(r.app.id())
            .filter(|prev| prev.meta.verified_build.is_some() && same_files(prev, &r.app));
        r.app.meta.verified_build = match known {
            Some(prev) => prev.meta.verified_build,
            None => look_up(r, proof, budget),
        };
    }
}

/// Each file Rustyard downloads: its name and, when GitHub gave one, its sha256.
fn downloads(app: &App) -> Vec<(String, Option<String>)> {
    offered_files(&app.manifest, &app.meta.assets)
        .into_iter()
        .map(|f| {
            let sha = f
                .digest
                .as_deref()
                .and_then(virustotal::sha256_of)
                .map(str::to_ascii_lowercase);
            (f.name, sha)
        })
        .collect()
}

fn same_files(a: &App, b: &App) -> bool {
    a.meta.latest_version == b.meta.latest_version && downloads(a) == downloads(b)
}

fn look_up(r: &Resolved, proof: &mut dyn Proof, budget: &mut u32) -> Option<bool> {
    let app = &r.app;
    let from_elsewhere = app
        .manifest
        .install
        .values()
        .any(|ov| matches!(ov.source(), Ok(Source::Url(_))));
    if from_elsewhere {
        return Some(false);
    }
    let files = downloads(app);
    if files.is_empty() {
        return None;
    }
    let (owner, repo) = app.manifest.github()?;
    let tag = app.meta.latest_version.as_deref()?;
    let mut spend = || (*budget > 0).then(|| *budget -= 1);
    let mut tag_on_branch = None;
    for (name, sha) in &files {
        if r.by_actions.contains(name) {
            let on_branch = match tag_on_branch {
                Some(known) => known,
                None => {
                    spend()?;
                    let known = proof.tag_on_branch(owner, repo, &r.default_branch, tag).ok()?;
                    tag_on_branch = Some(known);
                    known
                }
            };
            if on_branch {
                continue;
            }
        }
        let Some(sha) = sha else {
            return Some(false);
        };
        spend()?;
        if !proof.attested(owner, repo, sha).ok()? {
            return Some(false);
        }
    }
    Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustyard_core::assets::Asset;
    use rustyard_core::manifest::Manifest;
    use rustyard_core::registry::Meta;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const LINUX: &str = "tool-x86_64-unknown-linux-musl.tar.gz";
    const WINDOWS: &str = "tool-x86_64-pc-windows-msvc.zip";

    #[derive(Default)]
    struct Fake {
        attested: Vec<&'static str>,
        on_branch: bool,
        calls: u32,
        fails: bool,
    }

    impl Proof for Fake {
        fn attested(&mut self, _: &str, _: &str, sha: &str) -> Result<bool, String> {
            self.calls += 1;
            if self.fails {
                return Err("rate limited".into());
            }
            Ok(self.attested.contains(&sha))
        }
        fn tag_on_branch(&mut self, _: &str, _: &str, _: &str, _: &str) -> Result<bool, String> {
            self.calls += 1;
            if self.fails {
                return Err("rate limited".into());
            }
            Ok(self.on_branch)
        }
    }

    fn resolved(version: &str, by_actions: &[&str]) -> Resolved {
        let manifest = Manifest::parse(
            "name = \"tool\"\nrepository = \"https://github.com/a/tool\"\nalternatives_to = [\"grep\"]\ncategory = \"terminal\"\n",
            "tool",
        )
        .unwrap();
        let asset = |name: &str, sha: &str| Asset {
            name: name.into(),
            url: format!("https://github.com/a/tool/releases/download/{version}/{name}"),
            size: 1,
            digest: Some(format!("sha256:{sha}")),
        };
        Resolved {
            app: App {
                manifest,
                meta: Meta {
                    latest_version: Some(version.into()),
                    assets: vec![asset(LINUX, A), asset(WINDOWS, B)],
                    ..Meta::default()
                },
            },
            report: Vec::new(),
            warn: Vec::new(),
            funding_unknown: false,
            by_actions: by_actions.iter().map(|s| s.to_string()).collect(),
            default_branch: "main".into(),
        }
    }

    fn run(r: &mut Resolved, before: &[App], proof: &mut Fake, budget: u32) -> Option<bool> {
        let before = before.iter().map(|a| (a.id().to_string(), a.clone())).collect();
        let mut budget = budget;
        mark(std::slice::from_mut(r), &before, proof, &mut budget);
        r.app.meta.verified_build
    }

    #[test]
    fn files_uploaded_by_actions_from_the_default_branch_are_verified_with_one_request() {
        let mut gh = Fake {
            on_branch: true,
            ..Fake::default()
        };
        assert_eq!(run(&mut resolved("v1", &[LINUX, WINDOWS]), &[], &mut gh, 9), Some(true));
        assert_eq!(gh.calls, 1);
    }

    #[test]
    fn a_file_uploaded_by_hand_needs_an_attestation() {
        let mut gh = Fake {
            on_branch: true,
            ..Fake::default()
        };
        assert_eq!(run(&mut resolved("v1", &[LINUX]), &[], &mut gh, 9), Some(false));
        let mut gh = Fake {
            on_branch: true,
            attested: vec![B],
            ..Fake::default()
        };
        assert_eq!(run(&mut resolved("v1", &[LINUX]), &[], &mut gh, 9), Some(true));
    }

    #[test]
    fn actions_on_another_branch_is_not_enough() {
        let mut gh = Fake::default();
        assert_eq!(
            run(&mut resolved("v1", &[LINUX, WINDOWS]), &[], &mut gh, 9),
            Some(false)
        );
        let mut gh = Fake {
            attested: vec![A, B],
            ..Fake::default()
        };
        assert_eq!(run(&mut resolved("v1", &[LINUX, WINDOWS]), &[], &mut gh, 9), Some(true));
    }

    #[test]
    fn the_same_files_keep_their_answer_and_a_new_release_is_asked_again() {
        let mut prev = resolved("v1", &[]).app;
        prev.meta.verified_build = Some(true);
        let mut gh = Fake::default();
        assert_eq!(run(&mut resolved("v1", &[]), &[prev.clone()], &mut gh, 9), Some(true));
        assert_eq!(gh.calls, 0);
        assert_eq!(run(&mut resolved("v2", &[]), &[prev], &mut gh, 9), Some(false));
        assert!(gh.calls > 0);
    }

    #[test]
    fn no_answer_is_unknown_and_asked_again_next_time() {
        let mut gh = Fake {
            fails: true,
            ..Fake::default()
        };
        assert_eq!(run(&mut resolved("v1", &[LINUX, WINDOWS]), &[], &mut gh, 9), None);
        let mut gh = Fake {
            on_branch: true,
            ..Fake::default()
        };
        assert_eq!(run(&mut resolved("v1", &[LINUX, WINDOWS]), &[], &mut gh, 0), None);
        assert_eq!(gh.calls, 0);
        let unknown = resolved("v1", &[LINUX, WINDOWS]).app;
        assert_eq!(
            run(&mut resolved("v1", &[LINUX, WINDOWS]), &[unknown], &mut gh, 9),
            Some(true)
        );
    }

    #[test]
    fn nothing_to_download_has_no_badge_either_way() {
        let mut r = resolved("v1", &[]);
        r.app.meta.assets.clear();
        assert_eq!(run(&mut r, &[], &mut Fake::default(), 9), None);
    }

    #[test]
    fn a_file_without_a_digest_needs_actions_to_have_uploaded_it() {
        let mut r = resolved("v1", &[LINUX, WINDOWS]);
        r.app.meta.assets.iter_mut().for_each(|a| a.digest = None);
        let mut gh = Fake {
            on_branch: true,
            ..Fake::default()
        };
        assert_eq!(run(&mut r, &[], &mut gh, 9), Some(true));
        let mut r = resolved("v1", &[LINUX]);
        r.app.meta.assets.iter_mut().for_each(|a| a.digest = None);
        assert_eq!(run(&mut r, &[], &mut gh, 9), Some(false));
    }
}
