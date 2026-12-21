//! An application's download buttons, and the files Rustyard installs on each
//! computer with the checks behind them.

use crate::layout::pixel;
use crate::rustyard::{REPO, TO_REPO};
use crate::text::esc;
use rustyard_core::assets::{self, Filter, Resolution};
use rustyard_core::config::Config;
use rustyard_core::install::{self, Action, Host, Plan};
use rustyard_core::manifest::{Kind, Source};
use rustyard_core::pkgmgr::Manager;
use rustyard_core::platform::{Arch, Os, Platform};
use rustyard_core::receipts::Verification;
use rustyard_core::registry::{App, Index};
use rustyard_core::version;
use std::fmt::Write;

/// The file to hand someone on `platform`: something that opens with a
/// double click if the project publishes it, else what Rustyard would pick.
pub(super) fn download(app: &App, platform: Platform) -> Option<String> {
    let files = &app.meta.assets;
    let pick = |filter: Filter<'_>| match assets::resolve(files, platform, filter) {
        Resolution::Selected { asset, .. } => Some(asset.url.clone()),
        _ => None,
    };
    if let Some(o) = app.manifest.install.get(&platform.os) {
        return match o.source().ok()? {
            Source::Release(format) => pick(Filter {
                pattern: o.asset_pattern.as_deref(),
                arches: &o.arches,
                format,
                ..Filter::default()
            }),
            Source::Url(_) => o.url.clone(),
            Source::Package(_) => None,
        };
    }
    // `assets::prune` keeps what these queries pick in the index.
    assets::site_formats(platform.os)
        .iter()
        .find_map(|f| {
            pick(Filter {
                format: Some(*f),
                ..Filter::default()
            })
        })
        .or_else(|| pick(Filter::default()))
}

/// What the other computers of a system are called, for the small links.
pub(super) fn system_name(p: Platform) -> &'static str {
    match (p.os, p.arch) {
        (Os::Windows, Arch::Aarch64) => "Windows on ARM",
        (Os::Windows, _) => "Windows",
        (Os::Macos, Arch::Aarch64) => "Mac",
        (Os::Macos, _) => "older Mac (Intel)",
        (Os::Linux, Arch::Aarch64) => "Linux on ARM",
        (Os::Linux, _) => "Linux",
    }
}

/// Download buttons. crates/site-web keeps the visitor's own as the one big button
/// and makes the rest small links; without it they are all buttons.
pub(super) fn download_buttons(found: &[(Platform, String)]) -> String {
    let mut out = String::from("<div class=\"downloads\">\n");
    for (p, url) in found {
        let _ = writeln!(
            out,
            r#"<a class="button" data-os="{}" data-arch="{}" href="{}">Download for {}</a>"#,
            p.os.key(),
            if p.arch == Arch::Aarch64 { "arm" } else { "x86" },
            esc(url),
            system_name(*p)
        );
    }
    out.push_str("</div>\n");
    out
}

