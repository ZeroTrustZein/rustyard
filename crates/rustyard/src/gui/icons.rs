//! Application logos. The registry gives each app an optional logo URL
//! (its organisation's avatar or a square image in its repository). Logos
//! are fetched once, shrunk to a small square and kept in the cache
//! folder, so later starts work offline and never decode a large image.
//! Many apps share a logo (their organisation's avatar), so logos are
//! loaded and held once per URL, not once per app.

use iced::widget::image::Handle;
use rustyard_core::paths::Paths;
use rustyard_core::{Error, net, parallel};
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const SIZE: u32 = 96;
const MAX_DOWNLOAD: u64 = 4 * 1024 * 1024;
/// How long a logo that could not be fetched or read is left alone, so a
/// broken link costs one request a day rather than one every start.
const RETRY_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// Logos that arrive within this long of each other are shown together, so
/// hundreds of them do not redraw the window hundreds of times.
const BATCH: Duration = Duration::from_millis(100);
/// How old a file must be before it can count as unused: another Rustyard may
/// be writing it, or have a newer index that needs it.
const UNUSED_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
/// Hex digits in a file name now, and in one from Rustyard 0.43 or older.
const NAME: usize = 32;
const OLD_NAME: usize = 16;

fn folder(paths: &Paths) -> PathBuf {
    paths.cache.join("icons")
}

fn name(url: &str) -> String {
    net::sha256(url.as_bytes())[..NAME].to_string()
}

/// What Rustyard 0.43 and older called it. The hash may differ between Rust
/// versions; then the logo is fetched again.
fn old_name(url: &str) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut h);
    format!("{:0OLD_NAME$x}", h.finish())
}

fn cache_file(paths: &Paths, url: &str) -> PathBuf {
    folder(paths).join(name(url)).with_extension("png")
}

/// Give a logo, or its failure, that an older Rustyard saved the name it has now.
fn adopt_old(paths: &Paths, url: &str) {
    let (old, new) = (folder(paths).join(old_name(url)), folder(paths).join(name(url)));
    for ext in ["png", "failed"] {
        let _ = std::fs::rename(old.with_extension(ext), new.with_extension(ext));
    }
}

/// Next to the logo's cache file: the logo failed recently.
fn failed_marker(file: &Path) -> PathBuf {
    file.with_extension("failed")
}

fn failed_recently(marker: &Path) -> bool {
    std::fs::metadata(marker)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|age| age < RETRY_AFTER))
}

/// Write `img` to `file` through a temporary file of its own, so two
/// writers (another Rustyard, say) never interleave in the same file.
fn save(img: &::image::DynamicImage, file: &Path) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let Some(dir) = file.parent() else { return };
    let _ = std::fs::create_dir_all(dir);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let tmp = file.with_extension(format!("{}-{n}.tmp", std::process::id()));
    if img.save_with_format(&tmp, ::image::ImageFormat::Png).is_ok() && std::fs::rename(&tmp, file).is_ok() {
        return;
    }
    let _ = std::fs::remove_file(&tmp);
}

fn fetch(url: &str) -> Result<::image::DynamicImage, Error> {
    let bytes = net::get_bytes(url, MAX_DOWNLOAD)?;
    let img = ::image::load_from_memory(&bytes).map_err(|e| Error::new(e.to_string()))?;
    Ok(img.resize_to_fill(SIZE, SIZE, ::image::imageops::FilterType::Triangle))
}

fn load_one(paths: &Paths, url: &str) -> Option<Handle> {
    let file = cache_file(paths, url);
    let saved = ::image::open(&file).or_else(|_| {
        adopt_old(paths, url);
        ::image::open(&file)
    });
    let img = match saved {
        Ok(i) => i,
        Err(_) => {
            let marker = failed_marker(&file);
            if failed_recently(&marker) {
                return None;
            }
            match fetch(url) {
                Ok(img) => {
                    save(&img, &file);
                    let _ = std::fs::remove_file(&marker);
                    img
                }
                // No connection says nothing about the logo: try it again
                // next start. A server's refusal or an unreadable image does.
                Err(e) if e.is_network() => return None,
                Err(_) => {
                    let _ = std::fs::create_dir_all(file.parent()?);
                    let _ = std::fs::write(&marker, b"");
                    return None;
                }
            }
        }
    };
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    Some(Handle::from_rgba(w, h, rgba.into_raw()))
}

