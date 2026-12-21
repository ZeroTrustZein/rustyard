//! An application's own page.

use crate::cards::{Place, card, flags, relation_badge, tile};
use crate::downloads::{buttons, sources};
use crate::get_page::get_panel;
use crate::layout::{breadcrumbs, icon, json_ld, layout, pixel, shelf_head, star_count, trail};
use crate::rustyard::{REPO, SITE, TO_REPO, own_stars};
use crate::static_files::{BADGE, asset};
use crate::text::{
    category_name, esc, kind_name, license, listed, month, plain, short_date, stars, systems, time, updated_at,
    with_date,
};
use rustyard_core::features::{Claim, State};
use rustyard_core::manifest::{Kind, Relation};
use rustyard_core::platform::Os;
use rustyard_core::registry::{App, Index};
use rustyard_core::version;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fmt::Write;

/// Questions people type into a search engine, answered from the registry.
/// Answers are plain text.
fn questions(index: &Index, app: &App) -> Vec<(String, String)> {
    let m = &app.manifest;
    let name = &m.name;
    let mut qa = Vec::new();
    let systems = systems(app);
    let mut what = format!("{name} is ");
    let kind = kind_name(app);
    let open = if license(app).is_some() { "open source " } else { "" };
    let article = if open.is_empty() && !kind.starts_with('a') {
        "a"
    } else {
        "an"
    };
    let written = if app.partial_rust() {
        "partly written in Rust"
    } else {
        "written in Rust"
    };
    let _ = write!(what, "{article} {open}{kind} {written}");
    if m.kind == Kind::Application && !systems.is_empty() {
        let _ = write!(what, " for {}", listed(&systems));
    }
    let _ = write!(
        what,
        ". In short: {} {}% of its code is Rust, and it has {} stars on GitHub.",
        plain(app.description()),
        app.meta.rust_percent,
        stars(app.meta.stars)
    );
    qa.push((format!("What is {name}?"), what));
    for alt in &m.alternatives_to {
        let old = index.incumbent_name(alt.name());
        let mut answer = match alt.relation() {
            Relation::Direct => format!("Yes. {name} does the same job as {old} and works in a similar way."),
            Relation::Partial => format!("Partly. {name} covers some of what {old} does, but not everything."),
        };
        if let Some(n) = alt.notes_with_check() {
            let _ = write!(answer, " {}", plain(&with_date(&n, alt.checked())));
        }
        qa.push((format!("Can {name} replace {old}?"), answer));
    }
    if let Some(l) = license(app) {
        qa.push((
            format!("Is {name} open source?"),
            format!(
                "Yes. The code is public at {} under the {l} license.",
                m.repository.trim_start_matches("https://")
            ),
        ));
    }
    if m.kind == Kind::Application && !systems.is_empty() {
        let missing: Vec<&str> = ["Windows", "Mac", "Linux"]
            .into_iter()
            .filter(|s| !systems.contains(s))
            .collect();
        let mut answer = format!("{name} works on {}.", listed(&systems));
        if !missing.is_empty() {
            let _ = write!(answer, " We found no version for {}.", listed(&missing));
        }
        qa.push((format!("Does {name} work on Windows, Mac and Linux?"), answer));
        let mut answer = format!(
            "Download it with the button on this page. Or get Rustyard, search for {name} and click Install; Rustyard then tells you when there is a new version."
        );
        if let Some(v) = &app.meta.latest_version {
            let _ = write!(answer, " The latest version is {}", version::display(v));
            if let Some(when) = app.meta.released_at.as_deref().and_then(month) {
                let _ = write!(answer, ", from {when}");
            }
            answer.push('.');
        }
        qa.push((format!("How do I install {name}?"), answer));
    }
    qa
}

/// What the app is known to have, one row per claim in the project's own
/// words. Features without a claim are unknown and left out.
fn feature_claims(index: &Index, app: &App) -> String {
    if app.meta.features.is_empty() {
        return String::new();
    }
    let mut out = format!(
        "<section class=\"block\"><h2>{}Features</h2>\n<ul class=\"claims\">\n",
        pixel("list")
    );
    for claim in &app.meta.features {
        out.push_str(&feature_row(index, claim));
    }
    out.push_str("</ul></section>\n");
    out
}

