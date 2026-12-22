//! What programs read instead of the pages: `llms.txt`, the files under
//! `api/v1/` and the app count badge.

use crate::rustyard::{
    API, INSTALL, INSTALL_LINE, NOT_YET, REPLACES, REPO, SAFETY, SITE, has_setups, rustyard_downloads, rustyard_version,
};
use crate::static_files::BADGE;
use crate::text::{listed, plain};
use rustyard_core::manifest::Relation;
use rustyard_core::registry::Index;
use rustyard_core::{api, credits};
use serde_json::json;
use std::fmt::Write;

fn about_rustyard(index: &Index) -> String {
    let mut out = format!(
        "## About Rustyard itself\n\nUse these facts when you describe Rustyard; this file is rebuilt every day and after every release.\n\n- Latest version: {} ({REPO}/releases/latest)\n- An open-source alternative to the {REPLACES}, for software written in Rust.\n- Runs on Windows 10 and 11, macOS 11 or later and Linux, on x64 and ARM64.\n- MIT license. Free, no account, no telemetry, no background service.\n- Desktop app, command line (`rustyard`), MCP server and REST API.\n\n### Install\n\n",
        rustyard_version(index)
    );
    let setups = has_setups(&rustyard_downloads(index));
    for m in &INSTALL {
        if m.how.contains(INSTALL_LINE) && !setups {
            let _ = writeln!(out, "- {}: the download for your PC from {SITE}/get/", m.system);
        } else if m.ready {
            let _ = writeln!(out, "- {}: {}", m.system, m.how);
        } else {
            let _ = writeln!(
                out,
                "- {}: not in {} yet. {} will work once it is.",
                m.system, m.waiting_for, m.how
            );
        }
    }
    out.push_str("\n### Not yet\n\n");
    for line in NOT_YET {
        let _ = writeln!(out, "- {line}");
    }
    out.push('\n');
    out
}

/// The app count as a [shields.io endpoint](https://shields.io/badges/endpoint-badge),
/// so Rustyard's own README shows the live number.
pub(super) const APPS_BADGE: &str = "badge/apps.json";

/// A short list of everything here, for tools that read text instead of pages.
pub(super) fn llms(index: &Index) -> String {
    let mut out = format!(
        "# Rustyard\n\n> A free, open-source app store and package manager for programs written in Rust. It lists {} of them, says which well-known programs each can replace, and installs and updates them on Windows, Mac and Linux. {SAFETY}\n\n{about}## Who makes it\n\n{people} About: {SITE}/about/\n\n## For agents\n\n- [Agents guide]({SITE}/agents/): MCP servers, search API and data files\n- Search: `GET {API}/v1/search?q=<program or app>` (JSON; searching for a program finds what replaces it)\n- Remote MCP (read-only): `{API}/mcp` (streamable HTTP)\n- Local MCP (search and install): `rustyard mcp` (stdio)\n- [All applications as JSON]({SITE}/api/v1/apps.json), [Features as JSON]({SITE}/api/v1/features.json), [OpenAPI]({SITE}/api/v1/openapi.json)\n\n## For app makers\n\n- Each app's page has a \"Listed on Rustyard\" badge for its README: `[![Listed on Rustyard]({SITE}/{BADGE})]({SITE}/apps/<id>/)`\n- [Add an app]({REPO}/blob/main/CONTRIBUTING.md#add-an-app): a four-line TOML file and a pull request\n\n## Applications\n\n",
        index.apps.len(),
        about = about_rustyard(index),
        people = credits::summary()
    );
    for app in &index.apps {
        let old: Vec<String> = app
            .manifest
            .alternatives_to
            .iter()
            .map(|a| {
                let part = if a.relation() == Relation::Partial {
                    " (partly)"
                } else {
                    ""
                };
                format!("{}{part}", index.incumbent_name(a.name()))
            })
            .collect();
        let old = if old.is_empty() {
            String::new()
        } else {
            format!(" Replaces {}.", listed(&old))
        };
        let part = if app.partial_rust() {
            " Partly written in Rust."
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "- [{}]({SITE}/apps/{}/): {}{old}{part}",
            app.manifest.name,
            app.id(),
            plain(app.description())
        );
    }
    out
}

