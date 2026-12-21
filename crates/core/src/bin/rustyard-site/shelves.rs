//! The front page's shelves: the rankings, the swaps and the store window.

use crate::alternatives::replaced_programs;
use crate::cards::{Place, flags, replaces, tile};
use crate::layout::{icon, shelf_head, star_count};
use crate::static_files::asset;
use crate::text::{category_name, esc, short_date};
use rustyard_core::manifest::Relation;
use rustyard_core::registry::{App, FEATURED, Incumbent, Index};
use std::fmt::Write;

/// The most starred desktop apps and the newest releases, as two short
/// ranked lists like the app's Discover page.
pub(super) fn ranks(index: &Index) -> String {
    let mut desktop: Vec<&App> = index
        .apps
        .iter()
        .filter(|a| a.manifest.gui && !a.partial_rust())
        .collect();
    desktop.sort_by_key(|a| std::cmp::Reverse(a.meta.stars));
    desktop.truncate(RANKED);
    let mut recent: Vec<&App> = index.apps.iter().filter(|a| a.meta.released_at.is_some()).collect();
    recent.sort_by(|a, b| b.meta.released_at.cmp(&a.meta.released_at));
    recent.truncate(RANKED);
    format!(
        "<section class=\"ranks shelf wrap\" aria-label=\"Desktop apps and new releases\">\n{}{}</section>\n",
        ranked("Desktop apps", &desktop, |a| {
            a.manifest.category.as_deref().map(category_name).unwrap_or_default()
        }),
        ranked("New releases", &recent, |a| {
            let version = a.meta.latest_version.as_deref().unwrap_or_default();
            match a.meta.released_at.as_deref().and_then(short_date) {
                Some(day) => format!("{version} · {day}"),
                None => version.to_string(),
            }
        }),
    )
}

const RANKED: usize = 5;

fn ranked(title: &str, apps: &[&App], fact: impl Fn(&App) -> String) -> String {
    let rows: String = apps
        .iter()
        .enumerate()
        .map(|(i, app)| {
            format!(
                r#"<li><a href="/apps/{id}/"><span class="rank">{n}</span>{tile}<span class="what"><strong>{name}</strong><span>{fact}</span></span>{stars}</a></li>"#,
                id = esc(app.id()),
                n = i + 1,
                tile = tile(app),
                name = esc(&app.manifest.name),
                fact = esc(&fact(app)),
                stars = star_count(app.meta.stars),
            )
        })
        .collect();
    format!("<div class=\"ranked\"><h2>{}</h2><ol>{rows}</ol></div>\n", esc(title))
}

/// How many programs the front page lists under "Find by the program you use".
pub(super) const SWAP_ROWS: usize = 12;

/// The programs to find by on the front page: [`FEATURED`] first, as on the
/// app's Discover page, then those whose best alternative has the most
/// stars. Each with its alternatives written mainly in Rust, best first.
fn swap_programs(index: &Index) -> Vec<(&Incumbent, Vec<(&App, Relation)>)> {
    let found = |inc: &Incumbent| -> Vec<(&App, Relation)> {
        index
            .alternatives_for(inc)
            .into_iter()
            .filter(|(a, ..)| !a.partial_rust())
            .map(|(a, r, _)| (a, r))
            .collect()
    };
    let mut out: Vec<(&Incumbent, Vec<(&App, Relation)>)> = FEATURED
        .iter()
        .filter_map(|id| index.incumbent(id))
        .map(|inc| (inc, found(inc)))
        .filter(|(_, apps)| !apps.is_empty())
        .collect();
    let mut rest: Vec<(&Incumbent, Vec<(&App, Relation)>)> = index
        .incumbents
        .iter()
        .filter(|inc| !out.iter().any(|(o, _)| o.id == inc.id))
        .map(|inc| (inc, found(inc)))
        .filter(|(_, apps)| !apps.is_empty())
        .collect();
    let best = |apps: &[(&App, Relation)]| apps.iter().map(|(a, _)| a.meta.stars).max().unwrap_or(0);
    rest.sort_by(|a, b| best(&b.1).cmp(&best(&a.1)).then(a.0.name.cmp(&b.0.name)));
    out.extend(rest);
    out.truncate(SWAP_ROWS);
    out
}

