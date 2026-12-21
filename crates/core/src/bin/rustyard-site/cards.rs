//! An application's card and the labels on it.

use crate::home::ink;
use crate::layout::star_count;
use crate::text::{esc, updated_at};
use rustyard_core::manifest::Relation;
use rustyard_core::platform::Os;
use rustyard_core::registry::{App, Index};
use rustyard_core::version;
use std::fmt::Write;

/// The app's logo, from the site's own copy (see [`crate::pictures::local_icons`]), or its
/// first letter.
pub(super) fn tile(app: &App) -> String {
    match app.meta.icon.as_deref().filter(|u| u.starts_with("/icons/")) {
        Some(url) => format!(
            r#"<img class="tile" src="{}" width="44" height="44" alt="" loading="lazy">"#,
            esc(url)
        ),
        None => letter_tile(&app.manifest.name),
    }
}

/// The first letter of `name`, where there is no logo to show.
fn letter_tile(name: &str) -> String {
    let letter: String = name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    format!(r#"<span class="tile" aria-hidden="true">{}</span>"#, esc(&letter))
}

/// What an application replaces, by display name.
pub(super) fn replaces(index: &Index, app: &App) -> Vec<String> {
    app.manifest
        .alternatives_to
        .iter()
        .map(|a| index.incumbent_name(a.name()).to_string())
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Card,
    Page,
}

/// The labels on an app. The store window leaves out how the app was built
/// (Verified build, Unverified build, Large repo) and Vulnerable
/// dependencies: the app's page explains them.
pub(super) fn flags(app: &App, place: Place) -> String {
    let mut flag = String::new();
    if let Some(note) = app.unofficial_note() {
        let _ = write!(flag, r#" <span class="flag" title="{}">Unofficial</span>"#, esc(&note));
    }
    if let Some(note) = app.partial_rust_note() {
        let _ = write!(
            flag,
            r#" <span class="flag part" title="{}">Partly Rust · {}%</span>"#,
            esc(&note),
            app.meta.rust_percent
        );
    }
    if let Some(note) = app.new_project_note() {
        let _ = write!(
            flag,
            r#" <span class="flag new" title="{}">New project</span>"#,
            esc(&note)
        );
    }
    if place == Place::Page {
        if let Some(note) = app.verified_build_note() {
            let _ = write!(
                flag,
                r#" <span class="flag ok" title="{}">Verified build</span>"#,
                esc(&note)
            );
        }
        if let Some(note) = app.unverified_build_note() {
            let _ = write!(
                flag,
                r#" <span class="flag" title="{}">Unverified build</span>"#,
                esc(&note)
            );
        }
        if let Some(note) = app.large_repo_note() {
            let _ = write!(
                flag,
                r#" <span class="flag large" title="{}">Large repo</span>"#,
                esc(&note)
            );
        }
        if let Some(note) = app.advisories_note() {
            let _ = write!(
                flag,
                r#" <span class="flag" title="{}">Vulnerable dependencies</span>"#,
                esc(&note)
            );
        }
    }
    flag
}

/// The systems an app runs on, as Rustyard's keys: "windows macos linux".
fn os_keys(app: &App) -> String {
    Os::ALL
        .iter()
        .filter(|o| app.supports(**o))
        .map(|o| o.key())
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn card(index: &Index, app: &App) -> String {
    let direct = app.manifest.overall_relation() == Relation::Direct;
    card_replacing(app, &replaces(index, app), direct)
}

/// A release tag as a card shows it: "v1.2.3" for a plain version, and the
/// tag as published when it names more than the version, like
/// "rust-v0.179.0".
pub(super) fn card_version(tag: &str) -> String {
    let shown = version::display(tag);
    if shown.starts_with(|c: char| c.is_ascii_digit()) {
        format!("v{shown}")
    } else {
        shown.to_string()
    }
}

/// A card that says what the app is to `old` in the app's words: "Drop-in
/// for grep." or "Like VS Code.". crates/site-web swaps the names in `<s>` for
/// the one a search matched, and the lead with them.
pub(super) fn card_replacing(app: &App, old: &[String], direct: bool) -> String {
    let (struck, lead) = if direct {
        ("<s>", DROP_IN_LEAD)
    } else {
        (r#"<s class="partial">"#, SIMILAR_LEAD)
    };
    let updated = updated_at(app);
    let rust = match (app.meta.rust_percent, app.partial_rust_note()) {
        (0, _) => String::new(),
        (p, Some(note)) => format!(r#"<span title="{}">{p}% Rust</span>"#, esc(&note)),
        (p, None) => format!("<span>{p}% Rust</span>"),
    };
    let ver = app
        .meta
        .latest_version
        .as_deref()
        .map(|v| format!(r#"<span class="ver">{}</span>"#, esc(&card_version(v))))
        .unwrap_or_default();
    format!(
        r#"<a class="card ink-{ink}" href="/apps/{id}/" data-id="{id}" data-stars="{n}" data-updated="{updated}" data-name="{sort}" data-os="{os}" data-category="{cat}"><span class="card-top">{tile}{notes}</span><span class="what"><strong>{name}</strong><span class="for">{lead}{struck}{old}</s>.</span><span class="about">{about}</span></span><span class="meta">{stars}{rust}{ver}</span></a>
"#,
        ink = ink(app.manifest.category.as_deref().unwrap_or_default()),
        id = esc(app.id()),
        n = app.meta.stars,
        updated = esc(updated.unwrap_or_default()),
        sort = esc(&app.manifest.name.to_lowercase()),
        os = os_keys(app),
        cat = esc(app.manifest.category.as_deref().unwrap_or_default()),
        tile = tile(app),
        notes = card_labels(app),
        old = esc(&old.join(", ")),
        name = esc(&app.manifest.name),
        about = esc(app.description()),
        stars = star_count(app.meta.stars),
    )
}

const DROP_IN_LEAD: &str = r#"<span class="lead" title="Same job, same way of working.">Drop-in for </span>"#;
const SIMILAR_LEAD: &str = r#"<span class="lead" title="Covers much of the same, but works its own way.">Like </span>"#;

/// Unofficial, New project and Verified build
/// as quiet words beside a card's logo, each explained on hover.
fn card_labels(app: &App) -> String {
    let labels: String = [
        app.unofficial_note().map(|n| ("Unofficial", n)),
        app.new_project_note().map(|n| ("New", n)),
        app.verified_build_note().map(|n| ("Verified build", n)),
    ]
    .into_iter()
    .flatten()
    .map(|(word, note)| format!(r#"<span class="note" title="{}">{word}</span>"#, esc(&note)))
    .collect();
    if labels.is_empty() {
        return labels;
    }
    format!(r#"<span class="notes">{labels}</span>"#)
}

/// How closely an alternative matches, in the app's words: a drop-in, or
/// something similar that works its own way.
pub(super) fn relation_badge(r: Relation) -> &'static str {
    match r {
        Relation::Direct => {
            r#"<span class="rel direct"><span class="mark" aria-hidden="true"></span><strong>Drop-in</strong>: same job, same way of working.</span>"#
        }
        Relation::Partial => {
            r#"<span class="rel partial"><span class="mark" aria-hidden="true"></span><strong>Similar</strong>: covers much of the same, but works its own way.</span>"#
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate::pages;
    use crate::people::Faces;
    use rustyard_core::manifest::Alternative;
    use rustyard_core::registry::bundled;

    /// A card for an app in `category` with `percent` Rust that replaces one program.
    fn card_in(category: Option<&str>, percent: u8, relation: Relation) -> String {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let mut app = index.apps.remove(0);
        app.manifest.category = category.map(String::from);
        app.meta.rust_percent = percent;
        app.manifest.alternatives_to = vec![Alternative::Detailed {
            name: "Some Program".into(),
            relation,
            notes: None,
            compared_on: None,
            checked: None,
        }];
        card(&index, &app)
    }

    #[test]
    fn a_cards_edge_follows_its_category_and_its_label_what_it_replaces() {
        const DIRECT: &str = "</span><s>Some Program</s>.";
        const PARTIAL: &str = r#"</span><s class="partial">Some Program</s>."#;
        for (category, percent, relation, ink, label) in [
            (Some("productivity"), 94, Relation::Direct, "rust", DIRECT),
            (Some("data"), 40, Relation::Partial, "rust", PARTIAL),
            (Some("terminal"), 99, Relation::Direct, "char", DIRECT),
            (Some("system"), 40, Relation::Direct, "char", DIRECT),
            (Some("games"), 99, Relation::Partial, "orange", PARTIAL),
            (None, 40, Relation::Direct, "orange", DIRECT),
        ] {
            let html = card_in(category, percent, relation);
            let case = format!("{category:?} {percent}% {relation:?}: {html}");
            assert!(html.starts_with(&format!(r#"<a class="card ink-{ink}""#)), "{case}");
            assert!(html.contains(&format!("<span>{percent}% Rust</span>")), "{case}");
            assert!(html.contains(label), "{case}");
        }
    }

    #[test]
    fn a_card_says_drop_in_or_like_before_the_program_it_is_about() {
        let html = card_in(None, 99, Relation::Partial);
        let part = |from: &str, to: &str| {
            let rest = html.split(from).nth(1).unwrap_or_else(|| panic!("{from}: {html}"));
            rest.split(to).next().unwrap().to_string()
        };
        let top = part(r#"<span class="card-top">"#, r#"<span class="what">"#);
        let line = part(r#"<span class="for">"#, r#"<span class="about">"#);
        let meta = part(r#"<span class="meta">"#, "</a>");
        assert!(line.starts_with(SIMILAR_LEAD), "{line}");
        assert!(card_in(None, 99, Relation::Direct).contains(&format!("{DROP_IN_LEAD}<s>")));
        assert!(!top.contains("lead "), "{top}");
        assert!(!meta.contains("lead ") && !meta.contains("note"), "{meta}");
        assert!(!html.contains("Direct<") && !html.contains("Partial<"), "{html}");
    }

    #[test]
    fn a_card_shows_a_tag_with_a_prefix_as_published() {
        assert_eq!(card_version("v1.2.3"), "v1.2.3");
        assert_eq!(card_version("1.2.3"), "v1.2.3");
        assert_eq!(card_version("rust-v0.179.0"), "rust-v0.179.0");
        assert_eq!(card_version("@biomejs/biome@2.6.11"), "@biomejs/biome@2.6.11");
        assert_eq!(card_version("cargo-nextest-0.9.154"), "cargo-nextest-0.9.154");
    }

    #[test]
    fn a_new_project_is_labelled_before_its_downloads() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let app = index.apps.iter_mut().find(|a| a.id() == "rustdesk").unwrap();
        app.meta.new_project = true;
        app.meta.stars = 12;
        app.meta.created_at = Some("2026-11-02T10:00:00Z".into());
        let pages = pages(&index, &Faces::default());
        let rustdesk = &pages.iter().find(|(path, _)| path == "apps/rustdesk/").unwrap().1;
        assert!(rustdesk.contains("<span class=\"flag new\""), "{rustdesk}");
        let note = rustdesk
            .find("<p class=\"callout new\">New project: 12 stars, on GitHub since November 2026.")
            .unwrap();
        assert!(note < rustdesk.find("class=\"downloads\"").unwrap());
    }

    #[test]
    fn a_verified_build_is_labelled_on_its_page_and_card() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let plain = pages(&index, &Faces::default());
        assert!(plain.iter().all(|(_, html)| !html.contains("Verified build")));
        let app = index.apps.iter_mut().find(|a| a.id() == "rustdesk").unwrap();
        app.meta.verified_build = Some(true);
        let pages = pages(&index, &Faces::default());
        let rustdesk = &pages.iter().find(|(path, _)| path == "apps/rustdesk/").unwrap().1;
        assert!(
            rustdesk.contains("<span class=\"flag ok\" title=\"Verified build: every file"),
            "{rustdesk}"
        );
        assert!(
            pages
                .iter()
                .any(|(_, html)| html.contains(r#"<span class="note" title="Verified build: every file"#)),
            "no card shows it"
        );
    }

    fn pages_with<'a>(pages: &'a [(String, String)], text: &str) -> Vec<&'a str> {
        pages
            .iter()
            .filter(|(_, html)| html.contains(text))
            .map(|(path, _)| path.as_str())
            .collect()
    }

    #[test]
    fn a_large_repo_without_proof_is_labelled_large_repo_only_beside_its_download() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let app = index.apps.iter_mut().find(|a| a.id() == "rustdesk").unwrap();
        app.meta.verified_build = Some(false);
        app.meta.large_repo = true;
        let pages = pages(&index, &Faces::default());
        let rustdesk = &pages.iter().find(|(path, _)| path == "apps/rustdesk/").unwrap().1;
        assert!(
            rustdesk
                .contains(r#"<span class="flag large" title="Large repo: rustdesk/rustdesk has at least 10,000 stars"#),
            "{rustdesk}"
        );
        assert!(!rustdesk.contains("Unverified build"), "{rustdesk}");
        assert!(!rustdesk.contains("rustdesk/rustdesk/issues/new?title="), "{rustdesk}");
        assert_eq!(
            pages_with(&pages, "Large repo: rustdesk"),
            ["apps/rustdesk/", "alternatives/teamviewer/"],
            "TeamViewer's only alternative has its download there too"
        );
    }

    #[test]
    fn an_unverified_build_and_vulnerable_dependencies_are_labelled() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let app = index.apps.iter_mut().find(|a| a.id() == "rustdesk").unwrap();
        app.meta.verified_build = Some(false);
        app.meta.advisories = vec![rustyard_core::registry::Advisory {
            id: "RUSTSEC-2026-0001".into(),
            krate: "ringbuf".into(),
            version: "0.4.8".into(),
        }];
        let app = index.app("rustdesk").unwrap();
        assert!(!flags(app, Place::Card).contains("Vulnerable dependencies"));
        assert!(!card(&index, app).contains("Vulnerable dependencies"));
        let pages = pages(&index, &Faces::default());
        let rustdesk = &pages.iter().find(|(path, _)| path == "apps/rustdesk/").unwrap().1;
        assert!(rustdesk.contains(">Unverified build</span>"), "{rustdesk}");
        assert!(!rustdesk.contains(">Verified build</span>"));
        assert!(
            rustdesk.contains("ringbuf 0.4.8 (RUSTSEC-2026-0001)")
                && rustdesk.contains(">Vulnerable dependencies</span>"),
            "{rustdesk}"
        );
        let issues = rustdesk
            .matches("<a href=\"https://github.com/rustdesk/rustdesk/issues/new?title=")
            .count();
        assert_eq!(issues, 2, "{rustdesk}");
        assert_eq!(
            pages_with(&pages, "Unverified build: nothing shows"),
            ["apps/rustdesk/", "alternatives/teamviewer/"],
            "only beside its download, on no card"
        );
        assert!(rustdesk.find("Open an issue").unwrap() < rustdesk.find("class=\"downloads\"").unwrap());
    }

    #[test]
    fn a_card_leaves_out_how_the_app_was_built() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let app = index.apps.iter_mut().find(|a| a.id() == "ripgrep").unwrap();
        app.meta.verified_build = Some(true);
        assert!(flags(app, Place::Page).contains(">Verified build</span>"));
        assert!(!flags(app, Place::Card).contains("Verified build"));
    }

    #[test]
    fn the_unofficial_label_says_what_it_means_on_hover() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let app = index.apps.iter_mut().find(|a| a.id() == "ripgrep").unwrap();
        app.meta.unofficial = Some("Example".into());
        let flags = flags(app, Place::Page);
        assert!(
            flags.contains(
                r#"<span class="flag" title="Unofficial Example client: not made or approved by Example.">Unofficial</span>"#
            ),
            "{flags}"
        );
    }
}