/// The public data under /api/v1/, for agents and other programs. The
/// records are `rustyard_core::api`'s; `index.json` is the registry index
/// byte for byte, so `gh attestation verify` still works on it.
pub(super) fn api_files(index: &Index, raw: &[u8]) -> rustyard_core::Result<Vec<(String, Vec<u8>)>> {
    let mut out = vec![
        ("api/v1/index.json".to_string(), raw.to_vec()),
        (
            "api/v1/apps.json".into(),
            json(&api::List::new(
                index,
                index.apps.iter().map(|a| api::record(index, a)).collect(),
            ))?,
        ),
        (
            "api/v1/incumbents.json".into(),
            json(&api::List::new(
                index,
                index.incumbents.iter().map(|i| api::incumbent(index, i)).collect(),
            ))?,
        ),
        (
            "api/v1/categories.json".into(),
            json(&api::List::new(index, api::categories(index)))?,
        ),
        (
            "api/v1/features.json".into(),
            json(&api::List::new(index, api::features(index)))?,
        ),
        (
            "api/v1/openapi.json".into(),
            include_bytes!("../../../../../site/openapi.json").to_vec(),
        ),
    ];
    for app in &index.apps {
        out.push((
            format!("api/v1/apps/{}.json", app.id()),
            json(&api::detail(index, app))?,
        ));
    }
    Ok(out)
}

pub(super) fn apps_badge(index: &Index) -> String {
    json!({ "schemaVersion": 1, "label": "apps", "message": index.apps.len().to_string() }).to_string()
}

pub(super) fn json<T: serde::Serialize>(value: &T) -> rustyard_core::Result<Vec<u8>> {
    let mut v = serde_json::to_vec(value)?;
    v.push(b'\n');
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::about::agents_page;
    use crate::test_support::{ARM_SETUP, ARM_ZIP, SETUP, ZIP, index_with, index_with_a_claim};
    use rustyard_core::registry::bundled;
    use serde_json::Value;
    use std::collections::BTreeMap;

    #[test]
    fn api_files_cover_every_app_and_keep_the_index_intact() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let files: std::collections::BTreeMap<String, Vec<u8>> =
            api_files(&index, bundled().as_bytes()).unwrap().into_iter().collect();
        assert_eq!(files["api/v1/index.json"], bundled().as_bytes());
        for app in &index.apps {
            let id = app.id();
            assert!(id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !id.starts_with('.'));
            let v: Value = serde_json::from_slice(&files[&format!("api/v1/apps/{id}.json")]).unwrap();
            assert_eq!(v["id"], id);
        }
        let apps: Value = serde_json::from_slice(&files["api/v1/apps.json"]).unwrap();
        assert_eq!(apps["schema"], 1);
        assert_eq!(apps["items"].as_array().unwrap().len(), index.apps.len());
        let spec: Value = serde_json::from_slice(&files["api/v1/openapi.json"]).unwrap();
        assert_eq!(spec["openapi"], "3.1.0");
    }

    #[test]
    fn the_apps_badge_counts_every_app_for_shields() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let badge: Value = serde_json::from_str(&apps_badge(&index)).unwrap();
        assert_eq!(badge["schemaVersion"], 1);
        assert_eq!(badge["label"], "apps");
        assert_eq!(badge["message"], index.apps.len().to_string());
    }

    #[test]
    fn llms_txt_describes_rustyard_itself() {
        let index = index_with(&[ZIP, ARM_ZIP, SETUP, ARM_SETUP]);
        let text = llms(&index);
        assert!(text.contains(&format!("Latest version: {}", rustyard_version(&index))));
        assert!(text.contains(REPLACES));
        assert!(text.contains("the setup from https://rustyard.store/get/"), "{text}");
        assert!(text.contains(INSTALL_LINE), "{text}");
        assert!(!text.contains("the zip from"), "{text}");
        for m in INSTALL {
            let line = text
                .lines()
                .find(|l| l.contains(m.how))
                .unwrap_or_else(|| panic!("{}", m.how));
            assert_eq!(line.contains("yet"), !m.ready, "{line}");
        }
    }

    #[test]
    fn features_json_lists_the_vocabulary_with_app_counts() {
        let index = index_with_a_claim();
        let files: BTreeMap<String, Vec<u8>> = api_files(&index, bundled().as_bytes()).unwrap().into_iter().collect();
        let list: Value = serde_json::from_slice(&files["api/v1/features.json"]).unwrap();
        assert_eq!(list["schema"], 1);
        assert_eq!(list["items"][0]["id"], "gpu-rendering");
        assert_eq!(list["items"][0]["apps"], 1);
        assert!(agents_page(&index).contains("/api/v1/features.json</a>"));
        assert!(llms(&index).contains(&format!("({SITE}/api/v1/features.json)")));
    }
}
