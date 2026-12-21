#[allow(dead_code)]
#[path = "../build.rs"]
mod build_script;

use build_script::{COMMITTED, generated_at, source};
use std::path::{Path, PathBuf};

#[test]
fn the_committed_index_is_embedded_unless_another_is_named() {
    assert_eq!(source(None), Ok(PathBuf::from(COMMITTED)));
    assert_eq!(source(Some("".into())), Ok(PathBuf::from(COMMITTED)));
    let named = std::env::temp_dir().join("index.json");
    assert_eq!(source(Some(named.clone().into())), Ok(named));
}

#[test]
fn a_relative_path_is_refused() {
    assert!(
        source(Some("registry/index.json".into()))
            .unwrap_err()
            .contains("absolute")
    );
}

#[test]
fn only_json_with_its_own_timestamp_is_embedded() {
    let committed = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(COMMITTED)).unwrap();
    assert!(generated_at(&committed).is_ok());
    assert_eq!(
        generated_at(br#"{"apps":[],"generated_at":"2026-12-21T20:01:15Z"}"#).as_deref(),
        Ok("2026-12-21T20:01:15Z")
    );
    for bad in [
        "",
        "<html>Not Found</html>",
        r#"{"generated_at":"2026-12-21T20:01:15Z","apps":["#,
        "[]",
        r#"{"apps":[]}"#,
        r#"{"generated_at":1}"#,
        r#"{"generated_at":""}"#,
        r#"{"apps":[{"generated_at":"2026-12-21T20:01:15Z"}]}"#,
    ] {
        assert!(generated_at(bad.as_bytes()).is_err(), "{bad}");
    }
}
