//! Every asset name is classified into OS, architecture, libc and file
//! format using common naming conventions (Rust target triples, `amd64`,
//! `arm64`, `darwin`, `win64`, ...). Selection is deterministic: it either
//! picks exactly one best asset or reports why it cannot. It never guesses
//! an architecture or OS that the asset name does not state.

use crate::manifest::{Manifest, Source};
use crate::platform::{Arch, Os, Platform};
use crate::wildcard;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub size: u64,
    /// `sha256:<hex>` as reported by GitHub for release assets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Zip,
    TarGz,
    TarXz,
    /// A bare executable.
    Binary,
    AppImage,
    Dmg,
    Pkg,
    Msi,
    /// A Windows `.exe` installer (setup program).
    Installer,
    Deb,
    Rpm,
}

impl Format {
    pub fn from_key(key: &str) -> Option<Format> {
        Some(match key {
            "zip" => Format::Zip,
            "tar.gz" | "tgz" | "tar-gz" => Format::TarGz,
            "tar.xz" | "txz" | "tar-xz" => Format::TarXz,
            "binary" => Format::Binary,
            "appimage" => Format::AppImage,
            "dmg" | "app" => Format::Dmg,
            "pkg" => Format::Pkg,
            "msi" => Format::Msi,
            "exe" | "installer" => Format::Installer,
            "deb" => Format::Deb,
            "rpm" => Format::Rpm,
            _ => return None,
        })
    }

    /// Format from a file name, or `None` for anything that is not an
    /// installable artifact (checksums, signatures, docs, unknown archives).
    pub fn detect(name: &str) -> Option<Format> {
        let n = name.to_lowercase();
        let ends = |s: &str| n.ends_with(s);
        if ends(".tar.gz") || ends(".tgz") {
            return Some(Format::TarGz);
        }
        if ends(".tar.xz") || ends(".txz") {
            return Some(Format::TarXz);
        }
        for (ext, f) in [
            (".zip", Format::Zip),
            (".appimage", Format::AppImage),
            (".dmg", Format::Dmg),
            (".pkg", Format::Pkg),
            (".msi", Format::Msi),
            (".deb", Format::Deb),
            (".rpm", Format::Rpm),
        ] {
            if ends(ext) {
                return Some(f);
            }
        }
        if ends(".exe") {
            let installer = tokens(&n).any(|t| matches!(t, "setup" | "installer" | "install"));
            return Some(if installer { Format::Installer } else { Format::Binary });
        }
        // No recognised extension: a bare binary if the part after the last
        // dot is clearly not an extension (`tool-1.2.3-x86_64-linux`).
        match n.rsplit_once('.') {
            None => Some(Format::Binary),
            Some((_, ext)) if ext.contains(['-', '_']) || ext.chars().all(|c| c.is_ascii_digit()) => {
                Some(Format::Binary)
            }
            Some(_) => None,
        }
    }

    pub fn os(self) -> Option<Os> {
        match self {
            Format::AppImage | Format::Deb | Format::Rpm => Some(Os::Linux),
            Format::Dmg | Format::Pkg => Some(Os::Macos),
            Format::Msi | Format::Installer => Some(Os::Windows),
            Format::Zip | Format::TarGz | Format::TarXz | Format::Binary => None,
        }
    }

    pub fn is_archive(self) -> bool {
        matches!(self, Format::Zip | Format::TarGz | Format::TarXz)
    }

    /// Rustyard can install, update and remove this format by itself.
    /// The rest are handed to the operating system's own installer.
    pub fn is_managed(self) -> bool {
        matches!(
            self,
            Format::Zip | Format::TarGz | Format::TarXz | Format::Binary | Format::AppImage | Format::Dmg
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Format::Zip => "ZIP archive",
            Format::TarGz => "tar.gz archive",
            Format::TarXz => "tar.xz archive",
            Format::Binary => "standalone executable",
            Format::AppImage => "AppImage",
            Format::Dmg => "disk image (DMG)",
            Format::Pkg => "macOS installer package",
            Format::Msi => "Windows Installer (MSI)",
            Format::Installer => "Windows setup program",
            Format::Deb => "Debian package",
            Format::Rpm => "RPM package",
        }
    }

