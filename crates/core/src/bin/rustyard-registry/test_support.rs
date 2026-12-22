//! Registries, applications and releases that tests share.

use super::validate::validate;
use rustyard_core::manifest::Manifest;
use rustyard_core::registry::{App, Meta};
use rustyard_core::{assets, github};

pub(super) fn registry(name: &str, apps: &[(&str, &str)]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("rustyard-registry-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("apps")).unwrap();
    for (id, repo) in apps {
        let text = format!(
            "name = \"{id}\"\nrepository = \"https://github.com/{repo}\"\nalternatives_to = [\"grep\"]\ncategory = \"terminal\"\n"
        );
        std::fs::write(dir.join("apps").join(format!("{id}.toml")), text).unwrap();
    }
    std::fs::write(
        dir.join("incumbents.toml"),
        "[[incumbent]]\nid = \"grep\"\nname = \"grep\"\ncommands = [\"grep\"]\n",
    )
    .unwrap();
    dir
}

pub(super) fn manifests(name: &str) -> Vec<Manifest> {
    let dir = registry(name, &[("one", "a/one"), ("two", "a/two"), ("three", "a/three")]);
    let (m, _, _) = validate(&dir).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    m
}

pub(super) fn ids(m: &[Manifest]) -> Vec<&str> {
    m.iter().map(|m| m.id.as_str()).collect()
}

pub(super) fn release(tag: &str, published: &str) -> github::Release {
    github::Release {
        tag_name: tag.into(),
        published_at: Some(published.into()),
        draft: false,
        prerelease: false,
        assets: vec![github::ReleaseAsset {
            name: "tool-x86_64-unknown-linux-gnu.tar.gz".into(),
            browser_download_url: format!("https://example.com/{tag}.tar.gz"),
            size: 1,
            digest: None,
            uploader: None,
        }],
    }
}

pub(super) const OLD: &str = "2026-12-01T00:00:00Z";

pub(super) const NEW: &str = "2026-12-16T00:00:00Z";

pub(super) fn app(version: &str, repo_id: Option<u64>, owner_id: Option<u64>, files: &[(&str, &str)]) -> App {
    let manifest = Manifest::parse(
        "name = \"tool\"\nrepository = \"https://github.com/a/tool\"\nalternatives_to = [\"grep\"]\ncategory = \"terminal\"\n",
        "tool",
    )
    .unwrap();
    App {
        manifest,
        meta: Meta {
            latest_version: Some(version.into()),
            repo_id,
            owner_id,
            assets: files
                .iter()
                .map(|(name, digest)| assets::Asset {
                    name: name.to_string(),
                    url: format!("https://example.com/{name}"),
                    size: 1,
                    digest: Some(digest.to_string()),
                })
                .collect(),
            ..Meta::default()
        },
    }
}

pub(super) const TAR: &str = "tool-x86_64-unknown-linux-gnu.tar.gz";

pub(super) const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

pub(super) fn new_project(files: &[&str]) -> App {
    let digest = format!("sha256:{SHA}");
    let files: Vec<(&str, &str)> = files.iter().map(|n| (*n, digest.as_str())).collect();
    let mut a = app("v1", None, None, &files);
    a.meta.new_project = true;
    a
}
