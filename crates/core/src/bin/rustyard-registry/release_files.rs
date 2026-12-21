//! The release files each platform installs, and those the index keeps.

use rustyard_core::assets::{self, Filter, Resolution};
use rustyard_core::github;
use rustyard_core::manifest::{Manifest, Source};
use rustyard_core::pkgmgr::Manager;
use rustyard_core::platform::{Os, Platform};

/// The files of `release` that the index keeps, the systems they install on,
/// and one line per target for the log.
pub(super) struct Files {
    pub(super) assets: Vec<assets::Asset>,
    pub(super) platforms: Vec<Os>,
    pub(super) lines: Vec<String>,
}

/// The `.deb` or `.rpm` a Linux client with dpkg or rpm installs when the
/// release has no portable build for `target`.
fn distro_package(assets: &[assets::Asset], target: Platform, filter: Filter) -> Option<String> {
    [(true, false, "Debian, Ubuntu"), (false, true, "Fedora, openSUSE")]
        .into_iter()
        .filter_map(|(allow_deb, allow_rpm, distros)| {
            let filter = Filter {
                allow_deb,
                allow_rpm,
                ..filter
            };
            match assets::resolve(assets, target, filter) {
                Resolution::Selected { asset, emulated, .. } => Some(format!(
                    "{} ({distros}){}",
                    asset.name,
                    if emulated { " (emulated)" } else { "" }
                )),
                _ => None,
            }
        })
        .reduce(|a, b| format!("{a}, {b}"))
}

pub(super) fn files(m: &Manifest, release: Option<&github::Release>) -> Result<Files, String> {
    let mut lines = Vec::new();
    let all_assets = release.map(|r| r.assets()).unwrap_or_default();

    let mut assets_kept: Vec<_> = all_assets
        .iter()
        .filter(|a| {
            let t = assets::classify(&a.name);
            !t.excluded && t.os.is_some()
        })
        .cloned()
        .collect();
    let mut extra = Vec::new();
    for a in &assets_kept {
        for c in assets::checksum_candidates(&all_assets, &a.name) {
            extra.push(c.clone());
        }
        if let Some(s) = assets::signature_for(&all_assets, &a.name) {
            extra.push(s.clone());
        }
    }
    for e in extra {
        if !assets_kept.contains(&e) {
            assets_kept.push(e);
        }
    }
    // Explicit patterns may select assets that automatic matching excluded.
    for o in m.install.values() {
        if let Some(p) = &o.asset_pattern {
            for a in &all_assets {
                if rustyard_core::wildcard::matches(p, &a.name) && !assets_kept.contains(a) {
                    assets_kept.push(a.clone());
                }
            }
        }
    }

    let mut platforms = Vec::new();
    for os in Os::ALL {
        let mut ok = false;
        for target in Platform::TARGETS.iter().filter(|p| p.os == os) {
            let line = match m.install.get(&os).map(|o| (o, o.source())) {
                Some((_, Ok(Source::Package(mgr)))) => {
                    ok = true;
                    format!("{target}: {}", mgr.label())
                }
                Some((_, Ok(Source::Url(_)))) => {
                    ok = true;
                    format!("{target}: fixed URL")
                }
                other => {
                    let filter = match other {
                        Some((o, Ok(Source::Release(format)))) => Filter {
                            pattern: o.asset_pattern.as_deref(),
                            arches: &o.arches,
                            format,
                            allow_deb: true,
                            allow_rpm: false,
                        },
                        _ => Filter::default(),
                    };
                    match assets::resolve(&assets_kept, *target, filter) {
                        Resolution::Selected { asset, emulated, .. } => {
                            ok = true;
                            format!("{target}: {}{}", asset.name, if emulated { " (emulated)" } else { "" })
                        }
                        Resolution::Ambiguous(c) => {
                            return Err(format!(
                                "{}: ambiguous on {target}: {} — add an asset_pattern under [install.{}]",
                                m.id,
                                c.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "),
                                os.key()
                            ));
                        }
                        Resolution::NoMatch(_) => match distro_package(&assets_kept, *target, filter) {
                            Some(line) => {
                                ok = true;
                                format!("{target}: {line}")
                            }
                            None => format!("{target}: no release asset"),
                        },
                    }
                }
            };
            lines.push(line);
        }
        let via_package = m
            .packages
            .keys()
            .filter_map(|k| Manager::from_key(k))
            .any(|mgr| mgr.available_on(os) && !matches!(mgr, Manager::Cargo | Manager::CargoBinstall));
        if ok || via_package {
            platforms.push(os);
        }
    }

    Ok(Files {
        assets: assets_kept,
        platforms,
        lines,
    })
}

