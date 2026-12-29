//! Live `claude` processes kept between turns of a dashboard session.
//!
//! Spawning `claude -p --resume` for every message loads the whole profile
//! (MCP servers, plugins, hooks) again and waits for the process to exit:
//! measured 2026-12-20 at 5.9-7.5 s to first token and 7.7-9.9 s per turn on a
//! trivial reply. A process started with `--input-format stream-json` stays up
//! after its `result` line and takes the next message on stdin: 1.5-2.0 s to
//! first token. This pool keeps those processes for a short idle window.
//!
//! A process is reused only when nothing else wrote the session meanwhile: the
//! session file must still have the size and mtime it had after our last turn.
//! Otherwise (the same session continued in a terminal or the desktop app) it
//! is killed and the turn resumes from disk as before.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use tokio::io::{BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::task::JoinHandle;

/// Idle processes older than this are killed (they hold the profile's MCP servers).
pub(crate) const LIVE_IDLE_TTL: Duration = Duration::from_secs(15 * 60);
/// At most this many idle processes are kept by default; the oldest goes first.
pub(crate) const MAX_LIVE_PROCESSES: usize = 6;

fn max_live_processes() -> usize {
    if cfg!(test) {
        return MAX_LIVE_PROCESSES;
    }
    std::env::var("NEXUS_MAX_LIVE_CLAUDE_PROCESSES")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .map_or(MAX_LIVE_PROCESSES, |v| v.clamp(1, 12))
}

/// Everything that fixes how a `claude` process was started.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct LiveKey {
    pub session_id: String,
    pub repo_path: String,
    pub config_dir: Option<PathBuf>,
    pub add_dir: Option<PathBuf>,
    /// `--model` / `--effort` the process was started with: a turn asking for
    /// another model or effort never reuses it.
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// Size and mtime (ns) of the session's `.jsonl` file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SessionFingerprint {
    pub len: u64,
    pub mtime_ns: i128,
}

pub(crate) struct LiveClaude {
    pub child: Child,
    pub stdin: ChildStdin,
    pub lines: Lines<BufReader<ChildStdout>>,
    pub stderr_task: JoinHandle<String>,
    /// Kills the whole process group on drop (MCP servers included).
    pub guard: crate::sessions::ChildProcessGroupGuard,
    pub fingerprint: SessionFingerprint,
    pub idle_since: Instant,
}

// No `Drop` impl, so a turn can move the fields out. Dropping one kills it:
// `guard` SIGKILLs the process group and `child` was spawned `kill_on_drop`;
// the stderr reader then ends at EOF.

impl LiveClaude {
    fn reusable(&mut self, fingerprint: Option<SessionFingerprint>, now: Instant) -> bool {
        now.duration_since(self.idle_since) < LIVE_IDLE_TTL
            && fingerprint == Some(self.fingerprint)
            && matches!(self.child.try_wait(), Ok(None))
    }
}

fn pool() -> &'static Mutex<HashMap<LiveKey, LiveClaude>> {
    static POOL: OnceLock<Mutex<HashMap<LiveKey, LiveClaude>>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Takes the idle process for `key` when it can serve the next turn. A stale
/// one (session written elsewhere, expired, or exited) is killed and `None`
/// returned, so the caller spawns a fresh `--resume`.
pub(crate) fn take(key: &LiveKey, fingerprint: Option<SessionFingerprint>) -> Option<LiveClaude> {
    let mut live = pool().lock().ok()?.remove(key)?;
    if live.reusable(fingerprint, Instant::now()) {
        Some(live)
    } else {
        None
    }
}

/// Parks a process after a clean turn, evicting expired ones and, past
/// `max_live_processes()`, the longest idle. Dropped entries are killed after
/// the lock is released.
pub(crate) fn put(key: LiveKey, live: LiveClaude) {
    ensure_reaper();
    let keep = max_live_processes().saturating_sub(1);
    let evicted = {
        let Ok(mut map) = pool().lock() else { return };
        let mut out = evict_locked(&mut map, Instant::now(), keep);
        if let Some(old) = map.insert(key, live) {
            out.push(old);
        }
        out
    };
    drop(evicted);
}

fn evict_locked(
    map: &mut HashMap<LiveKey, LiveClaude>,
    now: Instant,
    keep: usize,
) -> Vec<LiveClaude> {
    let mut out = Vec::new();
    let expired: Vec<LiveKey> = map
        .iter()
        .filter(|(_, l)| now.duration_since(l.idle_since) >= LIVE_IDLE_TTL)
        .map(|(k, _)| k.clone())
        .collect();
    for k in expired {
        out.extend(map.remove(&k));
    }
    while map.len() > keep {
        let Some(oldest) = map
            .iter()
            .min_by_key(|(_, l)| l.idle_since)
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        out.extend(map.remove(&oldest));
    }
    out
}