/// Load the logos at `urls` (each once), a few at a time, and pass them to
/// `show` in batches as they are ready. Missing or broken logos are left out:
/// their apps fall back to a monogram.
pub fn load(paths: &Paths, urls: &[String], show: impl FnMut(Vec<(String, Handle)>)) {
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|s| {
        s.spawn(move || {
            parallel::map(urls, 8, |url| {
                if let Some(logo) = load_one(paths, url) {
                    let _ = tx.send((url.clone(), logo));
                }
            })
        });
        in_batches(rx, show);
    });
}

fn in_batches<T>(items: mpsc::Receiver<T>, mut show: impl FnMut(Vec<T>)) {
    while let Ok(first) = items.recv() {
        let mut batch = vec![first];
        let start = Instant::now();
        while let Ok(item) = items.recv_timeout(BATCH.saturating_sub(start.elapsed())) {
            batch.push(item);
        }
        show(batch);
    }
}

/// Remove the cached files of logos that are not among `urls`, and temporary
/// files a stopped Rustyard left behind. Only for the `urls` of an index just
/// downloaded: the one in the binary can be older and lack some that are in use.
pub fn remove_unused(paths: &Paths, urls: &[String]) {
    let used: HashSet<String> = urls.iter().flat_map(|u| [name(u), old_name(u)]).collect();
    let Ok(files) = std::fs::read_dir(folder(paths)) else {
        return;
    };
    for file in files.flatten() {
        let unused = file.file_name().to_str().is_some_and(|n| is_unused(n, &used));
        let old = file.metadata().is_ok_and(|m| {
            let age = m.modified().ok().and_then(|t| t.elapsed().ok());
            m.is_file() && age.is_some_and(|a| a >= UNUSED_AFTER)
        });
        if unused && old {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

/// Whether a file is one of ours that no logo in `used` needs.
fn is_unused(file: &str, used: &HashSet<String>) -> bool {
    let Some((name, ext)) = file.split_once('.') else {
        return false;
    };
    let ours = [NAME, OLD_NAME].contains(&name.len()) && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    ours && match ext {
        "png" | "failed" => !used.contains(name),
        _ => is_temporary(ext),
    }
}

/// `<process>-<number>.tmp`, as [`save`] names them.
fn is_temporary(ext: &str) -> bool {
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    ext.strip_suffix(".tmp")
        .and_then(|n| n.split_once('-'))
        .is_some_and(|(process, n)| number(process) && number(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(tag: &str) -> Paths {
        let dir = std::env::temp_dir().join(format!(
            "rustyard-icons-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        Paths::under(dir)
    }

    fn set_modified(file: &Path, time: std::time::SystemTime) {
        let file = std::fs::File::options().write(true).open(file).unwrap();
        file.set_modified(time).unwrap();
    }

    fn loaded(paths: &Paths, urls: &[String]) -> Vec<(String, Handle)> {
        let mut all = Vec::new();
        load(paths, urls, |batch| all.extend(batch));
        all
    }

    #[test]
    fn a_recent_failure_is_not_fetched_again() {
        let p = paths("failed");
        // Not https, so a fetch would fail at once; the marker must stop it
        // from being tried at all, and a fresh one is written by a failure.
        let url = "http://example.invalid/logo.png";
        let marker = failed_marker(&cache_file(&p, url));
        assert!(load_one(&p, url).is_none());
        assert!(failed_recently(&marker), "a refused logo is remembered");
        let old = std::time::SystemTime::now() - RETRY_AFTER - Duration::from_secs(60);
        set_modified(&marker, old);
        assert!(!failed_recently(&marker), "and tried again after a day");
        let _ = std::fs::remove_dir_all(&p.data);
    }

    #[test]
    fn a_lost_connection_is_not_remembered_as_a_failure() {
        let p = paths("offline");
        let unused = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr();
        let url = format!("https://{}/logo.png", unused.unwrap());
        assert!(load_one(&p, &url).is_none());
        assert!(!failed_marker(&cache_file(&p, &url)).exists());
    }

    #[test]
    fn a_cached_logo_loads_without_the_network() {
        let p = paths("cached");
        let url = "https://example.invalid/logo.png";
        let file = cache_file(&p, url);
        save(&::image::DynamicImage::new_rgba8(SIZE, SIZE), &file);
        assert!(file.exists());
        let leftovers = std::fs::read_dir(file.parent().unwrap()).unwrap().count();
        assert_eq!(leftovers, 1, "no temporary file is left behind");
        let got = loaded(&p, &[url.to_string()]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, url);
        let _ = std::fs::remove_dir_all(&p.data);
    }

    #[test]
    fn a_logo_saved_by_an_older_version_is_kept() {
        let p = paths("adopted");
        let [logo, broken] = ["logo", "broken"].map(|n| format!("https://example.invalid/{n}.png"));
        let old = |url: &str| folder(&p).join(old_name(url));
        save(
            &::image::DynamicImage::new_rgba8(SIZE, SIZE),
            &old(&logo).with_extension("png"),
        );
        std::fs::write(old(&broken).with_extension("failed"), b"").unwrap();
        let got = loaded(&p, &[logo.clone(), broken.clone()]);
        assert_eq!(got.len(), 1);
        assert!(cache_file(&p, &logo).exists() && !old(&logo).with_extension("png").exists());
        assert!(failed_marker(&cache_file(&p, &broken)).exists());
        let _ = std::fs::remove_dir_all(&p.data);
    }

    #[test]
    fn file_names_do_not_change() {
        let file = cache_file(&paths("name"), "https://example.com/logo.png");
        assert_eq!(file.file_name().unwrap(), "adc2cf2dbcde0df0a108066c5f6f9734.png");
    }

    #[test]
    fn logos_are_shown_in_batches_before_the_last_one_is_ready() {
        let (tx, rx) = mpsc::channel();
        for n in 0..600 {
            tx.send(n).unwrap();
        }
        let mut last = Some(tx);
        let mut batches = Vec::new();
        in_batches(rx, |batch| {
            batches.push(batch);
            if let Some(tx) = last.take() {
                tx.send(600).unwrap();
            }
        });
        assert!(batches.len() < 20, "{} redraws", batches.len());
        assert_eq!(batches.concat(), (0..=600).collect::<Vec<_>>());
        assert_eq!(batches.last().unwrap().last(), Some(&600));
        assert!(batches.len() > 1, "the first did not wait for the last");
    }

    #[test]
    fn only_old_files_of_ours_that_no_logo_needs_are_removed() {
        let p = paths("unused");
        let [used, gone] = ["used", "gone"].map(|n| format!("https://example.invalid/{n}.png"));
        let dir = folder(&p);
        std::fs::create_dir_all(dir.join(format!("{}.png", "a".repeat(NAME)))).unwrap();
        let files = |url: &str| {
            [name(url), old_name(url)].map(|n| [format!("{n}.png"), format!("{n}.failed"), format!("{n}.12-3.tmp")])
        };
        let keep = [
            "notes.png",
            "0123456789abcdef.txt",
            "0123456789ABCDEF.png",
            "0123456789abcdef.x-1.tmp",
            "0123.png",
        ];
        let now = std::time::SystemTime::now();
        let put = |file: &str, age: Duration| {
            std::fs::write(dir.join(file), b"").unwrap();
            set_modified(&dir.join(file), now - age);
        };
        let old = UNUSED_AFTER + Duration::from_secs(60);
        for file in files(&used).iter().chain(&files(&gone)).flatten() {
            put(file, old);
        }
        keep.iter().for_each(|file| put(file, old));
        let recent = format!("{}.png", name("https://example.invalid/recent.png"));
        put(&recent, Duration::from_secs(60));

        remove_unused(&p, std::slice::from_ref(&used));

        let left: HashSet<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|f| f.unwrap().file_name().into_string().unwrap())
            .collect();
        let mut expected: HashSet<String> = keep.iter().map(|f| f.to_string()).collect();
        expected.extend([recent, format!("{}.png", "a".repeat(NAME))]);
        for [png, failed, _] in files(&used) {
            expected.extend([png, failed]);
        }
        assert_eq!(left, expected);
        let _ = std::fs::remove_dir_all(&p.data);
    }
}