    /// Preference among compatible assets: portable, fully managed formats
    /// first, then OS installers, then distro packages.
    fn preference(self) -> i32 {
        match self {
            Format::TarGz | Format::Zip => 30,
            // The same build is often published twice; gzip is faster to unpack.
            Format::TarXz => 29,
            Format::Binary => 25,
            Format::AppImage => 22,
            Format::Dmg => 18,
            Format::Msi => 10,
            Format::Installer | Format::Pkg => 8,
            Format::Deb | Format::Rpm => 6,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Libc {
    Gnu,
    Musl,
    Msvc,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Traits {
    pub os: Option<Os>,
    pub arch: Option<Arch>,
    pub universal: bool,
    pub libc: Option<Libc>,
    pub format: Option<Format>,
    /// Source code, debug symbols, checksums, signatures, metadata.
    pub excluded: bool,
}

fn tokens(n: &str) -> impl Iterator<Item = &str> {
    n.split(|c: char| !c.is_ascii_alphanumeric()).filter(|t| !t.is_empty())
}

/// `aarch64-linux-android` names Linux, but needs Android's libc. Only the
/// triple counts: a program about Android is still a Linux build.
fn is_android(lowercase_name: &str) -> bool {
    lowercase_name.contains("linux-android")
}

/// A build for an architecture Rustyard never runs on (`riscv64`, `ppc64le`,
/// `s390x`, ...). It has no architecture Rustyard knows, so under an
/// `asset_pattern` it would otherwise tie with the build for the platform.
fn is_unsupported_arch(lowercase_name: &str) -> bool {
    const PREFIXES: [&str; 7] = ["riscv", "ppc", "powerpc", "s390", "loongarch", "mips", "sparc"];
    tokens(lowercase_name).any(|t| PREFIXES.iter().any(|p| t.starts_with(p)))
}

/// Velopack's update feed (`RELEASES-<channel>`, `releases.<channel>.json`,
/// `assets.<channel>.json`) and update packages (`.nupkg`): the app's own
/// updater reads them, and none of them installs the app.
fn is_update_feed(lowercase_name: &str) -> bool {
    let n = lowercase_name;
    n == "releases"
        || n.starts_with("releases-")
        || n.ends_with(".nupkg")
        || ((n.starts_with("releases.") || n.starts_with("assets.")) && n.ends_with(".json"))
}

pub fn classify(name: &str) -> Traits {
    let n = name.to_lowercase();
    let toks: Vec<&str> = tokens(&n).collect();
    let has = |t: &str| toks.contains(&t);
    // `AppleSilicon` and `appleM1` are glued names, while `pineapple` is a
    // project name that happens to end in apple.
    let apple = toks.iter().any(|t| t.starts_with("apple"));
    let format = Format::detect(&n);

    let excluded = format.is_none()
        || is_update_feed(&n)
        || toks.iter().any(|t| {
            matches!(
                *t,
                "src"
                    | "source"
                    | "sources"
                    | "debug"
                    | "dbg"
                    | "debuginfo"
                    | "symbols"
                    | "dsym"
                    | "pdb"
                    | "checksums"
                    | "sha256sums"
                    | "sha512sums"
                    | "sbom"
                    | "provenance"
                    | "vendor"
            )
        });

    let os = if n.contains("windows")
        || ["win", "win32", "win64", "msvc", "mingw", "mingw32", "mingw64"]
            .iter()
            .any(|t| has(t))
    {
        Some(Os::Windows)
    } else if n.contains("darwin") || n.contains("macos") || apple || has("osx") || has("mac") {
        Some(Os::Macos)
    } else if is_android(&n) {
        None
    } else if n.contains("linux") {
        Some(Os::Linux)
    } else if format == Some(Format::Binary) && n.ends_with(".exe") {
        Some(Os::Windows)
    } else {
        format.and_then(Format::os)
    };

    let arch = if n.contains("x86_64")
        || n.contains("x86-64")
        || n.contains("amd64")
        || has("x64")
        || has("win64")
        || has("linux64")
        || has("intel")
    {
        Some(Arch::X86_64)
    } else if n.contains("aarch64") || n.contains("arm64") || has("armv8") || n.contains("apple-silicon") {
        Some(Arch::Aarch64)
    } else if n.contains("armv7") || n.contains("armv6") || n.contains("armhf") || n.contains("armel") || has("arm") {
        Some(Arch::Arm)
    } else if n.contains("i686")
        || n.contains("i586")
        || n.contains("i386")
        || has("x86")
        || has("386")
        || has("win32")
        || has("ia32")
        || has("linux32")
    {
        Some(Arch::X86)
    } else {
        None
    };

    let libc = if n.contains("musl") {
        Some(Libc::Musl)
    } else if n.contains("msvc") {
        Some(Libc::Msvc)
    } else if has("gnu") || n.contains("gnu") || n.contains("mingw") {
        Some(Libc::Gnu)
    } else {
        None
    };

    Traits {
        os,
        arch,
        universal: n.contains("universal"),
        libc,
        format,
        excluded,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution<'a> {
    Selected {
        asset: &'a Asset,
        format: Format,
        /// Runs through the OS's x86-64 emulation (Rosetta 2, Windows on ARM).
        emulated: bool,
    },
    /// Several assets fit equally well, or none states its architecture.
    /// A maintainer must add an `asset_pattern` to the manifest.
    Ambiguous(Vec<&'a Asset>),
    NoMatch(String),
}

/// Constraints a manifest can place on selection.
#[derive(Debug, Clone, Copy, Default)]
pub struct Filter<'a> {
    pub pattern: Option<&'a str>,
    pub format: Option<Format>,
    /// Architectures the maintainer states the pattern's assets are built
    /// for, when their names do not say. Empty: any architecture.
    pub arches: &'a [Arch],
    /// Allow `.deb` / `.rpm` (only when the host has dpkg / rpm).
    pub allow_deb: bool,
    pub allow_rpm: bool,
}

pub fn resolve<'a>(assets: &'a [Asset], platform: Platform, filter: Filter<'_>) -> Resolution<'a> {
    let arches = platform.runnable_arches();
    let mut scored: Vec<(i32, &Asset, Format, bool)> = Vec::new();
    let mut unstated: Vec<&Asset> = Vec::new();

    for asset in assets {
        if let Some(p) = filter.pattern
            && !wildcard::matches(p, &asset.name)
        {
            continue;
        }
        // A pattern wide enough to match it does not make it run here.
        let lower = asset.name.to_lowercase();
        if is_android(&lower) || is_unsupported_arch(&lower) {
            continue;
        }
        let t = classify(&asset.name);
        // A maintainer's pattern plus type settles the format (an `.exe`
        // that is really an installer, say).
        let format = match (filter.pattern, filter.format, t.format) {
            (Some(_), Some(f), _) => f,
            (_, _, Some(f)) => f,
            (_, _, None) => continue,
        };
        if t.excluded && filter.pattern.is_none() {
            continue;
        }
        if let Some(f) = filter.format {
            if f != format {
                continue;
            }
        } else if (format == Format::Deb && !filter.allow_deb) || (format == Format::Rpm && !filter.allow_rpm) {
            continue;
        }
        if format.os().is_some_and(|o| o != platform.os) {
            continue;
        }
        match t.os {
            Some(o) if o != platform.os => continue,
            // An explicit pattern is the maintainer stating compatibility.
            None if filter.pattern.is_none() => continue,
            _ => {}
        }

        let rank = |a: Arch| arches.iter().position(|&x| x == a);
        let arch_score = match t.arch {
            Some(a) => match rank(a) {
                Some(0) => Some((100, false)),
                Some(_) => Some((40, true)),
                None => continue,
            },
            None if t.universal && platform.os == Os::Macos => Some((100, false)),
            None if filter.pattern.is_some() && !filter.arches.is_empty() => {
                match filter.arches.iter().filter_map(|&a| rank(a)).min() {
                    Some(0) => Some((100, false)),
                    Some(_) => Some((40, true)),
                    None => continue,
                }
            }
            None if filter.pattern.is_some() => Some((100, false)),
            None => None,
        };
        let Some((arch_score, emulated)) = arch_score else {
            unstated.push(asset);
            continue;
        };
        let libc_score = match (platform.os, t.libc) {
            (Os::Linux, Some(Libc::Musl)) => 3,
            (Os::Linux, Some(Libc::Gnu)) => 2,
            (Os::Windows, Some(Libc::Msvc)) => 3,
            (Os::Windows, Some(Libc::Gnu)) => 1,
            _ => 2,
        };
        // Windows ships zip natively; prefer it over a same-build tarball.
        let native = i32::from(platform.os == Os::Windows && format == Format::Zip);
        scored.push((
            arch_score + format.preference() + native + libc_score,
            asset,
            format,
            emulated,
        ));
    }

    // Equal scores: the shortest name is the base variant (`deno` over
    // `denort`, `zellij` over `zellij-no-web`). Equal lengths stay ambiguous.
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(a.1.name.len().cmp(&b.1.name.len()))
            .then_with(|| a.1.name.cmp(&b.1.name))
    });
    match scored.as_slice() {
        [] if !unstated.is_empty() => Resolution::Ambiguous(unstated),
        [] => Resolution::NoMatch(format!("no release asset for {platform}")),
        [(s0, a0, ..), (s1, a1, ..), ..] if s0 == s1 && a0.name.len() == a1.name.len() => Resolution::Ambiguous(
            scored
                .iter()
                .filter(|c| c.0 == *s0 && c.1.name.len() == a0.name.len())
                .map(|c| c.1)
                .collect(),
        ),
        [(_, asset, format, emulated), ..] => Resolution::Selected {
            asset,
            format: *format,
            emulated: *emulated,
        },
    }
}

/// `name` without its archive or program extension (`.zip`, `.tar.gz`,
/// `.exe`, ...), or `None` if it has none.
fn stem(name: &str) -> Option<&str> {
    [
        ".tar.gz",
        ".tar.xz",
        ".tgz",
        ".txz",
        ".zip",
        ".exe",
        ".msi",
        ".dmg",
        ".pkg",
        ".deb",
        ".rpm",
        ".appimage",
    ]
    .iter()
    .find_map(|ext| name.strip_suffix(ext))
    .filter(|s| !s.is_empty())
}

/// Publisher checksum files that may cover `asset_name`, most specific first:
/// `<asset>.sha256`, then `<stem>.sha256` (named after the archive without
/// its extension), then files with sums for several assets. Another file's
/// own checksum (`<other asset>.sha256`) is never one of them.
pub fn checksum_candidates<'a>(assets: &'a [Asset], asset_name: &str) -> Vec<&'a Asset> {
    let lower = asset_name.to_lowercase();
    let own_stem = stem(&lower);
    let named = |n: &str, base: &str| n == format!("{base}.sha256") || n == format!("{base}.sha256sum");
    let names: Vec<String> = assets.iter().map(|a| a.name.to_lowercase()).collect();
    let for_one_file = |n: &str| {
        let Some(base) = n.strip_suffix(".sha256").or_else(|| n.strip_suffix(".sha256sum")) else {
            return false;
        };
        !matches!(classify(base).format, None | Some(Format::Binary))
            || names.iter().any(|a| a == base || stem(a) == Some(base))
    };
    let mut exact: Vec<&Asset> = Vec::new();
    let mut by_stem: Vec<&Asset> = Vec::new();
    let mut sums: Vec<&Asset> = Vec::new();
    for a in assets {
        let n = a.name.to_lowercase();
        if named(&n, &lower) {
            exact.push(a);
        } else if own_stem.is_some_and(|s| named(&n, s)) {
            by_stem.push(a);
        } else if (n.contains("sha256") || n.contains("checksums"))
            && !n.contains("sha512")
            && !n.ends_with(".sig")
            && !n.ends_with(".asc")
            && !n.ends_with(".minisig")
            && classify(&n).excluded
            && !for_one_file(&n)
        {
            sums.push(a);
        }
    }
    exact.extend(by_stem);
    exact.extend(sums);
    exact
}

/// Signature files published next to `asset_name` (reported, not verified).
pub fn signature_for<'a>(assets: &'a [Asset], asset_name: &str) -> Option<&'a Asset> {
    let lower = asset_name.to_lowercase();
    assets.iter().find(|a| {
        let n = a.name.to_lowercase();
        [".sig", ".asc", ".minisig", ".sigstore", ".sigstore.json", ".bundle"]
            .iter()
            .any(|ext| n == format!("{lower}{ext}"))
    })
}

