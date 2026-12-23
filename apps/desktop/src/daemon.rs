//! Owns the bundled `nexus-daemon` process: seeds a per-user home, starts the
//! daemon there, waits until it answers, and stops it when the app exits.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const DEFAULT_BIND: &str = "127.0.0.1:4747";
const READY_TIMEOUT: Duration = Duration::from_secs(60);
#[cfg(unix)]
const STOP_GRACE: Duration = Duration::from_secs(12);
/// A slow or stuck shell profile must not keep the app from opening.
#[cfg(unix)]
const SHELL_PATH_TIMEOUT: Duration = Duration::from_secs(5);

/// First-run config, neutral on purpose: CLI subscriptions only, no paths, no
/// accounts, no memory vault. The daemon reads `*.toml` when no `*.local.toml`
/// exists, so a user can override any file without the app touching it.
const SEEDS: [(&str, &str); 3] = [
    ("accounts", include_str!("../seed/accounts.toml")),
    ("routing", include_str!("../seed/routing.toml")),
    ("policies", include_str!("../seed/policies.toml")),
];

/// Per-user data directory, or `THEONEBOT_HOME` when set (tests, power users).
pub fn resolve_home() -> Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("THEONEBOT_HOME").filter(|v| !v.is_empty()) {
        // Absolute, because the daemon runs with the home as its working
        // directory and would resolve a relative path twice.
        return std::path::absolute(&p).map_err(|e| format!("THEONEBOT_HOME: {e}"));
    }
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library").join("Application Support"))
    } else if cfg!(windows) {
        env("LOCALAPPDATA")
    } else {
        env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local").join("share")))
    };
    base.map(|b| b.join("theONEBOT"))
        .ok_or_else(|| "cannot find a per-user data directory".to_owned())
}

/// Creates `config/` and `runtime/logs/` and writes the seed files that are
/// missing. Existing files are never touched.
pub fn seed_home(home: &Path) -> std::io::Result<()> {
    let config = home.join("config");
    fs::create_dir_all(&config)?;
    fs::create_dir_all(home.join("runtime").join("logs"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(home, fs::Permissions::from_mode(0o700))?;
    }
    for (name, body) in SEEDS {
        let exists = ["local.toml", "toml", "example.toml"]
            .iter()
            .any(|ext| config.join(format!("{name}.{ext}")).is_file());
        if !exists {
            fs::write(config.join(format!("{name}.toml")), body)?;
        }
    }
    Ok(())
}

/// Reads `[network] bind_addr` with the daemon's lookup order (local, plain,
/// example) and refuses anything that is not loopback.
pub fn bind_addr(home: &Path) -> Result<SocketAddr, String> {
    let config = home.join("config");
    let mut raw = DEFAULT_BIND.to_owned();
    if let Some(p) = ["local.toml", "toml", "example.toml"]
        .iter()
        .map(|ext| config.join(format!("policies.{ext}")))
        .find(|p| p.is_file())
    {
        let text = fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        let table: toml::Table =
            toml::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))?;
        if let Some(b) = table
            .get("network")
            .and_then(|n| n.get("bind_addr"))
            .and_then(|b| b.as_str())
        {
            raw = b.to_owned();
        }
    }
    let addr: SocketAddr = raw.parse().map_err(|e| format!("bind_addr `{raw}`: {e}"))?;
    if !addr.ip().is_loopback() {
        return Err(format!("bind_addr `{raw}` is not a loopback address"));
    }
    Ok(addr)
}

/// Origin the window shows: the literal address the daemon listens on. A host name such
/// as `x.localhost` may resolve to `::1` first, where a program of another account on
/// this computer could be listening for the token.
pub fn dashboard_origin(addr: SocketAddr) -> String {
    format!("http://{addr}")
}

/// The token rides in the URL fragment, which is never sent over HTTP; the
/// dashboard stores it and strips it from the address.
pub fn dashboard_url(origin: &str, token: &str) -> String {
    format!("{origin}/#token={token}")
}

