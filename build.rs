// Embeds the application icon and version info into the Windows executable.
// Uses the MinGW `windres` resource compiler on the GNU toolchain.

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn find_windres() -> Option<PathBuf> {
    // 1) On PATH (works when building with MinGW bin prepended).
    if Command::new("windres").arg("--version").output().is_ok() {
        return Some(PathBuf::from("windres"));
    }
    // 2) Explicit override for portable toolchains.
    if let Ok(p) = env::var("WINDRES") {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

fn version_parts(version: &str) -> (u64, u64, u64) {
    let numeric = version.split(['-', '+']).next().unwrap_or(version);
    let mut it = numeric.split('.');
    let major = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.ico");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-env-changed=ZAPRETMANAGER_TEST_MANIFEST_URL");
    if let Ok(url) = env::var("ZAPRETMANAGER_TEST_MANIFEST_URL") {
        if !url.trim().is_empty() {
            println!("cargo:rustc-env=ZAPRETMANAGER_TEST_MANIFEST_URL={}", url.trim());
        }
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let windres = match find_windres() {
        Some(w) => w,
        None => {
            println!("cargo:warning=windres not found; building without icon resources");
            return;
        }
    };

    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
    let (major, minor, patch) = version_parts(&version);
    let template = match std::fs::read_to_string("app.rc") {
        Ok(t) => t,
        Err(_) => {
            println!("cargo:warning=app.rc not found; building without icon resources");
            return;
        }
    };
    let rc_text = template
        .replace("@VER_MAJOR@", &major.to_string())
        .replace("@VER_MINOR@", &minor.to_string())
        .replace("@VER_PATCH@", &patch.to_string())
        .replace("@VER_VERSION@", &version);

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let rc_path = out_dir.join("app_versioned.rc");
    let obj = out_dir.join("app_res.o");
    if std::fs::write(&rc_path, rc_text).is_err() {
        println!("cargo:warning=could not write versioned app.rc; building without icon resources");
        return;
    }

    let status = Command::new(&windres)
        .arg("--input-format=rc")
        .arg("--output-format=coff")
        .arg("-I")
        .arg(env::current_dir().unwrap())
        .arg("-I")
        .arg(&out_dir)
        .arg("-o")
        .arg(&obj)
        .arg(&rc_path)
        .status();

    match status {
        Ok(s) if s.success() => {
            println!("cargo:rustc-link-arg={}", obj.display());
        }
        _ => {
            println!("cargo:warning=windres failed; building without icon resources");
        }
    }
}
