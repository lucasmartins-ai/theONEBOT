//! Live PTY session hub backing `/api/v1/tasks/{id}/pty` WebSockets and
//! interactive "Assumir Controle" from the X-Ray Dashboard.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use nexus_harness::{DEFAULT_RING_BYTES, PtyError, PtySession};

const MAX_LIVE_PTYS: usize = 8;

#[derive(Debug, thiserror::Error)]
pub enum PtyHubError {
    #[error("invalid session id `{0}`")]
    InvalidSessionId(String),
    #[error("max concurrent PTY sessions ({0}) reached")]
    MaxSessionsReached(usize),
    #[error(transparent)]
    Spawn(#[from] PtyError),
}

struct PtyEntry {
    task_id: Option<String>,
    session: Arc<PtySession>,
}

#[derive(Clone, Default)]
pub struct PtyHub {
    sessions: Arc<Mutex<HashMap<String, PtyEntry>>>,
}

impl PtyHub {
    pub fn new() -> Self {
        Self::default()
    }

    fn prune_locked(map: &mut HashMap<String, PtyEntry>) {
        map.retain(|_, entry| !entry.session.has_exited());
    }

    pub fn get(&self, id: &str) -> Option<Arc<PtySession>> {
        let mut g = self.sessions.lock().ok()?;
        Self::prune_locked(&mut g);
        g.get(id).map(|e| Arc::clone(&e.session))
    }

    pub fn list_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .sessions
            .lock()
            .map(|mut g| {
                Self::prune_locked(&mut g);
                g.keys().cloned().collect()
            })
            .unwrap_or_default();
        ids.sort();
        ids
    }

    /// Spawns (or replaces) a live interactive shell PTY under `session_id`
    /// rooted at `cwd`, capped at [`MAX_LIVE_PTYS`] concurrent live sessions.
    /// Exited shells are reaped automatically, and the hub mutex is never held
    /// across the blocking OS `openpty` / `spawn` syscall.
    pub fn spawn_shell(
        &self,
        session_id: &str,
        cwd: &Path,
    ) -> Result<Arc<PtySession>, PtyHubError> {
        self.spawn_shell_for_task(session_id, None, cwd)
    }

    pub fn spawn_shell_for_task(
        &self,
        session_id: &str,
        task_id: Option<&str>,
        cwd: &Path,
    ) -> Result<Arc<PtySession>, PtyHubError> {
        if session_id.is_empty()
            || session_id.len() > 64
            || !session_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(PtyHubError::InvalidSessionId(session_id.to_owned()));
        }

        {
            let mut map = self
                .sessions
                .lock()
                .map_err(|_| PtyError::Backend("pty hub lock poisoned".into()))?;
            Self::prune_locked(&mut map);
            if !map.contains_key(session_id) && map.len() >= MAX_LIVE_PTYS {
                return Err(PtyHubError::MaxSessionsReached(MAX_LIVE_PTYS));
            }
        }

        // launchd does not export $SHELL, so this used to fall back to a bare
        // `/bin/sh` without the owner's PATH or profile. Use the real macOS login
        // shell (`-l` sources .zprofile/.zshrc) so the dashboard terminal behaves
        // like Terminal.app on the Mac.
        #[cfg(windows)]
        let shell = {
            let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
            format!(r"{root}\System32\WindowsPowerShell\v1.0\powershell.exe")
        };
        #[cfg(not(windows))]
        let shell = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.trim().is_empty() && Path::new(s).is_file())
            .or_else(|| {
                ["/bin/zsh", "/bin/bash"]
                    .into_iter()
                    .find(|s| Path::new(s).is_file())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "/bin/sh".to_owned());
        let env = [
            #[cfg(not(windows))]
            ("SHELL".to_owned(), shell.clone()),
            ("TERM".to_owned(), "xterm-256color".to_owned()),
            ("COLORTERM".to_owned(), "truecolor".to_owned()),
        ];

        let session = Arc::new(PtySession::spawn(
            &shell,
            &[if cfg!(windows) { "-NoLogo" } else { "-l" }.to_owned()],
            cwd,
            &env,
            true,
            DEFAULT_RING_BYTES,
        )?);

        let replaced = {
            let mut map = self
                .sessions
                .lock()
                .map_err(|_| PtyError::Backend("pty hub lock poisoned".into()))?;
            Self::prune_locked(&mut map);
            if !map.contains_key(session_id) && map.len() >= MAX_LIVE_PTYS {
                drop(map);
                session.kill();
                return Err(PtyHubError::MaxSessionsReached(MAX_LIVE_PTYS));
            }
            map.insert(
                session_id.to_owned(),
                PtyEntry {
                    task_id: task_id.map(str::to_owned),
                    session: Arc::clone(&session),
                },
            )
        };
        if let Some(old) = replaced {
            old.session.kill();
        }
        Ok(session)
    }

    pub fn remove(&self, id: &str) -> bool {
        let removed: Vec<PtyEntry> = self
            .sessions
            .lock()
            .map(|mut map| {
                let matched_keys: Vec<String> = map
                    .iter()
                    .filter(|(k, e)| k.as_str() == id || e.task_id.as_deref() == Some(id))
                    .map(|(k, _)| k.clone())
                    .collect();
                matched_keys
                    .into_iter()
                    .filter_map(|k| map.remove(&k))
                    .collect()
            })
            .unwrap_or_default();
        if removed.is_empty() {
            return false;
        }
        for entry in removed {
            entry.session.kill();
        }
        true
    }

    pub fn kill_all(&self) {
        let drained: Vec<_> = self
            .sessions
            .lock()
            .map(|mut map| map.drain().map(|(_, entry)| entry.session).collect())
            .unwrap_or_default();
        for sess in drained {
            sess.kill();
        }
    }
}