/// The filter `files` and clients use for `os`; `None` when the platform
/// installs from a package manager or a fixed URL.
fn release_filter(m: &Manifest, os: Os, allow_deb: bool, allow_rpm: bool) -> Option<Filter<'_>> {
    let o = m.install.get(&os);
    let format = match o.map(|o| o.source()) {
        Some(Ok(Source::Package(_) | Source::Url(_))) => return None,
        Some(Ok(Source::Release(format))) => format,
        _ => None,
    };
    Some(Filter {
        pattern: o.and_then(|o| o.asset_pattern.as_deref()),
        arches: o.map_or(&[], |o| o.arches.as_slice()),
        format,
        allow_deb,
        allow_rpm,
    })
}

/// The release files a client may install: the one each platform picks,
/// with and without dpkg and rpm on the system.
pub(super) fn offered_files(m: &Manifest, assets: &[assets::Asset]) -> Vec<assets::Asset> {
    let mut offered: Vec<assets::Asset> = Vec::new();
    for target in Platform::TARGETS {
        for (deb, rpm) in [(false, false), (true, false), (false, true), (true, true)] {
            let Some(filter) = release_filter(m, target.os, deb, rpm) else {
                continue;
            };
            if let Resolution::Selected { asset, .. } = assets::resolve(assets, target, filter)
                && !offered.contains(asset)
            {
                offered.push(asset.clone());
            }
        }
    }
    offered
}

