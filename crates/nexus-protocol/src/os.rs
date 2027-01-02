//! Operating-system differences shared by every crate.
//!
//! On Unix each helper is the plain std call it replaces, so nothing changes
//! there. On Windows they cover what std leaves to the caller: npm `.cmd` shims,
//! console windows, `\\?\` paths, the profile folder and killing a process tree.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Variables a child needs besides `PATH`/`HOME` when its environment is built
/// from an allowlist. Without `SystemRoot` even sockets fail on Windows.
#[cfg(not(windows))]
pub const EXTRA_ENV: &[&str] = &[];
#[cfg(windows)]
pub const EXTRA_ENV: &[&str] = &[
    "SystemRoot",
    "SystemDrive",
    "windir",
    "ComSpec",
    "PATHEXT",
    "USERPROFILE",
    "USERNAME",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "ProgramData",
    "ProgramFiles",
    "TEMP",
    "TMP",
];

/// The user's home folder: `HOME`, or `USERPROFILE` on Windows. Windows prefers
/// `USERPROFILE` because that is where the CLIs keep their data, whatever a
/// Git Bash session exported as `HOME`.
pub fn home_var_os() -> Option<OsString> {
    #[cfg(windows)]
    if let Some(p) = std::env::var_os("USERPROFILE").filter(|p| !p.is_empty()) {
        return Some(p);
    }
    std::env::var_os("HOME")
}

/// [`home_var_os`] with the signature of `std::env::var("HOME")`.
pub fn home_var() -> Result<String, std::env::VarError> {
    #[cfg(windows)]
    if let Ok(p) = std::env::var("USERPROFILE")
        && !p.is_empty()
    {
        return Ok(p);
    }
    std::env::var("HOME")
}

/// `~/x` inside the home folder. Anything else stays as it is.
pub fn expand_tilde(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/")
        && let Ok(home) = home_var()
    {
        return format!("{home}/{rest}");
    }
    path.to_owned()
}

/// `std::fs::canonicalize` without the `\\?\` prefix Windows adds. `cmd.exe`
/// refuses such a path as its folder and the CLIs name project folders after the
/// plain one. Every path check must use this one function: a plain path never
/// `starts_with` a prefixed one.
pub fn canonicalize(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    let canon = std::fs::canonicalize(path)?;
    #[cfg(windows)]
    if let Some(plain) = canon.to_str().and_then(strip_verbatim) {
        return Ok(PathBuf::from(plain));
    }
    Ok(canon)
}

/// `\\?\C:\x` → `C:\x`, `\\?\UNC\srv\share` → `\\srv\share`. `None` when there is
/// nothing to strip or when the plain form would name another file (Windows drops
/// trailing dots and spaces from it).
#[cfg(any(windows, test))]
fn strip_verbatim(path: &str) -> Option<String> {
    let rest = path.strip_prefix(r"\\?\")?;
    if rest.split('\\').any(|part| part.ends_with(['.', ' '])) {
        return None;
    }
    if let Some(unc) = rest.strip_prefix(r"UNC\") {
        return Some(format!(r"\\{unc}"));
    }
    let b = rest.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && &b[1..3] == br":\").then(|| rest.to_owned())
}

/// Text of a path with `/` separators, for rules written against Unix paths.
pub fn slashed(path: &str) -> std::borrow::Cow<'_, str> {
    if cfg!(windows) && path.contains('\\') {
        path.replace('\\', "/").into()
    } else {
        path.into()
    }
}

/// `Command::new(program)`. On Windows a bare name is looked up first, because
/// npm installs `claude.cmd` and std only tries `claude.exe`, and no console
/// window opens when the desktop app is the parent.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    #[cfg(windows)]
    {
        let mut cmd = Command::new(resolve_program(program.as_ref()));
        no_window(&mut cmd);
        cmd
    }
    #[cfg(not(windows))]
    Command::new(program)
}

/// [`command`] for work nobody is waiting in front of: on macOS the program and
/// everything it starts give way to the apps in use. It keeps its process id.
pub fn background_command(program: impl AsRef<OsStr>) -> Command {
    #[cfg(target_os = "macos")]
    if is_installed(program.as_ref()) {
        let mut cmd = Command::new("/usr/sbin/taskpolicy");
        cmd.args(["-c", "utility"]).arg(program);
        return cmd;
    }
    command(program)
}