pub(super) fn buttons(app: &App) -> String {
    let m = &app.manifest;
    let home = app
        .meta
        .homepage
        .as_deref()
        .filter(|h| h.starts_with("https://"))
        .unwrap_or(&m.repository);
    let visit = format!(r#"<a class="button" href="{}">Go to website</a>"#, esc(home));
    if m.kind != Kind::Application {
        return format!(
            "<div class=\"downloads\">{visit}</div>\n<p class=\"hint\">This is for programmers building their own apps.</p>\n"
        );
    }
    let found: Vec<(Platform, String)> = Platform::TARGETS
        .into_iter()
        .filter_map(|p| Some((p, download(app, p).filter(|u| u.starts_with("https://"))?)))
        .collect();
    if found.is_empty() {
        return format!("<div class=\"downloads\">{visit}</div>\n");
    }
    let mut out = download_buttons(&found);
    let _ = writeln!(
        out,
        r#"<p class="hint" id="unavailable" hidden>{} has no download for your computer.</p>"#,
        esc(&m.name)
    );
    if !m.gui {
        out.push_str("<p class=\"hint\">This one has no window. You use it by typing in a terminal.</p>\n");
    }
    out
}

enum Route {
    Download { plan: Box<Plan>, emulated: bool },
    Packages(Vec<(Manager, String)>),
    Nothing,
}

/// What the app installs on `host`: the same plan the app and CLI make, with
/// no package manager on the computer, so the file and its check are the ones
/// a visitor gets.
fn route(index: &Index, app: &App, host: &Host) -> Route {
    let os = host.platform.os;
    let m = &app.manifest;
    let packages = |only: Option<Manager>| -> Vec<(Manager, String)> {
        Manager::preference(os)
            .iter()
            .copied()
            .filter(|&mgr| only.is_none_or(|o| o == mgr))
            .filter(|mgr| app.supports(os) || !matches!(mgr, Manager::Cargo | Manager::CargoBinstall))
            .filter_map(|mgr| Some((mgr, m.package(mgr)?.to_string())))
            .collect()
    };
    let source = m.install.get(&os).and_then(|o| o.source().ok());
    if let Some(Source::Package(mgr)) = source {
        let only = packages(Some(mgr));
        return if only.is_empty() {
            Route::Nothing
        } else {
            Route::Packages(only)
        };
    }
    let fixed_url = matches!(source, Some(Source::Url(_)));
    // Without release data the planner would ask GitHub, which a build of the site never does.
    let known = fixed_url || (app.meta.latest_version.is_some() && !app.meta.assets.is_empty());
    let direct = Config {
        use_package_managers: false,
        install_with: None,
        ..Config::default()
    };
    if known
        && let Ok(plan) = install::plan(app, host, &direct, &index.blocked)
        && let Action::Download { file_name, .. } = &plan.action
    {
        let emulated = assets::classify(file_name)
            .arch
            .is_some_and(|a| a != host.platform.arch && host.platform.arch == Arch::Aarch64);
        return Route::Download {
            plan: Box::new(plan),
            emulated,
        };
    }
    let any = packages(None);
    if any.is_empty() {
        Route::Nothing
    } else {
        Route::Packages(any)
    }
}

fn download_file(route: &Route) -> Option<&str> {
    match route {
        Route::Download { plan, .. } => match &plan.action {
            Action::Download { file_name, .. } => Some(file_name),
            Action::Package { .. } => None,
        },
        _ => None,
    }
}

/// One route per computer, plus Linux with dpkg or rpm where that changes the file.
fn routes(index: &Index, app: &App) -> Vec<(String, Route)> {
    let mut out = Vec::new();
    for p in Platform::TARGETS {
        let base = route(index, app, &Host::with_managers(p, Vec::new()));
        let base_file = download_file(&base).map(str::to_string);
        out.push((computer_name(p).to_string(), base));
        if p.os != Os::Linux {
            continue;
        }
        for (dpkg, family) in [(true, "Debian, Ubuntu"), (false, "Fedora, openSUSE")] {
            let mut host = Host::with_managers(p, Vec::new());
            host.dpkg = dpkg;
            host.rpm = !dpkg;
            let r = route(index, app, &host);
            if download_file(&r).is_some_and(|f| Some(f) != base_file.as_deref()) {
                out.push((format!("{} ({family})", computer_name(p)), r));
            }
        }
    }
    out
}

/// The row label: which computer, said the way people know it.
fn computer_name(p: Platform) -> &'static str {
    match (p.os, p.arch) {
        (Os::Macos, Arch::Aarch64) => "Mac (Apple silicon)",
        (Os::Macos, _) => "Mac (Intel)",
        _ => system_name(p),
    }
}

