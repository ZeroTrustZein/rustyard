//! Logos and other pictures from elsewhere, shrunk and served by the site.

use rustyard_core::parallel;
use rustyard_core::registry::Index;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::path::Path;
use std::sync::LazyLock;

/// Logos are shown at 44 CSS pixels; twice that stays sharp on high-density
/// screens.
pub(super) const ICON_SIZE: u32 = 88;
/// Logos are other people's files, so their size is capped before and while
/// decoding them.
const ICON_MAX_DOWNLOAD: u64 = 4 * 1024 * 1024;
const ICON_MAX_SIDE: u32 = 4096;

/// Shrink a downloaded picture to at most `side` square (the page shows it
/// whole, `object-fit: contain`) and encode it as a PNG.
fn shrink_icon(bytes: &[u8], side: u32) -> Option<Vec<u8>> {
    use image::{ImageFormat, ImageReader, Limits, codecs::png, imageops::FilterType};
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    if !matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(ICON_MAX_SIDE);
    limits.max_image_height = Some(ICON_MAX_SIDE);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let mut img = reader.decode().ok()?;
    if img.width() > side || img.height() > side {
        img = img.resize(side, side, FilterType::Lanczos3);
    }
    // Most logos are opaque, often with an alpha channel all the same:
    // dropping it saves a quarter of the pixels.
    let rgba = img.to_rgba8();
    let img = if rgba.pixels().any(|p| p[3] < 255) {
        image::DynamicImage::ImageRgba8(rgba)
    } else {
        image::DynamicImage::ImageRgb8(img.to_rgb8())
    };
    let mut out = Vec::new();
    let encoder = png::PngEncoder::new_with_quality(&mut out, png::CompressionType::Best, png::FilterType::Adaptive);
    img.write_with_encoder(encoder).ok()?;
    Some(out)
}

/// Fetch every logo once, shrink it and write it under `out/icons/` with a
/// name from its contents, then point the apps at that copy, so visitors never
/// load a logo from elsewhere. A logo that cannot be fetched or read is
/// dropped, and its tile shows a letter instead.
pub(super) fn local_icons(index: &mut Index, out: &Path) {
    let urls: BTreeSet<String> = index
        .apps
        .iter()
        .filter_map(|a| a.meta.icon.clone())
        .filter(|u| u.starts_with("https://"))
        .collect();
    let urls: Vec<String> = urls.into_iter().collect();
    let icons = local_pictures(&urls, out, "icons");
    println!("fetched {} of {} logos", icons.len(), urls.len());
    for app in &mut index.apps {
        app.meta.icon = app
            .meta
            .icon
            .as_ref()
            .and_then(|u| icons.get(u))
            .map(|p| p.path.clone());
    }
}

/// Where each logo in [`PROGRAM_LOGOS`] is from and who licensed it.
const LOGO_RECORDS: &str = include_str!("../../../../../site/programs/logos.toml");

/// The licence texts that must go with the logos, as (address, text).
pub(super) const LOGO_NOTICES: (&str, &str) = (
    "icons/programs/NOTICES.txt",
    include_str!("../../../../../site/programs/NOTICES.txt"),
);

/// Logos of programs on /alternatives/, by the program's id, as their owners
/// published them.
const PROGRAM_LOGOS: [(&str, &[u8]); 12] = [
    ("bash", include_bytes!("../../../../../site/programs/bash.png")),
    (
        "conventional-changelog",
        include_bytes!("../../../../../site/programs/conventional-changelog.png"),
    ),
    ("curl", include_bytes!("../../../../../site/programs/curl.png")),
    (
        "flameshot",
        include_bytes!("../../../../../site/programs/flameshot.png"),
    ),
    ("git", include_bytes!("../../../../../site/programs/git.png")),
    ("jekyll", include_bytes!("../../../../../site/programs/jekyll.png")),
    ("jellyfin", include_bytes!("../../../../../site/programs/jellyfin.png")),
    ("jq", include_bytes!("../../../../../site/programs/jq.png")),
    ("prettier", include_bytes!("../../../../../site/programs/prettier.png")),
    ("tmux", include_bytes!("../../../../../site/programs/tmux.png")),
    (
        "windirstat",
        include_bytes!("../../../../../site/programs/windirstat.png"),
    ),
    ("zsh", include_bytes!("../../../../../site/programs/zsh.png")),
];

/// The file logos.toml. Its entries are read one by one, so that an error can
/// name the logo it is about.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LogoRecords {
    #[serde(default)]
    logo: Vec<toml::Table>,
}