/// `taskpolicy` reports a missing program as its own exit code, which would hide
/// that a CLI is not installed.
#[cfg(target_os = "macos")]
fn is_installed(program: &OsStr) -> bool {
    let path = Path::new(program);
    if path.components().count() > 1 {
        return path.is_file();
    }
    std::env::var_os("PATH")
        .is_some_and(|dirs| std::env::split_paths(&dirs).any(|d| d.join(path).is_file()))
}

/// Keeps a console child of a windowed app from opening a console.
#[cfg(windows)]
pub fn no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
}

/// Full path of an installed program, from `PATH` and the usual per-user folders.
/// Only absolute folders count, so a repository cannot offer its own `claude.cmd`.
#[cfg(windows)]
pub fn find_program(name: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = home_var_os().map(PathBuf::from) {
        for rel in [
            r".local\bin",
            r".bun\bin",
            r".cargo\bin",
            r".gemini\bin",
            "bin",
            r"AppData\Roaming\npm",
        ] {
            dirs.push(home.join(rel));
        }
    }
    find_in(name, &dirs, |p| p.is_file())
}

#[cfg(windows)]
fn resolve_program(program: &OsStr) -> PathBuf {
    if let Some(found) = program.to_str().and_then(find_program) {
        return found;
    }
    // A bare name nobody installed must not reach the std lookup, which would
    // follow a `.` in `PATH` into the repository.
    if Path::new(program).components().count() == 1 {
        return system32().join(program);
    }
    PathBuf::from(program)
}

#[cfg(windows)]
fn system32() -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
        .join("System32")
}

/// `.exe` before `.cmd`. The extensionless file npm also writes is a shell
/// script Windows cannot start, so it never matches.
#[cfg(any(windows, test))]
fn find_in(name: &str, dirs: &[PathBuf], is_file: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    const EXTENSIONS: [&str; 4] = ["exe", "cmd", "bat", "com"];
    let has_extension = Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|e| EXTENSIONS.iter().any(|k| k.eq_ignore_ascii_case(e)));
    let in_folder = |base: PathBuf| {
        if has_extension {
            return Some(base).filter(|p| is_file(p));
        }
        EXTENSIONS
            .iter()
            .map(|ext| {
                let mut file = base.clone().into_os_string();
                file.push(".");
                file.push(ext);
                PathBuf::from(file)
            })
            .find(|p| is_file(p))
    };
    if name.contains(['/', '\\']) {
        return in_folder(PathBuf::from(name));
    }
    dirs.iter()
        .filter(|d| d.is_absolute())
        .find_map(|d| in_folder(d.join(name)))
}

/// Runs one command line in `cmd.exe`, the counterpart of `sh -c`.
#[cfg(windows)]
pub fn shell_command(script: &str) -> io::Result<Command> {
    use std::os::windows::process::CommandExt;
    // cmd.exe stops at a line break and would silently run only the first line.
    if script.contains(['\r', '\n']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "multi-line commands are not supported on Windows; join the steps with `&&`",
        ));
    }
    let mut cmd = Command::new(system32().join("cmd.exe"));
    no_window(&mut cmd);
    // cmd.exe does not read std's argument quoting. With /S it drops the outer
    // pair of quotes and takes the rest as typed.
    cmd.args(["/D", "/S", "/C"]).raw_arg(format!("\"{script}\""));
    Ok(cmd)
}

/// Opens `path` and refuses a symlink or junction in its place: `O_NOFOLLOW`.
/// The check is on the open handle, so nothing can be swapped in between.
#[cfg(windows)]
pub fn open_nofollow(opts: &mut std::fs::OpenOptions, path: &Path) -> io::Result<std::fs::File> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    let file = opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path)?;
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::other(format!("{} is a symlink", path.display())));
    }
    Ok(file)
}

/// A child and everything it starts, killed when this value is dropped.
///
/// Windows only: a Job Object, because killing `cmd.exe` leaves the `node` behind
/// a `.cmd` shim running with the output pipe open. A process the child starts in
/// the instant before it joins the job is not covered. Unix callers use process
/// groups for this, and there the value is empty and does nothing.
#[derive(Debug, Default)]
pub struct ProcessTree {
    #[cfg(windows)]
    job: Option<win::Job>,
}

impl ProcessTree {
    /// Call right after the spawn, with the id of a child that was not reaped.
    pub fn adopt(pid: Option<u32>) -> Self {
        #[cfg(windows)]
        return Self {
            job: pid.and_then(win::Job::adopt),
        };
        #[cfg(not(windows))]
        {
            let _ = pid;
            Self {}
        }
    }

