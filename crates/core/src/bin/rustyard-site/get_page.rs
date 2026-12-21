//! The Get page, where people download Rustyard.

use crate::downloads::{download_buttons, system_name};
use crate::layout::{command, layout, pixel};
use crate::rustyard::{INSTALL, INSTALL_LINE, REPO, SAFETY, SITE, TO_REPO, is_setup, own_stars, rustyard_downloads};
use crate::text::{esc, listed, stars};
use rustyard_core::platform::Os;
use rustyard_core::registry::Index;
use rustyard_core::self_update;

/// The closing panel: Rustyard installs and updates all of this.
pub(super) fn get_panel() -> String {
    format!(
        "<aside class=\"cta\"><img src=\"/favicon.png\" width=\"44\" height=\"44\" alt=\"\"><div><h2>Install and update them all from one place</h2>\
<p>Rustyard finds these apps, installs them checked against their published checksums, and tells you when there is a new version. Free and open source. {SAFETY}</p></div>\
<a class=\"button\" href=\"/get/\">Get Rustyard</a></aside>\n"
    )
}

/// The command that installs Rustyard on `os` by itself, with nothing
/// downloaded first.
pub(super) fn install_command(os: Os) -> Option<&'static str> {
    INSTALL
        .iter()
        .find(|m| m.os == Some(os) && m.ready && m.how.starts_with('`') && !m.how.contains("./"))
        .map(|m| m.how.trim_matches('`'))
}

/// The systems Rustyard installs on today for `os`, as one phrase.
pub(super) fn install_systems(os: Os) -> String {
    let mut systems: Vec<&str> = Vec::new();
    for m in INSTALL.iter().filter(|m| m.os == Some(os) && m.ready) {
        if !systems.contains(&m.system) {
            systems.push(m.system);
        }
    }
    listed(&systems)
}

