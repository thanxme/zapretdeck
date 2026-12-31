//! ZIP extraction on the `zip` crate, replacing `tar.exe -xf`.
use super::*;
use std::io::copy;

/// Extracts a zip archive into `dest`. Entries with absolute paths or `..`
/// components are rejected, existing files are overwritten, symlink entries
/// are skipped.
pub fn extract_zip(zip_path: &Path, dest: &Path) -> Result<(), String> {
    let file = fs::File::open(zip_path).map_err(|e| format!("open zip: {e}"))?;
    let mut archive = ::zip::ZipArchive::new(file).map_err(|e| format!("zip: {e}"))?;
    fs::create_dir_all(dest).map_err(|e| format!("create dir: {e}"))?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("zip entry {i}: {e}"))?;
        let Some(rel) = entry.enclosed_name() else {
            return Err(format!("unsafe path in archive: {}", entry.name()));
        };
        let out_path = dest.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)
                .map_err(|e| format!("mkdir {}: {e}", rel.display()))?;
            continue;
        }
        // Skip symlink entries: they could point outside the destination.
        if let Some(mode) = entry.unix_mode() {
            if mode & 0o170000 == 0o120000 {
                continue;
            }
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
        }
        let mut out = fs::File::create(&out_path)
            .map_err(|e| format!("create {}: {e}", out_path.display()))?;
        copy(&mut entry, &mut out).map_err(|e| format!("extract {}: {e}", rel.display()))?;
    }
    Ok(())
}
