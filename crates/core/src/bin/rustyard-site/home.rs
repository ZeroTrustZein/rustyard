//! The front page: the hero, the search and the catalog.

use crate::about::{person_ld, rustyard_ld};
use crate::cards::card;
use crate::get_page::{install_command, install_systems};
use crate::layout::{command, features, icon, json_ld, layout, os_icon};
use crate::people::{contributed, own_contributed};
use crate::rustyard::{
    INSTALL_LINE, REPO, SAFETY, SITE, TO_REPO, has_setups, own_stars, rustyard_downloads, rustyard_version,
};
use crate::shelves::{popular, ranks, swaps, today};
use crate::star_chart::star_history;
use crate::static_files::asset;
use crate::text::{app_count, category_name, esc, stars};
use rustyard_core::api;
use rustyard_core::credits::PEOPLE;
use rustyard_core::features::{Claim, Feature};
use rustyard_core::platform::Os;
use rustyard_core::registry::{App, Index};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write;

const SEARCH_DATA: &str = r#"<script type="application/json" id="search-data">"#;

/// The colour of a category's tile and of the pixel edge on its cards, the
/// same as in the app.
pub(super) fn ink(category: &str) -> &'static str {
    match category {
        "productivity" | "data" => "rust",
        "terminal" | "system" => "char",
        _ => "orange",
    }
}

/// Categories by how many apps they hold, most first.
fn categories(index: &Index) -> Vec<(&str, usize)> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for app in &index.apps {
        if let Some(c) = app.manifest.category.as_deref() {
            *counts.entry(c).or_default() += 1;
        }
    }
    let mut out: Vec<(&str, usize)> = counts.into_iter().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    out
}

/// What the front page's search reads (crates/site-web): registry/index.json
/// cut down to the fields `search::search` uses and those an [`Index`] needs, in
/// the index's order. `<` is escaped so that no text can end the script element.
fn search_data(index: &Index) -> String {
    let apps: Vec<Value> = index
        .apps
        .iter()
        .map(|a| {
            let m = &a.manifest;
            let mut app = json!({
                "manifest": {
                    "id": m.id,
                    "name": m.name,
                    "repository": m.repository,
                    "binaries": m.binaries,
                    "alternatives_to": m.alternatives_to,
                    "category": m.category,
                    "description": m.description,
                    "unofficial": m.unofficial,
                },
                "meta": {
                    "description": a.meta.description,
                    "stars": a.meta.stars,
                    "platforms": a.meta.platforms,
                    "unofficial": a.meta.unofficial,
                    "keywords": a.meta.keywords,
                    "partial_rust": a.meta.partial_rust,
                    "new_project": a.meta.new_project,
                },
            });
            if !a.meta.features.is_empty() {
                app["meta"]["features"] = a.meta.features.iter().map(search_claim).collect();
            }
            app
        })
        .collect();
    let incumbents: Vec<Value> = index
        .incumbents
        .iter()
        .map(|i| json!({ "id": i.id, "name": i.name, "aliases": i.aliases, "maker": i.maker }))
        .collect();
    let mut data = json!({
        "schema": index.schema,
        "generated_at": index.generated_at,
        "apps": apps,
        "incumbents": incumbents,
    });
    if !index.features.is_empty() {
        data["features"] = index.features.iter().map(search_feature).collect();
    }
    data.to_string().replace('<', "\\u003c")
}

/// The words a query can name a feature by, and the categories it is about,
/// which pick the chips each category offers.
fn search_feature(f: &Feature) -> Value {
    let mut feature = json!({ "id": f.id, "name": f.name });
    if !f.aliases.is_empty() {
        feature["aliases"] = json!(f.aliases);
    }
    if !f.applies_to.is_empty() {
        feature["applies_to"] = json!(f.applies_to);
    }
    feature
}

/// What search reads of a claim. The evidence is required but not read, so
/// it is left empty.
fn search_claim(c: &Claim) -> Value {
    let mut claim = json!({ "feature": c.feature, "state": c.state, "source": c.source, "evidence": "" });
    if !c.os.is_empty() {
        claim["os"] = json!(c.os);
    }
    claim
}

