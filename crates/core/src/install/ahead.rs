//! Downloads for several installs at once. Everything after the download
//! still happens one install at a time, in the order asked for.

use super::*;
use std::sync::{Mutex, mpsc};

const AT_ONCE: usize = 4;
/// Downloads under way or waiting for their turn. Without a limit, a slow
/// install would fill the disk with everything that comes after it.
const AHEAD: usize = 8;

/// [`fetch`] for each of `plans`, a few at a time, while `place` gets them on
/// this thread, one by one and in order, to [`complete`]. A download that
/// fails is only that plan's error. `report` makes what each download reports
/// to, on the thread it runs on.
pub fn fetch_ahead<R: FnMut(Progress)>(
    plans: &[&Plan],
    paths: &Paths,
    report: impl Fn(usize) -> R + Sync,
    mut place: impl FnMut(usize, Result<Option<Download>>),
) {
    tidy(paths);
    let wanted: Vec<bool> = plans
        .iter()
        .map(|p| matches!(p.action, Action::Download { .. }))
        .collect();
    in_order(
        &wanted,
        |i| {
            let mut report = report(i);
            let download =
                fetch(plans[i], paths, &mut report).inspect_err(|e| report(Progress::Failed(e.to_string())))?;
            if let Some(size) = download.as_ref().and_then(|d| fs::metadata(&d.file).ok()) {
                let size = size.len();
                report(Progress::Download {
                    done: size,
                    total: size,
                });
            }
            Ok(download)
        },
        |i, download| place(i, download.unwrap_or(Ok(None))),
    );
}