    /// Kills the whole tree now.
    pub fn kill(&mut self) {
        #[cfg(windows)]
        if let Some(job) = self.job.take() {
            job.kill();
        }
    }

    /// Lets what is still running outlive this value.
    pub fn release(&mut self) {
        #[cfg(windows)]
        if let Some(job) = self.job.take() {
            job.release();
        }
    }
}

/// Kills the process group led by `pid`, a child started with `process_group(0)`
/// and not reaped yet. A system call and not the `kill` program: on Ubuntu 22.04
/// `kill -9 -<pid>` took down the caller too (procps 4.0.5 fixed how it reads
/// negative ids).
#[cfg(unix)]
pub fn kill_group(pid: Option<u32>) {
    if let Some(pgid) = pid.and_then(|id| i32::try_from(id).ok()).filter(|&id| id > 1) {
        // SAFETY: plain system call; `-pgid` names that child's own group only.
        unsafe {
            libc::kill(-pgid, libc::SIGKILL);
        }
    }
}

#[cfg(unix)]
struct ProcessRow {
    pid: u32,
    parent: u32,
    cpu: std::time::Duration,
    /// With the id it names one process: ids are reused.
    started: String,
}

/// `ps` prints whole seconds of CPU here, too coarse for two looks close together.
#[cfg(target_os = "linux")]
fn process_table() -> Option<Vec<ProcessRow>> {
    // SAFETY: plain system call without pointers.
    let hz = u32::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) })
        .ok()
        .filter(|&hz| hz > 0)?;
    let rows = std::fs::read_dir("/proc")
        .ok()?
        .flatten()
        .filter(|e| e.file_name().as_encoded_bytes()[0].is_ascii_digit())
        .filter_map(|e| std::fs::read(e.path().join("stat")).ok())
        .filter_map(|stat| parse_proc_stat(&String::from_utf8_lossy(&stat), hz))
        .collect();
    Some(rows)
}

/// A line of `/proc/<pid>/stat`, whose times count `hz` ticks a second.
#[cfg(all(unix, any(target_os = "linux", test)))]
fn parse_proc_stat(stat: &str, hz: u32) -> Option<ProcessRow> {
    // The program's name is in parentheses and may hold spaces and parentheses.
    let (head, rest) = stat.rsplit_once(") ")?;
    let cols: Vec<&str> = rest.split_whitespace().collect();
    let ticks = cols.get(11)?.parse::<u64>().ok()? + cols.get(12)?.parse::<u64>().ok()?;
    Some(ProcessRow {
        pid: head.split_once(' ')?.0.parse().ok()?,
        parent: cols.get(1)?.parse().ok()?,
        cpu: std::time::Duration::from_secs(ticks) / hz,
        started: (*cols.get(19)?).to_owned(),
    })
}

#[cfg(all(unix, not(target_os = "linux")))]
fn process_table() -> Option<Vec<ProcessRow>> {
    let out = Command::new("ps")
        .args(["-axo", "pid=,ppid=,time=,lstart="])
        .env("LC_ALL", "C")
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let rows = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut cols = line.split_whitespace();
            Some(ProcessRow {
                pid: cols.next()?.parse().ok()?,
                parent: cols.next()?.parse().ok()?,
                cpu: parse_cpu_time(cols.next()?)?,
                started: cols.collect::<Vec<_>>().join(" "),
            })
        })
        .collect();
    Some(rows)
}

/// `[[dd-]hh:]mm:ss[.cc]`, as `ps` prints CPU time.
#[cfg(all(unix, not(target_os = "linux")))]
fn parse_cpu_time(text: &str) -> Option<std::time::Duration> {
    let (days, clock) = match text.split_once('-') {
        Some((d, rest)) => (d.parse::<u32>().ok()?, rest),
        None => (0, text),
    };
    let mut secs = 0.0_f64;
    for part in clock.split(':') {
        secs = secs * 60.0 + part.parse::<f64>().ok()?;
    }
    std::time::Duration::try_from_secs_f64(secs + f64::from(days) * 86_400.0).ok()
}

