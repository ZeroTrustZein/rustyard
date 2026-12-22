use std::path::Path;
use std::process::{Command, Stdio};

type Result<T = ()> = std::result::Result<T, String>;

/// Every page loads `site`; the front page loads `home` instead, which adds
/// the search and the catalog, so other pages skip the registry code.
const BUILDS: [(&str, &[&str]); 2] = [("site", &[]), ("home", &["--features", "search"])];

pub fn run(root: &Path) -> Result {
    let lock = root.join("Cargo.lock");
    let lock = std::fs::read_to_string(&lock).map_err(|e| format!("{}: {e}", lock.display()))?;
    let version = locked_version(&lock, "wasm-bindgen").ok_or("Cargo.lock holds no wasm-bindgen")?;

    if installed_wasm_bindgen().as_deref() != Some(format!("wasm-bindgen {version}").as_str()) {
        cargo(
            root,
            &[
                "install",
                "-q",
                "wasm-bindgen-cli",
                "--version",
                &format!("={version}"),
                "--locked",
            ],
        )?;
    }
    for (name, features) in BUILDS {
        let mut args = vec![
            "build",
            "-q",
            "-p",
            "rustyard-site-web",
            "--profile",
            "site",
            "--target",
            "wasm32-unknown-unknown",
        ];
        args.extend(features);
        cargo(root, &args)?;
        let status = Command::new("wasm-bindgen")
            .args([
                "--target",
                "web",
                "--no-typescript",
                "--out-dir",
                "target/site-web",
                "--out-name",
                name,
            ])
            .arg("target/wasm32-unknown-unknown/site/rustyard_site_web.wasm")
            .current_dir(root)
            .status()
            .map_err(|e| format!("wasm-bindgen: {e}"))?;
        if !status.success() {
            return Err(format!("wasm-bindgen failed: {status}"));
        }
    }
    Ok(())
}

fn locked_version<'a>(lock: &'a str, package: &str) -> Option<&'a str> {
    let name = format!("name = \"{package}\"");
    let mut lines = lock.lines();
    lines.find(|line| *line == name)?;
    lines.next()?.strip_prefix("version = \"")?.strip_suffix('"')
}

fn installed_wasm_bindgen() -> Option<String> {
    let out = Command::new("wasm-bindgen")
        .arg("--version")
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

fn cargo(root: &Path, args: &[&str]) -> Result {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .args(args)
        .current_dir(root)
        .status()
        .map_err(|e| format!("cargo: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("cargo {} failed: {status}", args.join(" ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_locked_version() {
        let lock = "[[package]]\nname = \"wasm-bindgen-macro\"\nversion = \"9.9.9\"\n\n[[package]]\nname = \"wasm-bindgen\"\nversion = \"0.2.106\"\nsource = \"registry\"\n";
        assert_eq!(locked_version(lock, "wasm-bindgen"), Some("0.2.106"));
        assert_eq!(locked_version(lock, "serde"), None);
    }
}