/// "Find by the program you use": a program, the logos of what replaces it
/// and their names, linking to its alternatives page.
pub(super) fn swaps(index: &Index) -> String {
    let mut out = String::new();
    for (inc, apps) in swap_programs(index) {
        let logos: String = apps.iter().take(2).map(|(a, _)| tile(a)).collect();
        let names: Vec<String> = apps.iter().take(2).map(|(a, _)| esc(&a.manifest.name)).collect();
        let more = match apps.len().saturating_sub(2) {
            0 => String::new(),
            n => format!(r#"<span aria-hidden="true"> +{n}</span><span class="sr"> and {n} more</span>"#),
        };
        let _ = writeln!(
            out,
            r#"<a class="swap" href="/alternatives/{}/"><strong>{}</strong><span class="to" aria-hidden="true">→</span><span class="logos">{logos}</span><span class="names"><span class="sr">: </span>{}{more}</span></a>"#,
            esc(&inc.id),
            esc(&inc.name),
            names.join(", "),
        );
    }
    if out.is_empty() {
        return out;
    }
    format!(
        "<section id=\"swaps\" class=\"shelf wrap\">\n{}<div class=\"swaps\">\n{out}</div>\n</section>\n",
        shelf_head(
            "Find by the program you use",
            "",
            Some((
                &format!("All {} programs, A to Z", replaced_programs(index)),
                "/alternatives/"
            ))
        )
    )
}

/// What Rustyard does, beside the animation from the README. The still
/// picture stands in for it when the visitor asks for less motion.
/// How many of the most starred apps the store window picks from.
const POPULAR_POOL: usize = 24;
/// How many apps the store window shows.
pub(super) const POPULAR_SHOWN: usize = 6;

/// Days since 1970-01-01 in UTC, so the store window changes once a day.
pub(super) fn today() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86_400)
}

/// How many of the newest apps from contributors the store window picks from.
const CONTRIBUTED_POOL: usize = 8;
/// How many of the store window's apps come from contributors.
const CONTRIBUTED_SHOWN: usize = 1;

/// `shown` of the most starred all-Rust apps with a logo and a program they
/// replace, leaving out `skip`, a different few each `day`, most starred first.
fn popular_picks<'a>(index: &'a Index, day: u64, shown: usize, skip: &[&str]) -> Vec<&'a App> {
    let mut pool: Vec<&App> = index
        .apps
        .iter()
        .filter(|a| !a.partial_rust() && !replaces(index, a).is_empty() && !skip.contains(&a.id()))
        .collect();
    pool.sort_by_key(|a| (!tile(a).starts_with("<img"), std::cmp::Reverse(a.meta.stars)));
    pool.truncate(POPULAR_POOL);
    draw(&mut pool, shown, day);
    pool.sort_by_key(|a| std::cmp::Reverse(a.meta.stars));
    pool
}

/// Keeps `shown` of `pool`, picked by `seed`, the same ones for the same seed.
fn draw<T>(pool: &mut Vec<T>, shown: usize, mut seed: u64) {
    let shown = shown.min(pool.len());
    for i in 0..shown {
        let j = i + (splitmix64(&mut seed) % (pool.len() - i) as u64) as usize;
        pool.swap(i, j);
    }
    pool.truncate(shown);
}

/// A store window app, and who added it when that was someone outside the team.
type Pick<'a> = (&'a App, Option<&'a str>);

/// Today's store window: popular apps, and one of the newest apps from
/// contributors in a place that changes by day.
fn store_picks<'a>(index: &'a Index, added: &[(&'a str, &'a str)], day: u64) -> Vec<Pick<'a>> {
    let mut fresh: Vec<(&App, &str)> = added
        .iter()
        .filter_map(|(id, login)| index.apps.iter().find(|a| a.id() == *id).map(|a| (a, *login)))
        .filter(|(a, _)| !a.partial_rust() && !a.meta.archived)
        .take(CONTRIBUTED_POOL)
        .collect();
    fresh.sort_by_key(|(a, _)| !tile(a).starts_with("<img"));
    draw(&mut fresh, CONTRIBUTED_SHOWN, day.rotate_left(17));
    let skip: Vec<&str> = fresh.iter().map(|(a, _)| a.id()).collect();
    let mut picks: Vec<Pick> = popular_picks(index, day, POPULAR_SHOWN - fresh.len(), &skip)
        .into_iter()
        .map(|a| (a, None))
        .collect();
    let mut seed = day.rotate_left(29);
    for (app, login) in fresh {
        let slot = (splitmix64(&mut seed) % (picks.len() + 1) as u64) as usize;
        picks.insert(slot, (app, Some(login)));
    }
    picks
}

