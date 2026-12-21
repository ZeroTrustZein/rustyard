//! The registry's own files, read and checked offline: manifests,
//! `incumbents.toml`, `security.toml`, `features.toml` and `claims/`.

use rustyard_core::features::{Claim, Feature};
use rustyard_core::manifest::Manifest;
use rustyard_core::policy::{Policy, now_secs, rfc3339};
use rustyard_core::registry::{Incumbent, normalize};
use rustyard_core::self_update;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IncumbentsFile {
    incumbent: Vec<Incumbent>,
}

pub(super) fn validate(dir: &Path) -> Result<(Vec<Manifest>, Vec<Incumbent>, Policy), Vec<String>> {
    let mut errors = Vec::new();
    let mut manifests = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(dir.join("apps"))
        .map_err(|e| vec![format!("{}: {e}", dir.join("apps").display())])?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    for path in files {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                errors.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        match Manifest::parse(&text, &stem) {
            Ok(m) if m.id != stem => errors.push(format!("apps/{stem}.toml: id `{}` must match the file name", m.id)),
            Ok(m) if m.id == self_update::ID => {
                errors.push(format!("apps/{stem}.toml: `{stem}` means Rustyard itself"))
            }
            Ok(m) => manifests.push(m),
            Err(e) => errors.push(format!("apps/{stem}.toml: {e}")),
        }
    }

    let mut repos: BTreeMap<String, &str> = BTreeMap::new();
    let mut names: BTreeMap<String, &str> = BTreeMap::new();
    for m in &manifests {
        let repo = m
            .repository
            .trim_end_matches('/')
            .trim_end_matches(".git")
            .to_lowercase();
        if let Some(other) = repos.insert(repo, &m.id) {
            errors.push(format!("`{}` and `{other}` list the same repository", m.id));
        }
        if let Some(other) = names.insert(normalize(&m.name), &m.id) {
            errors.push(format!("`{}` and `{other}` have the same name", m.id));
        }
    }

    let incumbents = match std::fs::read_to_string(dir.join("incumbents.toml")) {
        Ok(t) => match toml::from_str::<IncumbentsFile>(&t) {
            Ok(f) => f.incumbent,
            Err(e) => {
                errors.push(format!("incumbents.toml: {e}"));
                Vec::new()
            }
        },
        Err(e) => {
            errors.push(format!("incumbents.toml: {e}"));
            Vec::new()
        }
    };
    let mut seen = BTreeMap::new();
    for inc in &incumbents {
        if !rustyard_core::manifest::is_valid_id(&inc.id) {
            errors.push(format!("incumbents.toml: invalid id `{}`", inc.id));
        }
        if seen.insert(inc.id.clone(), ()).is_some() {
            errors.push(format!("incumbents.toml: duplicate id `{}`", inc.id));
        }
        for c in &inc.commands {
            if !rustyard_core::manifest::is_valid_binary(c) {
                errors.push(format!("incumbents.toml: invalid command `{c}`"));
            }
        }
        for a in &inc.apps {
            if rustyard_core::registry::normalize(a).is_empty() {
                errors.push(format!("incumbents.toml: empty app name in `{}`", inc.id));
            }
        }
    }
    for m in &manifests {
        for alt in &m.alternatives_to {
            if !incumbents.iter().any(|i| i.matches(alt.name())) {
                errors.push(format!(
                    "apps/{}.toml: `{}` is not in incumbents.toml. Add it there, or use a name or alias it already has.",
                    m.id,
                    alt.name()
                ));
            }
        }
    }
    // Missing means nothing is blocked; the file is optional so test registries need none.
    let policy = match std::fs::read_to_string(dir.join("security.toml")) {
        Ok(t) => Policy::parse(&t).unwrap_or_else(|e| {
            errors.push(format!("security.toml: {e}"));
            Policy::default()
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Policy::default(),
        Err(e) => {
            errors.push(format!("security.toml: {e}"));
            Policy::default()
        }
    };
    let ids: Vec<&str> = manifests.iter().map(|m| m.id.as_str()).collect();
    errors.extend(policy.validate(&ids).into_iter().map(|p| format!("security.toml: {p}")));
    if let Err(e) = features(dir, &manifests, &incumbents) {
        errors.extend(e);
    }
    if errors.is_empty() {
        Ok((manifests, incumbents, policy))
    } else {
        Err(errors)
    }
}

pub(super) type Claims = BTreeMap<String, Vec<Claim>>;

/// `features.toml` and the claims in `claims/`, checked against the
/// manifests. Both are optional, so test registries need neither.
pub(super) fn features(
    dir: &Path,
    manifests: &[Manifest],
    incumbents: &[Incumbent],
) -> Result<(Vec<Feature>, Claims), Vec<String>> {
    let features = match std::fs::read_to_string(dir.join("features.toml")) {
        Ok(t) => rustyard_core::features::parse_features(&t, incumbents)
            .map_err(|e| e.into_iter().map(|e| format!("features.toml: {e}")).collect::<Vec<_>>())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(vec![format!("features.toml: {e}")]),
    };
    let mut files: Vec<_> = match std::fs::read_dir(dir.join("claims")) {
        Ok(entries) => entries.filter_map(|e| e.ok().map(|e| e.path())).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(vec![format!("claims: {e}")]),
    };
    files.sort();
    let mut errors = Vec::new();
    let mut claims = Claims::new();
    for path in files {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let Some(id) = name.strip_suffix(".toml") else {
            errors.push(format!("claims/{name}: only <app id>.toml files belong here"));
            continue;
        };
        let Some(app) = manifests.iter().find(|m| m.id == id) else {
            errors.push(format!("claims/{name}: no application `{id}` in apps/"));
            continue;
        };
        let parsed = std::fs::read_to_string(&path)
            .map_err(|e| vec![e.to_string()])
            .and_then(|t| rustyard_core::features::parse_claims(&t, app, &features));
        let today = &rfc3339(now_secs())[..10];
        match parsed {
            Ok(c) if c.is_empty() => errors.push(format!("claims/{name}: no claims")),
            Ok(c) if c.iter().any(|c| c.checked.as_deref().is_some_and(|d| d > today)) => {
                errors.push(format!("claims/{name}: a `checked` date is after today"))
            }
            Ok(c) => {
                claims.insert(id.to_string(), c);
            }
            Err(e) => errors.extend(e.into_iter().map(|e| format!("claims/{name}: {e}"))),
        }
    }
    if errors.is_empty() {
        Ok((features, claims))
    } else {
        Err(errors)
    }
}

/// The manifests named by `ids`, each once. An id without a manifest is an error.
pub(super) fn select(manifests: Vec<Manifest>, ids: &[&str]) -> Result<Vec<Manifest>, Vec<String>> {
    let missing: Vec<String> = ids
        .iter()
        .filter(|id| !manifests.iter().any(|m| m.id == **id))
        .map(|id| format!("no manifest with id `{id}` (expected apps/{id}.toml)"))
        .collect();
    if !missing.is_empty() {
        return Err(missing);
    }
    Ok(manifests.into_iter().filter(|m| ids.contains(&m.id.as_str())).collect())
}

/// Partial alternatives that the named manifests in `dir` add or change
/// compared with `base` must say what differs, the system they were compared
/// on and when (`today` or earlier). The ones already there are left alone.
pub(super) fn partials(base: &Path, dir: &Path, ids: &[&str], today: &str) -> Result<(), Vec<String>> {
    let read = |root: &Path, id: &str| -> Option<Manifest> {
        let text = std::fs::read_to_string(root.join("apps").join(format!("{id}.toml"))).ok()?;
        Manifest::parse(&text, id).ok()
    };
    let mut errors = Vec::new();
    for id in ids {
        let Some(m) = read(dir, id) else {
            errors.push(format!("apps/{id}.toml: missing or invalid"));
            continue;
        };
        let before = read(base, id).map(|b| b.alternatives_to).unwrap_or_default();
        for alt in m.alternatives_to.iter().filter(|a| !before.contains(a)) {
            let missing = alt.missing_partial_fields();
            if !missing.is_empty() {
                errors.push(format!(
                    "apps/{id}.toml: the partial alternative `{}` needs {}",
                    alt.name(),
                    missing.iter().map(|f| format!("`{f}`")).collect::<Vec<_>>().join(", ")
                ));
            }
            if let Some(d) = alt.checked().filter(|d| *d > today) {
                errors.push(format!(
                    "apps/{id}.toml: `{}` is checked on {d}, after today",
                    alt.name()
                ));
            }
        }
    }
    if errors.is_empty() {
        println!("Partial alternatives in {} manifests follow the template.", ids.len());
        Ok(())
    } else {
        Err(errors)
    }
}

/// Leave out applications that are blocked as a whole.
pub(super) fn without_blocked(manifests: Vec<Manifest>, policy: &Policy) -> Vec<Manifest> {
    manifests
        .into_iter()
        .filter(|m| match policy.blocks_app(&m.id) {
            Some(b) => {
                println!("{}: left out: blocked in security.toml ({})", m.id, b.reason);
                false
            }
            None => true,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{ids, manifests, registry};

    #[test]
    fn select_keeps_only_the_named_manifests() {
        let chosen = select(manifests("subset"), &["two", "one"]).unwrap();
        assert_eq!(ids(&chosen), ["one", "two"]);
    }

    #[test]
    fn select_lists_each_manifest_once() {
        let chosen = select(manifests("dupes"), &["two", "two"]).unwrap();
        assert_eq!(ids(&chosen), ["two"]);
    }

    #[test]
    fn select_with_no_ids_selects_nothing() {
        assert!(select(manifests("none"), &[]).unwrap().is_empty());
    }

    #[test]
    fn select_rejects_an_id_without_a_manifest() {
        let errors = select(manifests("unknown"), &["one", "four"]).unwrap_err();
        assert_eq!(errors, ["no manifest with id `four` (expected apps/four.toml)"]);
    }

    fn write_app(dir: &Path, id: &str, alternatives: &str) {
        std::fs::write(
            dir.join("apps").join(format!("{id}.toml")),
            format!(
                "name = \"{id}\"\nrepository = \"https://github.com/a/{id}\"\nalternatives_to = [{alternatives}]\n"
            ),
        )
        .unwrap();
    }

    const UNTEMPLATED: &str = r#"{ name = "grep", relation = "partial", notes = "Older note." }"#;

    const DONE: &str =
        r#"{ name = "ag", relation = "partial", notes = "No PCRE.", compared_on = "linux", checked = "2026-12-18" }"#;

    #[test]
    fn partials_checks_only_what_a_change_adds() {
        let base = registry("partials-base", &[]);
        let head = registry("partials-head", &[]);
        write_app(&base, "kept", UNTEMPLATED);
        write_app(&head, "kept", UNTEMPLATED);
        write_app(&head, "added", &format!("{UNTEMPLATED}, {DONE}"));
        write_app(&base, "edited", UNTEMPLATED);
        write_app(&head, "edited", &UNTEMPLATED.replace("Older", "Newer"));
        let errors = partials(&base, &head, &["kept", "added", "edited"], "2026-12-19").unwrap_err();
        for d in [base, head] {
            std::fs::remove_dir_all(d).unwrap();
        }
        assert_eq!(
            errors,
            [
                "apps/added.toml: the partial alternative `grep` needs `compared_on`, `checked`",
                "apps/edited.toml: the partial alternative `grep` needs `compared_on`, `checked`",
            ]
        );
    }

    #[test]
    fn partials_rejects_a_check_in_the_future() {
        let base = registry("partials-future-base", &[]);
        let head = registry("partials-future-head", &[]);
        write_app(&head, "new", DONE);
        let errors = partials(&base, &head, &["new"], "2026-12-17").unwrap_err();
        let ok = partials(&base, &head, &["new"], "2026-12-18");
        for d in [base, head] {
            std::fs::remove_dir_all(d).unwrap();
        }
        assert_eq!(errors, ["apps/new.toml: `ag` is checked on 2026-12-18, after today"]);
        assert_eq!(ok, Ok(()));
    }

    #[test]
    fn every_replaced_program_must_be_in_incumbents_toml() {
        let dir = registry("unknown-incumbent", &[("one", "a/one")]);
        assert!(validate(&dir).is_ok());
        std::fs::write(
            dir.join("apps").join("one.toml"),
            "name = \"one\"\nrepository = \"https://github.com/a/one\"\nalternatives_to = [\"GREP\", \"ack\"]\ncategory = \"terminal\"\n",
        )
        .unwrap();
        let errors = validate(&dir).unwrap_err();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            errors,
            ["apps/one.toml: `ack` is not in incumbents.toml. Add it there, or use a name or alias it already has."]
        );
    }

    #[test]
    fn validate_reads_security_toml() {
        let dir = registry("security", &[("one", "a/one")]);
        std::fs::write(
            dir.join("security.toml"),
            "[[block]]\napp = \"one\"\nreason = \"\"\ndate = \"2026-12-17\"\n\n[[accept]]\napp = \"two\"\nrepo_id = 1\n",
        )
        .unwrap();
        let errors = validate(&dir).unwrap_err();
        std::fs::write(
            dir.join("security.toml"),
            "[[block]]\napp = \"one\"\nreason = \"x\"\ndate = \"2026-12-17\"\n",
        )
        .unwrap();
        let (_, _, policy) = validate(&dir).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            errors,
            [
                "security.toml: block `one`: `reason` is empty",
                "security.toml: accept: no application `two`"
            ]
        );
        assert!(policy.blocks_app("one").is_some());
    }

    #[test]
    fn an_app_blocked_as_a_whole_is_left_out() {
        let policy = Policy::parse("[[block]]\napp = \"two\"\nreason = \"x\"\ndate = \"2026-12-17\"\n").unwrap();
        assert_eq!(ids(&without_blocked(manifests("blocked"), &policy)), ["one", "three"]);
    }
}