/// Class, short name and what the check means, said once under the list.
fn verdict(v: Verification) -> (&'static str, &'static str, &'static str) {
    match v {
        Verification::PublisherChecksum => (
            "ok",
            "Publisher checksum",
            "The file must match the SHA-256 in a checksum file the project published with the release.",
        ),
        Verification::RegistryPin => (
            "ok",
            "Registry checksum",
            "The file must match the SHA-256 recorded in Rustyard's reviewed registry entry.",
        ),
        Verification::GithubDigest => (
            "digest",
            "GitHub upload digest",
            "The file must match the SHA-256 GitHub recorded when it was uploaded. \
             That shows it has not changed since, not who built it.",
        ),
        Verification::PackageManager => (
            "pm",
            "Package manager",
            "The package manager downloads and checks it, not Rustyard.",
        ),
        Verification::Unverified => (
            "none",
            "Not verified",
            "The project publishes no checksum. Rustyard says so and asks before installing.",
        ),
    }
}

/// Where each computer's download comes from and how Rustyard checks it,
/// so careful visitors can see it before they run anything.
pub(super) fn sources(index: &Index, app: &App) -> String {
    let mut rows = String::new();
    let mut version = None;
    let mut used: Vec<Verification> = Vec::new();
    for (computer, route) in routes(index, app) {
        let mut notes = Vec::new();
        let (kind, what) = match &route {
            Route::Download { plan, emulated } => {
                let Action::Download { url, file_name, .. } = &plan.action else {
                    continue;
                };
                version.get_or_insert_with(|| plan.version.clone());
                let mut what = format!(
                    r#"<a href="{}" rel="noopener"><code>{}</code></a>"#,
                    esc(url),
                    esc(file_name)
                );
                let host = url
                    .strip_prefix("https://")
                    .and_then(|u| u.split('/').next())
                    .unwrap_or_default();
                if host != "github.com" {
                    let _ = write!(what, " from {}", esc(host));
                }
                if *emulated {
                    what.push_str(" (runs under emulation)");
                }
                if plan.verification == Verification::PublisherChecksum
                    && let Some(c) = assets::checksum_candidates(&app.meta.assets, file_name).first()
                {
                    notes.push(format!("Checked with <code>{}</code>.", esc(&c.name)));
                }
                let sha = plan.sha256().map(str::to_lowercase);
                if sha.is_some_and(|s| app.meta.attested.iter().any(|a| a.eq_ignore_ascii_case(&s))) {
                    notes.push(
                        "GitHub has a build attestation: built by GitHub Actions in the project's repository.".into(),
                    );
                }
                if let Some(sig) = assets::signature_for(&app.meta.assets, file_name) {
                    notes.push(format!(
                        "A signature is published (<code>{}</code>); Rustyard does not check signatures yet.",
                        esc(&sig.name)
                    ));
                }
                (Some(plan.verification), what)
            }
            Route::Packages(list) => {
                let named: Vec<String> = list
                    .iter()
                    .map(|(mgr, pkg)| format!("{} (<code>{}</code>)", esc(mgr.label()), esc(pkg)))
                    .collect();
                let what = match named.as_slice() {
                    [one] => format!("Installed with {one}."),
                    _ => format!(
                        "No direct download. Installed with the first of these on the computer: {}.",
                        named.join(", ")
                    ),
                };
                (Some(Verification::PackageManager), what)
            }
            Route::Nothing => (None, "No download for this computer.".to_string()),
        };
        let (tone, name) = match kind {
            Some(v) => {
                if !used.contains(&v) {
                    used.push(v);
                }
                let (tone, name, _) = verdict(v);
                (tone, name)
            }
            None => ("na", "None"),
        };
        let notes: String = notes.iter().map(|n| format!("<p>{n}</p>")).collect();
        let _ = writeln!(
            rows,
            "<li><div class=\"row\"><strong>{}</strong><span class=\"check {tone}\">{name}</span></div><p class=\"file\">{what}</p>{notes}</li>",
            esc(&computer)
        );
    }
    let release = version
        .map(|v| format!(" from release {}", esc(version::display(&v))))
        .unwrap_or_default();
    let key: String = [
        Verification::PublisherChecksum,
        Verification::RegistryPin,
        Verification::GithubDigest,
        Verification::PackageManager,
        Verification::Unverified,
    ]
    .into_iter()
    .filter(|v| used.contains(v))
    .map(|v| {
        let (tone, name, meaning) = verdict(v);
        format!("<div><dt><span class=\"check {tone}\">{name}</span></dt><dd>{meaning}</dd></div>")
    })
    .collect();
    let px = pixel("verified");
    format!(
        "<section class=\"block sources\" id=\"sources\"><h2>{px}Where the download comes from</h2>\n\
         <p class=\"lead\">What Rustyard installs on each computer{release}, and how it checks the file first. \
         A file that fails its check is deleted and nothing is installed.</p>\n\
         <ul>\n{rows}</ul>\n<dl class=\"key\">{key}</dl>\n\
         <p class=\"more\"><a {TO_REPO} href=\"{REPO}/blob/main/docs/HOW-IT-WORKS.md#security\" rel=\"noopener\">How Rustyard checks downloads</a></p></section>\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_page::app_page;
    use crate::generate::pages;
    use crate::get_page::install_command;
    use crate::people::Faces;
    use rustyard_core::registry::bundled;
    use serde_json::json;

    #[test]
    fn apps_have_a_download_and_no_commands() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let app = index.app("rustdesk").unwrap();
        for p in Platform::TARGETS {
            assert!(download(app, p).is_some(), "RustDesk for {p}");
        }
        for (path, mut html) in pages(&index, &Faces::default()) {
            if path.is_empty() {
                for os in Os::ALL {
                    if let Some(cmd) = install_command(os) {
                        html = html.replace(&esc(cmd), "");
                    }
                }
            }
            assert!(
                !html.contains("rustyard install") && !html.contains("brew install"),
                "{path}"
            );
            assert!(
                !path.starts_with("apps/") || html.contains("class=\"downloads\""),
                "{path}"
            );
        }
    }

    #[test]
    fn pruned_assets_give_the_same_downloads() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        for app in &index.apps {
            let mut pruned = app.clone();
            assets::prune(&pruned.manifest, &mut pruned.meta.assets);
            for p in Platform::TARGETS {
                assert_eq!(download(&pruned, p), download(app, p), "{} on {p}", app.id());
            }
        }
    }

    fn section(html: &str) -> &str {
        let start = html
            .find("<section class=\"block sources\"")
            .expect("a sources section");
        let len = html[start..].find("</section>").unwrap();
        &html[start..start + len]
    }

    fn file(name: &str, digest: bool) -> assets::Asset {
        assets::Asset {
            name: name.into(),
            url: format!("https://github.com/o/r/releases/download/v1.0.0/{name}"),
            size: 1,
            digest: digest.then(|| format!("sha256:{}", "a".repeat(64))),
        }
    }

    #[test]
    fn app_pages_name_the_file_rustyard_installs_on_each_computer() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let app = index.app("rustdesk").unwrap();
        let html = app_page(&index, app);
        let sources = section(&html);
        assert!(sources.contains("Where the download comes from</h2>"));
        let direct = Config {
            use_package_managers: false,
            ..Config::default()
        };
        for p in Platform::TARGETS {
            let plan = install::plan(app, &Host::with_managers(p, Vec::new()), &direct, &[]).unwrap();
            let Action::Download { file_name, .. } = &plan.action else {
                panic!("RustDesk on {p} is a download");
            };
            let row = format!("<strong>{}</strong>", esc(computer_name(p)));
            assert!(sources.contains(&row), "{row}");
            assert!(sources.contains(&format!("<code>{}</code>", esc(file_name))), "{p}");
            assert!(
                sources.contains(verdict(plan.verification).2),
                "{p}: the key explains the check"
            );
        }
    }

    fn ripgrep_page(files: Vec<assets::Asset>) -> String {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let app = index.apps.iter_mut().find(|a| a.id() == "ripgrep").unwrap();
        app.manifest.install.clear();
        app.meta.latest_version = Some("v1.0.0".into());
        app.meta.attested = vec!["a".repeat(64)];
        app.meta.assets = files;
        section(&app_page(&index, index.app("ripgrep").unwrap())).to_string()
    }

    #[test]
    fn a_publisher_checksum_names_its_file_with_any_signature_and_attestation() {
        let sources = ripgrep_page(vec![
            file("rg-x86_64-pc-windows-msvc.zip", true),
            file("rg-x86_64-pc-windows-msvc.zip.sha256", false),
            file("rg-x86_64-pc-windows-msvc.zip.sig", false),
        ]);
        assert!(sources.contains("from release 1.0.0"), "{sources}");
        assert!(sources.contains(r#"<span class="check ok">Publisher checksum</span>"#));
        assert!(sources.contains("Checked with <code>rg-x86_64-pc-windows-msvc.zip.sha256</code>."));
        assert!(sources.contains("Rustyard does not check signatures yet"));
        assert!(sources.contains("GitHub has a build attestation"));
        assert!(
            sources.contains("(runs under emulation)"),
            "Windows on ARM gets the x86-64 zip"
        );
        assert!(sources.contains(verdict(Verification::PublisherChecksum).2));
    }

    #[test]
    fn the_key_explains_only_the_checks_on_the_page() {
        let sources = ripgrep_page(vec![
            file("rg-aarch64-apple-darwin.tar.gz", true),
            file("rg-x86_64-unknown-linux-gnu.tar.gz", false),
        ]);
        assert!(sources.contains(r#"<span class="check digest">GitHub upload digest</span>"#));
        assert!(sources.contains(r#"<span class="check none">Not verified</span>"#));
        assert!(sources.contains(verdict(Verification::GithubDigest).2));
        assert!(sources.contains(verdict(Verification::Unverified).2));
        assert!(!sources.contains("Publisher checksum") && !sources.contains("Registry checksum"));
    }

    #[test]
    fn linux_with_dpkg_or_rpm_gets_its_own_row_when_the_file_differs() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let app = index.apps.iter_mut().find(|a| a.id() == "ripgrep").unwrap();
        app.manifest.install.clear();
        app.meta.latest_version = Some("v1.0.0".into());
        app.manifest.packages.clear();
        app.meta.assets = vec![file("rg_1.0.0_amd64.deb", true)];
        let html = app_page(&index, index.app("ripgrep").unwrap());
        let sources = section(&html);
        assert!(sources.contains("<strong>Linux (Debian, Ubuntu)</strong>"), "{sources}");
        assert!(sources.contains("<code>rg_1.0.0_amd64.deb</code>"));
        assert!(
            !sources.contains("Fedora"),
            "no .rpm, so rpm hosts get what other Linux computers get"
        );
    }

    #[test]
    fn package_managers_and_missing_downloads_are_said_plainly() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let app = index.apps.iter_mut().find(|a| a.id() == "ripgrep").unwrap();
        app.manifest.install.clear();
        app.manifest.install.insert(
            Os::Macos,
            serde_json::from_value(json!({"type": "homebrew", "package": "rg-<x>"})).unwrap(),
        );
        app.meta.latest_version = Some("v1.0.0".into());
        app.meta.assets = vec![file("rg-x86_64-pc-windows-msvc.zip", true)];
        let html = app_page(&index, index.app("ripgrep").unwrap());
        let sources = section(&html);
        assert!(
            sources.contains("Installed with Homebrew (<code>rg-&lt;x&gt;</code>)."),
            "{sources}"
        );
        assert!(sources.contains(verdict(Verification::PackageManager).2));
        assert!(sources.contains("<strong>Linux on ARM</strong>"));
        assert!(!sources.contains("<script") && !sources.contains("rg-<x>"));
    }

    #[test]
    fn libraries_have_no_download_section() {
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        let app = index.apps.iter_mut().find(|a| a.id() == "ripgrep").unwrap();
        app.manifest.kind = Kind::Library;
        let html = app_page(&index, index.app("ripgrep").unwrap());
        assert!(!html.contains("class=\"block sources\""));
    }
}
