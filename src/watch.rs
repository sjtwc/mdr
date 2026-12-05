//! Poll-based file watching with a quiet-period debounce.
//!
//! Polling keeps the reader dependency-free and handles atomic editor saves,
//! partial writes, and delete/recreate cycles uniformly across platforms.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

/// How often the reader checks watched files.
pub const POLL_INTERVAL: Duration = Duration::from_millis(400);
/// How long fingerprints must stay stable before a reload is triggered.
pub const DEBOUNCE: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fingerprint {
    modified: Option<SystemTime>,
    len: u64,
}

fn fingerprint(path: &Path) -> Option<Fingerprint> {
    let metadata = fs::metadata(path).ok()?;
    Some(Fingerprint {
        modified: metadata.modified().ok(),
        len: metadata.len(),
    })
}

/// Watches a set of files for changes using polling and debounce.
#[derive(Debug)]
pub struct FileWatcher {
    targets: Vec<PathBuf>,
    seen: BTreeMap<PathBuf, Option<Fingerprint>>,
    changed_at: Option<Instant>,
    debounce: Duration,
}

impl FileWatcher {
    /// Seed the baseline from the current filesystem state.
    #[must_use]
    pub fn new(targets: Vec<PathBuf>, debounce: Duration) -> Self {
        let seen = targets
            .iter()
            .map(|path| (path.clone(), fingerprint(path)))
            .collect();
        Self {
            targets,
            seen,
            changed_at: None,
            debounce,
        }
    }

    /// Replace the target list and reseed the baseline.
    pub fn retarget(&mut self, targets: Vec<PathBuf>) {
        self.targets = targets;
        self.seen = self
            .targets
            .iter()
            .map(|path| (path.clone(), fingerprint(path)))
            .collect();
        self.changed_at = None;
    }

    /// Check fingerprints and return `true` once changes have been stable for
    /// the debounce period.
    pub fn poll(&mut self, now: Instant) -> bool {
        let mut observed = false;
        for path in &self.targets {
            let current = fingerprint(path);
            if self.seen.get(path).copied() != Some(current) {
                self.seen.insert(path.clone(), current);
                observed = true;
            }
        }

        if observed {
            self.changed_at = Some(now);
        }

        match self.changed_at {
            Some(changed_at) if now.saturating_duration_since(changed_at) >= self.debounce => {
                self.changed_at = None;
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        time::{Duration, Instant},
    };

    use tempfile::tempdir;

    use super::FileWatcher;

    fn watcher(path: &std::path::Path, debounce_ms: u64) -> FileWatcher {
        FileWatcher::new(vec![path.to_path_buf()], Duration::from_millis(debounce_ms))
    }

    #[test]
    fn ignores_unchanged_files() {
        let dir = tempdir().expect("temp dir");
        let path = dir.path().join("doc.md");
        fs::write(&path, "one").expect("write");

        let mut watcher = watcher(&path, 10);
        let start = Instant::now();
        assert!(!watcher.poll(start));
        assert!(!watcher.poll(start + Duration::from_secs(1)));
    }

    #[test]
    fn detects_a_change_after_the_debounce() {
        let dir = tempdir().expect("temp dir");
        let path = dir.path().join("doc.md");
        fs::write(&path, "one").expect("write");

        let mut watcher = watcher(&path, 10);
        let start = Instant::now();
        fs::write(&path, "one and a longer body").expect("rewrite");

        assert!(!watcher.poll(start));
        assert!(watcher.poll(start + Duration::from_millis(20)));
        assert!(!watcher.poll(start + Duration::from_millis(30)));
    }

    #[test]
    fn partial_changes_restart_the_debounce() {
        let dir = tempdir().expect("temp dir");
        let path = dir.path().join("doc.md");
        fs::write(&path, "one").expect("write");

        let mut watcher = watcher(&path, 50);
        let start = Instant::now();
        fs::write(&path, "two").expect("write two");
        assert!(!watcher.poll(start));

        fs::write(&path, "three with more text").expect("write three");
        assert!(!watcher.poll(start + Duration::from_millis(40)));
        assert!(!watcher.poll(start + Duration::from_millis(60)));
        assert!(watcher.poll(start + Duration::from_millis(100)));
    }

    #[test]
    fn detects_delete_and_recreate() {
        let dir = tempdir().expect("temp dir");
        let path = dir.path().join("doc.md");
        fs::write(&path, "one").expect("write");

        let mut watcher = watcher(&path, 10);
        let start = Instant::now();
        fs::remove_file(&path).expect("remove");
        assert!(!watcher.poll(start));
        assert!(watcher.poll(start + Duration::from_millis(20)));

        fs::write(&path, "recreated with text").expect("recreate");
        assert!(!watcher.poll(start + Duration::from_millis(30)));
        assert!(watcher.poll(start + Duration::from_millis(50)));
    }

    #[test]
    fn retarget_seeds_a_new_baseline() {
        let dir = tempdir().expect("temp dir");
        let first = dir.path().join("first.md");
        let second = dir.path().join("second.md");
        fs::write(&first, "one").expect("write first");
        fs::write(&second, "two").expect("write second");

        let mut watcher = watcher(&first, 10);
        let start = Instant::now();
        assert!(!watcher.poll(start));

        fs::write(&second, "two with more text").expect("rewrite second");
        watcher.retarget(vec![second]);
        assert!(!watcher.poll(start + Duration::from_millis(20)));
    }
}
