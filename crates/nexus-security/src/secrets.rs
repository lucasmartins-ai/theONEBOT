//! Where secrets live, and the macOS sandbox that keeps commands nobody approved out of
//! them. Both read the same lists, so what asks for approval and what the kernel refuses
//! cannot drift apart.

use std::fmt::Write as _;
use std::path::Path;

/// Folders, by the end of their path. Lowercase, with `/`.
const FOLDERS: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".aws",
    ".kube",
    ".docker",
    ".config/gh",
    ".codex",
    ".claude",
    ".gemini",
    ".hermes/whatsapp",
    "library/keychains",
];

/// Whole file names, lowercase.
const FILES: &[&str] = &[
    ".daemon-token",
    ".bridge-token",
    "bridge.token",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
    ".zsh_history",
    ".bash_history",
    ".env",
    "environ",
    "id_rsa",
    "id_ed25519",
    "auth.json",
    ".credentials.json",
    "oauth_creds.json",
    "whatsapp.db",
];

/// Ends of file names, lowercase.
const ENDINGS: &[&str] = &[".local.toml", ".pem", ".key", ".p12"];

/// Where browsers, mail and messaging apps, password managers and other command-line
/// tools keep sessions, passwords and keys: any path with one of these in it. Lowercase.
const STORES: &[&str] = &[
    "/group.net.whatsapp",
    "/google/chrome",
    "/google-chrome",
    "/chromium",
    "/bravesoftware",
    "/microsoft edge",
    "/firefox/profiles",
    "/.mozilla",
    "/library/safari",
    "/library/cookies",
    "/library/messages",
    "/library/mail",
    "/.password-store",
    "/.config/op/",
    "/.azure",
    "/.config/gcloud",
    "/.config/rclone",
    "/.vault-token",
    "/.pgpass",
    "/.my.cnf",
    "/.s3cfg",
    "/.boto",
    "/.cargo/credentials",
    "/.gem/credentials",
    "/.terraform.d",
    "/.electrum",
    "/.bitcoin",
    "/.ethereum",
    "/.config/solana",
    "/remote-access.json",
    "/.envrc",
    "/.psql_history",
    "/.mysql_history",
    "/.python_history",
    "/.node_repl_history",
    "/fish_history",
    "id_ecdsa",
    "id_dsa",
    ".kdbx",
];

/// True for text that names one of the places other programs keep secrets in.
pub(crate) fn names_secret_store(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    STORES.iter().any(|p| lower.contains(p))
}

/// True for the path of a secret file or folder. Takes `/` separators and links already
/// followed.
pub fn is_secret_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or_default();
    names_secret_store(&lower)
        || FOLDERS.iter().any(|f| format!("{lower}/").contains(&format!("/{f}/")))
        || FILES.contains(&name)
        || name.starts_with(".env.")
        || ENDINGS.iter().any(|e| name.ends_with(e))
}

/// System services that ordinary read-only programs talk to: user names, time zone
/// changes, the log and the process list. All others stay out of reach, because a service
/// can write a file, read the keychain or the clipboard, or start a program for whoever asks.
const SERVICES: &[&str] = &[
    "com.apple.system.opendirectoryd.libinfo",
    "com.apple.system.opendirectoryd.membership",
    "com.apple.system.notification_center",
    "com.apple.logd",
    "com.apple.sysmond",
];

