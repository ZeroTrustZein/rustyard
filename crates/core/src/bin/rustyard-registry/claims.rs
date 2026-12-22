//! Drafts feature claims from repositories, and checks the quotes of those
//! already in the registry.

use super::SuggestOptions;
use super::validate::{features, select, validate};
use rustyard_core::features::{Claim, Feature, Source as ClaimSource, State};
use rustyard_core::manifest::Manifest;
use rustyard_core::registry::Index;
use rustyard_core::{github, suggest};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;

/// What an application's repository says about it: its README at the
/// default branch's newest commit, and its topics.
struct RepoWords {
    commit: String,
    readme: Option<(String, String)>,
    topics: Vec<String>,
}

fn repo_words(owner: &str, repo: &str) -> Result<RepoWords, String> {
    let found = github::repo(owner, repo)
        .map_err(|e| e.to_string())?
        .ok_or("the repository is not on GitHub")?;
    let commit = github::head_commit(owner, repo, &found.default_branch)
        .map_err(|e| e.to_string())?
        .ok_or("the default branch has no commit")?;
    let readme = match github::readme_path(owner, repo, &commit).map_err(|e| e.to_string())? {
        Some(path) => github::raw_file(owner, repo, &commit, &path)
            .map_err(|e| e.to_string())?
            .map(|text| (path, text)),
        None => None,
    };
    Ok(RepoWords {
        commit,
        readme,
        topics: found.topics,
    })
}

/// Drafts claims for the named applications, or all in the index, from
/// their READMEs and GitHub topics, and prints them. With `write`, appends
/// them to each application's claims file once the whole file still passes
/// the checks.
pub(super) fn suggest_claims(dir: &Path, index: &Path, o: &SuggestOptions) -> Result<(), Vec<String>> {
    let (manifests, incumbents, _) = validate(dir)?;
    let (features, claims) = features(dir, &manifests, &incumbents)?;
    let bytes = std::fs::read(index).map_err(|e| vec![format!("{}: {e}", index.display())])?;
    let index = Index::parse(&bytes).map_err(|e| vec![format!("{}: {e}", index.display())])?;
    let missing: Vec<String> = o
        .ids
        .iter()
        .filter(|id| !index.apps.iter().any(|a| a.manifest.id == **id))
        .map(|id| format!("no application `{id}` in the index"))
        .collect();
    if !missing.is_empty() {
        return Err(missing);
    }
    let chosen = index
        .apps
        .iter()
        .filter(|a| o.ids.is_empty() || o.ids.contains(&a.manifest.id.as_str()));
    let (mut drafted, mut apps, mut errors) = (0, 0, Vec::new());
    for app in chosen {
        let id = app.manifest.id.as_str();
        let Some(manifest) = manifests.iter().find(|m| m.id == id) else {
            eprintln!("{id}: left out: not in {}", dir.join("apps").display());
            continue;
        };
        let Some((owner, repo)) = manifest.github() else {
            continue;
        };
        let mut words = match repo_words(owner, repo) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("{id}: could not fetch: {e}");
                errors.push(format!("{id}: could not fetch: {e}"));
                continue;
            }
        };
        if let Some((path, _)) = words.readme.as_ref().filter(|(path, _)| !suggest::is_markdown(path)) {
            eprintln!("{id}: {path} is not Markdown, so only the topics are read");
            words.readme = None;
        }
        let claimed: Vec<String> = match o.ignore_claims {
            true => Vec::new(),
            false => claims
                .get(id)
                .into_iter()
                .flatten()
                .chain(&app.meta.features)
                .map(|c| c.feature.clone())
                .collect(),
        };
        let repository = format!("https://github.com/{owner}/{repo}");
        let evidence = words
            .readme
            .as_ref()
            .map(|(path, _)| suggest::permalink(owner, repo, &words.commit, path));
        let sources = suggest::Sources {
            category: manifest.category.as_deref(),
            repository: &repository,
            readme: evidence.as_deref().zip(words.readme.as_ref().map(|(_, t)| t.as_str())),
            topics: &words.topics,
            claimed: &claimed,
        };
        let found = suggest::suggest(&features, &sources);
        if found.is_empty() {
            continue;
        }
        match suggestions_toml(id, &found) {
            Ok(text) => print!("{text}"),
            Err(e) => {
                errors.push(format!("{id}: {e}"));
                continue;
            }
        }
        drafted += found.len();
        apps += 1;
        if o.write
            && let Err(e) = append_claims(dir, manifest, &features, &found)
        {
            errors.extend(e);
        }
    }
    eprintln!("{drafted} suggested claims for {apps} applications.");
    if errors.is_empty() { Ok(()) } else { Err(errors) }
}

