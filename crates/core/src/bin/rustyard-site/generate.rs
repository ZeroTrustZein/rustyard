//! Writes every file of the site to the output folder: the pages, the data
//! files, the pictures and the browser code.

use crate::about::{about_page, agents_page, signing_page, why_page};
use crate::alternatives::{alternatives_index, alternatives_page};
use crate::app_page::app_page;
use crate::data_files::{APPS_BADGE, api_files, apps_badge, llms};
use crate::get_page::get_page;
use crate::home::home;
use crate::layout::{layout, with_script};
use crate::people::{Faces, contributor_files, local_faces};
use crate::pictures::{LOGO_NOTICES, local_icons, program_logos};
use crate::rustyard::{DISCORD_INVITE, SITE};
use crate::star_chart::{own_star_times, star_chart_files, unix_now};
use crate::static_files::{FILES, GOOGLE_VERIFICATION, stylesheet, versioned};
use rustyard_core::registry::Index;
use std::fmt::Write;
use std::path::Path;

/// `web` is the folder `cargo xtask site-web` wrote the site's browser code
/// to (crates/site-web). Without it the pages run no script.
pub(super) fn build(index: &Path, out: &Path, web: Option<&Path>) -> rustyard_core::Result<usize> {
    // Before anything is written: no website with a logo that may not be on it.
    let logos = program_logos().as_ref().map_err(Clone::clone)?;
    let raw = std::fs::read(index)?;
    let mut index = Index::parse(&raw)?;
    for (path, bytes) in api_files(&index, &raw)? {
        let file = out.join(path);
        std::fs::create_dir_all(file.parent().expect("API files are in a folder"))?;
        std::fs::write(file, bytes)?;
    }
    // After the API files, which keep the registry's own logo addresses.
    local_icons(&mut index, out);
    let faces = local_faces(out);
    let mut pages = pages(&index, &faces);
    let mut not_found = not_found();
    let scripts = match web {
        Some(dir) => Some([script(dir, out, "site")?, script(dir, out, "home")?]),
        None => None,
    };
    for (i, (_, html)) in pages.iter_mut().enumerate() {
        let tag = scripts.as_ref().map(|[site, home]| if i == 0 { home } else { site });
        *html = with_script(html, tag.map(String::as_str));
    }
    not_found = with_script(&not_found, scripts.as_ref().map(|[site, _]| site.as_str()));
    for (path, html) in &pages {
        let dir = out.join(path);
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("index.html"), html)?;
    }
    let map = sitemap(&pages);
    let summary = llms(&index);
    let apps_badge = apps_badge(&index);
    let discord = discord_redirect();
    let files: [(&str, &[u8]); 14] = [
        ("discord/index.html", discord.as_bytes()),
        ("llms.txt", summary.as_bytes()),
        ("sitemap.xml", map.as_bytes()),
        ("404.html", not_found.as_bytes()),
        (
            "robots.txt",
            b"User-agent: *\nAllow: /\nSitemap: https://rustyard.store/sitemap.xml\n",
        ),
        ("style.css", stylesheet().as_bytes()),
        (APPS_BADGE, apps_badge.as_bytes()),
        GOOGLE_VERIFICATION,
        ("logo.png", include_bytes!("../../../../rustyard/assets/logo-256.png")),
        ("favicon.png", include_bytes!("../../../../rustyard/assets/logo-64.png")),
        // Asked for by address, without reading the page: browsers, bookmarks
        // and search engines want /favicon.ico, iPhones /apple-touch-icon.png.
        ("favicon.ico", include_bytes!("../../../../../site/favicon.ico")),
        (
            "apple-touch-icon.png",
            include_bytes!("../../../../../site/apple-touch-icon.png"),
        ),
        ("fonts/OFL.txt", include_bytes!("../../../../../site/fonts/OFL.txt")),
        (LOGO_NOTICES.0, LOGO_NOTICES.1.as_bytes()),
    ];
    let logos = logos.values().map(|l| (l.file.as_str(), l.png.as_slice()));
    for (name, bytes) in files.into_iter().chain(FILES).chain(logos) {
        let file = out.join(name);
        std::fs::create_dir_all(file.parent().expect("site files are in a folder"))?;
        std::fs::write(file, bytes)?;
    }
    for (name, svg) in star_chart_files(&own_star_times(), unix_now())
        .into_iter()
        .chain(contributor_files(&faces.thanks))
    {
        std::fs::write(out.join(name), svg)?;
    }
    Ok(pages.len())
}

