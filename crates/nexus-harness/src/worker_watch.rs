//! Tells a worker that is still working from one that hung.
//!
//! The CLI prints nothing while a command runs, so its silence alone proves
//! nothing: a healthy build can be quiet for many minutes.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use nexus_protocol::os;

/// Share of one core the programs started by the worker must use to count as
/// work. Idle MCP servers and programs waiting for a lock stay far below it.
const BUSY_SHARE: f64 = 0.02;
/// CPU alone proves less than words or files: a program stuck in a loop uses it
/// too. After this many silence limits with nothing else the worker is hung.
const CPU_ONLY_LIMITS: u32 = 12;
/// The same for files without a word from the CLI: a forgotten server that keeps
/// writing its log would hide a dead worker. Long, because a render writes too.
const FILES_ONLY_LIMITS: u32 = 36;
/// Looks per silence limit.
const LOOKS: u32 = 10;
/// Files checked per look, so a huge folder cannot hold the disk.
const MAX_ENTRIES: usize = 100_000;

/// What the CLI driver reports about a running worker.
#[derive(Debug, Default)]
pub struct WorkerActivity {
    pid: AtomicU32,
    last_output: Mutex<Option<Instant>>,
    /// What the worker started and is still running.
    pub(crate) programs: Arc<Mutex<os::StartedPrograms>>,
}

impl WorkerActivity {
    pub(crate) fn started(&self, pid: u32) {
        self.pid.store(pid, Ordering::Relaxed);
    }

    /// The id may belong to another program from now on.
    pub(crate) fn ended(&self) {
        self.pid.store(0, Ordering::Relaxed);
    }

    pub(crate) fn touch(&self) {
        *self.last_output.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    }

    fn last_output(&self) -> Option<Instant> {
        *self.last_output.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether the model answered at all, so its account works.
    pub fn answered(&self) -> bool {
        self.last_output().is_some()
    }

    /// Returns once the worker has shown no sign of work for `silence`: no output,
    /// no busy program below it and no file changed in `dir`.
    pub(crate) async fn until_hung(&self, dir: &Path, silence: Duration) {
        let look_every = (silence / LOOKS).max(Duration::from_millis(20));
        let begun = Instant::now();
        // Output or files, and then any sign at all.
        let (mut produced, mut alive) = (begun, begun);
        let mut cpu_before: Option<(Instant, HashMap<u32, Duration>)> = None;
        let mut looked_at = SystemTime::now();
        loop {
            tokio::time::sleep(look_every).await;
            let now = Instant::now();
            if let Some(at) = self.last_output() {
                produced = produced.max(at);
                alive = alive.max(at);
            }
            let since = std::mem::replace(&mut looked_at, SystemTime::now());
            let quiet = now.duration_since(produced) >= look_every;
            let pid = Some(self.pid.load(Ordering::Relaxed)).filter(|&p| p > 0);
            let programs = Arc::clone(&self.programs);
            let folder = dir.to_path_buf();
            let (cpu, wrote) = tokio::task::spawn_blocking(move || {
                let cpu = pid.and_then(|_| {
                    let mut programs = programs.lock().unwrap_or_else(|e| e.into_inner());
                    programs.cpu(pid)
                });
                (cpu, quiet && changed_since(&folder, since))
            })
            .await
            .unwrap_or_default();
            let spoke = self.last_output().unwrap_or(begun);
            if wrote && now.duration_since(spoke) < silence * FILES_ONLY_LIMITS {
                produced = now;
                alive = now;
            }
            if let (Some((then, before)), Some(after)) = (&cpu_before, &cpu)
                && is_busy(before, after, now.duration_since(*then))
                && now.duration_since(produced) < silence * CPU_ONLY_LIMITS
            {
                alive = now;
            }
            cpu_before = cpu.map(|c| (now, c));
            // Words that came while looking.
            alive = alive.max(spoke);
            if now.duration_since(alive) >= silence {
                return;
            }
        }
    }
}

fn is_busy(
    before: &HashMap<u32, Duration>,
    after: &HashMap<u32, Duration>,
    elapsed: Duration,
) -> bool {
    let used: Duration = after
        .iter()
        .map(|(pid, cpu)| cpu.saturating_sub(before.get(pid).copied().unwrap_or_default()))
        .sum();
    used > elapsed.mul_f64(BUSY_SHARE)
}

/// Whether a file below `dir` was written after `since`. Links are not followed.
fn changed_since(dir: &Path, since: SystemTime) -> bool {
    let mut left = MAX_ENTRIES;
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if left == 0 {
                return false;
            }
            left -= 1;
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                if !matches!(entry.file_name().to_str(), Some(".git" | "node_modules")) {
                    folders.push(entry.path());
                }
            } else if meta.modified().is_ok_and(|at| at > since) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cpu(rows: &[(u32, u64)]) -> HashMap<u32, Duration> {
        rows.iter()
            .map(|&(pid, ms)| (pid, Duration::from_millis(ms)))
            .collect()
    }

    #[test]
    fn only_real_cpu_use_counts_as_work() {
        let minute = Duration::from_secs(60);
        let before = cpu(&[(1, 5_000), (2, 90_000)]);
        // An idle server and a program that ended.
        assert!(!is_busy(&before, &cpu(&[(1, 5_060)]), minute));
        assert!(is_busy(&before, &cpu(&[(1, 9_000)]), minute));
        // Started since the last look.
        assert!(is_busy(&before, &cpu(&[(1, 5_000), (3, 2_000)]), minute));
    }

    #[test]
    fn file_changes_are_seen_below_the_folder_but_not_in_git() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("a/b")).unwrap();
        std::fs::create_dir_all(dir.path().join(".git")).unwrap();
        let past = SystemTime::now() - Duration::from_secs(60);
        std::fs::write(dir.path().join(".git/index"), "x").unwrap();
        assert!(!changed_since(dir.path(), past));
        std::fs::write(dir.path().join("a/b/frame.png"), "x").unwrap();
        assert!(changed_since(dir.path(), past));
        let future = SystemTime::now() + Duration::from_secs(60);
        assert!(!changed_since(dir.path(), future));
    }

    #[tokio::test]
    async fn a_process_that_only_waits_is_hung_and_output_postpones_it() {
        let dir = tempfile::tempdir().unwrap();
        let silence = Duration::from_millis(500);
        let activity = WorkerActivity::default();
        let begun = Instant::now();
        let talk = async {
            for _ in 0..8 {
                activity.touch();
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        tokio::join!(talk, activity.until_hung(dir.path(), silence));
        assert!(begun.elapsed() >= Duration::from_millis(1_150));
        assert!(activity.answered());
    }

    /// A log that a forgotten server keeps writing must not hide a dead worker.
    #[tokio::test]
    async fn files_alone_do_not_keep_a_silent_worker_forever() {
        let dir = tempfile::tempdir().unwrap();
        let activity = WorkerActivity::default();
        let log = async {
            loop {
                std::fs::write(dir.path().join("server.log"), "x").unwrap();
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let begun = Instant::now();
        tokio::select! {
            () = log => {}
            () = activity.until_hung(dir.path(), Duration::from_millis(50)) => {}
            () = tokio::time::sleep(Duration::from_secs(20)) => panic!("never caught"),
        }
        assert!(begun.elapsed() >= Duration::from_millis(1_500));
    }
}