/// Every process below `roots`, which are not included.
#[cfg(unix)]
fn below<'t>(table: &'t [ProcessRow], roots: &[u32]) -> Vec<&'t ProcessRow> {
    let mut seen: std::collections::HashSet<u32> = roots.iter().copied().collect();
    let mut parents = roots.to_vec();
    let mut found = Vec::new();
    while let Some(parent) = parents.pop() {
        for row in table.iter().filter(|r| r.parent == parent) {
            if seen.insert(row.pid) {
                parents.push(row.pid);
                found.push(row);
            }
        }
    }
    found
}

/// The programs a child started. It remembers them, because one whose parent
/// ended no longer shows whose it was. Empty on Windows, where [`ProcessTree`]
/// keeps track.
#[derive(Debug, Default)]
pub struct StartedPrograms {
    #[cfg(unix)]
    seen: std::collections::HashMap<u32, String>,
}

impl StartedPrograms {
    /// Looks again and returns the CPU time each one has used. `None` when the
    /// system cannot tell.
    pub fn cpu(
        &mut self,
        child: Option<u32>,
    ) -> Option<std::collections::HashMap<u32, std::time::Duration>> {
        #[cfg(unix)]
        return process_table().map(|table| {
            self.find(&table, child)
                .iter()
                .map(|r| (r.pid, r.cpu))
                .collect()
        });
        #[cfg(not(unix))]
        {
            let _ = child;
            None
        }
    }

    #[cfg(unix)]
    fn find<'t>(&mut self, table: &'t [ProcessRow], child: Option<u32>) -> Vec<&'t ProcessRow> {
        let mut found: Vec<&ProcessRow> = table
            .iter()
            .filter(|r| self.seen.get(&r.pid) == Some(&r.started))
            .collect();
        let roots: Vec<u32> = found.iter().map(|r| r.pid).chain(child).collect();
        found.extend(below(table, &roots));
        found.retain(|r| Some(r.pid) != child);
        self.seen = found.iter().map(|r| (r.pid, r.started.clone())).collect();
        found
    }

    /// Kills `child`, when it is still a child of this process, and everything it
    /// started, including what moved to a process group of its own, which
    /// [`kill_group`] misses.
    #[cfg(unix)]
    pub fn kill(&mut self, child: Option<u32>) {
        let Some(table) = process_table() else {
            return;
        };
        let ours = std::process::id();
        let child = child.filter(|&c| table.iter().any(|r| r.pid == c && r.parent == ours));
        // The child goes first, so it cannot start anything new meanwhile.
        signal_all(
            child
                .into_iter()
                .chain(self.find(&table, child).iter().map(|r| r.pid)),
            libc::SIGKILL,
        );
    }
}

#[cfg(unix)]
fn signal_all(pids: impl Iterator<Item = u32>, signal: i32) {
    for pid in pids
        .filter_map(|p| i32::try_from(p).ok())
        .filter(|&p| p > 1)
    {
        // SAFETY: plain system call on a process listed a moment ago.
        unsafe {
            libc::kill(pid, signal);
        }
    }
}

/// Whether a line of `ps` holds `args` up to the end of its last argument.
#[cfg(unix)]
fn has_args(line: &str, args: &str) -> bool {
    line.match_indices(args).any(|(at, _)| {
        line[at + args.len()..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace)
    })
}

/// Kills every program started with one of `args` in its command line whose
/// parent is gone, and everything below it. Returns how many such programs.
#[cfg(unix)]
pub fn kill_orphans_started_with(args: &[String]) -> usize {
    let out = Command::new("ps")
        .args(["-axww", "-o", "pid=,ppid=,command="])
        .env("LC_ALL", "C")
        .output();
    // In a container this process may be number 1, the parent of its own workers.
    let (Ok(out), true) = (out, std::process::id() != 1) else {
        return 0;
    };
    let orphans: Vec<u32> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|line| args.iter().any(|a| has_args(line, a)))
        .filter_map(|line| {
            let mut cols = line.split_whitespace();
            let pid = cols.next()?.parse().ok()?;
            (cols.next()? == "1").then_some(pid)
        })
        .collect();
    // Each one is stopped before its children are listed, so none starts unseen.
    let mut all = orphans.clone();
    let mut next = orphans.clone();
    while !next.is_empty() {
        signal_all(next.iter().copied(), libc::SIGSTOP);
        let table = process_table().unwrap_or_default();
        next = below(&table, &all)
            .iter()
            .map(|r| r.pid)
            .filter(|pid| !all.contains(pid))
            .collect();
        all.extend(&next);
    }
    signal_all(all.into_iter(), libc::SIGKILL);
    orphans.len()
}

