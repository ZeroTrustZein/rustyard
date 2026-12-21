//! The Worker keeps the last good index. A new one that lost more than half of
//! its apps or programs is refused: a registry does not shrink like that, a
//! broken build does.

use rustyard_core::registry::Index;

/// The index is under 1 MB; anything far larger is not the registry.
pub const MAX_BYTES: usize = 16 * 1024 * 1024;

const REFRESH_MS: f64 = 10.0 * 60.0 * 1000.0;
/// After a failed first fetch, wait this long before trying again.
const RETRY_MS: f64 = 60.0 * 1000.0;
pub const FETCH_TIMEOUT_MS: u64 = 10_000;
const ABANDONED_MS: f64 = 1.5 * FETCH_TIMEOUT_MS as f64;

#[derive(Debug, Default)]
pub struct Refresh {
    checked_ms: Option<f64>,
    started_ms: Option<f64>,
}

impl Refresh {
    pub fn start_if_due(&mut self, have_copy: bool, now: f64) -> bool {
        let past = |since: Option<f64>, wait: f64| since.is_none_or(|t| now - t >= wait);
        let due = if have_copy {
            past(self.checked_ms, REFRESH_MS) && past(self.started_ms, ABANDONED_MS)
        } else {
            past(self.checked_ms, RETRY_MS)
        };
        if due {
            self.started_ms = Some(now);
        }
        due
    }

    pub fn finished(&mut self, now: f64) {
        self.checked_ms = Some(now);
        self.started_ms = None;
    }
}

pub fn accept(bytes: &[u8], previous: Option<&Index>) -> Result<Index, String> {
    if bytes.len() > MAX_BYTES {
        return Err(format!("index.json is larger than {MAX_BYTES} bytes"));
    }
    let index = Index::parse(bytes).map_err(|e| e.to_string())?;
    if let Some(p) = previous {
        shrunk("apps", index.apps.len(), p.apps.len())?;
        shrunk("programs", index.incumbents.len(), p.incumbents.len())?;
        // RFC 3339 times in UTC compare as text.
        if index.generated_at < p.generated_at {
            return Err(format!(
                "index.json from {} is older than the copy in use ({})",
                index.generated_at, p.generated_at
            ));
        }
    }
    Ok(index)
}

fn shrunk(what: &str, now: usize, before: usize) -> Result<(), String> {
    if now * 2 < before {
        return Err(format!("index.json went from {before} to {now} {what}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const T: f64 = 1_000_000.0;

    #[test]
    fn requests_before_the_first_copy_each_fetch_it() {
        let mut r = Refresh::default();
        assert!(r.start_if_due(false, T));
        assert!(r.start_if_due(false, T + 1.0));
    }

    #[test]
    fn a_failed_first_fetch_is_tried_again_after_a_minute() {
        let mut r = Refresh::default();
        assert!(r.start_if_due(false, T));
        r.finished(T);
        assert!(!r.start_if_due(false, T + RETRY_MS - 1.0));
        assert!(r.start_if_due(false, T + RETRY_MS));
    }

    #[test]
    fn one_request_at_a_time_refreshes_a_stale_copy() {
        let mut r = Refresh::default();
        r.finished(T);
        assert!(!r.start_if_due(true, T + REFRESH_MS - 1.0));
        assert!(r.start_if_due(true, T + REFRESH_MS));
        assert!(!r.start_if_due(true, T + REFRESH_MS + 1.0));
    }

    #[test]
    fn a_refresh_that_never_finished_does_not_block_the_next() {
        let mut r = Refresh::default();
        r.finished(T);
        let started = T + REFRESH_MS;
        assert!(r.start_if_due(true, started));
        assert!(!r.start_if_due(true, started + ABANDONED_MS - 1.0));
        assert!(r.start_if_due(true, started + ABANDONED_MS));
    }

    fn bundled() -> Value {
        serde_json::from_str(&rustyard_core::registry::bundled()).unwrap()
    }

    fn bytes(v: &Value) -> Vec<u8> {
        serde_json::to_vec(v).unwrap()
    }

    #[test]
    fn a_normal_update_is_accepted() {
        let old = accept(rustyard_core::registry::bundled().as_bytes(), None).unwrap();
        let mut v = bundled();
        v["generated_at"] = "2999-01-01T00:00:00Z".into();
        v["apps"].as_array_mut().unwrap().pop();
        let new = accept(&bytes(&v), Some(&old)).unwrap();
        assert_eq!(new.apps.len(), old.apps.len() - 1);
    }

    #[test]
    fn a_broken_shrunk_older_or_huge_index_is_refused() {
        let old = accept(rustyard_core::registry::bundled().as_bytes(), None).unwrap();

        assert!(accept(b"{not json", Some(&old)).is_err());

        let mut broken = bundled();
        broken["apps"][0]["manifest"]["repository"] = "http://example.com/x".into();
        assert!(
            accept(&bytes(&broken), Some(&old)).is_err(),
            "a manifest that fails validation"
        );

        let mut schema = bundled();
        schema["schema"] = 2.into();
        assert!(accept(&bytes(&schema), None).is_err());

        let mut shrunk = bundled();
        shrunk["generated_at"] = "2999-01-01T00:00:00Z".into();
        shrunk["apps"].as_array_mut().unwrap().truncate(3);
        let err = accept(&bytes(&shrunk), Some(&old)).unwrap_err();
        assert!(err.contains("apps"), "{err}");

        let mut older = bundled();
        older["generated_at"] = "2000-01-01T00:00:00Z".into();
        assert!(accept(&bytes(&older), Some(&old)).unwrap_err().contains("older"));

        let huge = vec![b' '; MAX_BYTES + 1];
        assert!(accept(&huge, None).unwrap_err().contains("larger"));
    }
}
