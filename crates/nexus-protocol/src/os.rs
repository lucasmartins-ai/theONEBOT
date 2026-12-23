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
}
