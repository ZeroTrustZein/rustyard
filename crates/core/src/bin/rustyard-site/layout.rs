//! The page around every page's content, and the parts pages share.

use crate::rustyard::{PRIVACY, REPO, SITE, TO_REPO, own_stars};
use crate::static_files::asset;
use crate::text::{esc, stars};
use rustyard_core::credits;
use rustyard_core::platform::Os;
use serde_json::{Value, json};

/// A pixel moon, shown in the light theme, and a pixel sun, shown in the dark.
const THEME_ICONS: &str = r#"<svg class="moon" viewBox="0 0 12 12" aria-hidden="true" shape-rendering="crispEdges"><path d="M4 0h4v1h-4zM2 1h3v1h-3zM1 2h3v1h-3zM1 3h2v1h-2zM0 4h3v1h-3zM0 5h3v1h-3zM0 6h3v1h-3zM0 7h3v1h-3zM1 8h3v1h-3zM10 8h1v1h-1zM1 9h4v1h-4zM8 9h3v1h-3zM2 10h8v1h-8zM4 11h4v1h-4z"/></svg><svg class="sun" viewBox="0 0 12 12" aria-hidden="true" shape-rendering="crispEdges"><path d="M5 0h2v1h-2zM1 1h1v1h-1zM5 1h2v1h-2zM10 1h1v1h-1zM2 2h1v1h-1zM9 2h1v1h-1zM4 3h4v1h-4zM3 4h6v1h-6zM0 5h2v1h-2zM3 5h6v1h-6zM10 5h2v1h-2zM0 6h2v1h-2zM3 6h6v1h-6zM10 6h2v1h-2zM3 7h6v1h-6zM4 8h4v1h-4zM2 9h1v1h-1zM9 9h1v1h-1zM1 10h1v1h-1zM5 10h2v1h-2zM10 10h1v1h-1zM5 11h2v1h-2z"/></svg>"#;

/// Where [`layout`] puts the page's script, which [`with_script`] fills in.
pub(super) const SCRIPT_SLOT: &str = "<!-- script -->\n";

pub(super) fn with_script(page: &str, tag: Option<&str>) -> String {
    page.replacen(SCRIPT_SLOT, tag.unwrap_or_default(), 1)
}

/// One of the README's pixel-art icons. They are drawn on a grid of 3-pixel
/// squares, so they stay sharp at 36 and 54 pixels.
pub(super) fn pixel(name: &str) -> String {
    format!(
        r#"<img class="px" src="{}" width="54" height="54" alt="">"#,
        asset(&format!("art/icon-{name}.svg"))
    )
}

/// Cards of an icon, a title and a line of HTML, as the README lays them out.
pub(super) fn features(items: &[(&str, &str, &str)]) -> String {
    let cards: String = items
        .iter()
        .map(|(px, title, html)| format!("<li>{}<h3>{}</h3><p>{html}</p></li>\n", pixel(px), esc(title)))
        .collect();
    format!("<ul class=\"features\">\n{cards}</ul>\n")
}

