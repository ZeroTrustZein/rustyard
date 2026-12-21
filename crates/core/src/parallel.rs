//! Slow, independent work on a few threads at once.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Run `work` on every item, at most `workers` at a time, and return the
/// results in the order of `items`. A worker takes the next item as soon as it
/// is done with one, so a slow item holds up no other. An item whose work
/// panics is an `Err`, and the rest still run.
pub fn map<T: Sync, R: Send>(
    items: &[T],
    workers: usize,
    work: impl Fn(&T) -> R + Sync,
) -> Vec<std::thread::Result<R>> {
    let next = AtomicUsize::new(0);
    let worker = || {
        let mut done = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(i) else { return done };
            done.push((i, catch_unwind(AssertUnwindSafe(|| work(item)))));
        }
    };
    let mut done: Vec<_> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..workers.clamp(1, items.len().max(1)))
            .map(|_| s.spawn(worker))
            .collect();
        threads
            .into_iter()
            .flat_map(|t| t.join().expect("a worker catches the panics of its items"))
            .collect()
    });
    done.sort_unstable_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::sync::{Barrier, Mutex};
    use std::time::Duration;

    #[test]
    fn results_keep_the_order_of_the_items() {
        let items: Vec<u64> = (0..50).collect();
        let got = map(&items, 8, |n| {
            std::thread::sleep(Duration::from_millis(50 - n));
            n * 2
        });
        let got: Vec<u64> = got.into_iter().map(|r| r.unwrap()).collect();
        assert_eq!(got, items.iter().map(|n| n * 2).collect::<Vec<_>>());
        assert!(map(&[], 8, |n: &u8| *n).is_empty());
    }

    #[test]
    fn a_slow_item_does_not_hold_up_the_rest() {
        let (tx, rx) = mpsc::channel();
        let rx = Mutex::new(rx);
        let items: Vec<usize> = (0..20).collect();
        let got = map(&items, 2, |&n| {
            if n > 0 {
                tx.send(n).unwrap();
                return 0;
            }
            let rx = rx.lock().unwrap();
            (1..20)
                .filter(|_| rx.recv_timeout(Duration::from_secs(30)).is_ok())
                .count()
        });
        assert_eq!(got[0].as_ref().unwrap(), &19, "the others ran while the first waited");
    }

    #[test]
    fn at_most_the_given_number_run_at_once() {
        let (running, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let together = Barrier::new(3);
        map(&[(); 12], 3, |()| {
            most.fetch_max(running.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            together.wait();
            running.fetch_sub(1, Ordering::SeqCst);
        });
        assert_eq!(most.into_inner(), 3);
    }

    #[test]
    fn a_panic_is_that_items_error_only() {
        let got = map(&[1, 2, 3], 1, |&n| {
            assert_ne!(n, 2, "expected by this test");
            n
        });
        let got: Vec<_> = got.into_iter().map(|r| r.ok()).collect();
        assert_eq!(got, [Some(1), None, Some(3)]);
    }
}
