//! When the Worker fetches the registry index and what it does with the
//! answer. The runtime can drop a request at any await and never run its
//! cleanup, so nothing here depends on a fetch reporting back: a background
//! refresh holds a lease that runs out by itself. Requests cannot wait for
//! each other's I/O either, so while there is no index each one fetches it.

use crate::data;
use rustyard_core::registry::Index;
use std::rc::Rc;

/// How old the copy may get before it is checked again.
pub const REFRESH_MS: u64 = 10 * 60 * 1000;
/// After a failed first fetch, wait this long before trying again.
pub const RETRY_MS: u64 = 60 * 1000;
/// The whole fetch, body included. GitHub Pages answers in well under a
/// second.
pub const TIMEOUT_MS: u64 = 10 * 1000;
/// How long a background refresh keeps others from starting.
pub const LEASE_MS: u64 = 30 * 1000;

const _: () = assert!(LEASE_MS > TIMEOUT_MS);

/// The registry as one isolate last saw it.
#[derive(Default)]
pub struct Registry {
    index: Option<Rc<Index>>,
    etag: Option<String>,
    checked_ms: Option<u64>,
    lease: Option<Lease>,
    last_ticket: u64,
    /// The newest ticket that brought or confirmed the copy in use.
    confirmed: u64,
}

struct Lease {
    ticket: u64,
    started_ms: u64,
}

/// One fetch of `index.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct Ticket {
    id: u64,
    /// The copy in use when the fetch started, for `If-None-Match`.
    pub etag: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Answer with what there is, which can be nothing.
    Answer,
    /// Answer with the copy there is and fetch after the response.
    RefreshBehind(Ticket),
    /// There is no copy: fetch before answering.
    FetchFirst(Ticket),
}

pub enum Outcome {
    New {
        bytes: Vec<u8>,
        etag: Option<String>,
    },
    Unchanged,
    /// A 404: normal before the first index is published.
    Missing,
    Failed(String),
}

impl Registry {
    pub fn index(&self) -> Option<Rc<Index>> {
        self.index.clone()
    }

    /// Whether the copy in use is the one with this ETag, so its body need
    /// not be read again.
    pub fn holds(&self, etag: Option<&str>) -> bool {
        self.index.is_some() && etag.is_some() && self.etag.as_deref() == etag
    }

    pub fn next_step(&mut self, now_ms: u64) -> Step {
        let since_check = self.checked_ms.map(|checked| now_ms.saturating_sub(checked));
        if self.index.is_none() {
            return match since_check {
                Some(ms) if ms < RETRY_MS => Step::Answer,
                _ => Step::FetchFirst(self.ticket()),
            };
        }
        let leased = self
            .lease
            .as_ref()
            .is_some_and(|lease| now_ms.saturating_sub(lease.started_ms) < LEASE_MS);
        if leased || since_check.is_some_and(|ms| ms < REFRESH_MS) {
            return Step::Answer;
        }
        let ticket = self.ticket();
        self.lease = Some(Lease {
            ticket: ticket.id,
            started_ms: now_ms,
        });
        Step::RefreshBehind(ticket)
    }

    fn ticket(&mut self) -> Ticket {
        self.last_ticket += 1;
        Ticket {
            id: self.last_ticket,
            etag: self.etag.clone(),
        }
    }