/// An entry of logos.toml, which explains the fields.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LogoRecord {
    id: String,
    pub(super) author: String,
    pub(super) license: String,
    pub(super) license_url: String,
    pub(super) source: String,
    statement: String,
}

/// A program's logo, ready to show and to credit.
pub(super) struct ProgramLogo {
    pub(super) record: LogoRecord,
    /// Where the site serves it: `icons/programs/git.png`.
    pub(super) file: String,
    /// The logo made smaller (see [`shrink_icon`]).
    pub(super) png: Vec<u8>,
}

/// The logos by program id, or what is wrong with them. [`crate::generate::build`] stops on an
/// error, so the pages can rely on the logos.
pub(super) fn program_logos() -> &'static rustyard_core::Result<BTreeMap<String, ProgramLogo>> {
    static LOGOS: LazyLock<rustyard_core::Result<BTreeMap<String, ProgramLogo>>> =
        LazyLock::new(|| read_logos(LOGO_RECORDS, &PROGRAM_LOGOS, LOGO_NOTICES.1));
    &LOGOS
}

/// Pairs each logo in `files` with its entry in `records`. A logo is only
/// shown with a complete one, because the licence decides whether it may be.
fn read_logos(
    records: &str,
    files: &[(&str, &[u8])],
    notices: &str,
) -> rustyard_core::Result<BTreeMap<String, ProgramLogo>> {
    let mut pngs = BTreeMap::new();
    for (id, bytes) in files {
        if pngs.insert(*id, *bytes).is_some() {
            rustyard_core::bail!("program logo {id}: {id}.png is there twice");
        }
    }
    let records: LogoRecords =
        toml::from_str(records).map_err(|e| rustyard_core::Error::new(format!("site/programs/logos.toml: {e}")))?;
    let mut logos = BTreeMap::new();
    for (i, entry) in records.logo.into_iter().enumerate() {
        let id = match entry.get("id").and_then(toml::Value::as_str) {
            Some(id) if !id.trim().is_empty() => id.to_string(),
            _ => rustyard_core::bail!("site/programs/logos.toml: entry {} has no id", i + 1),
        };
        let record: LogoRecord = entry
            .try_into()
            .map_err(|e| rustyard_core::Error::new(format!("program logo {id}: {}", e.message())))?;
        if logos.contains_key(&id) {
            rustyard_core::bail!("program logo {id}: two entries in logos.toml");
        }
        for (field, text) in [("author", &record.author), ("license", &record.license)] {
            if text.trim().is_empty() {
                rustyard_core::bail!("program logo {id}: {field} is empty");
            }
        }
        for (field, url) in [
            ("license_url", &record.license_url),
            ("source", &record.source),
            ("statement", &record.statement),
        ] {
            if url.strip_prefix("https://").is_none_or(|rest| rest.trim().is_empty()) {
                rustyard_core::bail!("program logo {id}: {field} is not an https:// address");
            }
        }
        if ["MIT", "ISC"].contains(&record.license.as_str()) && !has_notice(notices, &id) {
            rustyard_core::bail!("program logo {id}: no license text under \"== {id}\" in NOTICES.txt");
        }
        let Some(bytes) = pngs.remove(id.as_str()) else {
            rustyard_core::bail!("program logo {id}: an entry in logos.toml but no {id}.png");
        };
        let Some(png) = shrink_icon(bytes, ICON_SIZE) else {
            rustyard_core::bail!("program logo {id}: {id}.png is not an image this can read");
        };
        let file = format!("icons/programs/{}.png", record.id);
        logos.insert(id, ProgramLogo { record, file, png });
    }
    if let Some(id) = pngs.keys().next() {
        rustyard_core::bail!("program logo {id}: {id}.png has no entry in logos.toml");
    }
    Ok(logos)
}

/// Whether there is text under the heading `== <id>`.
fn has_notice(notices: &str, id: &str) -> bool {
    let heading = format!("== {id}");
    notices
        .lines()
        .skip_while(|line| *line != heading)
        .skip(1)
        .take_while(|line| !line.starts_with("== "))
        .any(|line| !line.trim().is_empty())
}

/// A picture from elsewhere, shrunk and saved on the site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Picture {
    /// Where the site serves it, such as `/icons/0a1b2c3d4e5f6071.png`.
    pub(super) path: String,
    pub(super) png: Vec<u8>,
}

