//! The team and the contributors, with their pictures.

use crate::pictures::{ICON_SIZE, Picture, local_pictures};
use crate::text::esc;
use rustyard_core::credits::PEOPLE;
use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::Path;

/// GitHub logins of Rustyard's contributors: the authors of merged pull
/// requests, most first, then anyone else GitHub counts commits for. The Site
/// workflow saves them to the file `RUSTYARD_CONTRIBUTORS` names, one a line.
fn own_contributors() -> String {
    file_named_by("RUSTYARD_CONTRIBUTORS")
}

/// The apps people added to the registry, newest first, as `<app id> <login>`
/// a line. The Site workflow saves them to the file `RUSTYARD_CONTRIBUTED` names.
pub(super) fn own_contributed() -> String {
    file_named_by("RUSTYARD_CONTRIBUTED")
}

fn file_named_by(var: &str) -> String {
    std::env::var_os(var)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default()
}

/// Someone outside the team, not a bot, with a login GitHub could have
/// given, so it is safe in a link.
fn outside_login(login: &str) -> bool {
    !login.is_empty()
        && login.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !login.ends_with("-bot")
        && !PEOPLE.iter().any(|p| p.login.eq_ignore_ascii_case(login))
}

/// The people outside the team to thank, each once.
fn contributors(list: &str) -> Vec<&str> {
    let mut seen = BTreeSet::new();
    list.lines()
        .map(str::trim)
        .filter(|l| outside_login(l) && seen.insert(l.to_ascii_lowercase()))
        .collect()
}

/// The apps people outside the team added, newest first, with who added each.
pub(super) fn contributed(list: &str) -> Vec<(&str, &str)> {
    list.lines()
        .filter_map(|l| l.trim().split_once(' '))
        .map(|(id, login)| (id, login.trim()))
        .filter(|(_, login)| outside_login(login))
        .collect()
}

/// Someone on the team or outside it, with the site's copy of their GitHub
/// picture when it could be fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Contributor {
    pub(super) login: String,
    pub(super) avatar: Option<Picture>,
}

/// The people the About page shows: the team, and the contributors to thank.
#[derive(Debug, Default)]
pub(super) struct Faces {
    pub(super) team: Vec<Contributor>,
    pub(super) thanks: Vec<Contributor>,
}

/// The team and the people to thank, with the site's own copies of their
/// GitHub pictures, so visitors never load one from GitHub.
pub(super) fn local_faces(out: &Path) -> Faces {
    let list = own_contributors();
    let team: Vec<&str> = PEOPLE.iter().map(|p| p.login).collect();
    let thanks = contributors(&list);
    let urls: Vec<String> = team.iter().chain(&thanks).map(|l| avatar_url(l)).collect();
    let avatars = local_pictures(&urls, out, "avatars");
    println!("fetched {} of {} pictures of people", avatars.len(), urls.len());
    let with_pictures = |logins: Vec<&str>| {
        logins
            .into_iter()
            .map(|login| Contributor {
                login: login.to_string(),
                avatar: avatars.get(&avatar_url(login)).cloned(),
            })
            .collect()
    };
    Faces {
        team: with_pictures(team),
        thanks: with_pictures(thanks),
    }
}

fn avatar_url(login: &str) -> String {
    format!("https://avatars.githubusercontent.com/{login}?size={ICON_SIZE}")
}

/// A contributor's picture, or the first letter of their login.
pub(super) fn avatar(c: &Contributor) -> String {
    match &c.avatar {
        Some(p) => format!(
            r#"<img class="avatar" src="{}" width="40" height="40" alt="" loading="lazy">"#,
            esc(&p.path)
        ),
        None => format!(
            r#"<span class="avatar" aria-hidden="true">{}</span>"#,
            initial(&c.login)
        ),
    }
}

fn initial(login: &str) -> String {
    login.chars().take(1).flat_map(char::to_uppercase).collect()
}

const THANKS_W: usize = 720;
const THANKS_COLUMNS: usize = 8;
const THANKS_CELL_H: usize = 96;
const THANKS_PICTURE: usize = 56;
/// Longer logins are cut short to fit under their picture.
const THANKS_LOGIN_CHARS: usize = 13;

/// The contributors as pictures with their logins, light and dark, for the
/// README. GitHub shows a README's SVG as an image, which loads nothing from
/// elsewhere, so the pictures are inside it.
pub(super) fn contributor_files(thanks: &[Contributor]) -> Vec<(&'static str, String)> {
    if thanks.is_empty() {
        return Vec::new();
    }
    [
        ("contributors-light.svg", "#4a4945", "#e8e6dc"),
        ("contributors-dark.svg", "#d6d2ca", "#3b3934"),
    ]
    .into_iter()
    .map(|(file, text, edge)| (file, contributor_svg(thanks, text, edge)))
    .collect()
}