fn in_order<T: Send>(wanted: &[bool], fetch: impl Fn(usize) -> T + Sync, mut place: impl FnMut(usize, Option<T>)) {
    let (free, room) = mpsc::channel();
    for _ in 0..AHEAD {
        let _ = free.send(());
    }
    let mut queue = Vec::new();
    let waiting: Vec<_> = wanted
        .iter()
        .enumerate()
        .map(|(i, wanted)| {
            wanted.then(|| {
                let (tx, rx) = mpsc::channel();
                queue.push((i, tx));
                rx
            })
        })
        .collect();
    let workers = queue.len().min(AT_ONCE);
    let queue = Mutex::new((queue.into_iter(), room));
    let next = || {
        let mut queue = queue.lock().ok()?;
        let job = queue.0.next()?;
        queue.1.recv().ok()?;
        Some(job)
    };
    let work = || {
        while let Some((i, done)) = next() {
            let _ = done.send(fetch(i));
        }
    };
    thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(work);
        }
        // Owned here, so that the workers stop waiting for room if `place` panics.
        let free = free;
        for (i, download) in waiting.into_iter().enumerate() {
            let download = download.map(|d| d.recv().expect("the download reports back"));
            let fetched = download.is_some();
            place(i, download);
            if fetched {
                let _ = free.send(());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::tests::temp_dir;
    use crate::manifest::Manifest;
    use crate::net::tests::{Reply, download_here, serve};
    use crate::platform::Arch;
    use crate::registry::Meta;
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    /// Runs `n` pretend downloads and returns the most that ran at once, the
    /// most kept ahead of the one being placed, and the order they were placed in.
    fn run(wanted: &[bool], first_is_slow: bool) -> (usize, usize, Vec<usize>) {
        let (running, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let (held, most_held) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let mut placed = Vec::new();
        in_order(
            wanted,
            |i| {
                most_held.fetch_max(held.fetch_add(1, SeqCst) + 1, SeqCst);
                most.fetch_max(running.fetch_add(1, SeqCst) + 1, SeqCst);
                let started = std::time::Instant::now();
                while i == 0 && first_is_slow && held.load(SeqCst) < AHEAD && started.elapsed().as_secs() < 10 {
                    thread::sleep(Duration::from_millis(1));
                }
                thread::sleep(Duration::from_millis(20));
                running.fetch_sub(1, SeqCst);
                i
            },
            |i, got| {
                assert_eq!(got, wanted[i].then_some(i));
                placed.push(i);
                if got.is_some() {
                    held.fetch_sub(1, SeqCst);
                }
            },
        );
        (most.into_inner(), most_held.into_inner(), placed)
    }

    #[test]
    fn downloads_run_together_and_are_placed_in_order() {
        let (most, held, placed) = run(&[true; 20], true);
        assert!((2..=AT_ONCE).contains(&most), "{most}");
        assert_eq!(held, AHEAD, "a slow first download does not let the rest fill the disk");
        assert_eq!(placed, (0..20).collect::<Vec<_>>());
    }

    #[test]
    fn what_needs_no_download_keeps_its_place() {
        let wanted: Vec<bool> = (0..30).map(|i| i % 3 == 0).collect();
        let (_, held, placed) = run(&wanted, true);
        assert!(held <= AHEAD);
        assert_eq!(placed, (0..30).collect::<Vec<_>>());
        assert_eq!(run(&[false; 3], false), (0, 0, vec![0, 1, 2]));
        assert_eq!(run(&[], false), (0, 0, vec![]));
    }

    fn app(id: &str) -> App {
        let toml = format!("name = \"{id}\"\nrepository = \"https://github.com/a/{id}\"\nbinaries = [\"{id}\"]");
        App {
            manifest: Manifest::parse(&toml, id).unwrap(),
            meta: Meta::default(),
        }
    }

    const PLATFORM: crate::platform::Platform = crate::platform::Platform {
        os: Os::Linux,
        arch: Arch::X86_64,
    };

    fn plan_of(id: &str, url: &str, body: &str) -> Plan {
        use sha2::Digest;
        Plan {
            id: id.into(),
            name: id.into(),
            version: "v1.0.0".into(),
            action: Action::Download {
                url: url.into(),
                file_name: "program".into(),
                size: 0,
                format: Format::Binary,
                check: Check {
                    digest: Some(format!("sha256:{}", net::hex(&sha2::Sha256::digest(body)))),
                    ..Check::default()
                },
            },
            verification: Verification::GithubDigest,
            notes: Vec::new(),
            elevated: false,
        }
    }

    fn sends(body: &'static str) -> Reply {
        Box::new(move |s| write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap())
    }

    fn staged(paths: &Paths) -> usize {
        fs::read_dir(&paths.staging).map_or(0, Iterator::count)
    }

    /// A missing file and one with the wrong bytes fail alone; the apps around
    /// them, two of them the same app, are installed.
    #[cfg(unix)]
    #[test]
    fn one_failure_does_not_touch_the_others() {
        let dir = temp_dir("ahead");
        let paths = Paths::under(dir.clone());
        let host = Host::with_managers(PLATFORM, Vec::new());
        let replies = [
            sends("one"),
            net::tests::reply("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n"),
            sends("tampered"),
            sends("four"),
            sends("newer"),
        ];
        let (urls, servers): (Vec<_>, Vec<_>) = replies.into_iter().map(|r| serve(vec![r])).unzip();
        let plans = [
            plan_of("one", &urls[0], "one"),
            plan_of("two", &urls[1], "two"),
            plan_of("three", &urls[2], "three"),
            plan_of("four", &urls[3], "four"),
            plan_of("one", &urls[4], "newer"),
        ];
        let mut results = Vec::new();
        in_order(
            &[true; 5],
            |i| fetch_with(&download_here, &plans[i], &paths, &mut |_| {}),
            |i, download| {
                let done = download
                    .unwrap()
                    .and_then(|d| complete(&plans[i], &app(&plans[i].id), &host, &paths, d, false, &mut |_| {}));
                let program = paths.apps.join(&plans[i].id).join(&plans[i].id);
                results.push((done.map(|_| ()).map_err(|e| e.0), fs::read_to_string(program).ok()));
            },
        );
        for s in servers {
            s.join().unwrap();
        }
        assert_eq!(results[0], (Ok(()), Some("one".into())));
        assert!(results[1].0.as_ref().unwrap_err().contains("404"), "{results:?}");
        assert!(
            results[2].0.as_ref().unwrap_err().contains("published checksum"),
            "{results:?}"
        );
        assert_eq!((&results[1].1, &results[2].1), (&None, &None));
        assert_eq!(results[3], (Ok(()), Some("four".into())));
        assert_eq!(results[4], (Ok(()), Some("newer".into())));
        assert_eq!(staged(&paths), 0, "nothing is left in staging");
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_failed_download_is_reported_before_its_turn() {
        let dir = temp_dir("ahead-failed");
        let paths = Paths::under(dir.clone());
        let refused = ["one", "two"].map(|id| plan_of(id, "http://127.0.0.1/file", id));
        let (tx, rx) = mpsc::channel();
        let mut placed = Vec::new();
        fetch_ahead(
            &refused.each_ref(),
            &paths,
            |i| {
                let tx = tx.clone();
                move |p| drop(tx.send((i, p)))
            },
            |i, download| {
                if i == 0 {
                    let mut said = std::iter::from_fn(|| rx.recv_timeout(Duration::from_secs(10)).ok());
                    assert!(said.any(|(row, p)| row == 1 && matches!(p, Progress::Failed(_))));
                }
                placed.push((i, download.is_ok()));
            },
        );
        assert_eq!(placed, [(0, false), (1, false)]);
        assert_eq!(staged(&paths), 0);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_download_that_changed_while_it_waited_is_refused() {
        let dir = temp_dir("ahead-changed");
        let paths = Paths::under(dir.clone());
        let (url, server) = serve(vec![sends("good")]);
        let plan = plan_of("tool", &url, "good");
        let download = fetch_with(&download_here, &plan, &paths, &mut |_| {}).unwrap();
        server.join().unwrap();
        fs::write(&download.as_ref().unwrap().file, "evil").unwrap();
        let host = Host::with_managers(PLATFORM, Vec::new());
        let done = complete(&plan, &app("tool"), &host, &paths, download, false, &mut |_| {});
        assert!(done.unwrap_err().0.contains("changed on disk"));
        assert!(!paths.apps.join("tool").exists());
        assert_eq!(staged(&paths), 0);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn two_downloads_of_one_app_do_not_share_a_folder() {
        let dir = temp_dir("ahead-stage");
        let paths = Paths::under(dir.clone());
        let stages: Vec<Cleanup> = thread::scope(|s| {
            let made: Vec<_> = (0..16).map(|_| s.spawn(|| stage(&paths, "tool").unwrap())).collect();
            made.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert_eq!(staged(&paths), 16);
        tidy_at(&paths, receipts::now() + STAGE_MAX_AGE - 60);
        assert_eq!(staged(&paths), 16, "still in use");
        tidy_at(&paths, receipts::now() + STAGE_MAX_AGE + 60);
        assert_eq!(staged(&paths), 0);
        drop(stages);
        fs::remove_dir_all(dir).ok();
    }
}
