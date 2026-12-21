//! Every saved version of a file, kept for a while on this computer. It
//! brings back what neither undo nor Git has.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Versions kept of one file.
const KEEP: usize = 60;
const MAX_SIZE: usize = 1024 * 1024;

fn folder(data: &Path, file: &Path) -> PathBuf {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    file.hash(&mut h);
    data.join("history").join(format!("{:016x}", h.finish()))
}

/// Files with secrets are never copied to another place.
fn is_secret(file: &Path) -> bool {
    let name = file.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let ext = file.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    name.starts_with(".env") || matches!(ext.as_str(), "env" | "pem" | "key" | "p12" | "pfx")
}

/// Keeps `text` as the newest version, if it differs from the one before.
pub fn keep(data: &Path, file: &Path, text: &str) {
    if text.is_empty() || text.len() > MAX_SIZE || is_secret(file) {
        return;
    }
    let old = versions(data, file);
    if old
        .first()
        .is_some_and(|v| std::fs::read_to_string(&v.1).is_ok_and(|t| t == text))
    {
        return;
    }
    let dir = folder(data, file);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let mut now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    while dir.join(now.to_string()).exists() {
        now += 1;
    }
    std::fs::write(dir.join(now.to_string()), text).ok();
    for v in old.iter().skip(KEEP - 1) {
        std::fs::remove_file(&v.1).ok();
    }
}

/// When, and the file that holds the text. The newest first.
pub fn versions(data: &Path, file: &Path) -> Vec<(SystemTime, PathBuf)> {
    let mut out: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(folder(data, file))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let ms: u64 = e.file_name().to_str()?.parse().ok()?;
            Some((UNIX_EPOCH + Duration::from_millis(ms), e.path()))
        })
        .collect();
    out.sort_by_key(|v| std::cmp::Reverse(v.0));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_kept_once_each_and_not_for_ever() {
        let d = crate::project::test_dir("history");
        let f = Path::new("/p/a.txt");
        for t in ["one", "one", "two"] {
            keep(&d, f, t);
        }
        let v = versions(&d, f);
        assert_eq!(v.len(), 2);
        assert_eq!(std::fs::read_to_string(&v[0].1).as_deref().ok(), Some("two"));
        for i in 0..KEEP + 9 {
            keep(&d, f, &i.to_string());
        }
        assert_eq!(versions(&d, f).len(), KEEP);
        keep(&d, Path::new("/p/.env.local"), "KEY=1");
        assert!(versions(&d, Path::new("/p/.env.local")).is_empty());
        std::fs::remove_dir_all(d).ok();
    }
}