/// The `sandbox-exec` profile for commands nobody approved: no writing, no network, no
/// other programs doing it for them, no reading of a secret, whatever way the command gets
/// to it. The kernel checks the file that gets opened, so symbolic links, options and
/// quoting make no difference. A hard link that already has another name is not caught.
pub fn read_only_profile(home: Option<&Path>) -> String {
    let mut p = String::from(
        "(version 1)(allow default)(deny network*)(deny file-write*)\
         (allow file-write* (literal \"/dev/null\"))(deny signal)(deny job-creation)\
         (deny lsopen)(deny appleevent-send)(deny user-preference-write)(deny mach-lookup)\
         (allow mach-lookup",
    );
    for service in SERVICES {
        let _ = write!(p, " (global-name \"{service}\")");
    }
    // Raw disks hold every file, and a terminal takes typed text from whoever opens it.
    p.push_str(")(deny file-read-data file-read-xattr (regex #\"^/dev/(tty|r?disk)\")");
    let mut deny = |pattern: String| {
        let _ = write!(p, " (regex #\"{pattern}\")");
    };
    for f in FOLDERS {
        deny(format!("/{}(/|$)", any_case(f)));
    }
    // A second Claude profile lives in a folder such as `~/.claude-work`.
    deny(format!("/{}[^/]*(/|$)", any_case(".claude")));
    for f in FILES {
        deny(format!("/{}$", any_case(f)));
    }
    deny(format!("/{}[^/]*$", any_case(".env.")));
    for e in ENDINGS {
        deny(format!("{}$", any_case(e)));
    }
    for s in STORES {
        deny(any_case(s));
    }
    p.push(')');
    // The one kind of file under `~/.claude` that free commands may read.
    if let Some(home) = home.and_then(Path::to_str)
        && home.starts_with('/')
        && home.bytes().all(|b| b.is_ascii_graphic() && b != b'"' || b == b' ')
    {
        let _ = write!(
            p,
            "(allow file-read-data file-read-xattr (regex #\"^{}/\\.claude/scheduled-tasks/[-A-Za-z0-9_]+/SKILL\\.md$\"))",
            any_case(home)
        );
    }
    p
}

/// `text` as a pattern that matches it in upper and lower case.
fn any_case(text: &str) -> String {
    text.chars().fold(String::new(), |mut out, c| {
        let _ = match c {
            c if c.is_ascii_alphabetic() => {
                write!(out, "[{}{}]", c.to_ascii_lowercase(), c.to_ascii_uppercase())
            }
            c if c.is_ascii_digit() || matches!(c, '/' | '_' | '-' | ' ') => write!(out, "{c}"),
            c => write!(out, "\\{c}"),
        };
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_paths_are_told_from_ordinary_ones() {
        for secret in [
            "/u/a/.ssh",
            "/u/a/.SSH/work",
            "/u/a/p/.env",
            "/u/a/p/.env.local",
            "/u/a/p/server.PEM",
            "/u/a/.config/gh/hosts.yml",
            "/u/a/Library/Keychains/login.keychain-db",
            "/u/a/Library/Application Support/Google/Chrome/Default/Cookies",
            "/u/a/p/config/accounts.local.toml",
        ] {
            assert!(is_secret_path(secret), "{secret}");
        }
        for plain in ["/u/a/p/environment.rs", "/u/a/p/.envelope", "/u/a/keyboard", "/u/a/.sshx/a", "/u/a"] {
            assert!(!is_secret_path(plain), "{plain}");
        }
    }

    /// The kernel must refuse everything `is_secret_path` names: one file for each entry
    /// of each list, read through the real sandbox.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_sandbox_refuses_every_listed_place() {
        let root = std::env::temp_dir().join(format!("nexus-secrets-{}", std::process::id()));
        let mut files: Vec<String> = Vec::new();
        files.extend(FOLDERS.iter().map(|f| format!("{f}/x")));
        files.extend(FILES.iter().map(|f| (*f).to_owned()));
        files.extend(FILES.iter().map(|f| format!("up/{}", f.to_ascii_uppercase())));
        files.extend(ENDINGS.iter().map(|e| format!("name{e}")));
        files.extend(STORES.iter().map(|s| format!("s{}/x", s.trim_end_matches('/'))));
        files.extend([".env.local", ".claude-work/x"].map(str::to_owned));
        let plain = ["notes.txt", "environment.rs", ".envelope", "keyboard"].map(str::to_owned);
        for (i, f) in files.iter().chain(&plain).enumerate() {
            let path = root.join(i.to_string()).join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, format!("CANARY{i}.")).unwrap();
        }
        let out = std::process::Command::new("/usr/bin/sandbox-exec")
            .args(["-p", &read_only_profile(None), "/usr/bin/grep", "-rh", "CANARY"])
            .arg(&root)
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&root);
        let seen = String::from_utf8_lossy(&out.stdout);
        for (i, f) in files.iter().enumerate() {
            assert!(!seen.contains(&format!("CANARY{i}.")), "read `{f}`");
        }
        for (i, f) in plain.iter().enumerate() {
            assert!(seen.contains(&format!("CANARY{}.", files.len() + i)), "`{f}` was refused");
        }
    }
}