/// One background task kills expired processes even when no new turn comes.
fn ensure_reaper() {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.get().is_some() || tokio::runtime::Handle::try_current().is_err() {
        return;
    }
    if STARTED.set(()).is_err() {
        return;
    }
    tokio::spawn(async {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        loop {
            tick.tick().await;
            let evicted = match pool().lock() {
                Ok(mut map) => evict_locked(&mut map, Instant::now(), max_live_processes()),
                Err(_) => Vec::new(),
            };
            drop(evicted);
        }
    });
}

/// The stream-json user line `claude --input-format stream-json` reads.
pub(crate) fn user_message_line(text: &str) -> String {
    let mut line = serde_json::json!({
        "type": "user",
        "message": { "role": "user", "content": text },
    })
    .to_string();
    line.push('\n');
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;
    use tokio::io::AsyncBufReadExt;

    async fn spawn_sleeper() -> LiveClaude {
        // Both wait for input for as long as stdin stays open.
        let program = if cfg!(windows) { "cmd.exe" } else { "/bin/cat" };
        let mut cmd = tokio::process::Command::new(program);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);
        let mut child = cmd.spawn().unwrap();
        let guard = crate::sessions::ChildProcessGroupGuard::new(child.id());
        let stdin = child.stdin.take().unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        LiveClaude {
            child,
            stdin,
            lines,
            stderr_task: tokio::spawn(async { String::new() }),
            guard,
            fingerprint: SessionFingerprint {
                len: 10,
                mtime_ns: 1,
            },
            idle_since: Instant::now(),
        }
    }

    fn key(sid: &str) -> LiveKey {
        LiveKey {
            session_id: sid.into(),
            repo_path: "/r".into(),
            config_dir: None,
            add_dir: None,
            model: None,
            effort: None,
        }
    }

    #[test]
    fn user_line_is_one_json_object() {
        let line = user_message_line("oi \"aspas\"\nlinha");
        assert!(line.ends_with('\n') && line.matches('\n').count() == 1);
        let v: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(v["type"], "user");
        assert_eq!(v["message"]["content"], "oi \"aspas\"\nlinha");
    }

    #[tokio::test]
    async fn reuse_requires_same_fingerprint_and_live_process() {
        let fp = SessionFingerprint {
            len: 10,
            mtime_ns: 1,
        };
        put(key("pool-a"), spawn_sleeper().await);
        assert!(take(&key("pool-a"), Some(fp)).is_some());
        // Taken out: a second caller finds nothing.
        assert!(take(&key("pool-a"), Some(fp)).is_none());

        put(key("pool-b"), spawn_sleeper().await);
        let moved = SessionFingerprint {
            len: 11,
            mtime_ns: 2,
        };
        assert!(take(&key("pool-b"), Some(moved)).is_none());
        // A stale entry is dropped, not kept for later.
        assert!(take(&key("pool-b"), Some(fp)).is_none());

        let mut dead = spawn_sleeper().await;
        dead.child.start_kill().unwrap();
        let _ = dead.child.wait().await;
        put(key("pool-c"), dead);
        assert!(take(&key("pool-c"), Some(fp)).is_none());
    }

    #[tokio::test]
    async fn model_or_effort_change_never_reuses_a_process() {
        let fp = SessionFingerprint {
            len: 10,
            mtime_ns: 1,
        };
        let opus_xhigh = LiveKey {
            model: Some("claude-opus-5-6".into()),
            effort: Some("xhigh".into()),
            ..key("pool-iso")
        };
        put(opus_xhigh.clone(), spawn_sleeper().await);
        // Same session, default model/effort: not served by the Opus process.
        assert!(take(&key("pool-iso"), Some(fp)).is_none());
        let other_effort = LiveKey {
            effort: Some("high".into()),
            ..opus_xhigh.clone()
        };
        assert!(take(&other_effort, Some(fp)).is_none());
        let other_model = LiveKey {
            model: Some("claude-sonnet-5-5".into()),
            ..opus_xhigh.clone()
        };
        assert!(take(&other_model, Some(fp)).is_none());
        assert!(take(&opus_xhigh, Some(fp)).is_some());
    }

    #[tokio::test]
    async fn eviction_keeps_the_most_recent_and_drops_expired() {
        let mut map = HashMap::new();
        let now = Instant::now();
        for (i, age) in [(0u64, 30u64), (1, 20), (2, 10)] {
            let mut l = spawn_sleeper().await;
            l.idle_since = now - Duration::from_secs(age);
            map.insert(key(&format!("e{i}")), l);
        }
        let mut old = spawn_sleeper().await;
        old.idle_since = now - LIVE_IDLE_TTL - Duration::from_secs(1);
        map.insert(key("expired"), old);

        let evicted = evict_locked(&mut map, now, 2);
        assert_eq!(evicted.len(), 2);
        assert!(map.contains_key(&key("e1")) && map.contains_key(&key("e2")));
    }
}