pub(super) fn get_page(index: &Index) -> String {
    let releases = format!("{REPO}/releases/latest");
    let found = rustyard_downloads(index);
    let assets = index.rustyard.as_ref().map(|r| r.assets.as_slice()).unwrap_or_default();
    // With a setup on a Windows button, the zip is the portable option.
    let portable: Vec<String> = found
        .iter()
        .filter(|(_, url)| is_setup(url))
        .filter_map(|(p, _)| {
            let a = self_update::own_portable_download(assets, *p)?;
            Some(format!(r#"<a href="{}">{}</a>"#, esc(&a.url), system_name(*p)))
        })
        .collect();
    let portable = if portable.is_empty() {
        String::new()
    } else {
        format!(
            "<p class=\"hint center portable\" data-os=\"windows\">Or get the portable zip, which runs without installing: {}.</p>\n",
            portable.join(", ")
        )
    };
    // What to do with the file a Windows button gives.
    let step = |url: &str| {
        if is_setup(url) {
            format!(
                "open the downloaded Rustyard setup. It installs Rustyard for your user without administrator rights and adds it to the Start menu and to Apps in Settings. Or open PowerShell and run:{} If you took the portable zip, unpack it and run <b>rustyard</b>.",
                command(INSTALL_LINE, "")
            )
        } else if url.ends_with(".zip") {
            "unpack the downloaded zip and run <b>rustyard</b>.".to_string()
        } else {
            "choose the file for your computer on the page that opens.".to_string()
        }
    };
    let mut steps: Vec<(&str, String)> = found
        .iter()
        .filter(|(p, _)| p.os == Os::Windows)
        .map(|(p, url)| (system_name(*p), step(url)))
        .collect();
    // One step, for "Windows", unless x64 and ARM64 get different files.
    steps.dedup_by(|a, b| a.1 == b.1);
    let windows: String = steps
        .iter()
        .map(|(system, step)| {
            format!(
                "<li data-os=\"windows\"><strong>{system}:</strong> {step} If Windows warns you, that is because we haven’t paid for a certificate yet: choose More info, then Run anyway.</li>\n"
            )
        })
        .collect();
    let body = format!(
        r#"<section class="get-hero">
<img src="/logo.png" width="96" height="96" alt="">
<h1>Get Rustyard</h1>
<p class="lede">Finds, installs and updates every app on this site for you. Free and open source, for Windows, Mac and Linux.</p>
{}{portable}</section>
<ol class="steps">
{windows}<li data-os="macos"><strong>Mac:</strong> open the downloaded file, then open <b>Rustyard</b>. If it is blocked, go to System Settings, Privacy &amp; Security and choose Open Anyway.</li>
<li data-os="linux"><strong>Linux:</strong> unpack the downloaded file and open <b>rustyard</b> inside it.</li>
</ol>
<div id="thanks" class="thanks" hidden>
<p><strong>Your download has started.</strong> Follow the step above to open it.</p>
<p>Like the idea? If you have a GitHub account, <a {TO_REPO} href="{REPO}">give Rustyard a star</a>.{}</p>
</div>
<section class="doc get-cli">
<h2>{px_tools}In a terminal</h2>
<p>The <code>rustyard</code> command without the window, for servers, containers and anyone who lives in a terminal. On macOS or Linux:</p>
{install_sh}
<p>It puts <code>rustyard</code> in <code>~/.local/bin</code>, checks the download against its published checksum, and adds the folder to your PATH. <a href="/install.sh">Read the script</a> before you run it, or <a {TO_REPO} href="{REPO}#install">install it with Homebrew</a>. The app above includes the same command.</p>
</section>
<p class="hint center">The Windows files are not code-signed yet. We have applied to <a href="https://signpath.org">SignPath Foundation</a> for free code signing: <a href="/code-signing/">Code signing policy</a>.</p>
<p class="hint center"><a {TO_REPO} href="{}">All files and checksums</a></p>
<p class="hint center safe">{SAFETY}</p>
"#,
        download_buttons(&found),
        own_stars()
            .map(|n| format!(" {} people have so far.", stars(n)))
            .unwrap_or_default(),
        esc(&releases),
        install_sh = command(&format!("curl -fsSL {SITE}/install.sh | sh"), ""),
        px_tools = pixel("tools"),
    );
    layout(
        "Download Rustyard for Windows, Mac and Linux",
        "Download Rustyard, the free, open-source app store for apps written in Rust, for Windows 10 and 11, macOS 11 or later and Linux, on x64 and ARM64.",
        "get/",
        &body,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_files::llms;
    use crate::generate::pages;
    use crate::home::home;
    use crate::people::Faces;
    use crate::static_files::FILES;
    use crate::test_support::{
        ARM_SETUP, ARM_ZIP, RELEASE, SETUP, SETUP_SHA256, SIGNING_LINK, ZIP, index_with, main_of, page_at, without_tags,
    };

    #[test]
    fn the_get_page_offers_the_windows_installer_the_site_serves() {
        let (name, script) = FILES.iter().find(|(n, _)| *n == "install.ps1").unwrap();
        assert_eq!(format!("{SITE}/{name}"), "https://rustyard.store/install.ps1");
        let script = std::str::from_utf8(script).unwrap();
        assert!(INSTALL_LINE.contains(&format!("{SITE}/{name}")));
        // Run through `irm | iex`: `exit` would close the user's window.
        assert!(script.contains(INSTALL_LINE) && script.contains("--silent"));
        assert!(!script.lines().any(|l| l.trim_start().starts_with("exit")));
        let get = get_page_with(&[ZIP, ARM_ZIP, SETUP, ARM_SETUP]);
        assert!(get.contains(&format!("<code>{}</code>", esc(INSTALL_LINE))), "{get}");
        assert!(!get.contains("inside it. If Windows"), "the zip is not the main way");
        assert!(get.contains("More info") && get.contains("Run anyway"), "{get}");
    }

    /// The Get page when Rustyard's newest release has these files.
    fn get_page_with(names: &[&str]) -> String {
        get_page(&index_with(names))
    }

    fn windows_step(get: &str) -> &str {
        get.lines()
            .find(|l| l.starts_with(r#"<li data-os="windows">"#))
            .expect("a Windows step")
    }

    #[test]
    fn without_a_setup_the_get_page_describes_the_zip() {
        let get = get_page_with(&[ZIP]);
        let button = format!(r#"data-os="windows" data-arch="x86" href="{RELEASE}{ZIP}">"#);
        assert!(get.contains(&button), "{get}");
        // The button is the zip already.
        assert!(!get.contains(r#"class="hint center portable""#), "{get}");
        assert!(!get.contains("Rustyard setup"), "{get}");
        let step = windows_step(&get);
        for part in ["unpack", "More info", "Run anyway"] {
            assert!(step.contains(part), "no {part} in {step}");
        }
    }

    #[test]
    fn the_install_command_is_not_offered_without_the_setup_it_needs() {
        for files in [&[][..], &[ZIP], &[ZIP, ARM_ZIP]] {
            let index = index_with(files);
            let (get, llms) = (get_page(&index), llms(&index));
            assert!(!get.contains("install.ps1"), "{files:?}: {get}");
            assert!(!llms.contains("install.ps1"), "{files:?}: {llms}");
            assert!(!llms.contains("the setup from"), "{files:?}: {llms}");
            assert!(llms.contains(&format!("{SITE}/get/")), "{files:?}: {llms}");
        }
        // Not on any page. With one setup it would fail on the other kind of
        // PC, so only that setup's step on the Get page has it.
        for (files, with_it) in [
            (&[ZIP, ARM_ZIP][..], &[][..]),
            (&[ZIP, ARM_ZIP, SETUP], &["get/"]),
            (&[ZIP, ARM_ZIP, SETUP, ARM_SETUP], &["", "get/"]),
        ] {
            let index = index_with(files);
            let found: Vec<String> = pages(&index, &Faces::default())
                .into_iter()
                .filter(|(_, html)| html.contains("install.ps1"))
                .map(|(path, _)| path)
                .collect();
            assert_eq!(found, with_it, "{files:?}");
            assert_eq!(llms(&index).contains("install.ps1"), files.len() == 4, "{files:?}");
            // The front page still has the download and the other commands.
            let home = home(&index);
            assert!(home.contains(r#"<a class="button big windows""#), "{files:?}");
            assert!(home.contains(r#"<p class="cmd macos">"#), "{files:?}");
        }
    }

    #[test]
    fn each_windows_step_describes_the_file_of_its_button() {
        let step = |get: &str, system: &str| -> String {
            let start = format!(r#"<li data-os="windows"><strong>{system}:</strong>"#);
            get.lines()
                .find(|l| l.starts_with(&start))
                .unwrap_or_else(|| panic!("no step for {system} in {get}"))
                .to_string()
        };
        let (x64, arm) = ("Windows", "Windows on ARM");
        for (files, with_setup, with_zip) in [
            (&[ZIP, ARM_ZIP, SETUP], x64, arm),
            (&[ZIP, ARM_ZIP, ARM_SETUP], arm, x64),
        ] {
            let get = get_page_with(files);
            let setup = step(&get, with_setup);
            assert!(setup.contains("downloaded Rustyard setup"), "{setup}");
            assert!(setup.contains("install.ps1"), "{setup}");
            let zip = step(&get, with_zip);
            assert!(zip.contains("unpack the downloaded zip"), "{zip}");
            assert!(!zip.contains("setup") && !zip.contains("install.ps1"), "{zip}");
            // The zip is no extra choice where the button gives it already.
            let portable = get.lines().find(|l| l.contains("Or get the portable zip")).unwrap();
            assert!(portable.contains(&format!(">{with_setup}</a>")), "{portable}");
            assert!(!portable.contains(&format!(">{with_zip}</a>")), "{portable}");
        }
        // No file for Windows on ARM: its button opens the release page.
        let arm = step(&get_page_with(&[ZIP, SETUP]), arm);
        assert!(!arm.contains("downloaded") && !arm.contains("install.ps1"), "{arm}");
        // The same kind of file for both is one step.
        for files in [&[ZIP, ARM_ZIP][..], &[ZIP, ARM_ZIP, SETUP, ARM_SETUP]] {
            let get = get_page_with(files);
            assert_eq!(get.matches(r#"<li data-os="windows">"#).count(), 1, "{get}");
            step(&get, x64);
        }
    }

    #[test]
    fn the_get_page_downloads_the_windows_setup_and_offers_the_zip() {
        let get = get_page_with(&[ZIP, SETUP, SETUP_SHA256]);
        let button = format!(r#"data-os="windows" data-arch="x86" href="{RELEASE}{SETUP}">"#);
        assert!(get.contains(&button), "{get}");
        let step = windows_step(&get);
        for part in ["Rustyard setup", "portable zip", "unpack"] {
            assert!(step.contains(part), "no {part} in {step}");
        }
        let zip = format!(r#"<a href="{RELEASE}{ZIP}">Windows</a>"#);
        let portable = get
            .lines()
            .find(|l| l.contains("portable zip"))
            .expect("a portable link");
        assert!(
            portable.contains(r#"data-os="windows""#) && portable.contains(&zip),
            "{portable}"
        );
        // No Windows on ARM zip in this release: no link for it.
        assert!(!portable.contains("Windows on ARM"), "{portable}");
    }

    #[test]
    fn the_get_page_says_who_we_asked_to_sign_the_windows_files() {
        let get = page_at("get/");
        let main = main_of(&get);
        assert!(main.contains(SIGNING_LINK), "{main}");
        assert!(without_tags(main).contains("SignPath Foundation"), "{main}");
    }
}
