//! The chart of Rustyard's stars over time, drawn as a pixel-art billboard.

use crate::layout::{github_mark, project_links};
use crate::rustyard::{REPO, TO_REPO, own_stars};
use crate::static_files::versioned;
use crate::text::stars;
use std::fmt::Write;

/// When each of Rustyard's stars was given, as Unix seconds, oldest first.
/// The Site workflow saves GitHub's list of them to the file
/// `RUSTYARD_STAR_TIMES` names, one time a line.
pub(super) fn own_star_times() -> Vec<i64> {
    let Some(path) = std::env::var_os("RUSTYARD_STAR_TIMES") else {
        return Vec::new();
    };
    let mut times: Vec<i64> = std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(unix_time)
        .collect();
    times.sort_unstable();
    times
}

/// GitHub's "2026-12-17T12:03:04Z" as Unix seconds.
fn unix_time(s: &str) -> Option<i64> {
    let (date, clock) = s.trim().strip_suffix('Z')?.split_once('T')?;
    let mut d = date.split('-').map(str::parse::<i64>);
    let (year, month, day) = (d.next()?.ok()?, d.next()?.ok()?, d.next()?.ok()?);
    let mut c = clock.split(':').map(str::parse::<i64>);
    let (h, m, s) = (c.next()?.ok()?, c.next()?.ok()?, c.next()?.ok()?);
    Some(days_from_civil(year, month, day) * 86_400 + h * 3600 + m * 60 + s)
}

/// Days since 1970-01-01, by Howard Hinnant's `days_from_civil`.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// The inverse of [`days_from_civil`]: year, month (1 to 12) and day.
fn civil_from_days(days: i64) -> (i64, usize, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month as usize, day)
}

/// A moment in UTC as "Dec 17", with the hour when the chart spans days and
/// the year when it spans most of one.
fn moment(t: i64, span: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let (year, month, day) = civil_from_days(t.div_euclid(86_400));
    let date = format!("{} {day}", MONTHS[month - 1]);
    match span {
        s if s < 4 * 86_400 => format!("{date}, {:02}:00", t.rem_euclid(86_400) / 3600),
        s if s > 300 * 86_400 => format!("{date}, {year}"),
        _ => date,
    }
}

/// The step between the chart's grid lines and how many there are: three to
/// five steps of 1, 1.5, 2, 2.5, 3 or 5 times a power of ten, with the
/// lowest top that still clears `total`.
fn chart_scale(total: usize) -> (usize, usize) {
    let target = total + 1;
    let mut best: Option<(usize, usize)> = None;
    let mut magnitude = 1;
    while magnitude <= target {
        for step in [2, 3, 4, 5, 6, 10]
            .map(|f| magnitude * f / 2)
            .into_iter()
            .filter(|&s| s > 0)
        {
            let lines = target.div_ceil(step);
            if (3..=5).contains(&lines) && best.is_none_or(|(s, l)| step * lines < s * l) {
                best = Some((step, lines));
            }
        }
        magnitude *= 10;
    }
    best.unwrap_or((1, target))
}

const SCENE_W: i64 = 720;
const SCENE_H: i64 = 300;
/// Where the yard art from the site's footer starts; the sky above it is
/// filled with its top colour.
const YARD_TOP: i64 = 48;
const BOARD: (i64, i64, i64, i64) = (16, 14, 452, 214);
const SCREEN: (i64, i64, i64, i64) = (26, 24, 442, 204);
/// The width of a character in the chart's 13px monospace labels, rounded up.
const LABEL_CHAR: i64 = 8;
const PLOT_RIGHT: i64 = 426;
const PLOT_TOP: i64 = 64;
const PLOT_BOTTOM: i64 = 170;
const POSTS: [i64; 2] = [92, 368];
const GROUND: i64 = 276;
const HEADLINE_X: i64 = 478;
const HEADLINE_UNITS: std::ops::RangeInclusive<i64> = 3..=6;
const INK: &str = "#1c1411";

/// One theme of the star chart: the site's dusk yard for light, its night
/// yard for dark.
struct Scene {
    file: &'static str,
    yard: &'static str,
    sky_top: &'static str,
    screen: &'static str,
    grid: &'static str,
    label: &'static str,
    title: &'static str,
    line: &'static str,
    lamp: &'static str,
    count: &'static str,
    count_shadow: &'static str,
    star: &'static str,
    caption: &'static str,
}

