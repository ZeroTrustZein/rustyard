//! Version comparison for release tags such as `v1.2.3`, `14.1.1`,
//! `jj-v0.24.0` or `2.0.0-rc.1`.

use std::cmp::Ordering;

/// "Zed 1.2.0", or just "Zed" when a package manager decides the version.
pub fn titled(name: &str, tag: &str) -> String {
    format!("{name} {}", display(tag)).trim_end().to_string()
}

#[derive(Debug, PartialEq, Eq)]
struct Parsed {
    nums: Vec<u64>,
    pre: Option<String>,
}

fn parse(tag: &str) -> Option<Parsed> {
    let start = tag.find(|c: char| c.is_ascii_digit())?;
    let rest = &tag[start..];
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(rest.len());
    let nums: Vec<u64> = rest[..end]
        .split('.')
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap_or(u64::MAX))
        .collect();
    // Build metadata ("+build") is not part of the version and is dropped
    // before reading the pre-release.
    let suffix = rest[end..].split('+').next().unwrap_or("");
    let suffix = suffix.trim_start_matches(['-', '_']);
    let pre = if suffix.is_empty() {
        None
    } else {
        Some(suffix.to_lowercase())
    };
    Some(Parsed { nums, pre })
}

pub fn display(tag: &str) -> &str {
    tag.strip_prefix('v').unwrap_or(tag)
}

/// SemVer precedence for dotted prerelease identifiers: numeric ones
/// compare numerically and rank below alphanumeric ones; when all earlier
/// identifiers are equal, the one with more identifiers ranks higher.
fn compare_pre(a: &str, b: &str) -> Ordering {
    let mut xs = a.split('.');
    let mut ys = b.split('.');
    loop {
        match (xs.next(), ys.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let x_num = !x.is_empty() && x.bytes().all(|c| c.is_ascii_digit());
                let y_num = !y.is_empty() && y.bytes().all(|c| c.is_ascii_digit());
                let o = match (x_num, y_num) {
                    (true, true) => x
                        .parse::<u64>()
                        .unwrap_or(u64::MAX)
                        .cmp(&y.parse::<u64>().unwrap_or(u64::MAX)),
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                    (false, false) => x.cmp(y),
                };
                if o != Ordering::Equal {
                    return o;
                }
            }
        }
    }
}

pub fn compare(a: &str, b: &str) -> Ordering {
    match (parse(a), parse(b)) {
        (Some(pa), Some(pb)) => {
            let len = pa.nums.len().max(pb.nums.len());
            for i in 0..len {
                let x = pa.nums.get(i).copied().unwrap_or(0);
                let y = pb.nums.get(i).copied().unwrap_or(0);
                match x.cmp(&y) {
                    Ordering::Equal => {}
                    o => return o,
                }
            }
            match (&pa.pre, &pb.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(x), Some(y)) => compare_pre(x, y),
            }
        }
        _ => a.cmp(b),
    }
}

pub fn is_newer(latest: &str, installed: &str) -> bool {
    compare(latest, installed) == Ordering::Greater
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordering() {
        assert!(is_newer("v1.2.4", "1.2.3"));
        assert!(is_newer("14.1.1", "14.1.0"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("1.0.0", "1.0.0-rc.1"));
        assert!(!is_newer("1.0.0", "v1.0.0"));
        assert!(!is_newer("1.0", "1.0.0"));
        assert!(is_newer("jj-v0.25.0", "jj-v0.24.0"));
        assert!(!is_newer("1.0.0+build5", "1.0.0"));
    }

    #[test]
    fn prerelease_precedence() {
        assert!(is_newer("1.0.0-rc.10", "1.0.0-rc.2"));
        assert!(!is_newer("1.0.0-rc.2", "1.0.0-rc.10"));
        assert!(is_newer("1.0.0-alpha", "1.0.0-1"));
        assert!(is_newer("1.0.0-alpha.1", "1.0.0-alpha"));
        assert!(is_newer("1.0.0-alpha.beta", "1.0.0-alpha.1"));
        assert!(is_newer("1.0.0-beta.11", "1.0.0-beta.2"));
        assert!(is_newer("1.0.0-rc.1", "1.0.0-beta.11"));
    }

    #[test]
    fn build_metadata_is_ignored() {
        assert_eq!(compare("1.0.0+build5", "1.0.0"), Ordering::Equal);
        assert!(!is_newer("1.0.0", "1.0.0+build5"));
        assert_eq!(compare("1.0.0+build-5", "1.0.0"), Ordering::Equal);
        assert!(!is_newer("1.0.0", "1.0.0+build-5"));
        assert_eq!(compare("1.0.0-rc.1+build5", "1.0.0-rc.1"), Ordering::Equal);
        assert!(is_newer("1.0.0-rc.2", "1.0.0-rc.1+build5"));
    }

    #[test]
    fn display_strips_v() {
        assert_eq!(display("v1.2"), "1.2");
        assert_eq!(display("1.2"), "1.2");
    }
}