/// GitHub Pages cannot answer with a redirect, so the page itself does it.
fn discord_redirect() -> String {
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="refresh" content="0; url={DISCORD_INVITE}">
<meta name="robots" content="noindex">
<meta name="referrer" content="no-referrer">
<title>Rustyard on Discord</title>
</head>
<body><p><a href="{DISCORD_INVITE}">Join the Rustyard Discord</a></p></body>
</html>
"#
    )
}

fn sitemap(pages: &[(String, String)]) -> String {
    let mut map = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    for (path, _) in pages {
        let _ = writeln!(map, "<url><loc>{SITE}/{path}</loc></url>");
    }
    map.push_str("</urlset>\n");
    map
}

/// Copies the `name` build of crates/site-web from `dir` to the site, and
/// returns the tag that loads it. wasm-bindgen's loader (`--target web`)
/// only exports a start function, so a call to it is added at the end, with
/// the module's versioned address: the page itself carries no script.
fn script(dir: &Path, out: &Path, name: &str) -> rustyard_core::Result<String> {
    let wasm = std::fs::read(dir.join(format!("{name}_bg.wasm")))?;
    let wasm_at = versioned(&format!("{name}.wasm"), &wasm);
    let glue = String::from_utf8(std::fs::read(dir.join(format!("{name}.js")))?)
        .map_err(|e| rustyard_core::Error::new(format!("{name}.js: {e}")))?;
    let glue = starting(&glue, &wasm_at)?;
    std::fs::write(out.join(format!("{name}.wasm")), &wasm)?;
    std::fs::write(out.join(format!("{name}.js")), &glue)?;
    Ok(format!(
        "<script type=\"module\" src=\"{}\"></script>\n",
        versioned(&format!("{name}.js"), glue.as_bytes())
    ))
}

fn starting(glue: &str, wasm_at: &str) -> rustyard_core::Result<String> {
    if !glue.contains("__wbg_init as default") {
        rustyard_core::bail!("wasm-bindgen's loader no longer exports __wbg_init: update rustyard-site");
    }
    Ok(format!("{glue}\n__wbg_init({{ module_or_path: \"{wasm_at}\" }});\n"))
}

pub(super) fn not_found() -> String {
    layout(
        "Not found · Rustyard",
        "There is no page at this address on rustyard.store.",
        "404.html",
        "<section class=\"missing\"><h1>Nothing here.</h1>\n<p class=\"lede\">There is no page at this address. The app may have been renamed or removed from the registry.</p>\n\
<p class=\"links\"><a class=\"button\" href=\"/\">Search all applications</a> <a class=\"button quiet\" href=\"/alternatives/\">Find by the program you use</a></p></section>\n",
    )
}