fn contributor_svg(thanks: &[Contributor], text: &str, edge: &str) -> String {
    use base64::Engine as _;
    let cell_w = THANKS_W / THANKS_COLUMNS;
    let height = thanks.len().div_ceil(THANKS_COLUMNS) * THANKS_CELL_H;
    let logins: Vec<&str> = thanks.iter().map(|c| c.login.as_str()).collect();
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{THANKS_W}" height="{height}" viewBox="0 0 {THANKS_W} {height}" role="img" aria-label="Rustyard's contributors: {}">"#,
        esc(&logins.join(", "))
    );
    let _ = write!(
        svg,
        r#"<style>.t{{font:12px -apple-system,"Segoe UI",Helvetica,Arial,sans-serif;fill:{text}}}.l{{font-size:22px;font-weight:600}}</style><defs><clipPath id="round" clipPathUnits="objectBoundingBox"><circle cx=".5" cy=".5" r=".5"/></clipPath></defs>"#
    );
    for (row, people) in thanks.chunks(THANKS_COLUMNS).enumerate() {
        let left = (THANKS_W - people.len() * cell_w) / 2;
        let top = row * THANKS_CELL_H + 8;
        for (i, c) in people.iter().enumerate() {
            let cx = left + i * cell_w + cell_w / 2;
            let r = THANKS_PICTURE / 2;
            match &c.avatar {
                Some(p) => {
                    let _ = write!(
                        svg,
                        r#"<image href="data:image/png;base64,{}" x="{}" y="{top}" width="{THANKS_PICTURE}" height="{THANKS_PICTURE}" clip-path="url(#round)"/>"#,
                        base64::engine::general_purpose::STANDARD.encode(&p.png),
                        cx - r
                    );
                }
                None => {
                    let _ = write!(
                        svg,
                        r#"<circle cx="{cx}" cy="{}" r="{r}" fill="{edge}"/><text class="t l" x="{cx}" y="{}" text-anchor="middle">{}</text>"#,
                        top + r,
                        top + r + 8,
                        esc(&initial(&c.login))
                    );
                }
            }
            let _ = write!(
                svg,
                r#"<circle cx="{cx}" cy="{}" r="{r}" fill="none" stroke="{edge}"/><text class="t" x="{cx}" y="{}" text-anchor="middle">{}</text>"#,
                top + r,
                top + THANKS_PICTURE + 20,
                esc(&short_login(&c.login))
            );
        }
    }
    svg.push_str("</svg>\n");
    svg
}

fn short_login(login: &str) -> String {
    if login.chars().count() <= THANKS_LOGIN_CHARS {
        return login.to_string();
    }
    let mut short: String = login.chars().take(THANKS_LOGIN_CHARS - 1).collect();
    short.push('…');
    short
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::thanks;

    #[test]
    fn contributors_leave_out_the_team_and_bots() {
        let list = "byggmesterPRO\nMSKRE\nsemantic-release-bot\ndependabot[bot]\nDamienDrash\n\nerkamyaman\n<script>\ndamiendrash\n";
        assert_eq!(contributors(list), ["DamienDrash", "erkamyaman"]);
    }

    #[test]
    fn contributor_files_carry_their_pictures_in_both_themes() {
        assert!(contributor_files(&[]).is_empty());
        let files = contributor_files(&thanks());
        let names: Vec<_> = files.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["contributors-light.svg", "contributors-dark.svg"]);
        for (_, svg) in &files {
            assert!(svg.starts_with(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="720" height="96" viewBox="0 0 720 96" role="img" aria-label="Rustyard's contributors: Squirreljetpack, erkamyaman">"#
            ));
            assert!(svg.contains(r#"href="data:image/png;base64,AQID""#));
            assert!(svg.contains(">Squirreljetp…</text>"));
            assert!(svg.contains(r#"text-anchor="middle">E</text>"#));
            assert!(!svg.replace("http://www.w3.org/2000/svg", "").contains("http"));
        }
        let nine = vec![thanks()[1].clone(); 9];
        assert!(contributor_files(&nine)[0].1.contains(r#"height="192""#));
    }

    #[test]
    fn contributed_apps_leave_out_the_team_and_bots() {
        let list = "cyst Squirreljetpack\nzed mskre\nfoo dependabot[bot]\nbar renovate-bot\n\nraddle ppmpreetham\n";
        assert_eq!(
            contributed(list),
            [("cyst", "Squirreljetpack"), ("raddle", "ppmpreetham")]
        );
    }
}