/// Formats the website offers first on `os`, because they open with a double
/// click. Used by `download` in the rustyard-site tool.
pub fn site_formats(os: Os) -> &'static [Format] {
    match os {
        Os::Windows => &[Format::Installer, Format::Msi],
        Os::Macos => &[Format::Dmg, Format::Pkg],
        Os::Linux => &[Format::AppImage],
    }
}

/// Reduce a release's assets to those a client or the website can use: what
/// [`resolve`] picks, or finds ambiguous, on every target with every filter
/// they pass, plus the checksum and signature file each pick is checked with.
/// Selection on the result is the same as on the full list, because the
/// winner, its ties and the first checksum and signature file stay, in order.
/// The digests of checksum and signature files are dropped: nothing reads them.
/// An empty list would make clients ask the GitHub API for the release, so one
/// asset stays when nothing is selected.
pub fn prune(manifest: &Manifest, assets: &mut Vec<Asset>) {
    let mut picked: BTreeSet<&str> = BTreeSet::new();
    let mut side: BTreeSet<&str> = BTreeSet::new();
    for platform in Platform::TARGETS {
        let mut filters = Vec::new();
        match manifest.install.get(&platform.os).map(|o| (o, o.source())) {
            Some((o, Ok(Source::Release(format)))) => filters.push(Filter {
                pattern: o.asset_pattern.as_deref(),
                arches: &o.arches,
                format,
                ..Filter::default()
            }),
            // A fixed URL, a package manager or an invalid override: no asset.
            Some(_) => {}
            None => {
                filters.push(Filter::default());
                filters.extend(site_formats(platform.os).iter().map(|&f| Filter {
                    format: Some(f),
                    ..Filter::default()
                }));
            }
        }
        // Clients allow .deb and .rpm according to the tools the host has.
        let filters = filters.into_iter().flat_map(|f| {
            [(false, false), (true, false), (false, true), (true, true)].map(|(allow_deb, allow_rpm)| Filter {
                allow_deb,
                allow_rpm,
                ..f
            })
        });
        for filter in filters {
            match resolve(assets, platform, filter) {
                Resolution::Selected { asset, .. } => {
                    picked.insert(&asset.name);
                    if let Some(c) = checksum_candidates(assets, &asset.name).first() {
                        side.insert(&c.name);
                    }
                    if let Some(s) = signature_for(assets, &asset.name) {
                        side.insert(&s.name);
                    }
                }
                Resolution::Ambiguous(c) => picked.extend(c.iter().map(|a| a.name.as_str())),
                Resolution::NoMatch(_) => {}
            }
        }
    }
    if picked.is_empty() && side.is_empty() {
        assets.truncate(1);
        return;
    }
    let side: BTreeSet<String> = side.difference(&picked).map(|s| s.to_string()).collect();
    let picked: BTreeSet<String> = picked.into_iter().map(str::to_string).collect();
    assets.retain(|a| picked.contains(&a.name) || side.contains(&a.name));
    for a in assets.iter_mut().filter(|a| side.contains(&a.name)) {
        a.digest = None;
    }
}