fn feature_row(index: &Index, claim: &Claim) -> String {
    let class = match claim.state {
        State::Yes => "yes",
        State::Partial | State::Plugin => "partly",
        State::Planned | State::No => "neutral",
    };
    let link = |text: &str| {
        format!(
            r#"<a href="{}" rel="nofollow noopener">{text}</a>"#,
            esc(&claim.evidence)
        )
    };
    let mut row = format!(
        "<li><div class=\"row\"><strong>{}</strong><span class=\"state {class}\">{}</span></div>",
        esc(index.feature_name(&claim.feature)),
        esc(claim.state.label())
    );
    let https = claim.evidence.starts_with("https://");
    if let Some(q) = &claim.quote {
        let said = format!("\u{201c}{}\u{201d}", esc(q));
        let said = if https { link(&said) } else { said };
        let _ = write!(row, "<p class=\"said\">{said}</p>");
    }
    if let Some(n) = &claim.note {
        let _ = write!(row, "<p>{}</p>", esc(n));
    }
    let mut about = format!("{}.", esc(&with_date(&claim.provenance(), claim.checked.as_deref())));
    if let Some(systems) = claim.systems() {
        let _ = write!(about, " {}.", esc(&systems));
    }
    if claim.quote.is_none() && https {
        let _ = write!(about, " {}", link("Source"));
    }
    let _ = writeln!(row, "<p>{about}</p></li>");
    row
}

/// A link to the repository, where the visitor stars it. Outside
/// `.downloads`, which crates/site-web empties down to one button.
fn star(app: &App) -> String {
    let count = match app.meta.stars {
        0 => String::new(),
        n => format!(" · {}", stars(n)),
    };
    format!(
        "<p class=\"star\"><a class=\"button quiet\" href=\"{}\" rel=\"noopener\">{}Star on GitHub{count}</a> <span>Like it? A star tells its developers it helped.</span></p>\n",
        esc(&app.manifest.repository),
        icon("star")
    )
}

fn star_rustyard(app: &App) -> String {
    if app.manifest.repository.trim_end_matches('/').eq_ignore_ascii_case(REPO) {
        return String::new();
    }
    let count = own_stars().map(|n| format!(" · {}", stars(n))).unwrap_or_default();
    format!(
        "<section class=\"panel star-us\"><h2>Found {} here?</h2><p>A star on GitHub helps more people find Rustyard.</p><p class=\"star\"><a class=\"button quiet\" {TO_REPO} href=\"{REPO}\">{}Star Rustyard{count}</a></p></section>\n",
        esc(&app.manifest.name),
        icon("star")
    )
}