const SCENES: [Scene; 2] = [
    Scene {
        file: "stars-light.svg",
        yard: include_str!("../../../../../site/art/footer.svg"),
        sky_top: "#faf9f5",
        screen: "#fffaf3",
        grid: "#eadccb",
        label: "#7a6a5c",
        title: "#b5400f",
        line: "#f05000",
        lamp: "#5a544d",
        count: INK,
        count_shadow: "#fd5501",
        star: "#fd5501",
        caption: "#3b2a22",
    },
    Scene {
        file: "stars-dark.svg",
        yard: include_str!("../../../../../site/art/footer-night.svg"),
        sky_top: "#191816",
        screen: "#1d191c",
        grid: "#352d32",
        label: "#a8a39a",
        title: "#ff7f3a",
        line: "#ff7f3a",
        lamp: "#ffd28a",
        count: "#fff1e0",
        count_shadow: "#c23e02",
        star: "#fd5501",
        caption: "#d9d3c8",
    },
];

/// The yard art's drawing without its own `<svg>` element, to place inside
/// the chart.
fn yard_drawing(svg: &str) -> &str {
    let start = svg.find('>').map_or(0, |i| i + 1);
    let end = svg.rfind("</svg>").unwrap_or(svg.len());
    &svg[start..end]
}

/// The rows of a glyph in the yard's 5-by-7 stencil type.
fn stencil(c: char) -> &'static [&'static str; 7] {
    match c {
        '0' => &[".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."],
        '1' => &["..#..", ".##..", "..#..", "..#..", "..#..", "..#..", ".###."],
        '2' => &[".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####"],
        '3' => &["#####", "...#.", "..#..", "...#.", "....#", "#...#", ".###."],
        '4' => &["...#.", "..##.", ".#.#.", "#..#.", "#####", "...#.", "...#."],
        '5' => &["#####", "#....", "####.", "....#", "....#", "#...#", ".###."],
        '6' => &["..##.", ".#...", "#....", "####.", "#...#", "#...#", ".###."],
        '7' => &["#####", "....#", "...#.", "..#..", ".#...", ".#...", ".#..."],
        '8' => &[".###.", "#...#", "#...#", ".###.", "#...#", "#...#", ".###."],
        '9' => &[".###.", "#...#", "#...#", ".####", "....#", "...#.", ".##.."],
        ',' => &["..", "..", "..", "..", "..", ".#", "#."],
        'A' => &[".###.", "#...#", "#...#", "#####", "#...#", "#...#", "#...#"],
        'B' => &["####.", "#...#", "#...#", "####.", "#...#", "#...#", "####."],
        'G' => &[".####", "#....", "#....", "#.###", "#...#", "#...#", ".###."],
        'H' => &["#...#", "#...#", "#...#", "#####", "#...#", "#...#", "#...#"],
        'I' => &["###", ".#.", ".#.", ".#.", ".#.", ".#.", "###"],
        'N' => &["#...#", "##..#", "#.#.#", "#..##", "#...#", "#...#", "#...#"],
        'O' => &[".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."],
        'R' => &["####.", "#...#", "#...#", "####.", "#.#..", "#..#.", "#...#"],
        'S' => &[".####", "#....", "#....", ".###.", "....#", "....#", "####."],
        'T' => &["#####", "..#..", "..#..", "..#..", "..#..", "..#..", "..#.."],
        'U' => &["#...#", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."],
        'Y' => &["#...#", "#...#", ".#.#.", "..#..", "..#..", "..#..", "..#.."],
        '*' => &[
            "...#...", "..###..", "#######", ".#####.", "..###..", ".##.##.", "##...##",
        ],
        _ => &["...", "...", "...", "...", "...", "...", "..."],
    }
}

/// Text in stencil type as one path of `unit`-sized pixels, and the width
/// it takes.
fn stencil_path(text: &str, x: i64, y: i64, unit: i64) -> (String, i64) {
    let mut d = String::new();
    let mut left = x;
    for c in text.chars() {
        let rows = stencil(c);
        for (r, row) in rows.iter().enumerate() {
            let mut run: Option<i64> = None;
            for (k, on) in row.chars().map(|p| p == '#').chain([false]).enumerate() {
                let k = k as i64;
                match (on, run) {
                    (true, None) => run = Some(k),
                    (false, Some(start)) => {
                        let _ = write!(
                            d,
                            "M{} {}h{}v{unit}h-{}z",
                            left + start * unit,
                            y + r as i64 * unit,
                            (k - start) * unit,
                            (k - start) * unit
                        );
                        run = None;
                    }
                    _ => {}
                }
            }
        }
        left += (rows[0].len() as i64 + 1) * unit;
    }
    (d, left - x - unit)
}

/// Where the plot starts: far enough in that the widest count on its axis
/// fits on the screen beside it.
fn plot_left(total: usize) -> i64 {
    let (step, lines) = chart_scale(total);
    SCREEN.0 + 12 + grouped(step * lines).len() as i64 * LABEL_CHAR + 10
}

/// The largest pixel size for the headline count, its star and their shadow
/// that still ends inside the scene.
fn headline_unit(count: &str) -> i64 {
    let fits = |unit: i64| {
        let (_, digits) = stencil_path(count, 0, 0, unit);
        HEADLINE_X + digits + 9 * unit + unit / 2 < SCENE_W - 16
    };
    HEADLINE_UNITS
        .rev()
        .find(|&u| fits(u))
        .unwrap_or(*HEADLINE_UNITS.start())
}

fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The billboard the graph hangs on: two posts, a rust frame
/// with bolts and a lid, and two lamps on top.
fn billboard(svg: &mut String, scene: &Scene) {
    let (left, top, right, bottom) = BOARD;
    for x in POSTS {
        let _ = write!(
            svg,
            r##"<rect x="{x}" y="{bottom}" width="12" height="{}" fill="{INK}"/><rect x="{}" y="{bottom}" width="8" height="{}" fill="#4a4540"/><rect x="{}" y="{bottom}" width="2" height="{}" fill="#5a544d"/>"##,
            GROUND - bottom,
            x + 2,
            GROUND - bottom - 2,
            x + 2,
            GROUND - bottom - 2
        );
    }
    for x in [POSTS[0] + 30, POSTS[1] - 18] {
        let _ = write!(
            svg,
            r##"<rect x="{x}" y="4" width="2" height="10" fill="{INK}"/><rect x="{}" y="0" width="16" height="8" fill="{INK}"/><rect x="{}" y="2" width="12" height="4" fill="{}"/>"##,
            x - 7,
            x - 5,
            scene.lamp
        );
    }
    let (w, h) = (right - left, bottom - top);
    let _ = write!(
        svg,
        r##"<rect x="{}" y="{top}" width="{}" height="{h}" fill="{INK}"/><rect x="{left}" y="{}" width="{w}" height="{}" fill="{INK}"/><rect x="{}" y="{}" width="{}" height="{}" fill="#c23e02"/><rect x="{}" y="{}" width="{}" height="4" fill="#ff7f3a"/><rect x="{}" y="{}" width="{}" height="4" fill="#87300b"/><rect x="{}" y="{}" width="{}" height="2" fill="url(#bolts)"/><rect x="{}" y="{}" width="{}" height="2" fill="url(#bolts)"/>"##,
        left + 2,
        w - 4,
        top + 2,
        h - 4,
        left + 2,
        top + 2,
        w - 4,
        h - 4,
        left + 2,
        top + 2,
        w - 4,
        left + 2,
        bottom - 6,
        w - 4,
        left + 8,
        top + 3,
        w - 16,
        left + 8,
        bottom - 5,
        w - 16,
    );
    let (sl, st, sr, sb) = SCREEN;
    let _ = write!(
        svg,
        r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{INK}"/><rect x="{sl}" y="{st}" width="{}" height="{}" fill="{}"/>"#,
        sl - 2,
        st - 2,
        sr - sl + 4,
        sb - st + 4,
        sr - sl,
        sb - st,
        scene.screen
    );
}

/// How Rustyard's stars added up: a line graph on a billboard in the yard
/// from the site's footer, at dusk for light and at night for dark, with the
/// count in the yard's stencil type beside it. Drawn whole with its own
/// colours, so it also stands alone as an image. Empty without star times.
fn star_scene(times: &[i64], now: i64, scene: &Scene) -> String {
    let Some(&first) = times.first() else {
        return String::new();
    };
    let total = times.len();
    let span = (now - first).max(3600);
    let (step, lines) = chart_scale(total);
    let ceiling = (step * lines) as f64;
    let height = (PLOT_BOTTOM - PLOT_TOP) as f64;
    let y_of = |n: usize| PLOT_BOTTOM as f64 - height * n as f64 / ceiling;
    let left = plot_left(total);
    let width = PLOT_RIGHT - left;
    let at = |x: i64| first + span * x / width;

    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{SCENE_W}" height="{SCENE_H}" viewBox="0 0 {SCENE_W} {SCENE_H}" role="img" aria-label="GitHub stars for Rustyard: {total} by {}, counted from the first star on {} (UTC)">"#,
        moment(now, span),
        moment(first, span)
    );
    let _ = write!(
        svg,
        r#"<style>.t{{font:13px ui-monospace,"SF Mono",Menlo,Consolas,monospace}}</style><defs><linearGradient id="fade" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{0}" stop-opacity=".32"/><stop offset="1" stop-color="{0}" stop-opacity="0"/></linearGradient><pattern id="bolts" width="16" height="2" patternUnits="userSpaceOnUse"><rect width="2" height="2" fill="{INK}" fill-opacity=".55"/></pattern></defs>"#,
        scene.line
    );
    let _ = write!(
        svg,
        r#"<g shape-rendering="crispEdges"><rect width="{SCENE_W}" height="{}" fill="{}"/><svg y="{YARD_TOP}" width="{SCENE_W}" height="{}" viewBox="0 0 1600 560">{}</svg>"#,
        YARD_TOP + 1,
        scene.sky_top,
        SCENE_H - YARD_TOP,
        yard_drawing(scene.yard)
    );
    billboard(&mut svg, scene);

    let (title, _) = stencil_path("STAR HISTORY", SCREEN.0 + 14, SCREEN.1 + 12, 2);
    let _ = write!(svg, r#"<path d="{title}" fill="{}"/>"#, scene.title);
    for k in 0..=lines {
        let y = y_of(step * k).round() as i64;
        let _ = write!(
            svg,
            r#"<rect x="{left}" y="{y}" width="{width}" height="1" fill="{}"/>"#,
            if k == 0 { scene.label } else { scene.grid }
        );
    }
    svg.push_str("</g>");

    let recent = total - times.partition_point(|&t| t <= now - 86_400);
    let note = if recent > 0 {
        format!("+{} in the last day", grouped(recent))
    } else {
        format!("since {}", moment(first, 400 * 86_400))
    };
    let _ = write!(
        svg,
        r#"<text class="t" x="{}" y="{}" text-anchor="end" fill="{}">{note}</text>"#,
        SCREEN.2 - 14,
        SCREEN.1 + 25,
        scene.label
    );
    for k in 0..=lines {
        let _ = write!(
            svg,
            r#"<text class="t" x="{}" y="{:.0}" text-anchor="end" fill="{}">{}</text>"#,
            left - 10,
            y_of(step * k) + 4.0,
            scene.label,
            grouped(step * k)
        );
    }
    for (x, anchor) in [(0, "start"), (width / 2, "middle"), (width, "end")] {
        let _ = write!(
            svg,
            r#"<text class="t" x="{}" y="{}" text-anchor="{anchor}" fill="{}">{}</text>"#,
            left + x,
            PLOT_BOTTOM + 22,
            scene.label,
            moment(at(x), span)
        );
    }

    let mut line = String::new();
    for x in (0..width).step_by(2).chain([width]) {
        let n = times.partition_point(|&s| s <= at(x));
        let _ = write!(
            line,
            "{}{} {:.1}",
            if line.is_empty() { "M" } else { "L" },
            left + x,
            y_of(n)
        );
    }
    let end_y = y_of(total);
    let _ = write!(
        svg,
        r#"<path d="{line}L{PLOT_RIGHT} {PLOT_BOTTOM}L{left} {PLOT_BOTTOM}Z" fill="url(#fade)"/><path d="{line}" fill="none" stroke="{0}" stroke-width="2.5" stroke-linejoin="round" stroke-linecap="round"/><circle cx="{PLOT_RIGHT}" cy="{end_y:.1}" r="9" fill="{0}" fill-opacity=".2"/><circle cx="{PLOT_RIGHT}" cy="{end_y:.1}" r="4.5" fill="{0}" stroke="{1}" stroke-width="2"/>"#,
        scene.line, scene.screen
    );

    let count = grouped(total);
    let unit = headline_unit(&count);
    let (shadow, _) = stencil_path(&count, HEADLINE_X + unit / 2 + 1, 62 + unit / 2 + 1, unit);
    let (digits, used) = stencil_path(&count, HEADLINE_X, 62, unit);
    let star_x = HEADLINE_X + used + 2 * unit;
    let (star_shadow, _) = stencil_path("*", star_x + unit / 2 + 1, 62 + unit / 2 + 1, unit);
    let (star, _) = stencil_path("*", star_x, 62, unit);
    let (caption, _) = stencil_path("STARS ON GITHUB", HEADLINE_X, 62 + 7 * unit + 14, 2);
    let _ = write!(
        svg,
        r#"<g shape-rendering="crispEdges"><path d="{shadow}{star_shadow}" fill="{}"/><path d="{digits}" fill="{}"/><path d="{star}" fill="{}"/><path d="{caption}" fill="{}"/></g></svg>"#,
        scene.count_shadow, scene.count, scene.star, scene.caption
    );
    svg.push('\n');
    svg
}

/// The star chart as files of its own, `stars-light.svg` and
/// `stars-dark.svg`, for the README and the home page. GitHub's image proxy
/// keeps them no longer than the Pages cache allows, so the README's chart
/// follows each hourly build.
pub(super) fn star_chart_files(times: &[i64], now: i64) -> Vec<(&'static str, String)> {
    if times.is_empty() {
        return Vec::new();
    }
    SCENES.iter().map(|s| (s.file, star_scene(times, now, s))).collect()
}

/// The star chart for the home page: the light and dark files, shown by
/// theme, under a layer that names the count at each point on hover.
fn star_chart(times: &[i64], now: i64) -> String {
    let Some(&first) = times.first() else {
        return String::new();
    };
    let span = (now - first).max(3600);
    let label = format!(
        "GitHub stars for Rustyard: {} by {}, counted from the first star on {} (UTC)",
        times.len(),
        moment(now, span),
        moment(first, span)
    );
    let [light, dark] = SCENES
        .each_ref()
        .map(|s| versioned(s.file, star_scene(times, now, s).as_bytes()));
    const GROUPS: i64 = 14;
    let left = plot_left(times.len());
    let width = (PLOT_RIGHT - left) / GROUPS;
    let mut hits = String::new();
    for g in 0..GROUPS {
        let t = first + span * (g + 1) / GROUPS;
        let _ = write!(
            hits,
            r#"<rect class="sh-hit" x="{}" y="{PLOT_TOP}" width="{width}" height="{}"><title>{} stars by {} UTC</title></rect>"#,
            left + g * width,
            PLOT_BOTTOM - PLOT_TOP,
            times.partition_point(|&s| s <= t),
            moment(t, span)
        );
    }
    format!(
        r#"<div class="sh"><img class="sh-light" src="{light}" width="{SCENE_W}" height="{SCENE_H}" alt="{label}"><img class="sh-dark" src="{dark}" width="{SCENE_W}" height="{SCENE_H}" alt="{label}"><svg class="sh-hits" viewBox="0 0 {SCENE_W} {SCENE_H}" aria-hidden="true">{hits}</svg></div>"#
    )
}

pub(super) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The closing pitch to star the project, with how its stars added up.
/// Empty when the build has no star times.
pub(super) fn star_history() -> String {
    let times = own_star_times();
    let chart = star_chart(&times, unix_now());
    if chart.is_empty() {
        return String::new();
    }
    let count = own_stars().unwrap_or(times.len() as u64);
    let since = moment(times[0], 400 * 86_400);
    format!(
        r#"<section class="stars-history wrap" aria-labelledby="stars-title">
<div><h2 id="stars-title">Free, open source, built in the open.</h2><p>MIT licensed. If Rustyard found you something good, a star helps others find it.</p><a class="button big" {TO_REPO} href="{REPO}">{gh}Star on GitHub<span class="n"><span class="st" aria-hidden="true">★</span> {n}</span></a><p class="links"><a href="/get/">Download</a>{links}</p></div>
<figure><figcaption><strong>Star history</strong><span>{n} stars since {since}</span></figcaption>{chart}</figure>
</section>
"#,
        gh = github_mark(),
        n = stars(count),
        links = project_links(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_times_round_trip_through_days() {
        assert_eq!(unix_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(unix_time("2026-12-17T09:30:05Z"), Some(1_797_499_805));
        assert_eq!(
            unix_time("2024-02-29T12:00:00Z").map(|t| civil_from_days(t / 86_400)),
            Some((2024, 2, 29))
        );
        assert_eq!(unix_time("not a time"), None);
    }

    #[test]
    fn star_chart_counts_up_to_the_last_star() {
        assert_eq!(star_chart(&[], 0), "");
        let first = unix_time("2026-12-17T09:00:00Z").unwrap();
        let times: Vec<i64> = (0..329).map(|i| first + i * 300).collect();
        let html = star_chart(&times, first + 30 * 3600);
        assert!(html.contains(r#"src="/stars-light.svg?v="#) && html.contains(r#"src="/stars-dark.svg?v="#));
        assert!(html.contains("GitHub stars for Rustyard: 329 by Dec 18, 15:00"));
        assert!(html.contains("<title>329 stars by Dec 18, 15:00 UTC</title>"));
        assert_eq!(chart_scale(405), (150, 3));
        assert_eq!(chart_scale(329), (100, 4));
        assert_eq!(chart_scale(2), (1, 3));
        assert_eq!(chart_scale(12_000), (2500, 5));
    }

    #[test]
    fn star_chart_files_stand_alone_in_both_themes() {
        assert!(star_chart_files(&[], 0).is_empty());
        let first = unix_time("2026-12-17T09:00:00Z").unwrap();
        let files = star_chart_files(&[first, first + 60], first + 3600);
        let names: Vec<_> = files.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["stars-light.svg", "stars-dark.svg"]);
        for (_, svg) in &files {
            assert!(svg.starts_with(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="720" height="300" viewBox="0 0 720 300""#
            ));
            assert!(svg.contains(r#"<svg y="48" width="720" height="252" viewBox="0 0 1600 560">"#));
            assert!(svg.contains(">+2 in the last day</text>"));
            assert!(!svg.replace("http://www.w3.org/2000/svg", "").contains("http"));
            assert!(svg.trim_end().ends_with("</svg>"));
        }
        assert!(files[0].1.contains("#fffaf3") && files[1].1.contains("#1d191c"));
        assert_eq!(grouped(12_345), "12,345");
        assert_eq!(stencil_path("1,0", 0, 0, 2).1, 2 * (5 + 1 + 2 + 1 + 5));
        assert_eq!(files[0].1, star_chart_files(&[first, first + 60], first + 3600)[0].1);
    }

    #[test]
    fn star_chart_fits_counts_of_any_length() {
        for total in [2, 1_047, 9_999, 12_345, 99_999, 123_456, 1_234_567] {
            let (step, lines) = chart_scale(total);
            let label = grouped(step * lines).len() as i64 * LABEL_CHAR;
            assert!(plot_left(total) - 10 - label >= SCREEN.0 + 8, "axis of {total}");
            assert!(PLOT_RIGHT - plot_left(total) >= 250, "plot of {total}");

            let count = grouped(total);
            let unit = headline_unit(&count);
            let (_, digits) = stencil_path(&count, 0, 0, unit);
            assert!(
                HEADLINE_X + digits + 9 * unit + unit / 2 < SCENE_W,
                "headline of {total}"
            );
        }
        assert_eq!(headline_unit("1,047"), 6);
        assert_eq!(headline_unit("12,345"), 5);
    }
}
