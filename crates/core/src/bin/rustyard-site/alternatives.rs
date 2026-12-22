//! The pages per program an application can replace, and the list of them.

use crate::app_page::{callouts, standing};
use crate::cards::{Place, card_replacing, card_version, flags, relation_badge, tile};
use crate::downloads::buttons;
use crate::get_page::get_panel;
use crate::layout::{breadcrumbs, icon, json_ld, layout, star_count, trail};
use crate::pictures::{LOGO_NOTICES, program_logos};
use crate::rustyard::SITE;
use crate::static_files::versioned;
use crate::text::{esc, listed, plain, stars, systems, time, updated_at, with_date};
use rustyard_core::manifest::{Kind, Relation};
use rustyard_core::registry::{App, Incumbent, Index};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fmt::Write;

/// Programs with at least one listed alternative.
pub(super) fn replaced_programs(index: &Index) -> usize {
    index
        .incumbents
        .iter()
        .filter(|i| !index.alternatives_for(i).is_empty())
        .count()
}

/// "Compared on Linux, checked Dec 19, 2026.", as far as the manifest says.
fn comparison(inc: &Incumbent, app: &App) -> Option<String> {
    let alt = app.alternative_to(inc)?;
    Some(with_date(&alt.checked_note()?, alt.checked()))
}

