//! Registry maintenance tool, run by GitHub Actions (and by maintainers).
//!
//!   rustyard-registry validate <registry-dir>
//!       Offline checks: every manifest parses and validates, ids match file
//!       names, no duplicate applications, incumbents are well-formed.
//!
//!   rustyard-registry build <registry-dir> <out.json> [previous.json] [--full] [--sample N] [--compat compat.json]
//!       Everything `validate` does, plus for each application: confirm the
//!       repository exists and is mainly Rust, fetch its metadata and newest
//!       release that is not blocked, check that
//!       release-asset matching is unambiguous on every target platform, and
//!       write the compact index clients download.
//!       Applications whose manifest is the same in `previous.json` are taken
//!       from there, which saves GitHub's hourly request limit; `--full` looks
//!       them all up, and `--sample N` also looks up N applications spread
//!       evenly over the registry, so a change to the lookup code meets real
//!       releases without the cost of a full build. Every application looked up is compared with
//!       `previous.json`: one whose repository was re-created or changed owner,
//!       or whose release files were replaced, stays at its previous entry.
//!       Those holds go to `alerts.md` next to `out.json`; warnings only to
//!       the log.
//!       Applications that are not established (see `policy::established`)
//!       are marked as new projects, and the file each platform installs is
//!       checked for a GitHub build attestation; files seen before keep the
//!       answer they had. Every application gets the Verified build badge
//!       when its downloaded files came from GitHub Actions in its repository
//!       (see `verified`). An application that cannot be looked up keeps its
//!       previous entry, with an alert, unless many fail at once.
//!
//!       With `--compat compat.json`, the compatibility tests there that
//!       describe each offered release go into the index (see `compat`);
//!       without it, tests already in the index are kept while they still
//!       describe the offered release.
//!
//!   rustyard-registry check <registry-dir> [<id>...]
//!       Everything `validate` does, plus the online checks of `build` for the
//!       named applications only. Writes nothing. Pull requests use it so a
//!       new manifest costs a few API requests instead of a full rebuild.
//!
//!   rustyard-registry partials <base-dir> <registry-dir> [<id>...]
//!       For the named applications, every partial alternative that differs
//!       from `<base-dir>` must have `notes`, `compared_on` and `checked`.
//!       Pull requests run it with the base branch's registry. Offline.
//!
//!   rustyard-registry suggest <registry-dir> <index.json> [<id>...] [--write | --ignore-claims]
//!       Drafts claims for the named applications, or every one in the
//!       index, from the README on their default branch, when it is
//!       Markdown, and their GitHub topics (see `suggest`), and prints them as TOML with the heading
//!       each sentence is under. Features an application already has a claim
//!       for get no draft. `--write` adds the drafts to the end of
//!       `claims/<id>.toml` and writes nothing for an application whose file
//!       would then fail the checks. `--ignore-claims` drafts every feature
//!       as if there were no claims yet, to compare drafts with them; it
//!       cannot write.
//!
//!   rustyard-registry quotes <registry-dir> [<id>...]
//!       Fetches the evidence of every claim with a quote and checks that the
//!       quote is on the page, or for an upstream claim on the repository
//!       itself, that it is one of its topics or in its description. A page
//!       is read as HTML when it starts as one or its link is not a Markdown
//!       file. A missing quote or a page that
//!       is gone (HTTP 404 or 410) fails the check; pages that cannot be
//!       fetched for another reason are listed apart and do not.
//!
//!   rustyard-registry attach <registry-dir> <index.json> <out.json>
//!       Writes `index.json` with the registry's features and claims in
//!       place of its own. Offline. CI uses it to test feature search on the
//!       bundled index, which has none.
//!
//! Set GITHUB_TOKEN to avoid the anonymous API rate limit.

use app_check::{review_files, sandbox_report, verdict};
use build::{attach, build};
use claims::{quotes, suggest_claims};
use resolve::check;
use rustyard_core::policy::{now_secs, rfc3339};
use std::path::Path;
use std::process::ExitCode;
use validate::{features, partials, validate};