/// A line icon from the site's own set, drawn on a 24-unit grid in the text
/// colour. Decorative: what it stands for is always in the text beside it.
pub(super) fn icon(name: &str) -> String {
    let paths = match name {
        "search" => r#"<circle cx="11" cy="11" r="6.5"/><path d="m16 16 4.5 4.5"/>"#,
        "screen" => r#"<rect x="3" y="4.5" width="18" height="12" rx="2"/><path d="M8.5 20h7M12 16.5V20"/>"#,
        "star" => {
            r#"<path class="fill" d="M12 3.2l2.7 5.6 6.1.8-4.5 4.2 1.1 6.1L12 17l-5.4 2.9 1.1-6.1-4.5-4.2 6.1-.8z"/>"#
        }
        "arrow" => r#"<path d="M5 12h14M13 6l6 6-6 6"/>"#,
        "download" => r#"<path d="M12 4v11M7 10.5l5 5 5-5M5 19.5h14"/>"#,
        "heart" => {
            r#"<path class="fill" d="M12 20s-7.5-4.6-7.5-10.2A4.3 4.3 0 0 1 12 7.2a4.3 4.3 0 0 1 7.5 2.6C19.5 15.4 12 20 12 20z"/>"#
        }
        _ => r#"<circle cx="12" cy="12" r="3"/>"#,
    };
    format!(r#"<svg class="i" viewBox="0 0 24 24" aria-hidden="true">{paths}</svg>"#)
}

/// GitHub's mark, filled in the text colour. Decorative like [`icon`].
pub(super) fn github_mark() -> &'static str {
    r#"<svg class="gh" viewBox="0 0 16 16" aria-hidden="true"><path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38v-1.34c-2.23.48-2.7-1.07-2.7-1.07-.36-.92-.89-1.17-.89-1.17-.73-.5.05-.49.05-.49.8.06 1.23.83 1.23.83.72 1.22 1.87.87 2.33.66.07-.52.28-.87.5-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.83-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82a7.6 7.6 0 0 1 4 0c1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48v2.2c0 .21.15.46.55.38A8.01 8.01 0 0 0 16 8c0-4.42-3.58-8-8-8Z"/></svg>"#
}

fn discord_mark() -> &'static str {
    r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M20.317 4.3698a19.7913 19.7913 0 00-4.8851-1.5152.0741.0741 0 00-.0785.0371c-.211.3753-.4447.8648-.6083 1.2495-1.8447-.2762-3.68-.2762-5.4868 0-.1636-.3933-.4058-.8742-.6177-1.2495a.077.077 0 00-.0785-.037 19.7363 19.7363 0 00-4.8852 1.515.0699.0699 0 00-.0321.0277C.5334 9.0458-.319 13.5799.0992 18.0578a.0824.0824 0 00.0312.0561c2.0528 1.5076 4.0413 2.4228 5.9929 3.0294a.0777.0777 0 00.0842-.0276c.4616-.6304.8731-1.2952 1.226-1.9942a.076.076 0 00-.0416-.1057c-.6528-.2476-1.2743-.5495-1.8722-.8923a.077.077 0 01-.0076-.1277c.1258-.0943.2517-.1923.3718-.2914a.0743.0743 0 01.0776-.0105c3.9278 1.7933 8.18 1.7933 12.0614 0a.0739.0739 0 01.0785.0095c.1202.099.246.1981.3728.2924a.077.077 0 01-.0066.1276 12.2986 12.2986 0 01-1.873.8914.0766.0766 0 00-.0407.1067c.3604.698.7719 1.3628 1.225 1.9932a.076.076 0 00.0842.0286c1.961-.6067 3.9495-1.5219 6.0023-3.0294a.077.077 0 00.0313-.0552c.5004-5.177-.8382-9.6739-3.5485-13.6604a.061.061 0 00-.0312-.0286zM8.02 15.3312c-1.1825 0-2.1569-1.0857-2.1569-2.419 0-1.3332.9555-2.4189 2.157-2.4189 1.2108 0 2.1757 1.0952 2.1568 2.419 0 1.3332-.9555 2.4189-2.1569 2.4189zm7.9748 0c-1.1825 0-2.1569-1.0857-2.1569-2.419 0-1.3332.9554-2.4189 2.1569-2.4189 1.2108 0 2.1757 1.0952 2.1568 2.419 0 1.3332-.946 2.4189-2.1568 2.4189Z"/></svg>"#
}

/// A star count with its icon, read out as "97.2k GitHub stars".
pub(super) fn star_count(n: u64) -> String {
    format!(
        r#"<span class="count" title="GitHub stars">{}{}<span class="sr"> GitHub stars</span></span>"#,
        icon("star"),
        stars(n)
    )
}