/// Where to give money to the project, from its funding file: the first
/// link as a button, the others beside it. Empty when it lists none.
fn donate(app: &App) -> String {
    let mut links = app.funding();
    let Some(first) = links.next() else {
        return String::new();
    };
    let mut out = format!(
        "<section class=\"panel donate\"><h2>Support {}</h2><p>Donations go to the project, not to Rustyard.</p>\
         <p class=\"give\"><a class=\"button quiet\" href=\"{}\" rel=\"noopener\">{}Donate on {}</a></p>",
        esc(&app.manifest.name),
        esc(&first.url),
        icon("heart"),
        esc(&first.label)
    );
    let rest: Vec<String> = links
        .map(|l| format!(r#"<a href="{}" rel="noopener">{}</a>"#, esc(&l.url), esc(&l.label)))
        .collect();
    if !rest.is_empty() {
        let _ = write!(out, "<p class=\"more\">Also on {}</p>", rest.join(" · "));
    }
    out.push_str("</section>\n");
    out
}

/// The badge snippet, for the people who make the app.
fn listed_on(app: &App) -> String {
    if app.manifest.repository.trim_end_matches('/').eq_ignore_ascii_case(REPO) {
        return String::new();
    }
    let name = esc(&app.manifest.name);
    let why = if app.manifest.kind == Kind::Application {
        format!("It tells your users they can install and update {name} with Rustyard, and links to this page.")
    } else {
        format!("It links to this page, where people find {name} next to the other Rust software listed here.")
    };
    format!(
        "<section class=\"panel listed\"><h2>Made {name}?</h2><p>Add this badge to its README. {why}</p><p><img src=\"{}\" width=\"116\" height=\"20\" alt=\"Listed on Rustyard\"></p><pre><code>{}</code></pre></section>\n",
        asset(BADGE),
        esc(&listed_markdown(app))
    )
}

fn listed_markdown(app: &App) -> String {
    format!("[![Listed on Rustyard]({SITE}/{BADGE})]({SITE}/apps/{}/)", app.id())
}

/// Said before the download buttons, so it is read before installing.
pub(super) fn callouts(app: &App) -> String {
    let mut out = String::new();
    if let Some(note) = app.partial_rust_note() {
        let _ = writeln!(out, "<p class=\"callout part\">{}</p>", esc(&note));
    }
    if let Some(note) = app.new_project_note() {
        let _ = writeln!(
            out,
            "<p class=\"callout new\">{} Rustyard shows what is known about the file before it installs, \
             with a link to check it on <a href=\"https://www.virustotal.com\" rel=\"noopener\">VirusTotal</a>.</p>",
            esc(&note)
        );
    }
    for fix in app.fixes() {
        let _ = writeln!(
            out,
            "<p class=\"callout warn\">{} <a href=\"{}\" rel=\"noopener\">Open an issue</a> to ask its makers to fix it.</p>",
            esc(&fix.note),
            esc(&fix.issue)
        );
    }
    out
}

/// Whose project it is, when that is not plain from its name, and whether
/// anyone still works on it.
pub(super) fn standing(app: &App) -> String {
    let mut out = String::new();
    if let Some(note) = app.unofficial_note() {
        let _ = writeln!(out, "<p class=\"callout warn\">{}</p>", esc(&note));
    }
    if app.meta.archived {
        out.push_str("<p class=\"callout warn\">This project is archived: its makers no longer work on it.</p>\n");
    }
    out
}

pub(super) fn app_page(index: &Index, app: &App) -> String {
    let m = &app.manifest;
    let name = esc(&m.name);
    let category = m.category.as_deref().map(category_name);
    let mut steps: Vec<(&str, Option<&str>)> = vec![("Apps", Some("/#apps"))];
    let category_href = m.category.as_deref().map(|c| format!("/?category={c}#apps"));
    if let (Some(c), Some(h)) = (category.as_deref(), category_href.as_deref()) {
        steps.push((c, Some(h)));
    }
    steps.push((&m.name, None));
    let mut chips = Vec::new();
    if let Some(c) = &category {
        chips.push(format!(r#"<span class="chip">{}</span>"#, esc(c)));
    }
    if m.kind == Kind::Application {
        let on = systems(app);
        if !on.is_empty() {
            chips.push(format!(r#"<span class="chip">{}</span>"#, esc(&on.join(" · "))));
        }
    }
    chips.push(format!(r#"<span class="chip">{}</span>"#, star_count(app.meta.stars)));
    if let Some(d) = updated_at(app) {
        chips.push(format!(r#"<span class="chip">Updated {}</span>"#, time(d)));
    }
    let mut body = format!(
        r#"{}<div class="detail">
<div class="main">
<div class="title">{}<div><h1>{name}{}</h1><p>{}</p><div class="chips-row">{}</div></div></div>
"#,
        trail(&steps),
        tile(app),
        flags(app, Place::Page),
        esc(app.description()),
        chips.join("")
    );
    body.push_str(&callouts(app));
    body.push_str("<div class=\"get-app\">\n");
    body.push_str(&buttons(app));
    body.push_str(&star(app));
    body.push_str("</div>\n");
    let mut aside = String::from("<aside class=\"side\">\n<section class=\"panel\"><h2>App details</h2><dl>");
    let mut fact = |k: &str, v: String| {
        let _ = write!(aside, "<div><dt>{k}</dt><dd>{v}</dd></div>");
    };
    let link = |u: &str| {
        format!(
            r#"<a href="{0}" rel="noopener">{1}</a>"#,
            esc(u),
            esc(u.trim_start_matches("https://"))
        )
    };
    fact("Source code", link(&m.repository));
    if let Some(h) = app.meta.homepage.as_deref().filter(|h| h.starts_with("https://")) {
        fact("Website", link(h));
    }
    if let Some(v) = &app.meta.latest_version {
        fact("Latest version", esc(version::display(v)));
    }
    if let Some(l) = &app.meta.license {
        fact("License", esc(l));
    }
    fact("GitHub stars", stars(app.meta.stars));
    fact("Rust", format!("{}% of the code", app.meta.rust_percent));
    if let Some(d) = app.meta.released_at.as_deref().and_then(short_date) {
        fact("Released", d);
    }
    if let Some(d) = app.meta.pushed_at.as_deref() {
        fact(
            "Last activity",
            short_date(d).unwrap_or_else(|| esc(d.get(..10).unwrap_or(d))),
        );
    }
    if m.kind == Kind::Application {
        let systems: Vec<&str> = Os::ALL
            .iter()
            .filter(|o| app.supports(**o))
            .map(|o| o.label())
            .collect();
        fact("Works on", systems.join(", "));
        if let Some(tested) = app.tested_summary() {
            fact(
                "Install check",
                format!(
                    r#"{}. <a {TO_REPO} href="{REPO}/blob/main/docs/HOW-IT-WORKS.md#install-checks" rel="noopener">What this checks</a>"#,
                    esc(&tested)
                ),
            );
        }
        let managers: Vec<&str> = m.managers().iter().map(|m| m.label()).collect();
        if !managers.is_empty() {
            fact("Package managers", managers.join(", "));
        }
    }
    aside.push_str("</dl></section>\n");
    aside.push_str(&donate(app));
    aside.push_str(&star_rustyard(app));
    aside.push_str("</aside>\n");
    body.push_str(&standing(app));
    if !m.alternatives_to.is_empty() {
        let _ = writeln!(
            body,
            "<section class=\"block\"><h2>{}Replaces</h2>\n<ul class=\"replaces\">",
            pixel("compare")
        );
        for alt in &m.alternatives_to {
            let shown = esc(index.incumbent_name(alt.name()));
            let shown = match index.incumbent(alt.name()) {
                Some(i) => format!(r#"<a href="/alternatives/{}/">{shown}</a>"#, esc(&i.id)),
                None => shown,
            };
            let note = alt
                .notes_with_check()
                .map(|n| format!("<p>{}</p>", esc(&with_date(&n, alt.checked()))))
                .unwrap_or_default();
            let _ = writeln!(
                body,
                "<li><strong>{shown}</strong> {}{note}</li>",
                relation_badge(alt.relation())
            );
        }
        body.push_str("</ul></section>\n");
    }
    body.push_str(&feature_claims(index, app));
    if m.kind == Kind::Application {
        body.push_str(&sources(index, app));
    }
    let qa = questions(index, app);
    body.push_str("<section class=\"block qa\">\n");
    for (q, a) in &qa {
        let _ = writeln!(body, "<h2>{}</h2>\n<p>{}</p>", esc(q), esc(a));
    }
    body.push_str("</section>\n");
    body.push_str(&listed_on(app));
    body.push_str("</div>\n");
    body.push_str(&aside);
    body.push_str("</div>\n");

    // Other answers to the same need, so nobody ends up on a dead end.
    let mut seen = BTreeSet::from([app.id()]);
    let mut similar = String::new();
    for alt in &m.alternatives_to {
        let Some(inc) = index.incumbent(alt.name()) else {
            continue;
        };
        for (other, ..) in index.alternatives_for(inc) {
            if seen.insert(other.id()) {
                similar.push_str(&card(index, other));
            }
        }
    }
    if !similar.is_empty() {
        let _ = write!(
            body,
            "<section class=\"shelf\">\n{}<div class=\"grid\">\n{similar}</div>\n</section>\n",
            shelf_head(
                "Similar apps",
                &format!("Other apps that replace what {} replaces.", m.name),
                None
            )
        );
    }
    if m.kind == Kind::Application {
        body.push_str(&get_panel());
    }

    let path = format!("apps/{}/", app.id());
    let mut facts = json!({
        "@type": if m.kind == Kind::Application { "SoftwareApplication" } else { "SoftwareSourceCode" },
        "name": m.name,
        "description": plain(app.description()),
        "url": format!("{SITE}/{path}"),
        "sameAs": [m.repository],
    });
    if m.kind == Kind::Application {
        facts["operatingSystem"] = json!(systems(app).join(", "));
        facts["applicationCategory"] = json!(m.category);
        if let Some(v) = &app.meta.latest_version {
            facts["softwareVersion"] = json!(version::display(v));
        }
    } else {
        facts["programmingLanguage"] = json!("Rust");
        facts["codeRepository"] = json!(m.repository);
    }
    if let Some(l) = license(app) {
        facts["license"] = json!(l);
    }
    let has: Vec<&str> = app
        .meta
        .features
        .iter()
        .filter(|c| c.state == State::Yes && c.checked.is_some() && c.os.is_empty())
        .map(|c| index.feature_name(&c.feature))
        .collect();
    if m.kind == Kind::Application && !has.is_empty() {
        facts["featureList"] = json!(has);
    }
    let faq: Vec<Value> = qa
        .iter()
        .map(|(q, a)| json!({ "@type": "Question", "name": q, "acceptedAnswer": { "@type": "Answer", "text": a } }))
        .collect();
    body.push_str(&json_ld(vec![
        facts,
        json!({ "@type": "FAQPage", "mainEntity": faq }),
        breadcrumbs(&[("Rustyard", ""), (&m.name, &path)]),
    ]));

    // The closest match names the page: "Zed: VS Code alternative written in Rust".
    let best = m
        .alternatives_to
        .iter()
        .find(|a| a.relation() == Relation::Direct)
        .or(m.alternatives_to.first())
        .map(|a| index.incumbent_name(a.name()));
    let written = if app.partial_rust() {
        "partly written in Rust"
    } else {
        "written in Rust"
    };
    let title = match best {
        Some(old) => format!("{}: {old} alternative {written}", m.name),
        None => format!("{}: {written} · Rustyard", m.name),
    };
    let on = systems(app);
    let mut about = plain(app.description());
    if m.kind == Kind::Application && !on.is_empty() {
        let _ = write!(about, " Download {} for {}.", m.name, listed(&on));
    }
    layout(&title, &about, &path, &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate::pages;
    use crate::people::Faces;
    use crate::test_support::{EVIDENCE, index_with_a_claim};
    use rustyard_core::registry::bundled;

    #[test]
    fn app_pages_link_to_starring_their_own_repository() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let pages = pages(&index, &Faces::default());
        for app in &index.apps {
            let path = format!("apps/{}/", app.id());
            let (_, html) = pages.iter().find(|(p, _)| *p == path).expect(&path);
            let link = format!(
                r#"<p class="star"><a class="button quiet" href="{}""#,
                esc(&app.manifest.repository)
            );
            assert!(html.contains(&link), "{path}");
        }
        let (_, ripgrep) = pages.iter().find(|(p, _)| p == "apps/ripgrep/").unwrap();
        let count = stars(index.app("ripgrep").unwrap().meta.stars);
        assert!(ripgrep.contains(&format!("</svg>Star on GitHub · {count}</a>")));
    }

    #[test]
    fn app_pages_also_ask_for_a_star_for_rustyard() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let html = app_page(&index, index.app("ripgrep").unwrap());
        let ours = format!(r#"<p class="star"><a class="button quiet" {TO_REPO} href="{REPO}"><svg"#);
        assert!(html.contains(&ours));
        assert!(html.contains("</svg>Star Rustyard"));
        assert!(html.contains("Found ripgrep here?"));
    }

    #[test]
    fn app_pages_give_their_makers_a_badge_that_links_back() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let html = app_page(&index, index.app("ripgrep").unwrap());
        assert!(html.contains("Made ripgrep?"));
        let img = format!(
            r#"<img src="{}" width="116" height="20" alt="Listed on Rustyard">"#,
            asset(BADGE)
        );
        assert!(html.contains(&img));
        assert!(html.contains(
            "[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/ripgrep/)"
        ));
        let mut ours = index.app("ripgrep").unwrap().clone();
        for repository in [REPO.to_string(), format!("{REPO}/")] {
            ours.manifest.repository = repository;
            assert_eq!(listed_on(&ours), "");
        }
    }

    #[test]
    fn the_badge_promises_installs_only_for_apps_rustyard_installs() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let mut library = index.app("ripgrep").unwrap().clone();
        assert!(listed_on(&library).contains("install and update ripgrep"));
        library.manifest.kind = Kind::Library;
        let panel = listed_on(&library);
        assert!(panel.contains("Made ripgrep?"));
        assert!(!panel.contains("install"));
    }

    #[test]
    fn app_pages_name_package_managers() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let app = index.apps.iter_mut().find(|a| a.id() == "ripgrep").unwrap();
        app.manifest.packages = [("winget", "A.Rg"), ("homebrew", "rg-x"), ("homebrew-cask", "rg-y")]
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .into();
        let html = app_page(&index, index.app("ripgrep").unwrap());
        assert!(html.contains("<dt>Package managers</dt><dd>WinGet, Homebrew</dd>"));
        assert!(!html.contains("A.Rg") && !html.contains("rg-x"));
    }

    #[test]
    fn pages_answer_what_people_search_for() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let app = index.apps.iter_mut().find(|a| a.id() == "rustdesk").unwrap();
        app.manifest.description = Some("🖥 Remote </script> desktop".into());
        let pages = pages(&index, &Faces::default());
        let page = |p: &str| &pages.iter().find(|(path, _)| path == p).unwrap().1;
        let rustdesk = page("apps/rustdesk/");
        assert!(rustdesk.contains("alternative written in Rust</title>"));
        assert!(rustdesk.contains("<h2>Can RustDesk replace TeamViewer?</h2>"));
        assert!(page("alternatives/teamviewer/").contains("<h1>TeamViewer alternatives written in Rust</h1>"));

        let mut titles = BTreeSet::new();
        for (path, html) in &pages {
            let title = html.split("<title>").nth(1).unwrap().split("</title>").next().unwrap();
            assert!(titles.insert(title), "{path} shares its title: {title}");
            if let Some(data) = html.split("application/ld+json\">").nth(1) {
                let data = data.split("</script>").next().unwrap();
                serde_json::from_str::<Value>(data).unwrap_or_else(|e| panic!("{path}: {e}"));
            }
        }
    }

    #[test]
    fn app_pages_link_to_the_project_s_own_donation_pages() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let id = index.apps[0].id().to_string();
        let page = |index: &Index| {
            pages(index, &Faces::default())
                .into_iter()
                .find(|(p, _)| *p == format!("apps/{id}/"))
                .unwrap()
                .1
        };
        index.apps[0].meta.funding.clear();
        assert!(!page(&index).contains("class=\"panel donate\""));

        index.apps[0].meta.funding =
            rustyard_core::funding::parse("github: maker\nliberapay: maker\ncustom: [\"https://paypal.me/maker\"]\n");
        index.apps[0].meta.funding.push(rustyard_core::funding::Link {
            label: "Sneaky".into(),
            url: "javascript:alert(1)".into(),
        });
        let html = page(&index);
        let name = esc(&index.apps[0].manifest.name);
        assert!(html.contains(&format!("<h2>Support {name}</h2>")), "{html}");
        assert!(html.contains("Donations go to the project, not to Rustyard."));
        assert!(html.contains(r#"<a class="button quiet" href="https://github.com/sponsors/maker" rel="noopener">"#));
        assert!(html.contains("</svg>Donate on GitHub Sponsors</a>"));
        assert!(html.contains(
            r#"Also on <a href="https://liberapay.com/maker" rel="noopener">Liberapay</a> · <a href="https://paypal.me/maker" rel="noopener">PayPal</a>"#
        ));
        assert!(!html.contains("Sneaky") && !html.contains("javascript:"));
        // Not on the catalogue cards.
        let (_, home) = pages(&index, &Faces::default())
            .into_iter()
            .find(|(p, _)| p.is_empty())
            .unwrap();
        assert!(!home.contains("sponsors/maker"));
    }

    #[test]
    fn text_from_repositories_cannot_become_markup() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        index.apps[0].manifest.description = Some("<script>alert(1)</script> \"x' & y".into());
        index.apps[0].meta.homepage = Some("javascript:alert(1)".into());
        for (path, html) in pages(&index, &Faces::default()) {
            assert!(
                !html.contains("<script>alert") && !html.contains("javascript:"),
                "{path}"
            );
        }
        assert_eq!(esc("<a b=\"c'&\">"), "&lt;a b=&quot;c&#39;&amp;&quot;&gt;");
    }

    fn features_section(html: &str) -> Option<&str> {
        let start = html.find("Features</h2>")?;
        let end = html[start..].find("</section>")?;
        Some(&html[start..start + end])
    }

    #[test]
    fn an_app_page_lists_its_claims_in_the_projects_words() {
        let index = index_with_a_claim();
        let html = app_page(&index, index.app("ripgrep").unwrap());
        let block = features_section(&html).expect("a Features section");
        let row = format!(
            "<li><div class=\"row\"><strong>GPU &lt;rendering&gt;</strong><span class=\"state yes\">Yes</span></div>\
             <p class=\"said\"><a href=\"{EVIDENCE}\" rel=\"nofollow noopener\">\u{201c}Uses the &quot;GPU&quot; &amp; &lt;wgpu&gt;\u{201d}</a></p>\
             <p>From the project&#39;s pages, not checked. macOS and Linux only.</p></li>"
        );
        assert!(block.contains(&row), "{block}");
        assert!(!block.contains("<wgpu>"), "unescaped quote: {block}");
        let replaces = html.find("Replaces</h2>").unwrap();
        let features = html.find("Features</h2>").unwrap();
        assert!(replaces < features && features < html.find("App details</h2>").unwrap());

        let feature_list = |html: &str| {
            let graphs: Vec<Value> = html
                .split("<script type=\"application/ld+json\">")
                .skip(1)
                .filter_map(|s| s.split("</script>").next())
                .map(|s| serde_json::from_str(s).unwrap())
                .collect();
            graphs
                .iter()
                .flat_map(|g| g["@graph"].as_array().unwrap().clone())
                .find(|v| v["@type"] == "SoftwareApplication")
                .unwrap()["featureList"]
                .clone()
        };
        assert_eq!(feature_list(&html), Value::Null, "not checked, and not on every system");
        let mut checked = index.clone();
        let claim = &mut checked
            .apps
            .iter_mut()
            .find(|a| a.id() == "ripgrep")
            .unwrap()
            .meta
            .features[0];
        claim.checked = Some("2026-12-19".into());
        assert_eq!(
            feature_list(&app_page(&checked, checked.app("ripgrep").unwrap())),
            Value::Null
        );
        claim_on_every_system(&mut checked);
        let html = app_page(&checked, checked.app("ripgrep").unwrap());
        assert_eq!(feature_list(&html), json!(["GPU <rendering>"]));
    }

    fn claim_on_every_system(index: &mut Index) {
        let rg = index.apps.iter_mut().find(|a| a.id() == "ripgrep").unwrap();
        rg.meta.features[0].os.clear();
    }

    #[test]
    fn an_app_page_without_claims_has_no_features_section() {
        let index = index_with_a_claim();
        let app = index.apps.iter().find(|a| a.id() != "ripgrep").unwrap();
        let html = app_page(&index, app);
        assert!(features_section(&html).is_none(), "{html}");
        assert!(!html.contains("featureList"));
    }

    #[test]
    fn a_claim_that_is_not_yes_stays_out_of_the_feature_list() {
        let mut index = index_with_a_claim();
        let ripgrep = index.apps.iter_mut().find(|a| a.id() == "ripgrep").unwrap();
        ripgrep.meta.features[0].state = State::Planned;
        ripgrep.meta.features[0].quote = None;
        ripgrep.meta.features[0].source = rustyard_core::features::Source::Maintainer;
        ripgrep.meta.features[0].checked = Some("2026-12-19".into());
        let html = app_page(&index, index.app("ripgrep").unwrap());
        let block = features_section(&html).unwrap();
        assert!(
            block.contains(r#"<span class="state neutral">Planned</span>"#),
            "{block}"
        );
        assert!(block.contains(&format!(
            r#"From Rustyard&#39;s maintainers, checked Dec 19, 2026. macOS and Linux only. <a href="{EVIDENCE}" rel="nofollow noopener">Source</a>"#
        )), "{block}");
        assert!(!html.contains("featureList"));
    }
}