/// A program's only alternative, across the page: the app and its download,
/// then how it compares with the program.
fn sole_alternative(inc: &Incumbent, app: &App, relation: Relation, note: Option<&str>) -> String {
    let m = &app.manifest;
    let (id, name, old) = (esc(app.id()), esc(&m.name), esc(&inc.name));
    let mut chips = vec![star_count(app.meta.stars)];
    if app.meta.rust_percent > 0 {
        chips.push(format!("{}% Rust", app.meta.rust_percent));
    }
    if let Some(v) = &app.meta.latest_version {
        chips.push(esc(&card_version(v)));
    }
    if let Some(d) = updated_at(app) {
        chips.push(format!("Updated {}", time(d)));
    }
    let chips: String = chips
        .iter()
        .map(|c| format!(r#"<span class="chip">{c}</span>"#))
        .collect();
    let mut how = format!("<p>{}</p>\n", relation_badge(relation));
    if let Some(n) = note {
        let _ = writeln!(how, "<p>{}</p>", esc(&plain(n)));
    }
    if app.partial_rust() {
        let _ = writeln!(
            how,
            "<p>Rustyard lists it so you know it exists, but does not suggest it in place of {old}.</p>"
        );
    }
    if let Some(check) = comparison(inc, app) {
        let _ = writeln!(how, "<p class=\"hint\">{}</p>", esc(&check));
    }
    if m.kind == Kind::Application {
        let on = systems(app);
        how.push_str("<dl>");
        if !on.is_empty() {
            let _ = write!(how, "<div><dt>Works on</dt><dd>{}</dd></div>", listed(&on));
        }
        let place = if m.gui { "A window" } else { "A terminal" };
        let _ = writeln!(how, "<div><dt>Used in</dt><dd>{place}</dd></div></dl>");
    }
    format!(
        "<div class=\"sole\">\n<section>\n\
         <div class=\"title\">{tile}<div><h2><a href=\"/apps/{id}/\">{name}</a>{flags}</h2><p>{about}</p><div class=\"chips-row\">{chips}</div></div></div>\n\
         {callouts}{standing}<div class=\"get-app\">\n{buttons}<p class=\"about-app\"><a class=\"more\" href=\"/apps/{id}/\">More about {name}{arrow}</a></p>\n</div>\n</section>\n\
         <section class=\"panel how\"><h2>How it compares with {old}</h2>\n{how}</section>\n</div>\n",
        tile = tile(app),
        flags = flags(app, Place::Page),
        about = esc(app.description()),
        callouts = callouts(app),
        standing = standing(app),
        buttons = buttons(app),
        arrow = icon("arrow"),
    )
}

/// `found` are written mainly in Rust; `partial` only partly, and are
/// listed apart, after them. The only one there is gets the whole width.
pub(super) fn alternatives_page(
    inc: &Incumbent,
    found: &[(&App, Relation, Option<&str>)],
    partial: &[(&App, Relation, Option<&str>)],
) -> String {
    let old = &inc.name;
    let name = esc(old);
    let names: Vec<&str> = found.iter().map(|(a, ..)| a.manifest.name.as_str()).collect();
    let partial_names: Vec<&str> = partial.iter().map(|(a, ..)| a.manifest.name.as_str()).collect();
    let direct: Vec<&str> = found
        .iter()
        .filter(|(_, r, _)| *r == Relation::Direct)
        .map(|(a, ..)| a.manifest.name.as_str())
        .collect();
    // Answer first: people and search engines read the top.
    let mut intro = match direct.as_slice() {
        [] if names.is_empty() => format!(
            "No alternative to {old} written mainly in Rust is listed yet. {} {} partly written in Rust.",
            listed(&partial_names),
            if partial_names.len() == 1 { "is" } else { "are" }
        ),
        [] if names.len() == 1 => format!(
            "{} is an alternative to {old} written in Rust, but it does not do everything {old} does.",
            names[0]
        ),
        [] => format!(
            "{} are alternatives to {old} written in Rust. None of them does everything {old} does.",
            listed(&names)
        ),
        [one] => format!("{one} is an alternative to {old} written in Rust. It does the same job in a similar way."),
        many => format!(
            "{} are alternatives to {old} written in Rust. They do the same job in a similar way.",
            listed(many)
        ),
    };
    if !direct.is_empty() && direct.len() < names.len() {
        let partly: Vec<&str> = names.iter().copied().filter(|n| !direct.contains(n)).collect();
        let _ = write!(
            intro,
            " {} {} part of it.",
            listed(&partly),
            if partly.len() == 1 { "covers" } else { "cover" }
        );
    }
    if let Some((top, ..)) = found
        .iter()
        .max_by_key(|(a, ..)| a.meta.stars)
        .filter(|_| found.len() > 1)
    {
        let _ = write!(
            intro,
            " The most popular is {}, with {} stars on GitHub.",
            top.manifest.name,
            stars(top.meta.stars)
        );
    }
    let heading = if found.is_empty() {
        format!("{old} alternatives partly written in Rust")
    } else {
        format!("{old} alternatives written in Rust")
    };
    let mut body = format!(
        "{}<header class=\"page-head\"><h1>{}</h1>\n<p class=\"intro\">{}</p></header>\n",
        trail(&[("Alternatives", Some("/alternatives/")), (old, None)]),
        esc(&heading),
        esc(&intro)
    );
    let list = |body: &mut String, apps: &[(&App, Relation, Option<&str>)]| {
        body.push_str("<div class=\"alts\">\n");
        for (app, relation, note) in apps {
            body.push_str("<div class=\"alt\">");
            body.push_str(&card_replacing(
                app,
                std::slice::from_ref(old),
                *relation == Relation::Direct,
            ));
            let on = systems(app);
            let mut line = note.map(|n| format!(" {}", plain(n))).unwrap_or_default();
            if let Some(check) = comparison(inc, app) {
                let _ = write!(line, " {check}");
            }
            if app.manifest.kind == Kind::Application && !on.is_empty() {
                let _ = write!(line, " For {}.", listed(&on));
            }
            if app.manifest.kind == Kind::Application && !app.manifest.gui {
                line.push_str(" Used in a terminal.");
            }
            let _ = writeln!(
                body,
                "<p class=\"note\">{}{}</p></div>",
                relation_badge(*relation),
                esc(&line)
            );
        }
        body.push_str("</div>\n");
    };
    let sole = match (found, partial) {
        ([one], []) | ([], [one]) => Some(one),
        _ => None,
    };
    if let Some((app, relation, note)) = sole {
        body.push_str(&sole_alternative(inc, app, *relation, *note));
    } else if !found.is_empty() {
        list(&mut body, found);
    }
    if sole.is_none() && !partial.is_empty() {
        let _ = writeln!(
            body,
            "<h2>Partly written in Rust</h2>\n<p class=\"hint\">Rust is the second largest language in these. Rustyard lists them so you know they exist, but does not suggest them in place of {name}.</p>"
        );
        list(&mut body, partial);
    }
    if !inc.aliases.is_empty() {
        let _ = writeln!(
            body,
            "<p class=\"hint aka\">Also worth a look if you searched for: {}.</p>",
            esc(&inc.aliases.join(", "))
        );
    }
    body.push_str(&get_panel());
    let path = format!("alternatives/{}/", inc.id);
    let items: Vec<Value> = found
        .iter()
        .chain(partial)
        .enumerate()
        .map(|(i, (a, ..))| {
            json!({ "@type": "ListItem", "position": i + 1, "name": a.manifest.name, "url": format!("{SITE}/apps/{}/", a.id()) })
        })
        .collect();
    body.push_str(&json_ld(vec![
        json!({ "@type": "ItemList", "name": heading, "itemListElement": items }),
        breadcrumbs(&[("Rustyard", ""), ("Alternatives", "alternatives/"), (old, &path)]),
    ]));
    let title = match (found, partial_names.as_slice()) {
        ([], [one]) => format!("{old} alternative partly written in Rust: {one}"),
        ([], many) => format!("{} {old} alternatives partly written in Rust", many.len()),
        ([_], _) => format!("{old} alternative written in Rust: {}", names[0]),
        _ => format!("{} {old} alternatives written in Rust", found.len()),
    };
    layout(&title, &intro, &path, &body)
}

/// An app under a program it replaces on /alternatives/: its small logo, if
/// the site has it (see [`crate::pictures::local_icons`]), and its name. They share an element
/// with the comma before the next app, so that a line break cannot part them.
fn replacing_app(app: &App, last: bool) -> String {
    let logo = match app.meta.icon.as_deref().filter(|u| u.starts_with("/icons/")) {
        Some(url) => format!(
            r#"<img src="{}" width="16" height="16" alt="" loading="lazy">"#,
            esc(url)
        ),
        None => String::new(),
    };
    let partly = if app.partial_rust() { " (partly Rust)" } else { "" };
    let comma = if last { "" } else { "," };
    format!("<span>{logo}{}{partly}{comma}</span>", esc(&app.manifest.name))
}

/// Every program with a Rust alternative, so each of those pages is one
/// click from anywhere.
pub(super) fn alternatives_index(index: &Index) -> String {
    let mut rows: Vec<(&Incumbent, Vec<String>)> = index
        .incumbents
        .iter()
        .map(|i| {
            let found = index.alternatives_for(i);
            let apps = found
                .iter()
                .enumerate()
                .map(|(n, (app, ..))| replacing_app(app, n + 1 == found.len()))
                .collect();
            (i, apps)
        })
        .filter(|(_, apps): &(_, Vec<String>)| !apps.is_empty())
        .collect();
    rows.sort_by_key(|(i, _)| i.name.to_lowercase());
    let letter = |name: &str| -> char {
        name.chars()
            .next()
            .filter(|c| c.is_ascii_alphabetic())
            .map_or('#', |c| c.to_ascii_uppercase())
    };
    let letters: Vec<char> = rows
        .iter()
        .map(|(i, _)| letter(&i.name))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let jump: Vec<String> = letters
        .iter()
        .map(|l| {
            format!(
                r##"<a href="#letter-{}">{l}</a>"##,
                if *l == '#' { "0".into() } else { l.to_string() }
            )
        })
        .collect();
    let mut body = format!(
        "{}<header class=\"page-head\"><h1>Programs with a Rust alternative</h1>\n<p class=\"intro\">Find the program you use today. We list alternatives written in Rust for {} of them.</p></header>\n<nav class=\"jump\" aria-label=\"Jump to letter\">{}</nav>\n",
        trail(&[("Apps", Some("/#apps")), ("Alternatives", None)]),
        rows.len(),
        jump.join("")
    );
    let logos = program_logos()
        .as_ref()
        .expect("the website build stops on a logo without its record");
    let mut credits = String::new();
    let mut current = None;
    for (inc, apps) in &rows {
        let l = letter(&inc.name);
        if current != Some(l) {
            if current.is_some() {
                body.push_str("</ul></section>\n");
            }
            let id = if l == '#' { "0".to_string() } else { l.to_string() };
            let _ = writeln!(
                body,
                "<section class=\"letter\" id=\"letter-{id}\"><h2>{l}</h2><ul class=\"programs\">"
            );
            current = Some(l);
        }
        let logo = match logos.get(&inc.id) {
            Some(logo) => {
                let r = &logo.record;
                let _ = writeln!(
                    credits,
                    r#"<li><strong>{}</strong>: {} · <a href="{}">{}</a> · <a href="{}">source</a></li>"#,
                    esc(&inc.name),
                    esc(&r.author),
                    esc(&r.license_url),
                    esc(&r.license),
                    esc(&r.source)
                );
                format!(
                    r#"<img class="logo" src="{}" width="22" height="22" alt="" loading="lazy">"#,
                    esc(&versioned(&logo.file, &logo.png))
                )
            }
            None => String::new(),
        };
        let _ = writeln!(
            body,
            "<li><a href=\"/alternatives/{}/\"><strong>{}{logo}</strong><span>{}</span></a></li>",
            esc(&inc.id),
            esc(&inc.name),
            apps.join(" ")
        );
    }
    if current.is_some() {
        body.push_str("</ul></section>\n");
    }
    body.push_str("<section class=\"credits\"><p>The names and logos of these programs belong to their owners, and Rustyard is not affiliated with them.</p>\n");
    if !credits.is_empty() {
        let _ = writeln!(
            body,
            "<details><summary>Logo credits</summary>\n<p>We only made the logos smaller. Some licenses ask for their text to go with the logo: <a href=\"{}\">read those texts</a>.</p>\n<ul>\n{credits}</ul></details>",
            versioned(LOGO_NOTICES.0, LOGO_NOTICES.1.as_bytes())
        );
    }
    body.push_str("</section>\n");
    layout(
        "Programs with an alternative written in Rust",
        "A list of well-known programs and the alternatives to them written in Rust, for Windows, Mac and Linux.",
        "alternatives/",
        &body,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::card;
    use crate::generate::pages;
    use crate::people::Faces;
    use crate::test_support::main_of;
    use rustyard_core::manifest::Alternative;
    use rustyard_core::platform::Os;
    use rustyard_core::registry::bundled;

    /// The apps on a program's second line on /alternatives/: each one's logo
    /// tag, empty without a logo, and the text after it.
    fn second_line(html: &str, program: &str) -> Vec<(String, String)> {
        let start = format!("<li><a href=\"/alternatives/{program}/\">");
        let (_, entry) = html.split_once(start.as_str()).unwrap();
        let (entry, _) = entry.split_once("</span></span></a></li>").unwrap();
        let (_, apps) = entry.split_once("</strong><span><span>").unwrap();
        apps.split("</span> <span>")
            .map(|app| app.split_at(app.find('>').map_or(0, |end| end + 1)))
            .map(|(logo, text)| (logo.to_string(), text.to_string()))
            .collect()
    }

    /// The logo tag directly before `name` on a program's second line.
    fn logo_before(html: &str, program: &str, name: &str) -> String {
        let apps = second_line(html, program);
        let app = apps.iter().find(|(_, text)| text.trim_end_matches(',') == name);
        app.unwrap_or_else(|| panic!("no {name} for {program}: {apps:?}"))
            .0
            .clone()
    }

    fn small_logo(src: &str) -> String {
        format!(r#"<img src="{src}" width="16" height="16" alt="" loading="lazy">"#)
    }

    #[test]
    fn a_replacing_app_shows_its_logo_only_from_the_site() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        for (icon, logo) in [
            (Some("/icons/x.png"), small_logo("/icons/x.png")),
            (Some("https://a.example/x.png"), String::new()),
            (None, String::new()),
        ] {
            let app = index.apps.iter_mut().find(|a| a.id() == "rustdesk").unwrap();
            app.meta.icon = icon.map(String::from);
            let html = alternatives_index(&index);
            assert_eq!(logo_before(&html, "teamviewer", "RustDesk"), logo, "{icon:?}");
        }
    }

    #[test]
    fn several_replacing_apps_keep_their_order_and_their_own_logos() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let program = index
            .incumbents
            .iter()
            .max_by_key(|i| index.alternatives_for(i).len())
            .unwrap()
            .clone();
        let ids: Vec<String> = index
            .alternatives_for(&program)
            .iter()
            .map(|(a, ..)| a.id().to_string())
            .collect();
        assert!(ids.len() > 3, "{} has few alternatives", program.id);
        for (n, id) in ids.iter().enumerate() {
            let app = index.apps.iter_mut().find(|a| a.id() == id).unwrap();
            app.meta.icon = (n % 2 == 0).then(|| format!("/icons/{id}.png"));
            app.meta.partial_rust = n == 1;
            if n == 0 {
                app.manifest.name.push_str(" <&>");
            }
        }
        let apps = index.alternatives_for(&program);
        let expected: Vec<(String, String)> = apps
            .iter()
            .enumerate()
            .map(|(n, (app, ..))| {
                let logo = app.meta.icon.as_deref().map(small_logo).unwrap_or_default();
                let partly = if app.partial_rust() { " (partly Rust)" } else { "" };
                let comma = if n + 1 < apps.len() { "," } else { "" };
                (logo, format!("{}{partly}{comma}", esc(&app.manifest.name)))
            })
            .collect();
        assert_eq!(second_line(&alternatives_index(&index), &program.id), expected);
    }

    #[test]
    fn an_alternatives_page_labels_a_card_for_its_own_program() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let pages = pages(&index, &Faces::default());
        let card_on = |path: &str| {
            let (_, html) = pages.iter().find(|(p, _)| p == path).unwrap();
            let end = html.split(r#"data-id="wezterm""#).nth(1).expect("WezTerm is listed");
            end.split("</a>").next().unwrap().to_string()
        };
        assert!(card_on("alternatives/terminal/").contains("</span><s>"));
        assert!(card_on("alternatives/tmux/").contains(r#"</span><s class="partial">"#));
        assert!(
            card(&index, index.app("wezterm").unwrap()).contains(r#"</span><s class="partial">"#),
            "partial overall, because it is for one of them"
        );
    }

    /// The page of `inc` with only these alternatives.
    fn alternatives_with(index: &Index, inc: &str, ids: &[&str]) -> String {
        let inc = index.incumbent(inc).unwrap();
        let (partial, found): (Vec<_>, Vec<_>) = index
            .alternatives_for(inc)
            .into_iter()
            .filter(|(a, ..)| ids.contains(&a.id()))
            .partition(|(a, ..)| a.partial_rust());
        assert_eq!(found.len() + partial.len(), ids.len());
        alternatives_page(inc, &found, &partial)
    }

    fn index_with_rustdesk(change: impl Fn(&mut App)) -> Index {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        change(index.apps.iter_mut().find(|a| a.id() == "rustdesk").unwrap());
        index
    }

    #[test]
    fn a_program_with_one_alternative_offers_its_download() {
        let index = index_with_rustdesk(|app| {
            app.meta.new_project = true;
            app.meta.unofficial = Some("Example".into());
            app.manifest.alternatives_to = vec![Alternative::Detailed {
                name: "teamviewer".into(),
                relation: Relation::Partial,
                notes: Some("No meetings.".into()),
                compared_on: Some(Os::Linux),
                checked: Some("2026-12-19".into()),
            }];
        });
        let app = index.app("rustdesk").unwrap();
        let html = alternatives_with(&index, "teamviewer", &["rustdesk"]);
        let main = main_of(&html);
        assert!(main.contains(r#"<div class="sole">"#) && !main.contains(r#"class="alts""#));
        assert!(main.contains(&buttons(app)), "the same buttons as the app's own page");
        let download = main.find(r#"class="downloads""#).unwrap();
        for label in ["New project", "Unofficial"] {
            assert!(main.find(&format!(">{label}</span>")).unwrap() < download, "{label}");
        }
        assert!(main.contains(r#"<h2><a href="/apps/rustdesk/">RustDesk</a>"#));
        assert!(main.contains("How it compares with TeamViewer</h2>"));
        assert!(main.contains(relation_badge(Relation::Partial)));
        assert!(main.contains("No meetings."));
        assert!(main.contains("Compared on Linux, checked Dec 19, 2026."));
        for id in main.split(" id=\"").skip(1).map(|s| s.split('"').next().unwrap()) {
            assert_eq!(html.matches(&format!(" id=\"{id}\"")).count(), 1, "{id} twice");
        }
    }

    #[test]
    fn a_sole_alternative_partly_in_rust_says_so_before_its_download() {
        let index = index_with_rustdesk(|app| {
            app.meta.partial_rust = true;
            app.meta.rust_percent = 44;
        });
        let html = alternatives_with(&index, "teamviewer", &["rustdesk"]);
        assert!(html.contains("<h1>TeamViewer alternatives partly written in Rust</h1>"));
        let note = html.find(r#"<p class="callout part">Partly written in Rust"#).unwrap();
        assert!(note < html.find(r#"class="downloads""#).unwrap());
        assert!(html.contains("does not suggest it in place of TeamViewer."));
    }

    #[test]
    fn a_sole_alternative_without_a_file_links_to_its_website() {
        let index = index_with_rustdesk(|app| app.meta.assets.clear());
        let html = alternatives_with(&index, "teamviewer", &["rustdesk"]);
        assert!(html.contains(">Go to website</a>") && !html.contains(">Download for "));
    }

    #[test]
    fn several_alternatives_keep_the_grid() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let inc = index
            .incumbents
            .iter()
            .find(|i| index.alternatives_for(i).len() > 1)
            .unwrap();
        let ids: Vec<&str> = index.alternatives_for(inc).iter().map(|(a, ..)| a.id()).collect();
        let html = alternatives_with(&index, &inc.id, &ids);
        assert!(html.contains(r#"<div class="alts">"#) && !html.contains(r#"class="sole""#));
    }

    #[test]
    fn partial_rust_is_labelled_and_listed_apart() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let app = index.apps.iter_mut().find(|a| a.id() == "rustdesk").unwrap();
        app.meta.partial_rust = true;
        app.meta.rust_percent = 44;
        let other = index.apps.iter_mut().find(|a| a.id() == "ripgrep").unwrap();
        other
            .manifest
            .alternatives_to
            .push(Alternative::Name("teamviewer".into()));
        let pages = pages(&index, &Faces::default());
        let page = |p: &str| &pages.iter().find(|(path, _)| path == p).unwrap().1;
        let rustdesk = page("apps/rustdesk/");
        assert!(
            rustdesk.contains("alternative partly written in Rust</title>"),
            "{rustdesk}"
        );
        // The label sits beside the name, and the note before the downloads.
        assert!(
            rustdesk.contains("<h1>RustDesk <span class=\"flag part\""),
            "{rustdesk}"
        );
        assert!(rustdesk.contains(">Partly Rust · 44%</span></h1>"));
        let note = rustdesk
            .find("<p class=\"callout part\">Partly written in Rust: Rust is 44% of the code")
            .unwrap();
        assert!(note < rustdesk.find("class=\"downloads\"").unwrap());
        let teamviewer = page("alternatives/teamviewer/");
        let (main, apart) = teamviewer.split_once("<h2>Partly written in Rust</h2>").unwrap();
        assert!(!main.contains("href=\"/apps/rustdesk/\"") && main.contains("href=\"/apps/ripgrep/\""));
        assert!(
            apart.contains("href=\"/apps/rustdesk/\"")
                && apart.contains(r#"<span title="Partly written in Rust: Rust is 44% of the code"#)
                && apart.contains(">44% Rust</span>"),
            "{apart}"
        );
        assert!(page("alternatives/").contains("RustDesk (partly Rust)"));
    }
}
