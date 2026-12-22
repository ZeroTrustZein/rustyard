//! Dates as the window writes them: "Dec 21, 2026".

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The day of an RFC 3339 timestamp or a `YYYY-MM-DD` date. `None` when it is
/// neither.
pub(super) fn day(stamp: &str) -> Option<String> {
    let date = stamp.get(..10)?;
    let number = |from: usize, to: usize| -> Option<usize> {
        let digits = &date.as_bytes()[from..to];
        digits
            .iter()
            .all(u8::is_ascii_digit)
            .then(|| digits.iter().fold(0, |n, d| n * 10 + usize::from(d - b'0')))
    };
    let dashes = [4, 7].iter().all(|i| date.as_bytes()[*i] == b'-');
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let name = MONTHS.get(month.checked_sub(1)?)?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let last = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    (dashes && (1..=last).contains(&day)).then(|| format!("{name} {day}, {year}"))
}

/// `s` with each `YYYY-MM-DD` in it written as [`day`] does. One that is part
/// of a longer word, as in a file's name, stays.
pub(super) fn in_text(s: &str) -> String {
    let in_word = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '/');
    let part_of_word = |c: char| in_word(c) || c == '.';
    let mut out = String::new();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let starts_word = !out.ends_with(part_of_word);
        let ends_word = || {
            let after = &rest[10..];
            !(after.starts_with(in_word) || after.strip_prefix('.').is_some_and(|s| s.starts_with(in_word)))
        };
        match day(rest).filter(|_| starts_word && ends_word()) {
            Some(date) => {
                out.push_str(&date);
                rest = &rest[10..];
            }
            None => {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_reads_month_day_and_year() {
        assert_eq!(day("2026-12-21T09:30:00Z").as_deref(), Some("Dec 21, 2026"));
        assert_eq!(day("2026-01-05").as_deref(), Some("Jan 5, 2026"));
        assert_eq!(day("2024-02-29").as_deref(), Some("Feb 29, 2024"));
        assert_eq!(day("2000-02-29").as_deref(), Some("Feb 29, 2000"));
    }

    #[test]
    fn a_malformed_date_is_none() {
        for bad in [
            "",
            "yesterday",
            "2026-12",
            "2026-13-01",
            "2026-00-10",
            "2026-12-00",
            "2026-12-32",
            "2026-02-29",
            "2026-02-30",
            "2026-02-31",
            "2026-04-31",
            "1900-02-29",
            "2026/12/21",
            "2026-1é-21",
            "+026-12-21",
        ] {
            assert_eq!(day(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_whole_dates_in_a_sentence_are_rewritten() {
        assert_eq!(
            in_text("Started on macOS (2026-12-18). Seen “2026-12-19”, checked 2026-12-20."),
            "Started on macOS (Dec 18, 2026). Seen “Dec 19, 2026”, checked Dec 20, 2026."
        );
        assert_eq!(in_text("released 2026-12-18."), "released Dec 18, 2026.");
        for same in [
            "tool-2026-12-18.zip",
            "v2026-12-18",
            "2026-12-18-nightly",
            "2026-12-18.tar",
            "é 2026-99-18",
        ] {
            assert_eq!(in_text(same), same);
        }
    }
}
