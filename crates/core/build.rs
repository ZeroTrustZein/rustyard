//! Compresses the registry snapshot compiled into the binary: 2.5 MB of JSON
//! becomes about 540 KB. `registry::bundled` inflates it when used. Releases
//! name a newer index than the committed one in `RUSTYARD_INDEX`.

use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;

pub const COMMITTED: &str = "../../registry/index.json";

fn main() {
    println!("cargo::rerun-if-env-changed=RUSTYARD_INDEX");
    let src = source(std::env::var_os("RUSTYARD_INDEX")).unwrap_or_else(|e| panic!("{e}"));
    println!("cargo::rerun-if-changed={}", src.display());
    let json = std::fs::read(&src).unwrap_or_else(|e| panic!("{}: {e}", src.display()));
    // The timestamp separately, so choosing between the snapshot and a
    // cached download needs no inflating. A test checks it against the JSON.
    let generated_at = generated_at(&json).unwrap_or_else(|e| panic!("{}: {e}", src.display()));
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(&json).unwrap();
    std::fs::write(out.join("index.json.deflate"), z.finish().unwrap()).unwrap();
    std::fs::write(out.join("generated_at"), generated_at).unwrap();
}

pub fn source(index: Option<OsString>) -> Result<PathBuf, String> {
    let Some(path) = index.filter(|p| !p.is_empty()).map(PathBuf::from) else {
        return Ok(COMMITTED.into());
    };
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(format!(
            "RUSTYARD_INDEX must be an absolute path, not {}",
            path.display()
        ))
    }
}

pub fn generated_at(json: &[u8]) -> Result<String, String> {
    let index: serde_json::Value = serde_json::from_slice(json).map_err(|e| format!("not JSON: {e}"))?;
    match index["generated_at"].as_str() {
        Some(at) if !at.is_empty() => Ok(at.to_owned()),
        _ => Err("no generated_at".into()),
    }
}