#[cfg(windows)]
impl Drop for ProcessTree {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
    };

    #[derive(Debug)]
    pub struct Job(HANDLE);

    // SAFETY: a job handle is a kernel object handle, usable from any thread.
    unsafe impl Send for Job {}
    // SAFETY: as above; `&Job` offers no operation at all.
    unsafe impl Sync for Job {}

    impl Job {
        pub fn adopt(pid: u32) -> Option<Self> {
            // SAFETY: documented Win32 calls on a fresh job and on a process whose
            // id is still held by the caller's child handle.
            unsafe {
                let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if raw.is_null() {
                    return None;
                }
                let job = Job(raw);
                if !job.set_limits(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE) {
                    return None;
                }
                let process = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
                if process.is_null() {
                    return None;
                }
                let assigned = AssignProcessToJobObject(job.0, process);
                CloseHandle(process);
                (assigned != 0).then_some(job)
            }
        }

        fn set_limits(&self, flags: u32) -> bool {
            // SAFETY: a zeroed struct is a valid "no limits" value and the size
            // passed is the size of that struct.
            unsafe {
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = flags;
                SetInformationJobObject(
                    self.0,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                ) != 0
            }
        }

        /// Kills every process in the job. They end with code 1: closing the
        /// handle would end them too, but with 0, which reads as success.
        pub fn kill(self) {
            // SAFETY: the handle is open until `self` drops at the end.
            unsafe {
                TerminateJobObject(self.0, 1);
            }
        }

        pub fn release(self) {
            self.set_limits(0);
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

    #[test]
    fn verbatim_prefix_is_removed_only_when_the_plain_path_means_the_same() {
        for (input, want) in [
            (r"\\?\C:\Users\me\app", Some(r"C:\Users\me\app")),
            (r"\\?\C:\", Some(r"C:\")),
            (r"\\?\UNC\srv\share\x", Some(r"\\srv\share\x")),
            (r"C:\Users\me", None),
            (r"\\?\Volume{b75e2c83}\x", None),
            (r"\\?\C:\Users\me\app.", None),
            (r"\\?\C:\Users\me \app", None),
        ] {
            assert_eq!(strip_verbatim(input).as_deref(), want, "{input}");
        }
    }

    /// Absolute on the OS that runs the test.
    fn dir(name: &str) -> PathBuf {
        PathBuf::from(if cfg!(windows) { r"C:\" } else { "/" }).join(name)
    }

    #[test]
    fn program_lookup_takes_exe_or_cmd_and_never_the_npm_shell_script() {
        let dirs = [PathBuf::from("."), dir("npm"), dir("local")];
        let files = [
            PathBuf::from("./claude.cmd"),
            dir("npm").join("claude"),
            dir("npm").join("claude.cmd"),
            dir("npm").join("codex"),
            dir("local").join("claude.exe"),
        ];
        let find = |name: &str| find_in(name, &dirs, |p| files.iter().any(|f| f == p));
        assert_eq!(find("claude"), Some(dir("npm").join("claude.cmd")));
        assert_eq!(find("claude.exe"), Some(dir("local").join("claude.exe")));
        assert_eq!(find("codex"), None);
        let full = dir("npm").join("claude");
        assert_eq!(find(full.to_str().unwrap()), Some(dir("npm").join("claude.cmd")));
    }

    #[test]
    fn program_names_with_a_dot_still_get_an_extension() {
        let tool = dir("bin").join("tool-1.2.exe");
        assert_eq!(find_in("tool-1.2", &[dir("bin")], |p| p == tool), Some(tool.clone()));
    }

    #[cfg(unix)]
    #[test]
    fn unix_helpers_are_the_plain_std_calls() {
        assert_eq!(command("claude").get_program(), "claude");
        assert_eq!(home_var_os(), std::env::var_os("HOME"));
        assert_eq!(slashed(r"a\b"), r"a\b");
        let tmp = std::env::temp_dir();
        assert_eq!(canonicalize(&tmp).unwrap(), std::fs::canonicalize(&tmp).unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn a_program_nobody_installed_is_never_looked_up_in_the_project() {
        let cmd = command("theonebot-no-such-program");
        assert!(Path::new(cmd.get_program()).starts_with(system32()));
        assert!(command("cmd").get_program().to_string_lossy().to_lowercase().ends_with("cmd.exe"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn background_work_and_what_it_starts_run_below_the_apps_in_use() {
        let grandchild = |mut cmd: Command| -> i32 {
            let out = cmd.args(["-c", "sh -c 'ps -o pri= -p $$'; :"]).output();
            let text = String::from_utf8(out.unwrap().stdout).unwrap();
            text.trim().parse().unwrap()
        };
        // What an app in use runs at (`BASEPRI_DEFAULT`). Not the caller's own level: a CI
        // runner or a daemon may already be lowered, and then both would be equal.
        const APPS_IN_USE: i32 = 31;
        let (lowered, caller) = (grandchild(background_command("sh")), grandchild(command("sh")));
        assert!(lowered < APPS_IN_USE, "lowered {lowered}, caller {caller}");
        for missing in ["nexus-no-such-cli", "/nonexistent/claude"] {
            let error = background_command(missing).spawn().unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::NotFound, "{missing}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn killing_a_group_takes_the_grandchild_and_spares_the_caller() {
        use std::io::Read;
        use std::os::unix::process::{CommandExt, ExitStatusExt};
        let mut child = Command::new("sh")
            .args(["-c", "sleep 60 & wait"])
            .process_group(0)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        kill_group(Some(child.id()));
        // The grandchild holds the pipe open for as long as it lives.
        let mut rest = String::new();
        child.stdout.take().unwrap().read_to_string(&mut rest).unwrap();
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGKILL));
    }

    #[cfg(windows)]
    #[test]
    fn dropping_the_tree_kills_a_grandchild() {
        let mut child = shell_command("ping -n 60 127.0.0.1 >NUL").unwrap().spawn().unwrap();
        let tree = ProcessTree::adopt(Some(child.id()));
        assert!(tree.job.is_some());
        drop(tree);
        assert!(!child.wait().unwrap().success());
    }

    #[cfg(unix)]
    #[test]
    fn cpu_time_and_process_tree_are_read_from_the_process_table() {
        use std::time::Duration;
        #[cfg(not(target_os = "linux"))]
        {
            assert_eq!(parse_cpu_time("0:01.50"), Some(Duration::from_millis(1500)));
            assert_eq!(parse_cpu_time("01:02:03"), Some(Duration::from_secs(3723)));
            assert_eq!(
                parse_cpu_time("1-00:00:01"),
                Some(Duration::from_secs(86_401))
            );
            assert_eq!(parse_cpu_time("?"), None);
        }
        let stat = "42 (a) b (c) S 7 42 42 0 -1 4194560 9 0 0 0 123 27 0 0 20 0 1 0 98765 1 2";
        let read = parse_proc_stat(stat, 100).unwrap();
        assert_eq!((read.pid, read.parent, read.started.as_str()), (42, 7, "98765"));
        assert_eq!(read.cpu, Duration::from_millis(1500));
        // The real table holds this process, below the one that started it.
        let me = std::process::id();
        let table = process_table().unwrap();
        let mine = table.iter().find(|r| r.pid == me).unwrap();
        assert!(mine.parent > 0 && !mine.started.is_empty());
        let row = |pid, parent, started: &str| ProcessRow {
            pid,
            parent,
            cpu: Duration::ZERO,
            started: started.into(),
        };
        let orphan = "  7     1 claude --resume 0199 --add-dir /w/task -p";
        assert!(has_args(orphan, "--resume 0199 --add-dir /w/task"));
        assert!(has_args(orphan, "/w/task -p"));
        assert!(!has_args(orphan, "--resume 0199 --add-dir /w/ta"));
        let mut programs = StartedPrograms::default();
        let mut find = |table: &[ProcessRow], child| {
            let mut pids: Vec<u32> = programs.find(table, child).iter().map(|r| r.pid).collect();
            pids.sort_unstable();
            pids
        };
        let table = [
            row(10, 1, "a"),
            row(11, 10, "a"),
            row(12, 11, "a"),
            row(20, 1, "a"),
        ];
        assert_eq!(find(&table, Some(10)), [11, 12]);
        // The child and 11 ended: 12 is still known, and brings what it started.
        let table = [row(12, 1, "a"), row(13, 12, "b"), row(20, 1, "a")];
        assert_eq!(find(&table, None), [12, 13]);
        // The same id used again by someone else.
        assert!(find(&[row(12, 1, "c")], None).is_empty());
    }
}