fn suggestions_toml(id: &str, found: &[suggest::Suggestion]) -> Result<String, String> {
    let mut out = format!("# {id}: {} suggested, for claims/{id}.toml\n", found.len());
    for s in found {
        let from = match (s.claim.source, s.headings.as_slice()) {
            (ClaimSource::Upstream, _) => "From the repository's GitHub topics".to_string(),
            (_, []) => "From the README, before any heading".to_string(),
            (_, headings) => format!("From the README, under \"{}\"", headings.join(" > ")),
        };
        out.push_str(&format!("\n# {from}\n{}", claim_toml(&s.claim)?));
    }
    out.push('\n');
    Ok(out)
}

/// The fields of a claim a draft has, in the order claims files use.
#[derive(Serialize)]
struct DraftEntry<'a> {
    state: State,
    source: ClaimSource,
    evidence: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    quote: Option<&'a str>,
}

fn claim_toml(claim: &Claim) -> Result<String, String> {
    let entry = DraftEntry {
        state: claim.state,
        source: claim.source,
        evidence: &claim.evidence,
        quote: claim.quote.as_deref(),
    };
    let table = BTreeMap::from([(claim.feature.as_str(), entry)]);
    toml::to_string(&table).map_err(|e| format!("`{}`: {e}", claim.feature))
}

/// Adds drafts to the end of `claims/<id>.toml`, leaving what is there as it
/// is. Writes nothing unless the whole file passes the checks.
fn append_claims(
    dir: &Path,
    manifest: &Manifest,
    features: &[Feature],
    found: &[suggest::Suggestion],
) -> Result<(), Vec<String>> {
    let name = format!("claims/{}.toml", manifest.id);
    let path = dir.join(&name);
    let mut text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(vec![format!("{name}: {e}")]),
    };
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    for s in found {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&claim_toml(&s.claim).map_err(|e| vec![format!("{name}: {e}")])?);
    }
    if let Err(errors) = rustyard_core::features::parse_claims(&text, manifest, features) {
        return Err(errors
            .into_iter()
            .map(|e| format!("{name}: {e}; nothing written"))
            .collect());
    }
    let written = std::fs::create_dir_all(dir.join("claims")).and_then(|()| std::fs::write(&path, text));
    written.map_err(|e| vec![format!("{name}: {e}")])?;
    eprintln!("{name}: added {}", found.len());
    Ok(())
}

/// Every quote in the claims of the named applications, or of all, must be
/// on its evidence page, or for an upstream claim on the repository itself
/// one of its topics or in its description. A page that is gone fails the
/// check; one that cannot be fetched for another reason is reported apart
/// and does not.
pub(super) fn quotes(dir: &Path, ids: &[&str]) -> Result<(), Vec<String>> {
    let (manifests, incumbents, _) = validate(dir)?;
    let (_, claims) = features(dir, &manifests, &incumbents)?;
    select(manifests, ids)?;
    let mut pages: BTreeMap<String, Evidence> = BTreeMap::new();
    let (mut found, mut missing, mut unfetched) = (0, Vec::new(), Vec::new());
    for (id, list) in claims
        .iter()
        .filter(|(id, _)| ids.is_empty() || ids.contains(&id.as_str()))
    {
        for claim in list {
            let Some(quote) = &claim.quote else {
                continue;
            };
            let repository = repository_evidence(claim);
            let key = match repository {
                Some((owner, repo)) => format!("repository {owner}/{repo}"),
                None => suggest::raw_url(&claim.evidence),
            };
            let evidence = pages.entry(key).or_insert_with(|| match repository {
                Some((owner, repo)) => match github::repo(owner, repo) {
                    Ok(Some(r)) => Evidence::Repository {
                        topics: r.topics,
                        description: r.description.unwrap_or_default(),
                    },
                    Ok(None) => Evidence::Gone,
                    Err(e) => Evidence::Unfetched(e.to_string()),
                },
                None => match github::page(&suggest::raw_url(&claim.evidence)) {
                    Ok(Some(text)) => Evidence::Text(text),
                    Ok(None) => Evidence::Gone,
                    Err(e) => Evidence::Unfetched(e.to_string()),
                },
            });
            match quote_check(quote, &claim.evidence, evidence) {
                QuoteCheck::Found => found += 1,
                QuoteCheck::Missing(why) => {
                    missing.push(format!("{id}/{}: {quote:?} {why} {}", claim.feature, claim.evidence))
                }
                QuoteCheck::Unchecked(e) => unfetched.push(format!("{id}/{}: {e}", claim.feature)),
            }
        }
    }
    for m in &missing {
        println!("missing: {m}");
    }
    for u in &unfetched {
        println!("could not fetch: {u}");
    }
    println!(
        "{found} quotes are on their pages, {} are not, and {} were not checked because their page could not be fetched.",
        missing.len(),
        unfetched.len()
    );
    match missing.len() {
        0 => Ok(()),
        n => Err(vec![format!("{n} quotes are not on their pages")]),
    }
}