/// The front page's download: a macOS, Windows and Linux switch made of
/// radio buttons, so it needs no script, and for the system picked the
/// download, the command that installs it and what it runs on. A system
/// with a build for each kind of processor goes to /get/, which picks the
/// one for the visitor's computer.
fn install_cta(index: &Index) -> String {
    let systems = [(Os::Macos, "Mac"), (Os::Windows, "Windows"), (Os::Linux, "Linux")];
    let files = rustyard_downloads(index);
    let version = esc(rustyard_version(index));
    let (mut radios, mut labels, mut links, mut cmds, mut notes) = (
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
    );
    for (i, (os, name)) in systems.iter().enumerate() {
        let key = os.key();
        let checked = if i == 0 { " checked" } else { "" };
        let _ = write!(
            radios,
            r#"<input class="sr" type="radio" name="system" id="get-{key}"{checked}>"#
        );
        let _ = write!(labels, r#"<label for="get-{key}">{}{name}</label>"#, os_icon(*os));
        let builds: Vec<&String> = files.iter().filter(|(p, _)| p.os == *os).map(|(_, u)| u).collect();
        let url = match builds.as_slice() {
            [only] => (*only).clone(),
            _ => "/get/".to_string(),
        };
        let told = if url.starts_with(REPO) && !url.starts_with(&format!("{REPO}/releases/download/")) {
            format!("{TO_REPO} ")
        } else {
            String::new()
        };
        let _ = write!(
            links,
            r#"<a class="button big {key}" {told}href="{}">{}Download for {name}{}</a>"#,
            esc(&url),
            icon("download"),
            os_icon(*os)
        );
        let cmd = match os {
            Os::Windows => has_setups(&files).then_some(INSTALL_LINE),
            _ => install_command(*os),
        };
        if let Some(cmd) = cmd {
            cmds.push_str(&command(cmd, key));
        }
        let _ = write!(
            notes,
            r#"<p class="note {key}">Free and open source · v{version} · {}</p>"#,
            esc(&install_systems(*os))
        );
    }
    format!(
        r##"<fieldset class="install"><legend class="sr">Download Rustyard for</legend>{radios}
<div class="seg">{labels}</div>
<div class="go">{links}</div>
{cmds}{notes}</fieldset>
"##
    )
}

/// The catalog in three numbers: apps, systems and the star count.
fn stats(apps: usize) -> String {
    let mut out = format!(
        r##"<section class="stats shelf wrap" aria-label="The catalog in numbers"><div class="stat-row">
<a class="stat" href="#apps"><span class="big">{apps}</span><span>Rust apps you can install</span></a>
<div class="stat"><span class="big">{systems}</span><span>systems: Windows, Mac and Linux</span></div>
"##,
        systems = Os::ALL.len(),
    );
    if let Some(n) = own_stars() {
        let _ = writeln!(
            out,
            r#"<a class="stat" {TO_REPO} href="{REPO}"><span class="big">{}<span class="st" aria-hidden="true">★</span></span><span>stars on GitHub. <span class="add">Add yours →</span></span></a>"#,
            stars(n)
        );
    }
    out.push_str("</div></section>\n");
    out
}

/// The README's reasons, under the app's pitch.
fn why_rustyard() -> String {
    format!(
        r#"<section id="why" class="why shelf wrap" aria-labelledby="why-title">
<div class="shelf-head"><div><h2 id="why-title">Why Rustyard</h2><p>One app for finding, installing and updating Rust software. <a href="/why/">Why we built it →</a></p></div></div>
{}</section>
"#,
        features(&[
            (
                "search",
                "Search by what you use",
                "Type <code>vscode</code>, <code>grep</code> or <code>postman</code>. Each match says whether it is a drop-in or similar, and what it can’t do yet."
            ),
            (
                "verified",
                "Verified installs",
                "Every download is checked against a checksum, installed into your user account and removed cleanly. Each release is test-installed on Windows, macOS and Linux."
            ),
            (
                "oxidize",
                "Oxidize your computer",
                "Finds programs you already have that a Rust app can replace, and can make <code>ls</code> open eza."
            ),
            (
                "native",
                "One native program",
                "No Electron, no browser engine. The GUI draws with the GPU, and the command line does everything the app does."
            ),
            (
                "private",
                "Private by default",
                "No account, no telemetry, no background service. Works offline."
            ),
            (
                "agents",
                "Open to agents",
                r#"Local and remote <a href="/agents/#mcp">MCP servers</a>, a <a href="/agents/#api">REST API</a> and the whole registry as JSON."#
            ),
        ])
    )
}

fn see_it(index: &Index) -> String {
    format!(
        r#"<section id="app" class="see shelf wrap" aria-labelledby="see-title">
<div><h2 id="see-title">Or let the app do the looking.</h2><p>It finds the programs on your computer that have a Rust alternative and installs them in one click. Free, and optional.</p>{install}</div>
<picture><source media="(prefers-reduced-motion: reduce)" srcset="{still}"><img src="{gif}" width="800" height="400" loading="lazy" decoding="async" alt="Containers labelled VS Code, grep and TeamViewer flip to Zed, ripgrep and RustDesk, then come together as the Rustyard logo."></picture>
</section>
"#,
        install = install_cta(index),
        still = asset("art/hero.png"),
        gif = asset("art/hero.gif"),
    )
}

pub(super) fn home(index: &Index) -> String {
    let added = own_contributed();
    // The app's order with nothing typed: all-Rust apps first, then by stars.
    let mut apps: Vec<&App> = index.apps.iter().collect();
    apps.sort_by(|a, b| {
        a.partial_rust()
            .cmp(&b.partial_rust())
            .then(b.meta.stars.cmp(&a.meta.stars))
            .then(a.manifest.name.cmp(&b.manifest.name))
    });
    let n = apps.len();
    let cats = categories(index);
    let (features, picked) = feature_menu(index).unwrap_or_default();
    let mut body = format!(
        r##"<section class="hero" aria-labelledby="hero-title">
<div class="hero-in wrap">
<div class="pitch">
<h1 id="hero-title">There’s a <span class="rust"><img class="r" src="{rust_r}" width="106" height="106" alt="R">ust</span> alternative for that.</h1>
<p class="lede">The Rustyard store has {n} free apps written in Rust, for Windows, Mac and Linux.</p>
<form role="search" action="/" method="get" class="search">
<label class="sr" for="q">Search by the program you use</label>
{search}<input id="q" name="q" type="search" placeholder="Search a program you use, like VS Code" autocomplete="off" autofocus role="combobox" aria-autocomplete="list" aria-expanded="false" aria-controls="suggest"><kbd aria-hidden="true">/</kbd>
<ul id="suggest" class="suggest" role="listbox" aria-label="Matching apps" hidden></ul>
</form>
<p class="next"><a class="browse" href="#apps">Browse all {n} apps{arrow}</a><a class="app-link" href="#app"><img src="/favicon.png" width="18" height="18" alt="">Get the desktop app</a></p>
</div>
{popular}</div>
<img class="band" src="{band}" width="1596" height="252" alt="">
</section>
{stats}{see}{why}{swaps}{ranks}<section id="apps" class="catalog wrap" aria-labelledby="apps-title">
<h2 id="apps-title">The catalog,<br><span>filtered your way.</span></h2>
<p class="safe">{SAFETY}</p>
<div class="filters">
<div class="bar">
<form class="filter" role="search" action="/#apps" method="get"><label class="sr" for="filter">Search the catalog</label>{search}<input id="filter" name="q" type="search" placeholder="Search apps, or a program you use" autocomplete="off"></form>
<div class="chips os" role="group" aria-label="Works on"><button type="button" data-os="" aria-pressed="true" aria-label="Any system" title="Any system">{screen}</button><button type="button" data-os="windows" aria-pressed="false" aria-label="Windows" title="Windows">{windows}</button><button type="button" data-os="macos" aria-pressed="false" aria-label="Mac" title="Mac">{macos}</button><button type="button" data-os="linux" aria-pressed="false" aria-label="Linux" title="Linux">{linux}</button></div>
{features}<label class="sort">Sort <select id="sort"><option value="" id="sort-default">Suggested</option><option value="stars">Most stars</option><option value="updated">Recently updated</option><option value="name">Name</option></select></label>
</div>
<div class="cats tiles" role="group" aria-label="Category"><button type="button" class="ink-orange" data-category="" aria-pressed="true"><strong>All apps</strong><span class="n">{all}</span></button>"##,
        rust_r = asset("art/rust-r.svg"),
        search = icon("search"),
        arrow = icon("arrow"),
        popular = popular(index, n, &contributed(&added), today()),
        band = asset("art/band.svg"),
        stats = stats(n),
        see = see_it(index),
        why = why_rustyard(),
        swaps = swaps(index),
        ranks = ranks(index),
        all = app_count(n),
        screen = icon("screen"),
        windows = os_icon(Os::Windows),
        macos = os_icon(Os::Macos),
        linux = os_icon(Os::Linux),
    );
    for (c, count) in &cats {
        let _ = write!(
            body,
            r#"<button type="button" class="ink-{2}" data-category="{0}" aria-pressed="false"><strong>{1}</strong><span class="n">{3}</span></button>"#,
            esc(c),
            esc(&category_name(c)),
            ink(c),
            app_count(*count)
        );
    }
    let unknown = if picked.is_empty() { "" } else { UNKNOWN_LINE };
    let _ = write!(
        body,
        r#"</div>
{picked}</div>
<p id="count" class="shown" aria-live="polite">{n} applications</p>
{unknown}<div class="grid" id="grid">
"#
    );
    for a in apps {
        body.push_str(&card(index, a));
    }
    let _ = write!(
        body,
        r#"</div>
<p class="more-row"><button id="more" class="button big quiet" type="button" hidden>Show more</button></p>
<div id="none" class="empty" hidden><h3>Nothing found</h3><p>Try what the software does, like “search” or “terminal”, or <a {TO_REPO} href="{REPO}/issues/new">suggest an application</a>.</p></div>
</section>
{}{SEARCH_DATA}{}</script>
"#,
        star_history(),
        search_data(index)
    );
    // Who makes Rustyard, so search engines connect the names to it.
    let mut graph = vec![json!({
        "@type": "WebSite",
        "@id": format!("{SITE}/#website"),
        "name": "Rustyard",
        "url": format!("{SITE}/"),
        "publisher": { "@id": format!("{SITE}/#organization") },
    })];
    graph.extend(rustyard_ld(rustyard_version(index)));
    graph.extend(PEOPLE.iter().map(person_ld));
    body.push_str(&json_ld(graph));
    layout(
        "Rustyard: find and install Rust alternatives to the apps you use",
        "Free, open-source app store for apps written in Rust. Find Rust alternatives to VS Code, grep or Postman and install them on Windows, macOS and Linux.",
        "",
        &body,
    )
}

/// Under the catalog's count, for apps left out because no claim speaks of a
/// feature pressed. crates/site-web fills it in, and hides it only from
/// sight while it is empty, so screen readers keep it as a live region.
const UNKNOWN_LINE: &str = r#"<p id="unknown" class="unknown sr" aria-live="polite"><span></span> <button type="button" hidden>Show them too</button></p>
"#;

/// The Features menu in the catalog's bar, and the row under the categories
/// that shows what was picked in it. The menu lists each feature some app is
/// known to have, most known first, to narrow the catalog to apps known to
/// have every one picked. That needs the search, so crates/site-web shows the
/// menu once it has loaded, with the features the category picked offers and
/// how many apps have each. `None` when no app is known to have a feature.
fn feature_menu(index: &Index) -> Option<(String, String)> {
    let features = api::offered_features(index, None, None);
    if features.is_empty() {
        return None;
    }
    let mut menu = String::from(
        r#"<div id="features" class="feats" hidden><button type="button" id="features-button" class="feats-button" aria-haspopup="dialog" aria-expanded="false" aria-controls="features-panel">Features<span id="features-n" class="n" hidden></span></button><div id="features-panel" class="feats-panel" role="dialog" aria-label="Filter by feature" hidden><input id="features-find" type="search" placeholder="Find a feature" autocomplete="off" aria-label="Find a feature"><div class="feats-list" role="group" aria-label="Features">"#,
    );
    for f in &features {
        let words: Vec<String> = std::iter::once(&f.name)
            .chain(&f.aliases)
            .map(|w| w.to_lowercase())
            .collect();
        let _ = write!(
            menu,
            r#"<label data-feature="{}" data-words="{}"{}><input type="checkbox"><span class="name">{}</span><span class="n"></span></label>"#,
            esc(&f.id),
            esc(&words.join("|")),
            f.description
                .as_deref()
                .map(|d| format!(r#" title="{}""#, esc(d)))
                .unwrap_or_default(),
            esc(&f.name)
        );
    }
    let _ = write!(
        menu,
        r#"</div><p id="features-none" class="feats-note" hidden>No feature by that name here.</p><p id="features-full" class="feats-note" hidden>{}</p></div></div>"#,
        esc(&rustyard_core::wording::too_many_features())
    );
    let picked = r#"<div id="features-picked" class="picked" role="group" aria-label="Features picked" hidden></div>
"#;
    Some((menu, picked.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shelves::{POPULAR_SHOWN, SWAP_ROWS};
    use crate::test_support::{
        ARM_SETUP, ARM_ZIP, SETUP, SIGNING_LINK, ZIP, feature_list, index_with, index_with_a_claim, page_at,
    };
    use rustyard_core::registry::bundled;
    use rustyard_core::search;
    use std::path::Path;

    #[test]
    fn front_page_carries_the_search_data_and_the_popular_swaps() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let html = home(&index);
        let start = html
            .find(r#"<script type="application/json" id="search-data">"#)
            .unwrap();
        let json = &html[start..];
        let json = &json[json.find('>').unwrap() + 1..json.find("</script>").unwrap()];
        let data: Value = serde_json::from_str(json).unwrap();
        let ids: Vec<&str> = data["apps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["manifest"]["id"].as_str().unwrap())
            .collect();
        let want: Vec<&str> = index.apps.iter().map(|a| a.id()).collect();
        assert_eq!(ids, want, "the index's order, which search breaks ties with");
        let carried: Index = serde_json::from_str(json).expect("the search reads it as an index");
        for q in ["vscode", "grep", "replace grep", "terminal", "partly", ""] {
            let ids = |i: &Index| -> Vec<(String, i64)> {
                search::search(i, q, Some(Os::Linux))
                    .iter()
                    .map(|h| (h.app.id().to_string(), h.score))
                    .collect()
            };
            assert_eq!(ids(&carried), ids(&index), "{q}");
        }
        assert_eq!(data["incumbents"].as_array().unwrap().len(), index.incumbents.len());
        for app in &index.apps {
            assert!(
                html.contains(&format!(r#"data-id="{}""#, esc(app.id()))),
                "{}",
                app.id()
            );
        }
        assert!(html.contains(r#"<section id="swaps" class="shelf wrap">"#));
        let vscode = html
            .split(r#"<a class="swap" href="/alternatives/vscode/"><strong>VS Code</strong>"#)
            .nth(1)
            .expect("VS Code is the first program to find by");
        let row = vscode.split("</a>").next().unwrap();
        assert!(row.contains("Zed"), "{row}");
        assert_eq!(html.matches(r#"<a class="swap""#).count(), SWAP_ROWS);
    }

    /// The bundled index with registry/features.toml and every claims file
    /// for an app in it, each checked against the app's manifest in the
    /// registry: the bundled index is a snapshot, and claims follow an app
    /// that has moved to another repository since.
    fn index_with_claims() -> Index {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let registry = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../registry");
        let text = std::fs::read_to_string(registry.join("features.toml")).unwrap();
        index.features = rustyard_core::features::parse_features(&text, &index.incumbents).unwrap();
        for app in &mut index.apps {
            let file = registry.join(format!("claims/{}.toml", app.id()));
            let Ok(text) = std::fs::read_to_string(file) else {
                continue;
            };
            let manifest = std::fs::read_to_string(registry.join(format!("apps/{}.toml", app.id())))
                .map(|m| rustyard_core::manifest::Manifest::parse(&m, app.id()).unwrap())
                .unwrap_or_else(|_| app.manifest.clone());
            app.meta.features = rustyard_core::features::parse_claims(&text, &manifest, &index.features).unwrap();
        }
        index
    }

    #[test]
    fn the_search_data_ranks_feature_words_like_the_whole_index() {
        let index = index_with_claims();
        let claimed = index.apps.iter().filter(|a| !a.meta.features.is_empty()).count();
        assert!(claimed > 10, "{claimed} apps with claims");
        assert!(
            index
                .apps
                .iter()
                .flat_map(|a| &a.meta.features)
                .any(|c| !c.os.is_empty()),
            "a claim limited to some systems"
        );
        let json = search_data(&index);
        let carried: Index = serde_json::from_str(&json).expect("the search reads it as an index");
        assert_eq!(carried.features.len(), index.features.len());
        for (kept, full) in carried.apps.iter().zip(&index.apps) {
            assert_eq!(kept.meta.features.len(), full.meta.features.len(), "{}", kept.id());
        }
        let queries = [
            "terminal with gpu rendering and splits",
            "editor with vi mode",
            "notes app no telemetry",
            "self hosted search engine",
            "terminal without gpu",
            "sixel",
            "vi mode",
            "s3 compatible storage",
            "fast grep with regex",
            "grep",
            "",
        ];
        for os in [None, Some(Os::Linux), Some(Os::Macos), Some(Os::Windows)] {
            for q in queries {
                let ranked = |i: &Index| -> Vec<String> {
                    search::search(i, q, os)
                        .iter()
                        .map(|h| format!("{} {} {:?}", h.app.id(), h.score, h.replaces))
                        .collect()
                };
                assert_eq!(ranked(&carried), ranked(&index), "{q} on {os:?}");
            }
        }
    }

    #[test]
    fn the_search_data_leaves_out_what_search_does_not_read() {
        let index = index_with_claims();
        let data: Value = serde_json::from_str(&search_data(&index)).unwrap();
        for f in data["features"].as_array().unwrap() {
            let keys: Vec<&str> = f.as_object().unwrap().keys().map(String::as_str).collect();
            assert!(
                keys.iter().all(|k| ["id", "name", "aliases", "applies_to"].contains(k)),
                "{keys:?}"
            );
        }
        let lsp = data["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == "lsp")
            .unwrap();
        assert_eq!(
            lsp["applies_to"],
            json!(["development", "productivity", "terminal"]),
            "the catalog offers chips by category"
        );
        let claims: Vec<&Value> = data["apps"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|a| a["meta"]["features"].as_array())
            .flatten()
            .collect();
        assert!(!claims.is_empty());
        for c in claims {
            assert_eq!(c["evidence"], "");
            for gone in ["quote", "note", "checked"] {
                assert!(c.get(gone).is_none(), "{gone} in {c}");
            }
        }

        let mut plain = index;
        plain.features.clear();
        for app in &mut plain.apps {
            app.meta.features.clear();
        }
        let data: Value = serde_json::from_str(&search_data(&plain)).unwrap();
        assert!(data.get("features").is_none(), "no features, no list");
        assert!(
            data["apps"]
                .as_array()
                .unwrap()
                .iter()
                .all(|a| a["meta"].get("features").is_none()),
            "no claims, no list"
        );
    }

    #[test]
    fn the_front_page_has_the_yard_layout() {
        let index = index_with(&[ZIP, ARM_ZIP, SETUP, ARM_SETUP]);
        let html = home(&index);
        let n = index.apps.len();
        assert!(html.contains(&format!(
            r#"There’s a <span class="rust"><img class="r" src="{}" width="106" height="106" alt="R">ust</span> alternative for that.</h1>"#,
            asset("art/rust-r.svg")
        )));
        assert!(html.contains(&format!(r#"<img class="band" src="{}""#, asset("art/band.svg"))));
        assert!(html.contains(r#"<input class="sr" type="radio" name="system" id="get-macos" checked>"#));
        assert!(html.contains("<code>brew install --cask rustyardorg/tap/rustyard</code>"));
        assert!(html.contains("<code>nix profile install github:rustyardorg/rustyard</code>"));
        for os in ["macos", "windows", "linux"] {
            assert!(
                html.contains(&format!(r#"<p class="cmd {os}">"#)),
                "every system has a command, so switching never shifts the page"
            );
        }
        assert!(html.contains(&format!("<code>{}</code>", esc(INSTALL_LINE))));
        let version = format!("v{}", rustyard_version(&index));
        assert!(html.contains(&format!(
            r#"<p class="note macos">Free and open source · {version} · macOS 11 or later</p>"#
        )));
        let hero = &html[html.find(r#"class="hero""#).unwrap()..html.find(r#"<img class="band""#).unwrap()];
        assert!(
            hero.contains(r#"<input id="q" name="q" type="search""#),
            "the hero is the store's search"
        );
        assert!(
            hero.contains(r#"role="combobox" aria-autocomplete="list" aria-expanded="false" aria-controls="suggest""#)
        );
        assert!(
            hero.contains(r#"<ul id="suggest" class="suggest" role="listbox""#),
            "matches drop down under the search"
        );
        assert!(hero.contains(&format!(r##"<a class="browse" href="#apps">Browse all {n} apps"##)));
        assert!(
            hero.contains(r##"<a class="app-link" href="#app">"##),
            "the app is offered, not pushed"
        );
        for gone in [r#"class="install""#, r#"class="safe""#] {
            assert!(!hero.contains(gone), "{gone}");
        }
        assert!(hero.contains("Popular picks today"));
        let window = hero.split(r#"<ul class="popular">"#).nth(1).unwrap();
        assert_eq!(window.matches("<li>").count(), POPULAR_SHOWN);
        assert!(window.contains(r##"<a class="button" href="#app">Oxidize"##));
        let app = &html[html.find(r#"<section id="app""#).unwrap()..html.find(r#"id="swaps""#).unwrap()];
        assert!(
            app.contains(r#"<fieldset class="install">"#),
            "the app's download is with the app"
        );
        assert!(!app.contains("badge"));
        for (os, name) in [("macos", "Mac"), ("windows", "Windows"), ("linux", "Linux")] {
            assert!(app.contains(&format!("Download for {name}<svg")), "{name}");
            let label = app.split(&format!(r#"<label for="get-{os}">"#)).nth(1).unwrap();
            assert!(label.split("</label>").next().unwrap().ends_with(name), "{name}");
        }
        assert!(html.contains(&format!(
            r#"<span class="big">{}</span><span>Rust apps you can install</span>"#,
            index.apps.len()
        )));
        assert!(!html.contains("programs with a Rust alternative"));
        assert!(html.contains(&format!(
            r#"srcset="{}"><img src="{}""#,
            asset("art/hero.png"),
            asset("art/hero.gif")
        )));
        assert!(html.contains(r#"loading="lazy" decoding="async" alt="Containers labelled"#));
        assert!(html.contains("<h2 id=\"apps-title\">The catalog,<br><span>filtered your way.</span></h2>"));
        let bar = &html[html.find(r#"<div class="bar">"#).unwrap()..html.find(r#"id="count""#).unwrap()];
        assert!(
            bar.contains(r#"<input id="filter" name="q" type="search""#),
            "the catalog has a search of its own"
        );
        assert!(
            !html.contains(r#"class="find""#),
            "the header is the same on every page, with no search"
        );
        assert!(
            html.contains(r#"<button id="more" class="button big quiet" type="button" hidden>Show more</button>"#),
            "the catalog shows a page of apps at a time"
        );
        let hero = html.find(r#"class="hero""#).unwrap();
        let stats = html.find(r#"class="stats shelf wrap""#).unwrap();
        let see = html.find(r#"class="see shelf wrap""#).unwrap();
        let why = html.find(r#"id="why""#).unwrap();
        let swaps = html.find(r#"id="swaps""#).unwrap();
        let catalog = html.find(r#"id="apps""#).unwrap();
        assert!(hero < stats && stats < see && see < why && why < swaps && swaps < catalog);
        let below_hero = &html[html.find(r#"<img class="band""#).unwrap()..html.find(r#"<section id="apps""#).unwrap()];
        let sections: Vec<&str> = below_hero.split("<section ").skip(1).collect();
        assert_eq!(sections.len(), 5);
        for section in sections {
            let class = section.split("class=\"").nth(1).unwrap().split('"').next().unwrap();
            assert!(
                class.split(' ').any(|c| c == "shelf"),
                "crates/site-web hides only shelves while the visitor types: {class}"
            );
        }
        assert!(html.contains(&format!(r#"<p class="safe">{SAFETY}</p>"#)));
        for os in ["windows", "linux"] {
            assert!(
                html.contains(&format!(r#"<a class="button big {os}" href="/get/">"#)),
                "{os} has a build for each processor, so /get/ picks one"
            );
        }
    }

    #[test]
    fn the_home_page_links_to_the_code_signing_policy() {
        assert!(page_at("").contains(SIGNING_LINK));
    }

    #[test]
    fn the_catalog_has_a_features_menu_with_each_feature_an_app_is_known_to_have() {
        let index = index_with_claims();
        let html = home(&index);
        let at = |needle: &str| html.find(needle).unwrap();
        assert!(
            html.contains(r#"<div id="features" class="feats" hidden><button type="button" id="features-button""#),
            "hidden until the search has loaded"
        );
        assert!(
            at(r#"id="filter""#) < at(r#"id="features""#) && at(r#"id="features""#) < at(r#"<label class="sort">"#),
            "in the bar, before the sort"
        );
        let list = feature_list(&html).expect("a list of features");
        let known = api::offered_features(&index, None, None);
        assert!(known.len() < index.features.len(), "a feature no app is known to have");
        let ids: Vec<&str> = list
            .split(r#"data-feature=""#)
            .skip(1)
            .map(|row| row.split('"').next().unwrap())
            .collect();
        assert_eq!(ids.len(), known.len());
        let apps = |id: &str| known.iter().find(|f| f.id == id).unwrap().apps;
        assert!(
            ids.windows(2).all(|w| apps(w[0]) >= apps(w[1])),
            "most known first: {ids:?}"
        );
        assert!(
            list.contains(r#"data-feature="vim-keybindings" data-words="vim keybindings"#),
            "{list}"
        );
        assert!(list.contains(r#"<input type="checkbox"><span class="name">Vim keybindings</span>"#));
        assert!(
            !html.contains("data-applies"),
            "crates/site-web picks each category's features from the search data"
        );
        assert!(!html.contains("more-features") && !html.contains("aria-pressed=\"false\">Vim"));
        assert!(at(r#"<div class="cats tiles""#) < at(r#"id="features-picked""#));
        assert!(at(r#"id="features-picked""#) < at(r#"id="count""#));
        assert!(
            html.contains(&format!(
                "applications</p>\n{UNKNOWN_LINE}<div class=\"grid\" id=\"grid\">"
            )),
            "the line about apps no claim speaks of sits under the count"
        );
        assert!(
            UNKNOWN_LINE.starts_with(r#"<p id="unknown" class="unknown sr" aria-live="polite">"#),
            "screen readers hear the line when it changes, so it is never hidden from them"
        );
    }

    #[test]
    fn the_catalog_has_no_features_menu_without_features() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        assert!(index.features.is_empty(), "registry/index.json has no features");
        let html = home(&index);
        assert!(!html.contains(r#"id="features""#) && !html.contains(r#"id="unknown""#));
        assert!(html.contains(&format!(
            "</button></div>\n</div>\n<p id=\"count\" class=\"shown\" aria-live=\"polite\">{} applications</p>\n<div class=\"grid\" id=\"grid\">",
            index.apps.len()
        )));
        let mut unclaimed = index_with_claims();
        for app in &mut unclaimed.apps {
            app.meta.features.clear();
        }
        assert_eq!(
            feature_menu(&unclaimed),
            None,
            "no menu for features no app is known to have"
        );
    }

    #[test]
    fn the_features_menu_escapes_names() {
        let (menu, _) = feature_menu(&index_with_a_claim()).unwrap();
        assert!(
            menu.contains(r#"<span class="name">GPU &lt;rendering&gt;</span>"#),
            "{menu}"
        );
        assert!(menu.contains(r#"data-words="gpu &lt;rendering&gt;"#), "{menu}");
    }
}