    /// Takes in what a fetch found, or says why the copy in use stays. A
    /// fetch that ends after a newer one already succeeded changes nothing.
    pub fn finish(&mut self, ticket: &Ticket, now_ms: u64, outcome: Outcome) -> Result<(), String> {
        if self.lease.as_ref().is_some_and(|lease| lease.ticket == ticket.id) {
            self.lease = None;
        }
        if ticket.id < self.confirmed {
            return Ok(());
        }
        self.checked_ms = Some(now_ms);
        match outcome {
            Outcome::New { bytes, etag } => {
                if !self.holds(etag.as_deref()) {
                    self.index = Some(Rc::new(data::accept(&bytes, self.index.as_deref())?));
                    self.etag = etag;
                }
                self.confirmed = ticket.id;
            }
            Outcome::Unchanged => self.confirmed = ticket.id,
            Outcome::Missing if self.index.is_none() => {}
            // One that disappears is more likely a broken deploy or an outage.
            Outcome::Missing => return Err("index.json: HTTP 404".into()),
            Outcome::Failed(why) => return Err(why),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const START: u64 = 1_800_000_000_000;

    fn dated(generated_at: &str) -> Outcome {
        let mut index: Value = serde_json::from_str(&rustyard_core::registry::bundled()).unwrap();
        index["generated_at"] = generated_at.into();
        Outcome::New {
            bytes: serde_json::to_vec(&index).unwrap(),
            etag: Some(format!("\"{generated_at}\"")),
        }
    }

    const OLD: &str = "2990-01-01T00:00:00Z";
    const NEW: &str = "2999-01-01T00:00:00Z";

    fn in_use(registry: &Registry) -> String {
        registry.index().unwrap().generated_at.clone()
    }

    fn fetch_first(registry: &mut Registry, now: u64) -> Ticket {
        match registry.next_step(now) {
            Step::FetchFirst(ticket) => ticket,
            other => panic!("expected FetchFirst, got {other:?}"),
        }
    }

    fn refresh_behind(registry: &mut Registry, now: u64) -> Ticket {
        match registry.next_step(now) {
            Step::RefreshBehind(ticket) => ticket,
            other => panic!("expected RefreshBehind, got {other:?}"),
        }
    }

    fn loaded() -> Registry {
        let mut registry = Registry::default();
        let first = fetch_first(&mut registry, START);
        registry.finish(&first, START, dated(OLD)).unwrap();
        registry
    }

    #[test]
    fn a_good_copy_is_checked_every_ten_minutes_by_one_request() {
        let mut registry = loaded();
        assert_eq!(registry.next_step(START + REFRESH_MS - 1), Step::Answer);
        let due = START + REFRESH_MS;
        let ticket = refresh_behind(&mut registry, due);
        assert_eq!(ticket.etag, Some(format!("\"{OLD}\"")));
        assert_eq!(registry.next_step(due + 1), Step::Answer);

        registry.finish(&ticket, due + 200, Outcome::Unchanged).unwrap();
        assert_eq!(registry.next_step(due + 200 + REFRESH_MS - 1), Step::Answer);
        refresh_behind(&mut registry, due + 200 + REFRESH_MS);
    }

    #[test]
    fn a_cancelled_refresh_only_holds_its_lease() {
        let mut registry = loaded();
        let due = START + REFRESH_MS;
        refresh_behind(&mut registry, due);
        assert_eq!(registry.next_step(due + LEASE_MS - 1), Step::Answer);
        let next = refresh_behind(&mut registry, due + LEASE_MS);
        registry.finish(&next, due + LEASE_MS, dated(NEW)).unwrap();
        assert_eq!(in_use(&registry), NEW);
    }

    #[test]
    fn a_cancelled_first_fetch_blocks_nobody() {
        let mut registry = Registry::default();
        fetch_first(&mut registry, START);
        fetch_first(&mut registry, START);
    }

    #[test]
    fn requests_without_an_index_each_fetch_it() {
        let mut registry = Registry::default();
        let first = fetch_first(&mut registry, START);
        let second = fetch_first(&mut registry, START + 5);

        registry.finish(&second, START + 100, dated(NEW)).unwrap();
        let shared = registry.index().unwrap();
        assert_eq!(registry.next_step(START + 100), Step::Answer);

        registry.finish(&first, START + 150, dated(OLD)).unwrap();
        assert!(Rc::ptr_eq(&shared, &registry.index().unwrap()));
    }

    #[test]
    fn the_same_index_is_not_parsed_twice() {
        let mut registry = Registry::default();
        let first = fetch_first(&mut registry, START);
        let second = fetch_first(&mut registry, START);
        registry.finish(&first, START + 100, dated(NEW)).unwrap();
        let shared = registry.index().unwrap();
        assert!(registry.holds(Some(&format!("\"{NEW}\""))));
        assert!(!registry.holds(Some("\"other\"")));
        assert!(!registry.holds(None));
        registry.finish(&second, START + 150, dated(NEW)).unwrap();
        assert!(Rc::ptr_eq(&shared, &registry.index().unwrap()));
    }

    #[test]
    fn a_failed_first_fetch_backs_off_for_a_minute() {
        for outcome in [Outcome::Failed("timed out".into()), Outcome::Missing] {
            let mut registry = Registry::default();
            let ticket = fetch_first(&mut registry, START);
            let failed = START + TIMEOUT_MS;
            let _ = registry.finish(&ticket, failed, outcome);
            assert!(registry.index().is_none());
            assert_eq!(registry.next_step(failed + RETRY_MS - 1), Step::Answer);
            fetch_first(&mut registry, failed + RETRY_MS);
        }
    }

    #[test]
    fn a_first_fetch_still_counts_when_another_failed_before_it() {
        let mut registry = Registry::default();
        let slow = fetch_first(&mut registry, START);
        let failing = fetch_first(&mut registry, START);
        assert!(
            registry
                .finish(&failing, START + 10, Outcome::Failed("HTTP 500".into()))
                .is_err()
        );
        registry.finish(&slow, START + 500, dated(OLD)).unwrap();
        assert_eq!(in_use(&registry), OLD);
        assert_eq!(registry.next_step(START + 500), Step::Answer);
    }

    #[test]
    fn a_late_older_refresh_leaves_the_newer_lease_and_index_alone() {
        let mut registry = loaded();
        let due = START + REFRESH_MS;
        let late = refresh_behind(&mut registry, due);
        let newer = refresh_behind(&mut registry, due + LEASE_MS);

        let failed = Outcome::Failed("timed out".into());
        assert!(registry.finish(&late, due + LEASE_MS + 1, failed).is_err());
        assert_eq!(
            registry.lease.as_ref().map(|lease| lease.ticket),
            Some(newer.id),
            "the newer refresh keeps its lease"
        );

        registry.finish(&newer, due + LEASE_MS + 2, dated(NEW)).unwrap();
        registry.finish(&late, due + LEASE_MS + 3, dated(OLD)).unwrap();
        assert_eq!(in_use(&registry), NEW);
        assert_eq!(registry.checked_ms, Some(due + LEASE_MS + 2));
    }

    #[test]
    fn a_newer_fetch_cannot_bring_back_an_older_index() {
        let mut registry = Registry::default();
        let first = fetch_first(&mut registry, START);
        let second = fetch_first(&mut registry, START);
        registry.finish(&first, START + 100, dated(NEW)).unwrap();
        let err = registry.finish(&second, START + 150, dated(OLD)).unwrap_err();
        assert!(err.contains("older"), "{err}");
        assert_eq!(in_use(&registry), NEW);
        assert!(registry.holds(Some(&format!("\"{NEW}\""))));
    }

    #[test]
    fn a_failed_refresh_keeps_the_copy_until_the_next_check() {
        let broken = Outcome::New {
            bytes: b"{not json".to_vec(),
            etag: Some("\"broken\"".into()),
        };
        for outcome in [Outcome::Failed("HTTP 500".into()), Outcome::Missing, broken] {
            let mut registry = loaded();
            let due = START + REFRESH_MS;
            let ticket = refresh_behind(&mut registry, due);
            assert!(registry.finish(&ticket, due + 1, outcome).is_err());
            assert_eq!(in_use(&registry), OLD);
            assert!(registry.holds(Some(&format!("\"{OLD}\""))));
            assert_eq!(registry.next_step(due + 1), Step::Answer);
            refresh_behind(&mut registry, due + 1 + REFRESH_MS);
        }
    }
}