/// What a quote is checked against.
enum Evidence {
    Text(String),
    /// A repository's GitHub topics and description.
    Repository {
        topics: Vec<String>,
        description: String,
    },
    /// The page or repository is gone: HTTP 404 or 410.
    Gone,
    /// The page could not be fetched, for this reason.
    Unfetched(String),
}

#[derive(Debug, PartialEq, Eq)]
enum QuoteCheck {
    Found,
    /// Why not, to put before the evidence link.
    Missing(&'static str),
    Unchecked(String),
}

/// Whether `quote` is in `evidence`, fetched from the link `url`.
fn quote_check(quote: &str, url: &str, evidence: &Evidence) -> QuoteCheck {
    match evidence {
        Evidence::Text(text) if suggest::quote_on_page(quote, text, url) => QuoteCheck::Found,
        Evidence::Text(_) => QuoteCheck::Missing("is not on"),
        Evidence::Repository { topics, description }
            if suggest::quote_in_topics(quote, topics) || suggest::quote_in_description(quote, description) =>
        {
            QuoteCheck::Found
        }
        Evidence::Repository { .. } => QuoteCheck::Missing("is neither a topic of nor in the description of"),
        Evidence::Gone => QuoteCheck::Missing("is quoted from a page that is gone:"),
        Evidence::Unfetched(e) => QuoteCheck::Unchecked(e.clone()),
    }
}

/// The repository whose topics or description a claim was drawn from: an
/// upstream claim whose evidence is the repository itself, as topic drafts
/// have.
fn repository_evidence(claim: &Claim) -> Option<(&str, &str)> {
    if claim.source != ClaimSource::Upstream {
        return None;
    }
    let rest = claim.evidence.strip_prefix("https://github.com/")?;
    let (owner, repo) = rest.strip_suffix('/').unwrap_or(rest).split_once('/')?;
    let plain = |s: &str| !s.is_empty() && !s.contains(['/', '#', '?']);
    (plain(owner) && plain(repo)).then_some((owner, repo))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::registry;

    #[test]
    fn drafts_are_added_after_the_claims_already_there_or_not_at_all() {
        let dir = registry("append", &[("one", "a/one")]);
        let features = vec![
            Feature {
                id: "themes".into(),
                name: "Themes".into(),
                aliases: Vec::new(),
                applies_to: Vec::new(),
                description: None,
                renamed_from: Vec::new(),
            },
            Feature {
                id: "tabs".into(),
                name: "Tabs".into(),
                aliases: Vec::new(),
                applies_to: Vec::new(),
                description: None,
                renamed_from: Vec::new(),
            },
        ];
        let (manifests, _, _) = validate(&dir).unwrap();
        let before = "[tabs]\nstate = \"no\"\nsource = \"maintainer\"\nevidence = \"https://github.com/a/one\"\nquote = \"No tabs\"";
        std::fs::create_dir_all(dir.join("claims")).unwrap();
        std::fs::write(dir.join("claims/one.toml"), before).unwrap();
        let draft = |evidence: &str| suggest::Suggestion {
            claim: Claim {
                feature: "themes".into(),
                state: State::Yes,
                source: ClaimSource::Extracted,
                evidence: evidence.into(),
                quote: Some("Pick a \"theme\".".into()),
                checked: None,
                note: None,
                os: Vec::new(),
            },
            headings: Vec::new(),
        };
        let bad = append_claims(&dir, &manifests[0], &features, &[draft("https://example.org/")]).unwrap_err();
        assert!(bad[0].contains("nothing written"), "{bad:?}");
        assert_eq!(std::fs::read_to_string(dir.join("claims/one.toml")).unwrap(), before);
        let evidence = "https://github.com/a/one/blob/0123abc/README.md";
        append_claims(&dir, &manifests[0], &features, &[draft(evidence)]).unwrap();
        let after = std::fs::read_to_string(dir.join("claims/one.toml")).unwrap();
        assert!(after.starts_with(&format!("{before}\n\n[themes]\n")), "{after}");
        let claims = rustyard_core::features::parse_claims(&after, &manifests[0], &features).unwrap();
        assert_eq!(claims[0].quote.as_deref(), Some("Pick a \"theme\"."));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_gone_page_or_a_missing_topic_fails_the_quote_check() {
        let readme = "https://github.com/o/r/blob/abc/README.md";
        let page = Evidence::Text("It has a TUI.".into());
        assert_eq!(quote_check("It has a TUI.", readme, &page), QuoteCheck::Found);
        assert!(matches!(
            quote_check("tui", readme, &Evidence::Text("intuitive".into())),
            QuoteCheck::Missing(_)
        ));
        assert!(matches!(
            quote_check("It has a TUI.", readme, &Evidence::Gone),
            QuoteCheck::Missing(_)
        ));
        let root = "https://github.com/o/r";
        let repository = Evidence::Repository {
            topics: vec!["cli".into(), "tui".into()],
            description: "A cat(1) clone with wings.".into(),
        };
        assert_eq!(quote_check("tui", root, &repository), QuoteCheck::Found);
        assert_eq!(
            quote_check("A cat(1) clone with wings.", root, &repository),
            QuoteCheck::Found
        );
        assert!(matches!(quote_check("mcp", root, &repository), QuoteCheck::Missing(_)));
        assert!(matches!(
            quote_check("clone with win", root, &repository),
            QuoteCheck::Missing(_)
        ));
        let offline = Evidence::Unfetched("timed out".into());
        assert_eq!(
            quote_check("tui", root, &offline),
            QuoteCheck::Unchecked("timed out".into())
        );
    }

    #[test]
    fn a_markdown_readme_that_shows_html_is_read_as_markdown() {
        let page = Evidence::Text("# Tpl\n\nIt writes `<html>` and has [themes][t].\n\n[t]: https://x/themes\n".into());
        let readme = "https://github.com/o/r/blob/abc/README.md";
        assert_eq!(
            quote_check("It writes <html> and has themes.", readme, &page),
            QuoteCheck::Found
        );
        let html = Evidence::Text("<!-- built -->\n<head></head><p>It has <b>themes</b>.</p>".into());
        assert_eq!(
            quote_check("It has themes.", "https://example.org/docs/", &html),
            QuoteCheck::Found
        );
    }

    #[test]
    fn upstream_claims_on_the_repository_are_checked_against_its_topics() {
        let claim = |source, evidence: &str| Claim {
            feature: "tui".into(),
            state: State::Yes,
            source,
            evidence: evidence.into(),
            quote: Some("tui".into()),
            checked: None,
            note: None,
            os: Vec::new(),
        };
        let root = claim(ClaimSource::Upstream, "https://github.com/o/r");
        assert_eq!(repository_evidence(&root), Some(("o", "r")));
        assert_eq!(
            repository_evidence(&claim(ClaimSource::Upstream, "https://github.com/o/r/")),
            Some(("o", "r"))
        );
        let file = claim(ClaimSource::Upstream, "https://github.com/o/r/blob/abc/README.md");
        assert_eq!(repository_evidence(&file), None);
        assert_eq!(
            repository_evidence(&claim(ClaimSource::Extracted, "https://github.com/o/r")),
            None
        );
    }
}