/// The daemon ships next to this executable (`Contents/MacOS` on macOS).
pub fn sidecar_path() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let path = exe
        .parent()
        .ok_or_else(|| "executable has no parent directory".to_owned())?
        .join(format!("nexus-daemon{}", std::env::consts::EXE_SUFFIX));
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!("bundled daemon not found at {}", path.display()))
    }
}

pub fn port_in_use(addr: SocketAddr) -> bool {
    TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok()
}

/// One app per home: a second launch must not start a second daemon. The lock
/// is released by the OS when the process ends, crash included.
pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    pub fn acquire(home: &Path) -> Result<Option<Self>, String> {
        let path = home.join("runtime").join("desktop.lock");
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { _file: file })),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(e)) => Err(format!("{}: {e}", path.display())),
        }
    }
}

/// Shared between the startup thread and the event loop. The daemon is
/// spawned and parked while the lock is held, and the exit path sets
/// `closing` under the same lock, so a window closed mid-startup can never
/// leave a daemon behind.
#[derive(Default)]
pub struct Slot {
    closing: bool,
    daemon: Option<Daemon>,
}

/// PATH for the daemon. An app opened from Finder or a desktop menu inherits
/// little more than `/usr/bin:/bin`, so the CLIs the user installed, and the
/// `node` some of them run on, would not be found. The user's own shell comes
/// first, then the inherited PATH, then the usual install folders.
pub fn daemon_path() -> Option<OsString> {
    #[cfg(unix)]
    let from_shell = login_shell_path(&user_shell(), SHELL_PATH_TIMEOUT);
    #[cfg(not(unix))]
    let from_shell: Option<OsString> = None;
    // On Windows HOME is at most a Git or MSYS leftover.
    let keys = if cfg!(windows) { ["USERPROFILE", "HOME"] } else { ["HOME", "USERPROFILE"] };
    let home = keys.into_iter().find_map(std::env::var_os);
    merge_paths(
        from_shell.as_deref(),
        std::env::var_os("PATH").as_deref(),
        home.as_deref().map(Path::new),
    )
}

