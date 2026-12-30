// Embeds the application icon and version info into the Windows executable.
// Uses the MinGW `windres` resource compiler on the GNU toolchain.
//
// Strict mode (variant A2): resource embedding must succeed for release
// builds and whenever ZAPRETDECK_STRICT_BUILD=1 is set (CI). Debug builds
// without the flag only emit a warning and continue without resources.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

const STRICT_ENV: &str = "ZAPRETDECK_STRICT_BUILD";

fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.ico");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-env-changed=ZAPRETDECK_TEST_MANIFEST_URL");
    println!("cargo:rerun-if-env-changed=WINDRES");
    println!("cargo:rerun-if-env-changed={STRICT_ENV}");
    if let Ok(url) = env::var("ZAPRETDECK_TEST_MANIFEST_URL") {
        if !url.trim().is_empty() {
            println!("cargo:rustc-env=ZAPRETDECK_TEST_MANIFEST_URL={}", url.trim());
        }
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // Deterministic PE timestamp (GNU ld only) so repeated release builds are
    // byte-for-byte identical (R2 reproducibility check in CI).
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        println!("cargo:rustc-link-arg=-Wl,--no-insert-timestamp");
    }

    match embed_resources() {
        Ok(obj) => println!("cargo:rustc-link-arg={}", obj.display()),
        Err(err) => fail_or_warn(strict_build(), &err),
    }
}

fn strict_build() -> bool {
    if env::var("PROFILE").as_deref() == Ok("release") {
        return true;
    }
    env::var(STRICT_ENV)
        .map(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

fn fail_or_warn(strict: bool, err: &str) {
    if strict {
        panic!(
            "не удалось встроить ресурсы (иконка и версия): {err}\n\
             Строгий режим включён для release-сборки и при {STRICT_ENV}=1.\n\
             Установите MinGW-w64 (MSYS2 UCRT64: pacman -S mingw-w64-ucrt-x86_64-gcc), \
             добавьте C:\\msys64\\ucrt64\\bin в PATH или задайте переменную WINDRES."
        );
    }
    println!(
        "cargo:warning=не удалось встроить ресурсы (иконка и версия): {} — сборка без ресурсов; \
         в release и при {STRICT_ENV}=1 это ошибка",
        err.replace('\n', " | ")
    );
}

fn embed_resources() -> Result<PathBuf, String> {
    let windres = find_windres()?;

    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
    let (major, minor, patch) = version_parts(&version);
    let template = std::fs::read_to_string("app.rc")
        .map_err(|e| format!("не удалось прочитать app.rc: {e}"))?;
    let rc_text = template
        .replace("@VER_MAJOR@", &major.to_string())
        .replace("@VER_MINOR@", &minor.to_string())
        .replace("@VER_PATCH@", &patch.to_string())
        .replace("@VER_VERSION@", &version);

    let out_dir = PathBuf::from(
        env::var("OUT_DIR").map_err(|e| format!("переменная OUT_DIR недоступна: {e}"))?,
    );
    let rc_path = out_dir.join("app_versioned.rc");
    let obj = out_dir.join("app_res.o");
    std::fs::write(&rc_path, rc_text)
        .map_err(|e| format!("не удалось записать {}: {e}", rc_path.display()))?;
    // Remove a stale object so a failed windres run can never pass the size check.
    let _ = std::fs::remove_file(&obj);

    let cur_dir = env::current_dir().map_err(|e| format!("не удалось определить текущий каталог: {e}"))?;
    let out = Command::new(&windres)
        .arg("--input-format=rc")
        .arg("--output-format=coff")
        .arg("-I")
        .arg(&cur_dir)
        .arg("-I")
        .arg(&out_dir)
        .arg("-o")
        .arg(&obj)
        .arg(&rc_path)
        .output()
        .map_err(|e| format!("не удалось запустить windres ({}): {e}", windres.display()))?;
    if !out.status.success() {
        return Err(format!(
            "windres завершился с ошибкой ({}): {}",
            out.status,
            short_output(&out.stderr, &out.stdout)
        ));
    }

    let len = std::fs::metadata(&obj)
        .map_err(|e| format!("windres не создал {}: {e}", obj.display()))?
        .len();
    if len == 0 {
        return Err(format!("windres создал пустой {}", obj.display()));
    }
    Ok(obj)
}

fn find_windres() -> Result<PathBuf, String> {
    // 1) Explicit override for portable toolchains.
    if let Some(raw) = env::var_os("WINDRES") {
        let raw = raw.to_string_lossy().trim().to_string();
        if !raw.is_empty() {
            let path = PathBuf::from(&raw);
            if !path.is_file() {
                return Err(format!("WINDRES={raw}: файл не найден"));
            }
            probe_windres(&path).map_err(|e| format!("WINDRES={raw}: {e}"))?;
            return Ok(path);
        }
    }
    // 2) On PATH (works when building with MinGW bin prepended).
    let path = PathBuf::from("windres");
    probe_windres(&path).map_err(|e| format!("windres из PATH: {e}"))?;
    Ok(path)
}

fn probe_windres(program: &Path) -> Result<(), String> {
    match Command::new(program).arg("--version").output() {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => Err(format!(
            "`--version` завершился с кодом {}: {}",
            out.status,
            short_output(&out.stderr, &out.stdout)
        )),
        Err(e) => Err(format!("не удалось запустить: {e}")),
    }
}

fn short_output(stderr: &[u8], stdout: &[u8]) -> String {
    let text = |bytes: &[u8]| {
        String::from_utf8_lossy(bytes)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" | ")
    };
    let err = text(stderr);
    let out = text(stdout);
    let combined = match (err.is_empty(), out.is_empty()) {
        (false, false) => format!("{err} / stdout: {out}"),
        (false, true) => err,
        (true, false) => out,
        (true, true) => "вывод пуст".to_string(),
    };
    const MAX_CHARS: usize = 1200;
    if combined.chars().count() > MAX_CHARS {
        let mut truncated: String = combined.chars().take(MAX_CHARS).collect();
        truncated.push('…');
        truncated
    } else {
        combined
    }
}

fn version_parts(version: &str) -> (u64, u64, u64) {
    let numeric = version.split(['-', '+']).next().unwrap_or(version);
    let mut it = numeric.split('.');
    let major = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}
