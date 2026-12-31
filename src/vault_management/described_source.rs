//! Where a Vault lives, as a client says it and is told it.
//!
//! The registry's [`VaultSource`] always names a folder of the server. Someone
//! who is not an admin sends no such path and sees none (ADR-60 decision 5),
//! so here it can be left out: an answer to them leaves it out, and a request
//! that does means the folder the Vault is on.

use super::*;
use crate::vault_registry::default_managed_git_poll_interval_secs;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum DescribedSource {
    /// Only to add a Vault: a new, empty folder in the home folder of whoever
    /// asks, named after the Vault.
    #[schemars(skip)]
    NewFolder {},
    Local {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<PathBuf>,
    },
    ExistingGit {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repository_path: Option<PathBuf>,
        repository_url: Option<String>,
        branch: Option<String>,
        vault_subdirectory: Option<PathBuf>,
        mode: VaultGitMode,
        #[serde(default = "default_managed_git_poll_interval_secs")]
        poll_interval_secs: u64,
    },
    ManagedGit {
        repository_url: String,
        branch: Option<String>,
        vault_subdirectory: Option<PathBuf>,
        mode: VaultGitMode,
        #[serde(default = "default_managed_git_poll_interval_secs")]
        poll_interval_secs: u64,
    },
}

impl std::fmt::Debug for DescribedSource {
    /// A Git address can hold what is nobody's business in a log.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::NewFolder {} => "NewFolder",
            Self::Local { .. } => "Local",
            Self::ExistingGit { .. } => "ExistingGit",
            Self::ManagedGit { .. } => "ManagedGit",
        })
    }
}

impl From<VaultSource> for DescribedSource {
    fn from(source: VaultSource) -> Self {
        match source {
            VaultSource::Local { path } => Self::Local { path: Some(path) },
            VaultSource::ExistingGit {
                repository_path,
                repository_url,
                branch,
                vault_subdirectory,
                mode,
                poll_interval_secs,
            } => Self::ExistingGit {
                repository_path: Some(repository_path),
                repository_url,
                branch,
                vault_subdirectory,
                mode,
                poll_interval_secs,
            },
            VaultSource::ManagedGit {
                repository_url,
                branch,
                vault_subdirectory,
                mode,
                poll_interval_secs,
            } => Self::ManagedGit {
                repository_url,
                branch,
                vault_subdirectory,
                mode,
                poll_interval_secs,
            },
        }
    }
}

impl DescribedSource {
    /// The same without the folder of the server.
    pub(super) fn without_its_folder(mut self) -> Self {
        match &mut self {
            Self::Local { path }
            | Self::ExistingGit {
                repository_path: path,
                ..
            } => *path = None,
            Self::NewFolder {} | Self::ManagedGit { .. } => {}
        }
        self
    }

    /// A Git address as the clone Hatchdoor keeps in `folder`. Any other
    /// source stays as it is.
    pub(super) fn into_clone_in(self, folder: &Path) -> Self {
        match self {
            Self::ManagedGit {
                repository_url,
                branch,
                vault_subdirectory,
                mode,
                poll_interval_secs,
            } => Self::ExistingGit {
                repository_path: Some(folder.to_path_buf()),
                repository_url: Some(repository_url),
                branch,
                vault_subdirectory,
                mode,
                poll_interval_secs,
            },
            other => other,
        }
    }

    /// Whether it names a folder of the server.
    pub(super) fn names_a_folder(&self) -> bool {
        matches!(
            self,
            Self::Local { path: Some(_) }
                | Self::ExistingGit {
                    repository_path: Some(_),
                    ..
                }
        )
    }

    /// The source this asks for. A folder it leaves out is the one of
    /// `current`, the source of the Vault it changes. `None` when nothing says
    /// which folder it is.
    pub(super) fn resolved_against(self, current: Option<&VaultSource>) -> Option<VaultSource> {
        let stands_on = current.and_then(LocalFolders::as_written);
        Some(match self {
            Self::NewFolder {} => return None,
            Self::Local { path } => VaultSource::Local {
                path: path.or(stands_on.map(|folders| folders.read))?,
            },
            Self::ExistingGit {
                repository_path,
                repository_url,
                branch,
                vault_subdirectory,
                mode,
                poll_interval_secs,
            } => VaultSource::ExistingGit {
                repository_path: repository_path.or(stands_on.map(|folders| folders.checked))?,
                repository_url,
                branch,
                vault_subdirectory,
                mode,
                poll_interval_secs,
            },
            Self::ManagedGit {
                repository_url,
                branch,
                vault_subdirectory,
                mode,
                poll_interval_secs,
            } => VaultSource::ManagedGit {
                repository_url,
                branch,
                vault_subdirectory,
                mode,
                poll_interval_secs,
            },
        })
    }
}