#[path = "rustyard-registry/advisories.rs"]
mod advisories;
#[path = "rustyard-registry/app_check.rs"]
mod app_check;
#[path = "rustyard-registry/audit.rs"]
mod audit;
#[path = "rustyard-registry/build.rs"]
mod build;
#[path = "rustyard-registry/claims.rs"]
mod claims;
#[path = "rustyard-registry/icon.rs"]
mod icon;
#[path = "rustyard-registry/json.rs"]
mod json;
#[path = "rustyard-registry/new_projects.rs"]
mod new_projects;
#[path = "rustyard-registry/reconcile.rs"]
mod reconcile;
#[path = "rustyard-registry/release_files.rs"]
mod release_files;
#[path = "rustyard-registry/resolve.rs"]
mod resolve;
#[path = "rustyard-registry/review.rs"]
mod review;
#[cfg(test)]
#[path = "rustyard-registry/test_support.rs"]
mod test_support;
#[path = "rustyard-registry/validate.rs"]
mod validate;
#[path = "rustyard-registry/verified.rs"]
mod verified;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["validate", dir] => validate(Path::new(dir)).and_then(|(apps, inc, policy)| {
            let (features, claims) = features(Path::new(dir), &apps, &inc)?;
            println!(
                "{} manifests, {} incumbents, {} blocks, {} features and claims for {} applications are valid.",
                apps.len(),
                inc.len(),
                policy.block.len(),
                features.len(),
                claims.len()
            );
            Ok(())
        }),
        ["build", dir, out, rest @ ..] => match build_options(rest) {
            Some(o) => build(Path::new(dir), Path::new(out), &o),
            None => Err(vec![
                "usage: build <dir> <out.json> [previous.json] [--full] [--sample N] [--compat compat.json]".into(),
            ]),
        },
        ["check", dir, ids @ ..] => check(Path::new(dir), ids),
        ["review", dir, out, files @ ..] => review_files(Path::new(dir), Path::new(out), files),
        ["sandbox", review, runs, out] => sandbox_report(Path::new(review), Path::new(runs), Path::new(out)),
        ["bait"] => {
            for b in audit::BAIT {
                println!("{b}");
            }
            Ok(())
        }
        ["verdict", review, parts, others, out, rest @ ..]
            if rest.len() <= 1 && rest.iter().all(|a| *a == "--auto") =>
        {
            verdict(
                Path::new(review),
                Path::new(parts),
                Path::new(others),
                Path::new(out),
                !rest.is_empty(),
            )
        }
        ["partials", base, dir, ids @ ..] => partials(Path::new(base), Path::new(dir), ids, &rfc3339(now_secs())[..10]),
        ["suggest", dir, index, rest @ ..] => match suggest_options(rest) {
            Some(o) => suggest_claims(Path::new(dir), Path::new(index), &o),
            None => Err(vec![
                "usage: suggest <dir> <index.json> [<id>...] [--write | --ignore-claims]".into(),
            ]),
        },
        ["quotes", dir, ids @ ..] => quotes(Path::new(dir), ids),
        ["attach", dir, index, out] => attach(Path::new(dir), Path::new(index), Path::new(out)),
        _ => Err(vec![
            "usage: rustyard-registry validate <dir> | build <dir> <out.json> [previous.json] [--full] [--sample N] [--compat compat.json] | check <dir> [<id>...] | review <dir> <out.json> <manifest.toml>... | sandbox <review.json> <runs-dir> <out.json> | verdict <review.json> <parts-dir> <other-files.txt> <out.md> [--auto] | partials <base-dir> <dir> [<id>...] | suggest <dir> <index.json> [<id>...] [--write | --ignore-claims] | quotes <dir> [<id>...] | attach <dir> <index.json> <out.json>"
                .into(),
        ]),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(errors) => {
            for e in &errors {
                eprintln!("error: {e}");
            }
            ExitCode::FAILURE
        }
    }
}

struct BuildOptions<'a> {
    previous: Option<&'a Path>,
    full: bool,
    sample: usize,
    compat: Option<&'a Path>,
}

fn build_options<'a>(args: &[&'a str]) -> Option<BuildOptions<'a>> {
    let mut o = BuildOptions {
        previous: None,
        full: false,
        sample: 0,
        compat: None,
    };
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        match arg {
            "--full" => o.full = true,
            "--sample" => o.sample = args.next()?.parse().ok()?,
            "--compat" => o.compat = Some(Path::new(args.next()?)),
            flag if flag.starts_with("--") => return None,
            previous if o.previous.is_none() => o.previous = Some(Path::new(previous)),
            _ => return None,
        }
    }
    Some(o)
}

struct SuggestOptions<'a> {
    ids: Vec<&'a str>,
    write: bool,
    ignore_claims: bool,
}

fn suggest_options<'a>(args: &[&'a str]) -> Option<SuggestOptions<'a>> {
    let mut o = SuggestOptions {
        ids: Vec::new(),
        write: false,
        ignore_claims: false,
    };
    for arg in args {
        match *arg {
            "--write" => o.write = true,
            "--ignore-claims" => o.ignore_claims = true,
            flag if flag.starts_with("--") => return None,
            id => o.ids.push(id),
        }
    }
    (!(o.write && o.ignore_claims)).then_some(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drafts_made_without_the_claims_cannot_be_written() {
        let o = suggest_options(&["one", "two", "--write"]).unwrap();
        assert_eq!(o.ids, ["one", "two"]);
        assert!(o.write && !o.ignore_claims);
        assert!(suggest_options(&["one", "--ignore-claims"]).is_some_and(|o| o.ignore_claims));
        assert!(suggest_options(&["one", "--write", "--ignore-claims"]).is_none());
        assert!(suggest_options(&["--force"]).is_none());
    }

    #[test]
    fn build_takes_previous_full_sample_and_compat_in_any_order() {
        let o = build_options(&["prev.json", "--compat", "compat.json", "--full", "--sample", "40"]).unwrap();
        assert_eq!(o.previous, Some(Path::new("prev.json")));
        assert_eq!(o.compat, Some(Path::new("compat.json")));
        assert!(o.full);
        assert_eq!(o.sample, 40);
        assert_eq!(build_options(&[]).unwrap().sample, 0);
        assert!(build_options(&["--sample"]).is_none());
        assert!(build_options(&["--sample", "many"]).is_none());
        assert!(build_options(&["--compat"]).is_none());
        assert!(build_options(&["a.json", "b.json"]).is_none());
        assert!(build_options(&["--fast"]).is_none());
    }
}
