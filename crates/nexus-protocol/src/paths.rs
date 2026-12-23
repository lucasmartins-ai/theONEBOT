//! Resolution of the nexus home directory (holds `config/` and `runtime/`).

use std::fmt;
use std::path::{Path, PathBuf};

/// Root directory of a nexus installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NexusHome {
    root: PathBuf,
}

/// Why the home directory could not be resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HomeError {
    /// `NEXUS_HOME` is set but does not point to an existing directory.
    EnvNotADirectory(PathBuf),
    /// `NEXUS_HOME` is unset and the current directory has no `config/`.
    NotFound { cwd: PathBuf },
}

impl fmt::Display for HomeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HomeError::EnvNotADirectory(p) => {
                write!(f, "NEXUS_HOME={} is not an existing directory", p.display())
            }
            HomeError::NotFound { cwd } => write!(
                f,
                "cannot locate nexus home: {} has no config/ directory; \
                 set NEXUS_HOME or run from the project root",
                cwd.display()
            ),
        }
    }
}

impl std::error::Error for HomeError {}

impl NexusHome {
    /// Resolves from the `NEXUS_HOME` env var and the current directory.
    pub fn from_env() -> Result<Self, HomeError> {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self::resolve(std::env::var_os("NEXUS_HOME").map(PathBuf::from), &cwd)
    }

    /// Pure resolution: `env` is the value of `NEXUS_HOME`, if set.
    /// No walking up parent directories.
    pub fn resolve(env: Option<PathBuf>, cwd: &Path) -> Result<Self, HomeError> {
        match env {
            Some(p) if p.is_dir() => Ok(Self { root: p }),
            Some(p) => Err(HomeError::EnvNotADirectory(p)),
            None if cwd.join("config").is_dir() => Ok(Self {
                root: cwd.to_path_buf(),
            }),
            None => Err(HomeError::NotFound {
                cwd: cwd.to_path_buf(),
            }),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn config_dir(&self) -> PathBuf {
        self.root.join("config")
    }

    pub fn runtime_dir(&self) -> PathBuf {
        self.root.join("runtime")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_wins_when_directory() {
        let d = std::env::temp_dir();
        let h = NexusHome::resolve(Some(d.clone()), Path::new("/nonexistent")).unwrap();
        assert_eq!(h.root(), d);
        assert_eq!(h.runtime_dir(), d.join("runtime"));
        assert_eq!(h.config_dir(), d.join("config"));
    }

    #[test]
    fn env_not_a_directory_is_error_even_if_cwd_valid() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let bad = PathBuf::from("/nonexistent/nexus-home");
        assert_eq!(
            NexusHome::resolve(Some(bad.clone()), &repo),
            Err(HomeError::EnvNotADirectory(bad))
        );
    }

    #[test]
    fn cwd_used_only_with_config_dir() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        assert_eq!(NexusHome::resolve(None, &repo).unwrap().root(), repo);

        // The crate dir has no config/ and its parents are not searched.
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let err = NexusHome::resolve(None, crate_dir).unwrap_err();
        assert!(err.to_string().contains("NEXUS_HOME"));
    }
}
