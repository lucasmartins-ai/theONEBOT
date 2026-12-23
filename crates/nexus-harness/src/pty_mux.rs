//! Pseudo-terminal multiplexer (`portable-pty`) with a bounded ring buffer and
//! live broadcast stream for `PTY_CHUNK` events and Sprint 5 `xterm.js` take-over.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::{broadcast, watch};

/// Default memory cap per PTY session (256 KiB).
pub const DEFAULT_RING_BYTES: usize = 256 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum PtyError {
    #[error("pty error: {0}")]
    Backend(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

/// Fixed-capacity byte ring buffer so long-running CLIs never exhaust RAM.
#[derive(Debug)]
pub struct PtyRingBuffer {
    cap: usize,
    buf: VecDeque<u8>,
}

impl PtyRingBuffer {
    pub fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1024),
            buf: VecDeque::with_capacity(cap.min(8192)),
        }
    }

    pub fn push(&mut self, bytes: &[u8]) {
        if bytes.len() >= self.cap {
            self.buf.clear();
            self.buf.extend(&bytes[bytes.len() - self.cap..]);
            return;
        }
        let excess = (self.buf.len() + bytes.len()).saturating_sub(self.cap);
        for _ in 0..excess {
            self.buf.pop_front();
        }
        self.buf.extend(bytes);
    }

    pub fn snapshot(&self) -> Vec<u8> {
        self.buf.iter().copied().collect()
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
}

pub struct PtySession {
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    ring: Arc<Mutex<PtyRingBuffer>>,
    tx: broadcast::Sender<Vec<u8>>,
    exit_rx: watch::Receiver<Option<u32>>,
}

impl PtySession {
    /// Spawns `program` with `args` inside a real PTY rooted at `cwd`, stripping
    /// ambient API keys when `strip_api_keys` is true.
    pub fn spawn(
        program: &str,
        args: &[String],
        cwd: &Path,
        extra_env: &[(String, String)],
        strip_api_keys: bool,
        ring_cap: usize,
    ) -> Result<Self, PtyError> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: 32,
                cols: 120,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| PtyError::Backend(e.to_string()))?;

        // Prepare master descriptors BEFORE spawning so failures never leak a child.
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| PtyError::Backend(e.to_string()))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| PtyError::Backend(e.to_string()))?;

        let mut cmd = CommandBuilder::new(program);
        cmd.args(args);
        cmd.cwd(cwd);
        if strip_api_keys {
            for k in [
                "ANTHROPIC_API_KEY",
                "OPENAI_API_KEY",
                "CODEX_API_KEY",
                "GEMINI_API_KEY",
                "GOOGLE_API_KEY",
            ] {
                cmd.env_remove(k);
            }
        }
        for (k, v) in extra_env {
            cmd.env(k, v);
        }

        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| PtyError::Backend(e.to_string()))?;
        drop(pair.slave);

        let killer = child.clone_killer();
        let ring = Arc::new(Mutex::new(PtyRingBuffer::new(ring_cap)));
        let (tx, _) = broadcast::channel(128);
        let (exit_tx, exit_rx) = watch::channel(None);

        let ring_c = Arc::clone(&ring);
        let tx_c = tx.clone();
        let reader_handle = std::thread::spawn(move || {
            let mut chunk = [0u8; 4096];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let data = chunk[..n].to_vec();
                        if let Ok(mut g) = ring_c.lock() {
                            g.push(&data);
                            let _ = tx_c.send(data);
                        } else {
                            let _ = tx_c.send(data);
                        }
                    }
                }
            }
        });

        std::thread::spawn(move || {
            let code = child.wait().map(|s| s.exit_code()).unwrap_or(1);
            // Allow the reader thread to finish draining final PTY output before
            // exposing the exit code to `wait()` callers.
            #[cfg(not(windows))]
            let _ = reader_handle.join();
            // ConPTY keeps its pipe open until the session is dropped, so the
            // reader never ends by itself there.
            #[cfg(windows)]
            {
                drop(reader_handle);
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            let _ = exit_tx.send(Some(code));
        });

        Ok(Self {
            master: Mutex::new(pair.master),
            writer: Mutex::new(writer),
            killer: Mutex::new(killer),
            ring,
            tx,
            exit_rx,
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Vec<u8>> {
        self.tx.subscribe()
    }

    /// Atomically snapshots the ring buffer and subscribes to subsequent chunks
    /// under the ring lock so callers neither miss nor duplicate bytes.
    pub fn subscribe_with_snapshot(&self) -> (Vec<u8>, broadcast::Receiver<Vec<u8>>) {
        match self.ring.lock() {
            Ok(g) => (g.snapshot(), self.tx.subscribe()),
            Err(_) => (Vec::new(), self.tx.subscribe()),
        }
    }

    pub fn snapshot(&self) -> Vec<u8> {
        self.ring.lock().map(|g| g.snapshot()).unwrap_or_default()
    }

    /// Returns true once the child process has exited and its PTY output drained.
    pub fn has_exited(&self) -> bool {
        self.exit_rx.borrow().is_some()
    }

    pub fn write_input(&self, bytes: &[u8]) -> Result<(), PtyError> {
        let mut w = self
            .writer
            .lock()
            .map_err(|_| PtyError::Backend("writer lock poisoned".into()))?;
        w.write_all(bytes)?;
        w.flush()?;
        Ok(())
    }

    pub fn resize(&self, rows: u16, cols: u16) -> Result<(), PtyError> {
        let m = self
            .master
            .lock()
            .map_err(|_| PtyError::Backend("master lock poisoned".into()))?;
        m.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| PtyError::Backend(e.to_string()))
    }

    pub fn kill(&self) {
        if let Ok(mut k) = self.killer.lock() {
            let _ = k.kill();
        }
    }

    /// Cancel-safe, repeatable wait returning the exact child exit code after
    /// final PTY output has drained into [`Self::snapshot`].
    pub async fn wait(&self) -> u32 {
        let mut rx = self.exit_rx.clone();
        loop {
            if let Some(code) = *rx.borrow() {
                return code;
            }
            if rx.changed().await.is_err() {
                return 1;
            }
        }
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_buffer_enforces_capacity() {
        let mut rb = PtyRingBuffer::new(1024);
        rb.push(&vec![b'a'; 800]);
        rb.push(&vec![b'b'; 500]);
        assert_eq!(rb.len(), 1024);
        let snap = rb.snapshot();
        assert_eq!(&snap[snap.len() - 500..], &vec![b'b'; 500]);
    }

    // ConPTY waits for a terminal to answer its cursor query; nobody does here.
    #[cfg(unix)]
    #[tokio::test]
    async fn pty_session_captures_output_and_preserves_exit_code() {
        let tmp = tempfile::tempdir().unwrap();
        let sess = PtySession::spawn(
            "/bin/sh",
            &["-c".into(), "echo hello-pty-mux".into()],
            tmp.path(),
            &[],
            true,
            DEFAULT_RING_BYTES,
        )
        .unwrap();
        assert_eq!(sess.wait().await, 0);
        // Repeatable wait returns the same exit code.
        assert_eq!(sess.wait().await, 0);
        let out = String::from_utf8_lossy(&sess.snapshot()).into_owned();
        assert!(out.contains("hello-pty-mux"), "{out:?}");
    }
}