/// Joins the three sources in order, absolute folders only, no repeats.
fn merge_paths(
    shell: Option<&OsStr>,
    inherited: Option<&OsStr>,
    home: Option<&Path>,
) -> Option<OsString> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let listed = [shell, inherited].into_iter().flatten().flat_map(std::env::split_paths);
    // Where npm and the Antigravity installer put commands on Windows.
    let windows: &[&str] =
        if cfg!(windows) { &["AppData/Roaming/npm", ".gemini/bin"] } else { &[] };
    let per_user = [".local/bin", ".bun/bin", ".npm-global/bin", ".cargo/bin", "bin"]
        .into_iter()
        .chain(windows.iter().copied())
        .filter_map(|rel| home.map(|h| h.join(rel)));
    let system: &[&str] =
        if cfg!(unix) { &["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] } else { &[] };
    for d in listed.chain(per_user).chain(system.iter().map(PathBuf::from)) {
        if d.is_absolute() && !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    std::env::join_paths(dirs).ok()
}

#[cfg(unix)]
fn user_shell() -> PathBuf {
    std::env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            PathBuf::from(if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/sh" })
        })
}

/// Asks the user's shell, started the way a terminal starts it, for its PATH.
/// A plain `sh` prints it, so fish and the POSIX shells answer alike; the
/// marker keeps whatever the profile prints out of the answer.
#[cfg(unix)]
fn login_shell_path(shell: &Path, timeout: Duration) -> Option<OsString> {
    use std::io::{BufRead, BufReader};
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::process::CommandExt;

    const MARK: &[u8] = b"__THEONEBOT_PATH__";
    let mut cmd = Command::new(shell);
    cmd.args(["-i", "-l", "-c"])
        .arg(r#"/bin/sh -c 'printf "\n__THEONEBOT_PATH__%s\n" "$PATH"'"#)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // SAFETY: setsid(2) is async-signal-safe. In a session of its own the
    // interactive shell cannot grab the terminal the app was started from.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    // Stops at the marker, not at EOF: a helper started by the profile can
    // keep the pipe open for as long as it lives.
    std::thread::spawn(move || {
        let path = BufReader::new(stdout)
            .split(b'\n')
            .map_while(Result::ok)
            .find_map(|line| line.strip_prefix(MARK).map(|v| OsString::from_vec(v.to_vec())));
        let _ = tx.send(path);
    });
    let path = rx.recv_timeout(timeout).ok().flatten();
    let grace = Instant::now() + Duration::from_millis(500);
    while path.is_some() && Instant::now() < grace {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return path;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    if let Ok(pid) = i32::try_from(child.id()) {
        // SAFETY: kill(2) on the process group of our own, not yet reaped, child.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    let _ = child.wait();
    path
}

/// Spawns the daemon straight into the slot, unless the app is closing.
/// `path` is resolved by the caller, before the lock: see [`daemon_path`].
pub fn spawn_into(
    slot: &Mutex<Slot>,
    bin: &Path,
    home: &Path,
    path: Option<&OsStr>,
) -> Result<u32, String> {
    let mut s = slot.lock().map_err(|_| "daemon slot poisoned".to_owned())?;
    if s.closing {
        return Err("the app is closing".to_owned());
    }
    let d = Daemon::spawn(bin, home, path)?;
    let pid = d.child.id();
    s.daemon = Some(d);
    Ok(pid)
}

/// Waits until the daemon we started says the port is its own (`runtime/daemon.ready`)
/// and `GET /api/v1/health` answers 200. Gives up when the daemon exits, the app starts
/// closing, or the timeout passes.
pub fn wait_ready(slot: &Mutex<Slot>, home: &Path, addr: SocketAddr) -> Result<(), String> {
    let deadline = Instant::now() + READY_TIMEOUT;
    let ready = ready_file(home);
    loop {
        let pid = {
            let mut s = slot.lock().map_err(|_| "daemon slot poisoned".to_owned())?;
            let Some(d) = s.daemon.as_mut() else {
                return Err("the app is closing".to_owned());
            };
            if let Ok(Some(status)) = d.child.try_wait() {
                return Err(format!("daemon exited during startup ({status})"));
            }
            d.child.id()
        };
        let ours = fs::read_to_string(&ready).is_ok_and(|s| s == format!("{pid} {addr}"));
        if ours && health_ok(addr) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "daemon did not answer on {addr} within {}s",
                READY_TIMEOUT.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

fn ready_file(home: &Path) -> PathBuf {
    home.join("runtime").join("daemon.ready")
}

/// Exit path: blocks any later spawn and stops the running daemon.
pub fn shutdown(slot: &Mutex<Slot>) {
    let taken = match slot.lock() {
        Ok(mut s) => {
            s.closing = true;
            s.daemon.take()
        }
        Err(p) => p.into_inner().daemon.take(),
    };
    if let Some(d) = taken {
        d.stop();
    }
}

pub struct Daemon {
    child: Child,
    #[cfg(windows)]
    _job: win::Job,
}

impl Daemon {
    pub fn spawn(bin: &Path, home: &Path, path: Option<&OsStr>) -> Result<Self, String> {
        let log_path = home.join("runtime").join("logs").join("desktop-daemon.log");
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .map_err(|e| format!("{}: {e}", log_path.display()))?;
        let log_err = log.try_clone().map_err(|e| e.to_string())?;
        // Left by an earlier run, whose process id could come back.
        let stale = ready_file(home);
        if let Err(e) = fs::remove_file(&stale)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(format!("{}: {e}", stale.display()));
        }
        let mut cmd = Command::new(bin);
        cmd.current_dir(home)
            .env("NEXUS_HOME", home)
            // Unix: the daemon shuts itself down when this app dies, even on a
            // force kill that skips our exit path.
            .env("NEXUS_WATCH_PARENT_PID", "1")
            .env_remove("NEXUS_START_WHATSAPP")
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(log_err));
        if let Some(path) = path {
            cmd.env("PATH", path);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        #[allow(unused_mut)]
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("start {}: {e}", bin.display()))?;
        // Windows: a kill-on-close job object plays the role of the parent watch.
        #[cfg(windows)]
        let _job = match win::Job::kill_on_close(&child) {
            Ok(job) => job,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };
        Ok(Self {
            child,
            #[cfg(windows)]
            _job,
        })
    }

    /// Graceful stop on unix (SIGTERM, then the daemon's own drain), kill after
    /// the grace period or right away on Windows.
    pub fn stop(mut self) {
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        #[cfg(unix)]
        {
            if let Ok(pid) = i32::try_from(self.child.id()) {
                // SAFETY: kill(2) on the pid of our own, not yet reaped, child.
                unsafe {
                    libc::kill(pid, libc::SIGTERM);
                }
            }
            let deadline = Instant::now() + STOP_GRACE;
            while Instant::now() < deadline {
                if matches!(self.child.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn health_ok(addr: SocketAddr) -> bool {
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(500)) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let req = format!("GET /api/v1/health HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    if s.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut buf = [0u8; 16];
    let n = s.read(&mut buf).unwrap_or(0);
    buf[..n].starts_with(b"HTTP/1.1 200") || buf[..n].starts_with(b"HTTP/1.0 200")
}

pub fn read_token(home: &Path) -> Result<String, String> {
    let path = home.join("runtime").join(".daemon-token");
    let token = fs::read_to_string(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .trim()
        .to_owned();
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) {
        return Err(format!("{} is empty or malformed", path.display()));
    }
    Ok(token)
}

#[cfg(windows)]
mod win {
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    pub struct Job(HANDLE);

    // SAFETY: a job handle is a kernel object handle, usable from any thread.
    unsafe impl Send for Job {}

    impl Job {
        /// The daemon dies with the last handle to this job, i.e. with the app.
        pub fn kill_on_close(child: &Child) -> Result<Self, String> {
            // SAFETY: documented Win32 calls on a fresh job and our own child.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return Err("CreateJobObjectW failed".to_owned());
                }
                let job = Job(job);
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                if SetInformationJobObject(
                    job.0,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                ) == 0
                {
                    return Err("SetInformationJobObject failed".to_owned());
                }
                if AssignProcessToJobObject(job.0, child.as_raw_handle() as HANDLE) == 0 {
                    return Err("AssignProcessToJobObject failed".to_owned());
                }
                Ok(job)
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: closing the handle we created exactly once.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("theonebot-desktop-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("config")).unwrap();
        dir
    }

    #[test]
    fn seed_writes_missing_files_and_keeps_existing_ones() {
        let dir = temp_home("seed");
        fs::write(
            dir.join("config/policies.local.toml"),
            "[network]\nbind_addr = \"127.0.0.1:5858\"\n",
        )
        .unwrap();
        seed_home(&dir).unwrap();
        assert!(dir.join("config/accounts.toml").is_file());
        assert!(dir.join("config/routing.toml").is_file());
        assert!(!dir.join("config/policies.toml").exists());
        assert_eq!(bind_addr(&dir).unwrap(), "127.0.0.1:5858".parse().unwrap());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bind_addr_defaults_and_rejects_non_loopback() {
        let dir = temp_home("bind");
        assert_eq!(bind_addr(&dir).unwrap(), DEFAULT_BIND.parse().unwrap());
        fs::write(
            dir.join("config/policies.toml"),
            "[network]\nbind_addr = \"0.0.0.0:4747\"\n",
        )
        .unwrap();
        assert!(bind_addr(&dir).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn second_lock_on_same_home_is_refused() {
        let dir = temp_home("lock");
        fs::create_dir_all(dir.join("runtime")).unwrap();
        let first = InstanceLock::acquire(&dir).unwrap();
        assert!(first.is_some());
        assert!(InstanceLock::acquire(&dir).unwrap().is_none());
        drop(first);
        assert!(InstanceLock::acquire(&dir).unwrap().is_some());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn origin_is_the_literal_address() {
        assert_eq!(dashboard_origin("127.0.0.1:4747".parse().unwrap()), "http://127.0.0.1:4747");
        assert_eq!(dashboard_origin("[::1]:4747".parse().unwrap()), "http://[::1]:4747");
    }

    /// Another program answers on the port while our daemon is still starting: the
    /// window must not open with the token until our own process claims the port.
    #[cfg(unix)]
    #[test]
    fn waits_for_our_own_daemon() {
        let dir = temp_home("ready");
        fs::create_dir_all(dir.join("runtime").join("logs")).unwrap();
        let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = other.local_addr().unwrap();
        std::thread::spawn(move || {
            for mut s in other.incoming().flatten() {
                let _ = s.read(&mut [0u8; 512]);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
            }
        });
        assert!(health_ok(addr));
        let slot = Mutex::new(Slot::default());
        let sh = fake_shell(&dir, "sleep 1");
        spawn_into(&slot, &sh, &dir, None).unwrap();
        assert!(wait_ready(&slot, &dir, addr).unwrap_err().contains("exited"));
        let sh = fake_shell(&dir, &format!("printf '%s {addr}' $$ > runtime/daemon.ready; sleep 30"));
        spawn_into(&slot, &sh, &dir, None).unwrap();
        wait_ready(&slot, &dir, addr).unwrap();
        shutdown(&slot);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn closing_slot_refuses_spawn() {
        let slot = Mutex::new(Slot::default());
        shutdown(&slot);
        let err = spawn_into(&slot, Path::new("/nonexistent"), Path::new("/"), None).unwrap_err();
        assert!(err.contains("closing"));
    }

    #[cfg(unix)]
    #[test]
    fn paths_merge_in_order_without_repeats() {
        let p = merge_paths(
            Some(OsStr::new("/nvm/bin:/usr/bin")),
            Some(OsStr::new("/usr/bin:relative:/sbin")),
            Some(Path::new("/home/me")),
        )
        .unwrap();
        let dirs: Vec<_> = std::env::split_paths(&p).collect();
        assert_eq!(dirs[..3], ["/nvm/bin", "/usr/bin", "/sbin"].map(PathBuf::from));
        assert!(dirs.contains(&PathBuf::from("/home/me/.local/bin")));
        assert!(!dirs.contains(&PathBuf::from("relative")));
        assert_eq!(dirs.iter().filter(|d| *d == Path::new("/usr/bin")).count(), 1);
    }

    #[cfg(unix)]
    fn fake_shell(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let sh = dir.join("fake-shell");
        fs::write(&sh, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&sh, fs::Permissions::from_mode(0o755)).unwrap();
        sh
    }

    #[cfg(unix)]
    #[test]
    fn shell_path_ignores_profile_noise_and_lingering_helpers() {
        let dir = temp_home("shell");
        // The profile prints a decoy and leaves a helper holding stdout open.
        let sh = fake_shell(
            &dir,
            "echo PATH=/decoy\nsleep 30 &\nPATH=/custom/bin:/usr/bin\nNOTE='a\nPATH=/decoy'\n\
             export PATH NOTE\nprintf 'no newline'\neval \"$4\"",
        );
        let t0 = Instant::now();
        let got = login_shell_path(&sh, Duration::from_secs(10));
        assert_eq!(got.as_deref(), Some(OsStr::new("/custom/bin:/usr/bin")));
        assert!(t0.elapsed() < Duration::from_secs(8));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn stuck_shell_times_out() {
        let dir = temp_home("stuck");
        let sh = fake_shell(&dir, "sleep 30");
        let t0 = Instant::now();
        assert_eq!(login_shell_path(&sh, Duration::from_millis(300)), None);
        assert!(t0.elapsed() < Duration::from_secs(5));
        assert_eq!(login_shell_path(Path::new("/nonexistent"), Duration::from_secs(1)), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn token_stays_in_fragment() {
        assert_eq!(
            dashboard_url("http://127.0.0.1:4747", "abc"),
            "http://127.0.0.1:4747/#token=abc"
        );
    }
}