/// Find the SHA-256 for `asset_name` in a checksum file's text. Accepts
/// `<hex>  <name>`, `<hex> *<name>`, `SHA256 (<name>) = <hex>` and a bare
/// `<hex>` (for single-file `.sha256` files).
pub fn parse_checksum(text: &str, asset_name: &str, single: bool) -> Option<String> {
    let is_hex = |s: &str| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit());
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("SHA256 (") {
            if let Some((name, hex)) = rest.split_once(") = ")
                && name == asset_name
                && is_hex(hex.trim())
            {
                return Some(hex.trim().to_lowercase());
            }
            continue;
        }
        let mut parts = line.split_whitespace();
        let (Some(first), second) = (parts.next(), parts.next()) else {
            continue;
        };
        if !is_hex(first) {
            continue;
        }
        match second {
            Some(name) => {
                let name = name.trim_start_matches('*');
                let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
                if base == asset_name {
                    return Some(first.to_lowercase());
                }
            }
            None if single => return Some(first.to_lowercase()),
            None => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assets(names: &[&str]) -> Vec<Asset> {
        names
            .iter()
            .map(|n| Asset {
                name: n.to_string(),
                url: format!("https://example.com/{n}"),
                size: 1,
                digest: None,
            })
            .collect()
    }

    fn pick(names: &[&str], os: Os, arch: Arch) -> Option<String> {
        let a = assets(names);
        match resolve(&a, Platform { os, arch }, Filter::default()) {
            Resolution::Selected { asset, .. } => Some(asset.name.clone()),
            _ => None,
        }
    }

    const SPEC: [&str; 3] = [
        "application-x86_64-pc-windows-msvc.zip",
        "application-aarch64-apple-darwin.tar.gz",
        "application-x86_64-unknown-linux-gnu.tar.gz",
    ];

    #[test]
    fn spec_example() {
        assert_eq!(pick(&SPEC, Os::Windows, Arch::X86_64).unwrap(), SPEC[0]);
        assert_eq!(pick(&SPEC, Os::Macos, Arch::Aarch64).unwrap(), SPEC[1]);
        assert_eq!(pick(&SPEC, Os::Linux, Arch::X86_64).unwrap(), SPEC[2]);
        // No Intel macOS or ARM Linux build: refuse rather than guess.
        assert_eq!(pick(&SPEC, Os::Macos, Arch::X86_64), None);
        assert_eq!(pick(&SPEC, Os::Linux, Arch::Aarch64), None);
    }

    #[test]
    fn apple_is_only_macos_as_its_own_token() {
        let names = [
            "pineapple-1.2.3-x86_64-unknown-linux-gnu.tar.gz",
            "pineapple-1.2.3-aarch64-apple-darwin.tar.gz",
            "pineapple-1.2.3-apple-silicon.tar.gz",
        ];
        assert_eq!(classify(names[0]).os, Some(Os::Linux));
        assert_eq!(classify(names[1]).os, Some(Os::Macos));
        assert_eq!(classify(names[2]).os, Some(Os::Macos));
        assert_eq!(pick(&names, Os::Linux, Arch::X86_64).unwrap(), names[0]);
    }

    #[test]
    fn apple_hyphen_underscore_and_glued_forms_are_macos() {
        for name in [
            "tool-1.0-apple-silicon.tar.gz",
            "tool-1.0-apple_silicon.tar.gz",
            "tool-1.0-AppleSilicon.tar.gz",
            "tool-1.0-applesilicon.tar.gz",
            "tool-1.0-appleM1.tar.gz",
            "tool-1.0-apple_m1.tar.gz",
        ] {
            assert_eq!(classify(name).os, Some(Os::Macos), "{name}");
        }
        for name in [
            "pineapple-1.0-x86_64-unknown-linux-gnu.tar.gz",
            "crabapple-1.0-x86_64-unknown-linux-gnu.tar.gz",
            "pineapple_silicon-1.0-x86_64-unknown-linux-gnu.tar.gz",
        ] {
            assert_eq!(classify(name).os, Some(Os::Linux), "{name}");
        }
    }

    #[test]
    fn ripgrep_style_release() {
        let names = [
            "ripgrep-14.1.1-aarch64-apple-darwin.tar.gz",
            "ripgrep-14.1.1-aarch64-apple-darwin.tar.gz.sha256",
            "ripgrep-14.1.1-x86_64-apple-darwin.tar.gz",
            "ripgrep-14.1.1-x86_64-pc-windows-gnu.zip",
            "ripgrep-14.1.1-x86_64-pc-windows-msvc.zip",
            "ripgrep-14.1.1-x86_64-pc-windows-msvc.zip.sha256",
            "ripgrep-14.1.1-i686-pc-windows-msvc.zip",
            "ripgrep-14.1.1-x86_64-unknown-linux-musl.tar.gz",
            "ripgrep-14.1.1-aarch64-unknown-linux-gnu.tar.gz",
            "ripgrep-14.1.1-armv7-unknown-linux-gnueabihf.tar.gz",
            "ripgrep_14.1.1-1_amd64.deb",
            "ripgrep-14.1.1.tar.gz",
        ];
        assert_eq!(
            pick(&names, Os::Windows, Arch::X86_64).unwrap(),
            "ripgrep-14.1.1-x86_64-pc-windows-msvc.zip"
        );
        assert_eq!(
            pick(&names, Os::Linux, Arch::X86_64).unwrap(),
            "ripgrep-14.1.1-x86_64-unknown-linux-musl.tar.gz"
        );
        assert_eq!(
            pick(&names, Os::Linux, Arch::Aarch64).unwrap(),
            "ripgrep-14.1.1-aarch64-unknown-linux-gnu.tar.gz"
        );
        assert_eq!(
            pick(&names, Os::Macos, Arch::X86_64).unwrap(),
            "ripgrep-14.1.1-x86_64-apple-darwin.tar.gz"
        );
        // Windows on ARM falls back to x86-64 emulation.
        let a = assets(&names);
        match resolve(
            &a,
            Platform {
                os: Os::Windows,
                arch: Arch::Aarch64,
            },
            Filter::default(),
        ) {
            Resolution::Selected { asset, emulated, .. } => {
                assert!(emulated);
                assert_eq!(asset.name, "ripgrep-14.1.1-x86_64-pc-windows-msvc.zip");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn aliases_and_formats() {
        let names = [
            "tool-linux-amd64.AppImage",
            "tool-macos-arm64.dmg",
            "tool-windows-x64-setup.exe",
            "tool-macos-universal.zip",
        ];
        assert_eq!(
            pick(&names, Os::Linux, Arch::X86_64).unwrap(),
            "tool-linux-amd64.AppImage"
        );
        assert_eq!(
            pick(&names, Os::Windows, Arch::X86_64).unwrap(),
            "tool-windows-x64-setup.exe"
        );
        // A universal build is native on both; the portable zip beats the dmg.
        assert_eq!(
            pick(&names, Os::Macos, Arch::Aarch64).unwrap(),
            "tool-macos-universal.zip"
        );
        assert_eq!(
            pick(&names, Os::Macos, Arch::X86_64).unwrap(),
            "tool-macos-universal.zip"
        );
    }

    #[test]
    fn excludes_non_installables() {
        for n in [
            "app-1.0-x86_64-linux.tar.gz.sha256",
            "app-1.0-x86_64-linux.tar.gz.sig",
            "app-x86_64-pc-windows-msvc.pdb",
            "app-debug-x86_64-linux.tar.gz",
            "app-src.tar.gz",
            "checksums.txt",
            "app.vsix",
        ] {
            assert!(classify(n).excluded, "{n} should be excluded");
        }
    }

    #[test]
    fn velopack_update_feed_is_never_installed() {
        let names = [
            "assets.linux-aarch64.json",
            "assets.linux-x86_64.json",
            "assets.macos-arm64.json",
            "assets.macos-x86_64.json",
            "assets.windows-arm64.json",
            "assets.windows-x86_64.json",
            "hyperbox-0.1.69-aarch64.tar.gz",
            "Hyperbox-0.1.69-linux-aarch64-delta.nupkg",
            "Hyperbox-0.1.69-linux-aarch64-full.nupkg",
            "Hyperbox-0.1.69-linux-aarch64.AppImage",
            "Hyperbox-0.1.69-linux-x86_64-delta.nupkg",
            "Hyperbox-0.1.69-linux-x86_64-full.nupkg",
            "Hyperbox-0.1.69-linux-x86_64.AppImage",
            "Hyperbox-0.1.69-macos-arm64-delta.nupkg",
            "Hyperbox-0.1.69-macos-arm64-full.nupkg",
            "Hyperbox-0.1.69-macos-arm64.dmg",
            "Hyperbox-0.1.69-macos-x86_64-delta.nupkg",
            "Hyperbox-0.1.69-macos-x86_64-full.nupkg",
            "Hyperbox-0.1.69-macos-x86_64.dmg",
            "Hyperbox-0.1.69-windows-arm64-delta.nupkg",
            "Hyperbox-0.1.69-windows-arm64-full.nupkg",
            "Hyperbox-0.1.69-windows-arm64-Portable.zip",
            "Hyperbox-0.1.69-windows-arm64-Setup.exe",
            "Hyperbox-0.1.69-windows-x86_64-delta.nupkg",
            "Hyperbox-0.1.69-windows-x86_64-full.nupkg",
            "Hyperbox-0.1.69-windows-x86_64-Portable.zip",
            "Hyperbox-0.1.69-windows-x86_64-Setup.exe",
            "hyperbox-0.1.69-x86_64.tar.gz",
            "install.ps1",
            "install.sh",
            "RELEASES-linux-aarch64",
            "RELEASES-linux-x86_64",
            "RELEASES-macos-arm64",
            "RELEASES-macos-x86_64",
            "RELEASES-windows-arm64",
            "RELEASES-windows-x86_64",
            "releases.linux-aarch64.json",
            "releases.linux-x86_64.json",
            "releases.macos-arm64.json",
            "releases.macos-x86_64.json",
            "releases.windows-arm64.json",
            "releases.windows-x86_64.json",
            "SHA256SUMS",
        ];
        for (os, arch, expected) in [
            (Os::Macos, Arch::Aarch64, "Hyperbox-0.1.69-macos-arm64.dmg"),
            (Os::Macos, Arch::X86_64, "Hyperbox-0.1.69-macos-x86_64.dmg"),
            (Os::Linux, Arch::Aarch64, "Hyperbox-0.1.69-linux-aarch64.AppImage"),
            (Os::Linux, Arch::X86_64, "Hyperbox-0.1.69-linux-x86_64.AppImage"),
            (Os::Windows, Arch::Aarch64, "Hyperbox-0.1.69-windows-arm64-Portable.zip"),
            (Os::Windows, Arch::X86_64, "Hyperbox-0.1.69-windows-x86_64-Portable.zip"),
        ] {
            assert_eq!(pick(&names, os, arch).as_deref(), Some(expected), "{os:?} {arch:?}");
        }
        for n in names.iter().filter(|n| {
            let n = n.to_lowercase();
            n.starts_with("releases") || n.starts_with("assets.") || n.ends_with(".nupkg")
        }) {
            assert!(classify(n).excluded, "{n} should be excluded");
        }
    }

    #[test]
    fn unsupported_architectures_are_skipped() {
        for n in [
            "app-1.0-linux-riscv64.tar.gz",
            "app-riscv64gc-unknown-linux-gnu.tar.gz",
            "app-1.0-linux-ppc64le.tar.gz",
            "app_1.0_s390x.deb",
            "app-loongarch64-unknown-linux-gnu.tar.gz",
        ] {
            assert!(is_unsupported_arch(n), "{n} names an unsupported architecture");
        }
        assert!(!is_unsupported_arch("app-1.0-linux-aarch64.tar.gz"));
        // A pattern that matches every Linux build still picks the right one.
        let a = assets(&[
            "app-0.21.1-linux-aarch64.tar.gz",
            "app-0.21.1-linux-riscv64.tar.gz",
            "app-0.21.1-linux-x86_64.tar.gz",
        ]);
        let f = Filter {
            pattern: Some("app-*-linux-*.tar.gz"),
            ..Filter::default()
        };
        for (arch, want) in [
            (Arch::Aarch64, "app-0.21.1-linux-aarch64.tar.gz"),
            (Arch::X86_64, "app-0.21.1-linux-x86_64.tar.gz"),
        ] {
            match resolve(&a, Platform { os: Os::Linux, arch }, f) {
                Resolution::Selected { asset, .. } => assert_eq!(asset.name, want),
                r => panic!("{r:?}"),
            }
        }
    }

    #[test]
    fn unstated_arch_is_ambiguous_not_guessed() {
        let a = assets(&["tool-linux.tar.gz", "tool-windows.zip"]);
        let p = Platform {
            os: Os::Linux,
            arch: Arch::X86_64,
        };
        assert!(matches!(resolve(&a, p, Filter::default()), Resolution::Ambiguous(_)));
        // A maintainer pattern settles it.
        let f = Filter {
            pattern: Some("*linux*"),
            ..Filter::default()
        };
        assert!(matches!(resolve(&a, p, f), Resolution::Selected { .. }));
    }

    #[test]
    fn same_build_in_two_archive_formats_is_not_ambiguous() {
        let pick = |names: &[&str], os| {
            let a = assets(names);
            match resolve(&a, Platform { os, arch: Arch::X86_64 }, Filter::default()) {
                Resolution::Selected { asset, .. } => asset.name.clone(),
                r => panic!("{r:?}"),
            }
        };
        assert_eq!(
            pick(
                &[
                    "t-x86_64-unknown-linux-musl.tar.xz",
                    "t-x86_64-unknown-linux-musl.tar.gz"
                ],
                Os::Linux
            ),
            "t-x86_64-unknown-linux-musl.tar.gz"
        );
        assert_eq!(
            pick(&["t.x86_64-windows.tgz", "t.x86_64-windows.zip"], Os::Windows),
            "t.x86_64-windows.zip"
        );
    }

    #[test]
    fn equal_candidates_are_ambiguous() {
        let a = assets(&[
            "cli-x86_64-unknown-linux-musl.tar.gz",
            "gui-x86_64-unknown-linux-musl.tar.gz",
        ]);
        let p = Platform {
            os: Os::Linux,
            arch: Arch::X86_64,
        };
        assert!(matches!(resolve(&a, p, Filter::default()), Resolution::Ambiguous(v) if v.len() == 2));
    }

    #[test]
    fn base_variant_wins_ties() {
        let names = [
            "libdenort-x86_64-pc-windows-msvc.zip",
            "deno-x86_64-pc-windows-msvc.zip",
            "denort-x86_64-pc-windows-msvc.zip",
        ];
        assert_eq!(
            pick(&names, Os::Windows, Arch::X86_64).unwrap(),
            "deno-x86_64-pc-windows-msvc.zip"
        );
    }

    #[test]
    fn android_builds_are_not_linux() {
        // navi v2.24.0: the Android triple is shorter than the GNU one.
        let names = [
            "navi-v2.24.0-aarch64-linux-android.tar.gz",
            "navi-v2.24.0-aarch64-unknown-linux-gnu.tar.gz",
            "navi-v2.24.0-armv7-linux-androideabi.tar.gz",
            "navi-v2.24.0-x86_64-unknown-linux-musl.tar.gz",
        ];
        assert_eq!(
            pick(&names, Os::Linux, Arch::Aarch64).unwrap(),
            "navi-v2.24.0-aarch64-unknown-linux-gnu.tar.gz"
        );
        assert_eq!(
            pick(&["t-aarch64-linux-android.tar.gz"], Os::Linux, Arch::Aarch64),
            None
        );
        // A program about Android is still a Linux build.
        let flasher = "android-flasher-x86_64-unknown-linux-gnu.tar.gz";
        assert_eq!(pick(&[flasher], Os::Linux, Arch::X86_64).unwrap(), flasher);
    }

    #[test]
    fn patterns_do_not_pick_android_builds() {
        let a = assets(&["t-aarch64-linux-android.tar.gz", "t-aarch64-unknown-linux-gnu.tar.gz"]);
        let filter = Filter {
            pattern: Some("t-*"),
            ..Filter::default()
        };
        let pick = |os| match resolve(
            &a,
            Platform {
                os,
                arch: Arch::Aarch64,
            },
            filter,
        ) {
            Resolution::Selected { asset, .. } => Some(asset.name.as_str()),
            _ => None,
        };
        assert_eq!(pick(Os::Linux), Some("t-aarch64-unknown-linux-gnu.tar.gz"));
        assert_eq!(pick(Os::Macos), None);
        assert_eq!(pick(Os::Windows), None);
    }

    #[test]
    fn stated_arches_for_unlabelled_assets() {
        let a = assets(&["Tool-Ubuntu20.04.AppImage"]);
        let arches = [Arch::X86_64];
        let f = Filter {
            pattern: Some("*.AppImage"),
            arches: &arches,
            ..Filter::default()
        };
        let x64 = Platform {
            os: Os::Linux,
            arch: Arch::X86_64,
        };
        let arm = Platform {
            os: Os::Linux,
            arch: Arch::Aarch64,
        };
        assert!(matches!(resolve(&a, x64, f), Resolution::Selected { .. }));
        assert!(matches!(resolve(&a, arm, f), Resolution::NoMatch(_)));
    }

    #[test]
    fn distro_packages_need_permission() {
        let a = assets(&["tool_1.0_amd64.deb", "tool-1.0.x86_64.rpm"]);
        let p = Platform {
            os: Os::Linux,
            arch: Arch::X86_64,
        };
        assert!(matches!(resolve(&a, p, Filter::default()), Resolution::NoMatch(_)));
        let f = Filter {
            allow_deb: true,
            ..Filter::default()
        };
        assert!(matches!(
            resolve(&a, p, f),
            Resolution::Selected {
                format: Format::Deb,
                ..
            }
        ));
    }

    #[test]
    fn checksums() {
        let text = "abc\n0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  dir/app.zip\n";
        assert_eq!(
            parse_checksum(text, "app.zip", false).unwrap(),
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        );
        assert_eq!(parse_checksum(text, "other.zip", false), None);
        let bsd = "SHA256 (app.zip) = 0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF";
        assert!(parse_checksum(bsd, "app.zip", false).is_some());
        let single = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n";
        assert!(parse_checksum(single, "app.zip", true).is_some());
        let a = assets(&["app.zip", "app.zip.sha256", "SHA256SUMS", "app.zip.sig"]);
        let c = checksum_candidates(&a, "app.zip");
        assert_eq!(
            c.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
            ["app.zip.sha256", "SHA256SUMS"]
        );
        assert_eq!(signature_for(&a, "app.zip").unwrap().name, "app.zip.sig");
    }

    #[test]
    fn another_files_checksum_does_not_cover_this_one() {
        let names = |c: Vec<&Asset>| c.iter().map(|a| a.name.clone()).collect::<Vec<_>>();
        let a = assets(&[
            "tool-x86_64-unknown-linux-gnu.tar.gz",
            "tool-x86_64-unknown-linux-gnu.tar.gz.sha256",
            "tool-x86_64-pc-windows-msvc.zip",
            "tool-aarch64-apple-darwin.tar.gz",
            "tool-aarch64-apple-darwin.sha256",
            "tool-docs.tar.gz.sha256",
        ]);
        assert!(checksum_candidates(&a, "tool-x86_64-pc-windows-msvc.zip").is_empty());
        assert_eq!(
            names(checksum_candidates(&a, "tool-x86_64-unknown-linux-gnu.tar.gz")),
            ["tool-x86_64-unknown-linux-gnu.tar.gz.sha256"]
        );
        let a = assets(&[
            "tool-linux.tar.gz",
            "tool-linux.tar.gz.sha256",
            "tool-windows.zip",
            "tool-1.0-checksums.sha256",
            "sha256sums.txt",
        ]);
        assert_eq!(
            names(checksum_candidates(&a, "tool-windows.zip")),
            ["tool-1.0-checksums.sha256", "sha256sums.txt"]
        );
    }

    /// Release assets from registry/index.json that name the checksum file
    /// after the archive without its extension.
    #[test]
    fn checksum_named_after_stem() {
        let first = |names: &[&str], asset: &str| {
            let a = assets(names);
            checksum_candidates(&a, asset).first().map(|c| c.name.clone())
        };
        let brush = [
            "brush-aarch64-apple-darwin.sha256",
            "brush-docs.tar.gz.sha256",
            "brush-x86_64-pc-windows-msvc.zip",
            "brush-x86_64-pc-windows-msvc.sha256",
            "brush-x86_64-unknown-linux-gnu.tar.gz",
            "brush-x86_64-unknown-linux-gnu.sha256",
        ];
        assert_eq!(
            first(&brush, "brush-x86_64-pc-windows-msvc.zip").unwrap(),
            "brush-x86_64-pc-windows-msvc.sha256"
        );
        assert_eq!(
            first(&brush, "brush-x86_64-unknown-linux-gnu.tar.gz").unwrap(),
            "brush-x86_64-unknown-linux-gnu.sha256"
        );
        let kdash = [
            "kdash-windows-aarch64.sha256",
            "kdash-windows.sha256",
            "kdash-windows.tar.gz",
        ];
        assert_eq!(first(&kdash, "kdash-windows.tar.gz").unwrap(), "kdash-windows.sha256");
        let ncspot = [
            "ncspot-v1.5.1-linux-x86_64.sha256",
            "ncspot-v1.5.1-windows-x86_64.sha256",
            "ncspot-v1.5.1-windows-x86_64.zip",
        ];
        assert_eq!(
            first(&ncspot, "ncspot-v1.5.1-windows-x86_64.zip").unwrap(),
            "ncspot-v1.5.1-windows-x86_64.sha256"
        );
        let zellij = [
            "zellij-aarch64-apple-darwin.sha256sum",
            "zellij-no-web-x86_64-pc-windows-msvc.sha256sum",
            "zellij-x86_64-pc-windows-msvc.sha256sum",
            "zellij-x86_64-pc-windows-msvc.zip",
        ];
        assert_eq!(
            first(&zellij, "zellij-x86_64-pc-windows-msvc.zip").unwrap(),
            "zellij-x86_64-pc-windows-msvc.sha256sum"
        );
        // `<asset>.sha256` still wins over the stem.
        assert_eq!(
            first(&["t.zip", "t.sha256", "t.zip.sha256"], "t.zip").unwrap(),
            "t.zip.sha256"
        );
        // A stem file holds sums for other files too: only a line that names
        // the asset counts (zellij's names target/release/zellij.exe).
        let text = format!("{}  target/release/zellij.exe\n", "a".repeat(64));
        assert_eq!(parse_checksum(&text, "zellij-x86_64-pc-windows-msvc.zip", false), None);
    }
}