/// Every page as (path, HTML). Paths end in `/` and are empty for the front page.
pub(super) fn pages(index: &Index, faces: &Faces) -> Vec<(String, String)> {
    let mut out = vec![
        (String::new(), home(index)),
        ("get/".into(), get_page(index)),
        ("alternatives/".into(), alternatives_index(index)),
        ("agents/".into(), agents_page(index)),
        ("about/".into(), about_page(index, faces)),
        ("why/".into(), why_page(index)),
        ("code-signing/".into(), signing_page()),
    ];
    for app in &index.apps {
        out.push((format!("apps/{}/", app.id()), app_page(index, app)));
    }
    for inc in &index.incumbents {
        let (partial, found): (Vec<_>, Vec<_>) = index
            .alternatives_for(inc)
            .into_iter()
            .partition(|(a, ..)| a.partial_rust());
        if !found.is_empty() || !partial.is_empty() {
            out.push((
                format!("alternatives/{}/", inc.id),
                alternatives_page(inc, &found, &partial),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::tile;
    use crate::layout::SCRIPT_SLOT;
    use crate::static_files::asset;
    use crate::test_support::page_at;
    use rustyard_core::registry::bundled;
    use std::collections::BTreeSet;

    const GLUE: &str = "async function __wbg_init(m) {}\nexport { initSync, __wbg_init as default };\n";

    #[test]
    fn each_page_loads_its_build_of_the_site_code_by_its_contents() {
        let dir = std::env::temp_dir().join(format!("rustyard-site-web-{}", std::process::id()));
        let (web, out) = (dir.join("web"), dir.join("out"));
        std::fs::create_dir_all(&web).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        for name in ["site", "home"] {
            std::fs::write(web.join(format!("{name}.js")), GLUE).unwrap();
            std::fs::write(web.join(format!("{name}_bg.wasm")), name).unwrap();
        }
        let tag = script(&web, &out, "home").unwrap();
        let served = std::fs::read_to_string(out.join("home.js")).unwrap();
        let wasm_at = versioned("home.wasm", b"home");
        assert!(
            served.ends_with(&format!("__wbg_init({{ module_or_path: \"{wasm_at}\" }});\n")),
            "{served}"
        );
        assert_eq!(std::fs::read(out.join("home.wasm")).unwrap(), b"home");
        let src = versioned("home.js", served.as_bytes());
        assert_eq!(tag, format!("<script type=\"module\" src=\"{src}\"></script>\n"));
        assert!(
            starting("export default init;", &wasm_at).is_err(),
            "a loader it cannot start"
        );

        let index = Index::parse(bundled().as_bytes()).unwrap();
        let plain = home(&index);
        assert!(plain.contains(SCRIPT_SLOT));
        assert!(
            !with_script(&plain, None).contains("<script type=\"module\""),
            "no script without the build"
        );
        assert!(with_script(&plain, Some(&tag)).contains(&tag));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_internal_link_has_a_page() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let pages = pages(&index, &Faces::default());
        let paths: BTreeSet<&str> = pages.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(paths.len(), pages.len(), "two pages share a path");
        for (path, html) in &pages {
            for link in html.split("href=\"/").skip(1) {
                let link = link.split('"').next().unwrap().split(['#', '?']).next().unwrap();
                let known = paths.contains(link)
                    || [
                        "style.css",
                        "favicon.png",
                        "apple-touch-icon.png",
                        "discord/",
                        LOGO_NOTICES.0,
                    ]
                    .contains(&link)
                    || FILES.iter().any(|(name, _)| *name == link);
                assert!(known, "{path} links to /{link}");
            }
        }
    }

    #[test]
    fn logos_are_served_from_the_site() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let app = index.apps.iter().find(|a| a.meta.icon.is_some()).unwrap();
        let url = app.meta.icon.clone().unwrap();
        // Not fetched: the letter, never the remote file.
        assert!(tile(app).starts_with("<span class=\"tile\""));
        for (path, html) in pages(&index, &Faces::default()) {
            assert!(!html.contains(&url) && !html.contains("src=\"https:"), "{path}");
            assert!(html.contains("img-src 'self';"), "{path}");
        }
        let id = app.id().to_string();
        let app = index.apps.iter_mut().find(|a| a.id() == id).unwrap();
        app.meta.icon = Some("/icons/abc.png".into());
        assert!(tile(app).contains(r#"src="/icons/abc.png""#));
    }

    #[test]
    fn fonts_and_pictures_are_served_from_the_site_by_their_contents() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let css = stylesheet();
        for url in css.split("url(\"").skip(1) {
            let url = url.split('"').next().unwrap();
            let name = url.trim_start_matches('/').split('?').next().unwrap();
            let (_, bytes) = FILES
                .iter()
                .find(|(n, _)| *n == name)
                .unwrap_or_else(|| panic!("{url}"));
            assert_eq!(url, versioned(name, bytes), "{name}");
        }
        for (path, html) in pages(&index, &Faces::default()) {
            assert!(html.contains("font-src 'self';"), "{path}");
            for font in ["fonts/Geist-Regular.woff2", "fonts/Geist-SemiBold.woff2"] {
                assert!(
                    html.contains(&format!(
                        r#"<link rel="preload" href="{}" as="font" type="font/woff2" crossorigin>"#,
                        asset(font)
                    )),
                    "{path} {font}"
                );
                assert!(css.contains(&asset(font)), "{font}");
            }
            for src in html.split(" src=\"/").skip(1) {
                let name = src.split(['"', '?']).next().unwrap();
                let served = FILES.iter().any(|(n, _)| *n == name)
                    || ["favicon.png", "logo.png"].contains(&name)
                    || name.starts_with("icons/")
                    || name.starts_with("avatars/");
                assert!(served, "{path} shows /{name}");
            }
        }
    }

    #[test]
    fn every_page_links_to_the_discord_redirect() {
        for path in ["", "get/", "about/", "why/"] {
            assert!(page_at(path).contains(r#"<a href="/discord/">Discord</a>"#), "/{path}");
            assert!(
                page_at(path).contains(r#"<a class="discord" href="/discord/""#),
                "/{path}"
            );
        }
        let redirect = discord_redirect();
        assert!(
            redirect.contains(&format!(r#"content="0; url={DISCORD_INVITE}""#)),
            "{redirect}"
        );
    }

    #[test]
    fn the_sitemap_has_every_page_and_the_code_signing_policy() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let pages = pages(&index, &Faces::default());
        let map = sitemap(&pages);
        assert_eq!(map.matches("<url>").count(), pages.len());
        assert!(map.contains("<loc>https://rustyard.store/code-signing/</loc>"));
    }
}