/// The next number from SplitMix64, a small seeded generator that gives
/// the same picks for the same day on every build.
fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The store window beside the front page's search: today's picks from the
/// most starred apps, each linking to its page.
pub(super) fn popular(index: &Index, apps: usize, added: &[(&str, &str)], day: u64) -> String {
    let mut out = format!(
        r##"<section class="window" aria-labelledby="popular-title"><div class="window-head"><h2 id="popular-title">Popular picks today</h2><a href="#apps">See all {apps}</a></div><ul class="popular">"##
    );
    for (app, added_by) in store_picks(index, added, day) {
        let what = match (replaces(index, app).first(), &app.manifest.category) {
            (Some(old), _) => format!("for {}", esc(old)),
            (None, Some(c)) => esc(&category_name(c)),
            (None, None) => String::new(),
        };
        let (class, crown, by) = match added_by {
            Some(login) => (
                r#" class="fresh""#,
                format!(
                    r#"<img class="crown" src="{}" width="22" height="16" alt="">"#,
                    asset("art/crown.svg")
                ),
                format!(
                    r#"<span class="by" aria-hidden="true">by {login}</span><span class="sr">, added by {login}</span>"#
                ),
            ),
            None => ("", String::new(), String::new()),
        };
        let _ = write!(
            out,
            r#"<li{class}><a href="/apps/{id}/">{crown}{tile}<strong>{name}</strong><span class="for">{what}</span>{by}{flags}</a></li>"#,
            flags = match flags(app, Place::Card) {
                f if f.is_empty() || added_by.is_some() => String::new(),
                f => format!(r#"<span class="flags">{}</span>"#, f.trim_start()),
            },
            id = esc(app.id()),
            tile = tile(app),
            name = esc(&app.manifest.name),
        );
    }
    let _ = writeln!(
        out,
        r##"</ul><div class="window-foot"><p><strong>Oxidize your stack.</strong> Find a Rust alternative for every program you use.</p><a class="button" href="#app">Oxidize{}</a></div></section>"##,
        icon("arrow")
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustyard_core::registry::bundled;
    use std::collections::BTreeSet;

    #[test]
    fn the_store_window_picks_popular_apps_that_change_by_day() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let ids = |day| {
            popular_picks(&index, day, POPULAR_SHOWN, &[])
                .iter()
                .map(|a| a.id().to_string())
                .collect::<Vec<_>>()
        };
        let mut pool: Vec<&App> = index
            .apps
            .iter()
            .filter(|a| !a.partial_rust() && !replaces(&index, a).is_empty())
            .collect();
        pool.sort_by_key(|a| (!tile(a).starts_with("<img"), std::cmp::Reverse(a.meta.stars)));
        let pool: Vec<String> = pool.iter().take(POPULAR_POOL).map(|a| a.id().to_string()).collect();
        let today = ids(20_440);
        assert_eq!(today, ids(20_440), "the same day gives the same picks");
        assert_eq!(today.len(), POPULAR_SHOWN);
        assert!(
            today.iter().all(|id| pool.contains(id)),
            "picks come from the most starred"
        );
        let mut unique = today.clone();
        unique.dedup();
        assert_eq!(unique.len(), POPULAR_SHOWN, "no app twice");
        assert!(
            (20_441..20_448).any(|day| ids(day) != today),
            "the picks change over a week"
        );
    }

    #[test]
    fn the_store_window_crowns_one_contributors_app_in_a_place_that_changes_by_day() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let added: Vec<(&str, &str)> = index
            .apps
            .iter()
            .filter(|a| !a.partial_rust() && !a.meta.archived)
            .rev()
            .take(3)
            .map(|a| (a.id(), "someone"))
            .collect();
        let crowned = |day| -> Vec<usize> {
            store_picks(&index, &added, day)
                .iter()
                .enumerate()
                .filter(|(_, (_, by))| by.is_some())
                .map(|(i, _)| i)
                .collect()
        };
        let places: BTreeSet<usize> = (20_440..20_470)
            .map(|day| {
                let at = crowned(day);
                assert_eq!(at.len(), 1, "one crowned app on day {day}");
                at[0]
            })
            .collect();
        assert!(places.len() > 3, "the crowned app moves around: {places:?}");
        let picks = store_picks(&index, &added, 20_440);
        assert_eq!(picks.len(), POPULAR_SHOWN);
        let ids: BTreeSet<&str> = picks.iter().map(|(a, _)| a.id()).collect();
        assert_eq!(ids.len(), POPULAR_SHOWN, "no app twice");
        assert_eq!(
            store_picks(&index, &added, 20_440),
            picks,
            "the same day gives the same picks"
        );
        assert!(store_picks(&index, &[], 20_440).iter().all(|(_, by)| by.is_none()));
        let html = popular(&index, 1, &added, 20_440);
        assert_eq!(html.matches(r#"<img class="crown""#).count(), 1);
        assert_eq!(html.matches(r#"<span class="sr">, added by someone</span>"#).count(), 1);
    }
}
