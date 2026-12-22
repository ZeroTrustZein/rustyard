//! Registry values as words for a page: escaped, counted, dated and named.

use rustyard_core::features::is_day;
use rustyard_core::manifest::Kind;
use rustyard_core::platform::Os;
use rustyard_core::registry::App;

/// Text for HTML, including attribute values. Descriptions come from other
/// people's repositories.
pub(super) fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

pub(super) fn stars(n: u64) -> String {
    if n >= 1000 {
        format!("{:.1}k", n as f64 / 1000.0).replace(".0k", "k")
    } else {
        n.to_string()
    }
}

/// `2026-04-06T19:24:18Z` as "Apr 6, 2026".
pub(super) fn short_date(date: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let stamp = date.get(..10)?;
    if !is_day(stamp) {
        return None;
    }
    let year: u32 = stamp.get(..4)?.parse().ok()?;
    let month: usize = stamp.get(5..7)?.parse().ok()?;
    let day: u32 = stamp.get(8..10)?.parse().ok()?;
    Some(format!("{} {day}, {year}", MONTHS.get(month.checked_sub(1)?)?))
}

/// `text` with the registry's `day`, like `2026-12-19`, written "Dec 19, 2026".
pub(super) fn with_date(text: &str, day: Option<&str>) -> String {
    match day.and_then(|d| Some((d, short_date(d)?))) {
        Some((day, shown)) => text.replace(day, &shown),
        None => text.to_string(),
    }
}

/// When the app last changed: its latest release, else the last push.
pub(super) fn updated_at(app: &App) -> Option<&str> {
    app.meta
        .released_at
        .as_deref()
        .or(app.meta.pushed_at.as_deref())
        .filter(|d| short_date(d).is_some())
}

/// A date the site's script (crates/site-web) rewrites as "3 days ago"; the plain date without it.
pub(super) fn time(date: &str) -> String {
    format!(
        r#"<time datetime="{}" data-rel>{}</time>"#,
        esc(date),
        short_date(date).unwrap_or_default()
    )
}

/// "terminal" as "Terminal".
pub(super) fn category_name(c: &str) -> String {
    let mut chars = c.chars();
    chars
        .next()
        .map(|f| f.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

pub(super) fn app_count(n: usize) -> String {
    match n {
        1 => "1 app".into(),
        n => format!("{n} apps"),
    }
}

/// "a", "a and b", "a, b and c".
pub(super) fn listed<S: AsRef<str>>(words: &[S]) -> String {
    match words {
        [] => String::new(),
        [one] => one.as_ref().to_string(),
        [first @ .., last] => {
            let first: Vec<&str> = first.iter().map(AsRef::as_ref).collect();
            format!("{} and {}", first.join(", "), last.as_ref())
        }
    }
}

/// `2026-04-06T19:24:18Z` as "April 2026".
pub(super) fn month(date: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let (year, rest) = date.split_once('-')?;
    let n: usize = rest.get(..2)?.parse().ok()?;
    Some(format!("{} {year}", MONTHS.get(n.checked_sub(1)?)?))
}

pub(super) fn systems(app: &App) -> Vec<&'static str> {
    Os::ALL
        .iter()
        .filter(|o| app.supports(**o))
        .map(|o| if *o == Os::Macos { "Mac" } else { o.label() })
        .collect()
}

/// The license, when GitHub recognises it.
pub(super) fn license(app: &App) -> Option<&str> {
    app.meta
        .license
        .as_deref()
        .filter(|l| !l.is_empty() && !["NOASSERTION", "Other"].contains(l))
}

/// The project's own words, as one sentence without emoji.
pub(super) fn plain(text: &str) -> String {
    let kept: String = text
        .chars()
        .filter(|c| c.is_ascii() || c.is_alphanumeric() || "–—’‘“”…".contains(*c))
        .collect();
    let kept = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    let end = if kept.is_empty() || kept.ends_with(['.', '!', '?', '…']) {
        ""
    } else {
        "."
    };
    format!("{kept}{end}")
}

pub(super) fn kind_name(app: &App) -> &'static str {
    match (app.manifest.kind, app.manifest.gui) {
        (Kind::Application, true) => "app",
        (Kind::Application, false) => "terminal program",
        (Kind::Library, _) => "programming library",
        (Kind::Framework, _) => "programming framework",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_from_the_registry_read_like_the_others() {
        assert_eq!(
            with_date("Checked 2026-12-09.", Some("2026-12-09")),
            "Checked Dec 9, 2026."
        );
        assert_eq!(with_date("Checked soon.", Some("soon")), "Checked soon.");
        assert_eq!(with_date("Not checked.", None), "Not checked.");
    }

    #[test]
    fn impossible_dates_are_not_shown() {
        assert_eq!(short_date("2026-02-29"), None);
        assert_eq!(short_date("2026-02-30"), None);
        assert_eq!(short_date("2026-04-31"), None);
        assert_eq!(short_date("2024-02-29").as_deref(), Some("Feb 29, 2024"));
        assert_eq!(
            with_date("Checked 2026-02-30.", Some("2026-02-30")),
            "Checked 2026-02-30."
        );
    }

    #[test]
    fn star_counts_read_like_the_app() {
        assert_eq!(stars(999), "999");
        assert_eq!(stars(136_000), "136k");
        assert_eq!(stars(136_400), "136.4k");
    }

    #[test]
    fn words() {
        assert_eq!(listed(&["a", "b", "c"]), "a, b and c");
        assert_eq!(listed(&["a"]), "a");
        assert_eq!(month("2026-04-06T19:24:18Z").as_deref(), Some("April 2026"));
        assert_eq!(month("soon"), None);
        assert_eq!(plain("✨ Fast  thing 🦀"), "Fast thing.");
    }
}