/// The release file Linux x86-64 installs: a plain build before a .deb or .rpm.
pub(super) fn linux_file(m: &Manifest, assets: &[assets::Asset]) -> Option<assets::Asset> {
    let target = Platform::TARGETS
        .into_iter()
        .find(|p| p.os == Os::Linux && p.arch == rustyard_core::platform::Arch::X86_64)?;
    [(false, false), (true, false), (false, true)]
        .into_iter()
        .find_map(
            |(deb, rpm)| match assets::resolve(assets, target, release_filter(m, Os::Linux, deb, rpm)?) {
                Resolution::Selected { asset, .. } => Some(asset.clone()),
                _ => None,
            },
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{OLD, TAR, new_project};
    use rustyard_core::registry::{Index, bundled};

    #[test]
    fn linux_counts_when_its_only_builds_are_deb_and_rpm() {
        let names = [
            "pay-respects-0.9.0-x86_64-pc-windows-msvc.zip",
            "pay-respects-0.9.0-x86_64-apple-darwin.tar.zst",
            "pay-respects-0.9.0-x86_64-unknown-linux-musl.tar.zst",
            "pay-respects_0.9.0-1_amd64.deb",
            "pay-respects_0.9.0-1_arm64.deb",
            "pay-respects-0.9.0-1.x86_64.rpm",
            "pay-respects-0.9.0-1.aarch64.rpm",
        ];
        let release = github::Release {
            tag_name: "v0.9.0".into(),
            published_at: Some(OLD.into()),
            draft: false,
            prerelease: false,
            assets: names
                .iter()
                .map(|n| github::ReleaseAsset {
                    name: (*n).into(),
                    browser_download_url: format!("https://example.com/{n}"),
                    size: 1,
                    digest: None,
                    uploader: None,
                })
                .collect(),
        };
        let m = Manifest::parse(
            "name = \"pay-respects\"\nrepository = \"https://github.com/iffse/pay-respects\"\ncategory = \"terminal\"\n",
            "pay-respects",
        )
        .unwrap();
        let found = files(&m, Some(&release)).unwrap();
        assert_eq!(found.platforms, [Os::Windows, Os::Linux]);
        assert!(found.lines.contains(
            &"Linux x86-64: pay-respects_0.9.0-1_amd64.deb (Debian, Ubuntu), pay-respects-0.9.0-1.x86_64.rpm (Fedora, openSUSE)"
                .to_string()
        ));
    }

    fn offered(names: &[&str]) -> Vec<String> {
        let a = new_project(names);
        let mut offered: Vec<String> = offered_files(&a.manifest, &a.meta.assets)
            .into_iter()
            .map(|f| f.name)
            .collect();
        offered.sort();
        offered
    }

    #[test]
    fn only_files_a_platform_installs_are_offered() {
        let names = [
            TAR,
            "tool_0.1.0_amd64.deb",
            "tool-0.1.0-1.x86_64.rpm",
            "tool-x86_64-pc-windows-msvc.zip",
            "tool-x86_64-pc-windows-msvc.zip.sha256",
            "tool-x86_64-unknown-freebsd.tar.gz",
        ];
        assert_eq!(offered(&names), ["tool-x86_64-pc-windows-msvc.zip", TAR]);
        assert_eq!(
            offered(&names[1..3]),
            ["tool-0.1.0-1.x86_64.rpm", "tool_0.1.0_amd64.deb"]
        );
    }

    /// The index's size in bytes, raw and compressed with gzip -9.
    fn sizes(index: &Index) -> (usize, usize) {
        use std::io::Write;
        let json = serde_json::to_string(index).unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(json.as_bytes()).unwrap();
        (json.len(), gz.finish().unwrap().len())
    }

    #[test]
    fn pruned_assets_install_the_same_files() {
        use rustyard_core::config::Config;
        use rustyard_core::install::{Host, plan};
        let full = Index::parse(bundled().as_bytes()).unwrap();
        let mut pruned = full.clone();
        for a in &mut pruned.apps {
            assets::prune(&a.manifest, &mut a.meta.assets);
        }
        let config = Config {
            use_package_managers: false,
            ..Config::default()
        };
        for (before, after) in full.apps.iter().zip(&pruned.apps) {
            let id = before.id();
            // An empty list sends clients to the GitHub API.
            assert_eq!(after.meta.assets.is_empty(), before.meta.assets.is_empty(), "{id}");
            if before.meta.latest_version.is_none() || before.meta.assets.is_empty() {
                continue;
            }
            for platform in Platform::TARGETS {
                for (dpkg, rpm) in [(false, false), (true, false), (false, true), (true, true)] {
                    let mut host = Host::with_managers(platform, Vec::new());
                    (host.dpkg, host.rpm) = (dpkg, rpm);
                    let run = |app| plan(app, &host, &config, &full.blocked).map_err(|e| e.to_string());
                    assert_eq!(run(after), run(before), "{id} on {platform}, dpkg {dpkg}, rpm {rpm}");
                }
            }
        }
        let (raw, gz) = sizes(&full);
        let (pruned_raw, pruned_gz) = sizes(&pruned);
        let count = |i: &Index| i.apps.iter().map(|a| a.meta.assets.len()).sum::<usize>();
        println!(
            "assets {} -> {}, index {raw} -> {pruned_raw} bytes, gzip -9 {gz} -> {pruned_gz} bytes",
            count(&full),
            count(&pruned)
        );
        assert!(pruned_raw * 10 < raw * 6, "{raw} -> {pruned_raw}");
    }
}