/// "Apps / Terminal / Zed", the last one the current page.
pub(super) fn trail(steps: &[(&str, Option<&str>)]) -> String {
    let parts: Vec<String> = steps
        .iter()
        .map(|(name, href)| match href {
            Some(h) => format!(r#"<a href="{}">{}</a>"#, esc(h), esc(name)),
            None => format!(r#"<span aria-current="page">{}</span>"#, esc(name)),
        })
        .collect();
    format!(
        "<nav class=\"trail\" aria-label=\"Breadcrumb\">{}</nav>\n",
        parts.join("<span class=\"sep\" aria-hidden=\"true\">/</span>")
    )
}

/// Facts for search engines (schema.org). `<` is escaped so that no text can
/// end the script element.
pub(super) fn json_ld(graph: Vec<Value>) -> String {
    let data = json!({ "@context": "https://schema.org", "@graph": graph });
    format!(
        "<script type=\"application/ld+json\">{}</script>\n",
        data.to_string().replace('<', "\\u003c")
    )
}

pub(super) fn breadcrumbs(steps: &[(&str, &str)]) -> Value {
    let items: Vec<Value> = steps
        .iter()
        .enumerate()
        .map(|(i, (name, path))| {
            json!({ "@type": "ListItem", "position": i + 1, "name": name, "item": format!("{SITE}/{path}") })
        })
        .collect();
    json!({ "@type": "BreadcrumbList", "itemListElement": items })
}

/// Where to read about and add to the project, for the closing pitch and the
/// footer.
pub(super) fn project_links() -> String {
    format!(
        r#"<a href="/agents/#mcp">MCP server</a><a href="/agents/#api">API</a><a {TO_REPO} href="{REPO}/tree/main/registry">Registry</a><a {TO_REPO} href="{REPO}/blob/main/CONTRIBUTING.md">Add an app</a><a href="/discord/">Discord</a>"#
    )
}

/// The page around `body`: the header, and the footer with its pixel-art
/// yard. The front page's hero shares the header's warm ground.
pub(super) fn layout(title: &str, description: &str, path: &str, body: &str) -> String {
    let (title, description) = (esc(title), esc(description));
    let count = own_stars().map(|n| format!(", {} stars", stars(n))).unwrap_or_default();
    let nav_count = format!(
        r#"<span class="n"><span class="st" aria-hidden="true">★</span>{}</span>"#,
        own_stars().map(stars).unwrap_or_default()
    );
    let footer_count = own_stars()
        .map(|n| format!(r#"<span class="st" aria-hidden="true">★</span> {} · "#, stars(n)))
        .unwrap_or_default();
    let authors = credits::names();
    let style = asset("style.css");
    let (regular, semibold) = (asset("fonts/Geist-Regular.woff2"), asset("fonts/Geist-SemiBold.woff2"));
    let wordmark = asset("art/wordmark.svg");
    let section = path.split('/').next().unwrap_or_default();
    let here = |s: &str| match (s == section, path == format!("{s}/")) {
        (true, true) => r#" aria-current="page""#,
        (true, false) => r#" aria-current="true""#,
        _ => "",
    };
    let (nav_apps, nav_alt, nav_agents, nav_about) =
        (here("apps"), here("alternatives"), here("agents"), here("about"));
    let home_class = if path.is_empty() { r#" class="home""# } else { "" };
    let (gh, discord, links) = (github_mark(), discord_mark(), project_links());
    format!(
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'self'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'; img-src 'self'; font-src 'self'; base-uri 'none'; form-action 'self'">
<meta name="referrer" content="no-referrer">
<title>{title}</title>
<meta name="description" content="{description}">
<meta name="author" content="{authors}">
<link rel="canonical" href="{SITE}/{path}">
<meta property="og:title" content="{title}">
<meta property="og:description" content="{description}">
<meta property="og:type" content="website">
<meta property="og:url" content="{SITE}/{path}">
<meta property="og:image" content="{SITE}/art/hero.png">
<meta property="og:image:width" content="1280">
<meta property="og:image:height" content="640">
<meta property="og:image:alt" content="The Rustyard logo. There's a Rust alternative for that.">
<meta name="twitter:card" content="summary_large_image">
<link rel="icon" href="/favicon.png">
<link rel="apple-touch-icon" href="/apple-touch-icon.png">
<link rel="preload" href="{regular}" as="font" type="font/woff2" crossorigin>
<link rel="preload" href="{semibold}" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="{style}">
{SCRIPT_SLOT}</head>
<body{home_class}>
<a class="skip" href="#main">Skip to content</a>
<header class="top">
<div class="top-in">
<a class="brand" href="/"><img src="/favicon.png" width="36" height="36" alt=""><span>rustyard</span></a>
<nav aria-label="Main"><a href="/#apps"{nav_apps}>Apps</a><a href="/alternatives/"{nav_alt}>Alternatives</a><a href="/agents/"{nav_agents}>For agents</a><a href="/about/"{nav_about}>About</a></nav>
<div class="actions"><button class="theme-toggle" type="button" aria-label="Switch to dark mode" hidden>{THEME_ICONS}</button><a class="discord" href="/discord/" aria-label="Rustyard on Discord" title="Discord">{discord}</a><a class="star-split" {TO_REPO} href="{REPO}" aria-label="Star Rustyard on GitHub{count}"><span class="s">{gh}Star</span>{nav_count}</a><a class="button" href="/get/">Get<span class="long"> Rustyard</span></a></div>
</div>
</header>
<main id="main">
{body}</main>
<footer class="bottom">
<div class="yard"><img class="wordmark" src="{wordmark}" width="474" height="94" alt=""></div>
<div class="bottom-in">
<div class="row"><p>A team effort by <a href="/about/">{authors}</a>. Not affiliated with the Rust Foundation.</p><nav aria-label="Footer"><a href="/#apps">Apps</a><a href="/alternatives/">Alternatives</a>{links}<a href="/code-signing/">Code signing policy</a></nav></div>
<div class="row"><p class="quiet">{PRIVACY}</p><div class="repo"><a class="pill" {TO_REPO} href="{REPO}">{footer_count}MIT licensed, open source</a><a class="gh-button" {TO_REPO} href="{REPO}" aria-label="Rustyard on GitHub">{gh}</a></div></div>
</div>
</footer>
</body>
</html>
"##
    )
}

/// A section's heading, one line on what it holds, and a link to all of it.
pub(super) fn shelf_head(title: &str, about: &str, more: Option<(&str, &str)>) -> String {
    let more = more
        .map(|(label, href)| {
            format!(
                r#"<a class="more" href="{}">{}{}</a>"#,
                esc(href),
                esc(label),
                icon("arrow")
            )
        })
        .unwrap_or_default();
    let about = if about.is_empty() {
        String::new()
    } else {
        format!("<p>{}</p>", esc(about))
    };
    format!(
        "<div class=\"shelf-head\"><div><h2>{}</h2>{about}</div>{more}</div>\n",
        esc(title)
    )
}

/// A command to run in a terminal. crates/site-web adds a button that copies
/// what is in its `<code>`, so the prompt stays outside.
pub(super) fn command(cmd: &str, class: &str) -> String {
    let class = if class.is_empty() {
        String::new()
    } else {
        format!(" {class}")
    };
    format!(
        r#"<p class="cmd{class}"><span aria-hidden="true">$</span><code>{}</code></p>"#,
        esc(cmd)
    )
}

pub(super) fn os_icon(os: Os) -> &'static str {
    match os {
        Os::Macos => {
            r#"<svg class="os" viewBox="0 0 24 24" aria-hidden="true"><path d="M12.152 6.896c-.948 0-2.415-1.078-3.96-1.04-2.04.027-3.91 1.183-4.961 3.014-2.117 3.675-.546 9.103 1.519 12.09 1.013 1.454 2.208 3.09 3.792 3.039 1.52-.065 2.09-.987 3.935-.987 1.831 0 2.35.987 3.96.948 1.637-.026 2.676-1.48 3.676-2.948 1.156-1.688 1.636-3.325 1.662-3.415-.039-.013-3.182-1.221-3.22-4.857-.026-3.04 2.48-4.494 2.597-4.559-1.429-2.09-3.623-2.324-4.39-2.376-2-.156-3.675 1.09-4.61 1.09zM15.53 3.83c.843-1.012 1.4-2.427 1.245-3.83-1.207.052-2.662.805-3.532 1.818-.78.896-1.454 2.338-1.273 3.714 1.338.104 2.715-.688 3.559-1.701"/></svg>"#
        }
        Os::Windows => {
            r#"<svg class="os" viewBox="0 0 24 24" aria-hidden="true"><path d="M0 3.449 9.75 2.1v9.451H0m10.949-9.602L24 0v11.4H10.949M0 12.6h9.75v9.451L0 20.699M10.949 12.6H24V24l-12.9-1.801"/></svg>"#
        }
        Os::Linux => {
            r#"<svg class="os" viewBox="0 0 24 24" aria-hidden="true"><path fill-rule="evenodd" d="M5.2 15.2a6.8 7.6 0 1 0 13.6 0a6.8 7.6 0 1 0-13.6 0zM8 16.6a4 4.8 0 1 0 8 0a4 4.8 0 1 0-8 0zM7.2 7a4.8 4.8 0 1 0 9.6 0a4.8 4.8 0 1 0-9.6 0zM9.2 6.4a1.1 1.1 0 1 0 2.2 0a1.1 1.1 0 1 0-2.2 0zM12.6 6.4a1.1 1.1 0 1 0 2.2 0a1.1 1.1 0 1 0-2.2 0zM10.8 8.5h2.4L12 10z"/><path d="M4.8 22.6a3.2 1.4 0 1 0 6.4 0a3.2 1.4 0 1 0-6.4 0zM12.8 22.6a3.2 1.4 0 1 0 6.4 0a3.2 1.4 0 1 0-6.4 0z"/></svg>"#
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::about::{about_page, agents_page};
    use crate::data_files::llms;
    use crate::generate::pages;
    use crate::get_page::get_page;
    use crate::home::home;
    use crate::people::Faces;
    use crate::rustyard::{INSTALL_LINE, SAFETY};
    use crate::static_files::FILES;
    use crate::test_support::{ARM_SETUP, ARM_ZIP, SETUP, ZIP, index_with};
    use rustyard_core::credits::PEOPLE;
    use rustyard_core::registry::{Index, bundled};

    #[test]
    fn commands_to_run_can_be_copied_and_samples_cannot() {
        let index = index_with(&[ZIP, ARM_ZIP, SETUP, ARM_SETUP]);
        let commands = |html: &str| -> Vec<String> {
            html.split(r#"<p class="cmd"#)
                .skip(1)
                .map(|c| {
                    c.split("<code>")
                        .nth(1)
                        .unwrap()
                        .split("</code>")
                        .next()
                        .unwrap()
                        .to_string()
                })
                .collect()
        };
        assert_eq!(
            commands(&get_page(&index)),
            [INSTALL_LINE, "curl -fsSL https://rustyard.store/install.sh | sh"]
        );
        let agents = agents_page(&index);
        assert_eq!(
            commands(&agents),
            [
                "claude mcp add rustyard -- rustyard mcp",
                "claude mcp add --transport http rustyard-web https://api.rustyard.store/mcp"
            ]
        );
        assert!(agents.contains("<pre><code>GET https://"));
        assert_eq!(commands(&home(&index)).len(), Os::ALL.len());
        for html in [get_page(&index), agents, home(&index)] {
            assert!(!html.contains("<button type=\"button\" class=\"copy"), "no dead button");
        }
    }

    #[test]
    fn every_page_says_what_it_keeps_and_downloads_say_what_is_checked() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        for (path, html) in pages(&index, &Faces::default()) {
            assert!(html.contains(&format!(r#"<p class="quiet">{PRIVACY}</p>"#)), "{path}");
            assert!(html.contains(SCRIPT_SLOT), "{path} has a place for its script");
            assert!(html.contains(r#"<button class="theme-toggle" type="button""#), "{path}");
            assert!(
                html.contains(r#"<span class="n"><span class="st" aria-hidden="true">★</span>"#),
                "{path} shows a star in the header even without a count"
            );
            if path.is_empty() || path == "get/" {
                assert!(html.contains(SAFETY), "{path}");
            }
        }
    }

    #[test]
    fn readme_icons_sit_in_their_headings_and_cards() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let get = get_page(&index);
        assert!(get.contains(&format!("<h2>{}In a terminal</h2>", pixel("tools"))));
        assert_eq!(get.matches(r#"class="px""#).count(), 1);
        let home = home(&index);
        assert_eq!(home.matches(&format!("<li>{}<h3>", pixel("search"))).count(), 1);
        assert!(about_page(&index, &Faces::default()).contains(r#"<h3>Add an app</h3>"#));
    }

    #[test]
    fn every_page_credits_the_people_who_make_rustyard() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let names = credits::names();
        for (path, html) in pages(&index, &Faces::default()) {
            assert!(
                html.contains(&format!(r#"<meta name="author" content="{names}">"#)),
                "{path}"
            );
            assert!(
                html.contains(&format!(
                    r#"A team effort by <a href="/about/">{names}</a>. Not affiliated with the Rust Foundation."#
                )),
                "{path}"
            );
        }
        let about = about_page(&index, &Faces::default());
        for p in &PEOPLE {
            assert!(about.contains(&format!("<h2>{}</h2>", p.name)), "{}", p.name);
            assert!(about.contains(&format!(r#"href="{}""#, p.github)), "{}", p.name);
            if let Some(l) = p.linkedin {
                assert!(about.contains(&format!(r#"href="{l}">LinkedIn</a>"#)), "{}", p.name);
                // In the structured data too, so search engines link the profiles.
                assert!(about.contains(&format!(r#""{l}""#)), "{}", p.name);
            }
        }
        let home = home(&index);
        for p in &PEOPLE {
            assert!(home.contains(&format!(r#""name":"{}""#, p.name)), "{}", p.name);
        }
        assert!(llms(&index).contains(&credits::summary()));
        assert!(!about.contains("most of"), "a team effort, not one author");
        assert!(about.contains(r#"<a href="https://wybe.me">Wybe Robotics</a>"#));
    }

    #[test]
    fn link_previews_show_the_wide_picture_the_site_serves() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        assert!(FILES.iter().any(|(n, _)| *n == "art/hero.png"));
        for (path, html) in pages(&index, &Faces::default()) {
            assert!(
                html.contains(r#"<meta property="og:image" content="https://rustyard.store/art/hero.png">"#),
                "{path}"
            );
            assert!(
                html.contains(r#"<meta name="twitter:card" content="summary_large_image">"#),
                "{path}"
            );
        }
    }

    #[test]
    fn links_to_the_repository_tell_github_only_the_site() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        for (path, html) in pages(&index, &Faces::default()) {
            assert!(
                html.contains(r#"<meta name="referrer" content="no-referrer">"#),
                "{path}"
            );
            let files = html.matches(&format!(r#"href="{REPO}/releases/download/"#)).count();
            let links = html.matches(&format!(r#"href="{REPO}"#)).count() - files;
            let told = html.matches(&format!(r#"{TO_REPO} href="{REPO}"#)).count();
            assert!(links > 0, "{path}");
            assert_eq!(links, told, "{path}");
        }
    }
}