/// Fetch each picture, shrink it and write it under `out/<folder>/` with a
/// name from its contents. The ones that cannot be fetched or read are left
/// out of the map.
pub(super) fn local_pictures(urls: &[String], out: &Path, folder: &str) -> BTreeMap<String, Picture> {
    let dir = out.join(folder);
    if urls.is_empty() || std::fs::create_dir_all(&dir).is_err() {
        return BTreeMap::new();
    }
    let pictures = parallel::map(urls, 8, |url| {
        let bytes = rustyard_core::net::get_bytes(url, ICON_MAX_DOWNLOAD)
            .map_err(|e| eprintln!("picture {url}: {e}"))
            .ok()?;
        let Some(png) = shrink_icon(&bytes, ICON_SIZE) else {
            eprintln!("picture {url}: not a PNG or JPEG image this can read");
            return None;
        };
        let name = format!("{}.png", rustyard_core::net::hex(&Sha256::digest(&png)[..8]));
        std::fs::write(dir.join(&name), &png).ok()?;
        let path = format!("/{folder}/{name}");
        Some((url.clone(), Picture { path, png }))
    });
    pictures.into_iter().filter_map(|p| p.ok().flatten()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::png;

    #[test]
    fn logos_are_shrunk_and_capped() {
        let small = |bytes: &[u8]| image::load_from_memory(&shrink_icon(bytes, ICON_SIZE).unwrap()).unwrap();
        let big = small(&png(1254, 627));
        assert_eq!((big.width(), big.height()), (88, 44));
        let tiny = small(&png(32, 32));
        assert_eq!((tiny.width(), tiny.height()), (32, 32));
        assert!(shrink_icon(&png(ICON_MAX_SIDE + 1, 1), ICON_SIZE).is_none());
        assert!(shrink_icon(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>", ICON_SIZE).is_none());
    }

    fn logo_record(id: &str, license: &str) -> String {
        format!(
            r#"
[[logo]]
id = "{id}"
author = "Ann"
license = "{license}"
license_url = "https://a.example/license"
source = "https://a.example/source"
statement = "https://a.example/statement"
"#
        )
    }

    #[test]
    fn program_logos_with_complete_records_are_read() {
        let picture = png(200, 100);
        let records = logo_record("git", "CC BY 3.0") + &logo_record("tmux", "ISC");
        let files: [(&str, &[u8]); 2] = [("git", &picture), ("tmux", &picture)];
        let logos = read_logos(&records, &files, "== tmux\n\nCopyright Ann\n").unwrap();
        assert_eq!(logos.keys().collect::<Vec<_>>(), ["git", "tmux"]);
        let git = &logos["git"];
        assert_eq!(git.file, "icons/programs/git.png");
        assert_eq!(git.record.author, "Ann");
        let shown = image::load_from_memory(&git.png).unwrap();
        assert_eq!((shown.width(), shown.height()), (88, 44));
    }

    #[test]
    fn a_program_logo_with_a_bad_record_is_an_error_that_names_it() {
        let picture = png(8, 8);
        let git: (&str, &[u8]) = ("git", &picture);
        let good = logo_record("git", "CC BY 3.0");
        let fails = |says: &str, records: &str, files: &[(&str, &[u8])], notices: &str| {
            let Err(e) = read_logos(records, files, notices) else {
                panic!("no error that says {says:?}");
            };
            assert!(e.0.contains("logo git: ") && e.0.contains(says), "{says:?}: {e}");
        };
        fails("no entry", "", &[git], "");
        fails("no git.png", &good, &[], "");
        fails("two entries", &(good.clone() + &good), &[git], "");
        fails("twice", &good, &[git, git], "");
        fails(
            "unknown field `colour`",
            &format!("{good}colour = \"red\"\n"),
            &[git],
            "",
        );
        fails(
            "missing field `author`",
            &good.replace("author = \"Ann\"\n", ""),
            &[git],
            "",
        );
        fails("author is empty", &good.replace("Ann", " "), &[git], "");
        fails("license is empty", &logo_record("git", ""), &[git], "");
        for (field, page) in [
            ("license_url", "license"),
            ("source", "source"),
            ("statement", "statement"),
        ] {
            let says = format!("{field} is not an https:// address");
            let address = format!("https://a.example/{page}");
            for bad in ["", "https://", "http://a.example/"] {
                fails(&says, &good.replace(&address, bad), &[git], "");
            }
        }
        let drawing: (&str, &[u8]) = ("git", b"<svg/>");
        fails("not an image", &good, &[drawing], "");
        for license in ["MIT", "ISC"] {
            for notices in ["", "== tmux\n\nText\n", "== git\n\n== tmux\n\nText\n"] {
                fails("NOTICES.txt", &logo_record("git", license), &[git], notices);
            }
        }
    }
}
