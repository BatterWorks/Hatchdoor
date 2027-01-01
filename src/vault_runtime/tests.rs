use super::*;
use crate::people::VaultAccess;
use crate::vault_executor::dispatch_vault_index_turn;
use tempfile::tempdir;

use crate::cache::SqliteCache;
use crate::cache::vault_snapshots::{VaultSnapshotFreshness, VaultSnapshotStatus};
use crate::embed::{Embedder, StubEmbedder};
use crate::vault_registry::{
    DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS, HttpsCredentialUpdate, NewVaultDefinition,
    VaultDefinitionEdit, VaultGitMode, VaultRegistrySnapshot, VaultRegistryStore,
    VaultSource as RegistryVaultSource,
};
use crate::vault_work::VaultWorkError;

/// Issue #132: a large affected-paths list must be capped, with `total`
/// carrying the true count — never an unbounded list, and never a
/// truncated-looking one with no way to tell how much was cut.
#[test]
fn runtime_error_detail_bounds_affected_paths_and_carries_the_true_total() {
    let paths = (0..(MAX_REPORTED_SYNC_ERROR_PATHS + 7))
        .map(|index| format!("note-{index}.md"))
        .collect::<Vec<_>>();
    let detail = VaultRuntimeErrorDetail::from(&VaultWorkErrorDetail::AffectedPaths(paths.clone()));
    match detail {
        VaultRuntimeErrorDetail::AffectedPaths {
            paths: reported,
            total,
        } => {
            assert_eq!(reported.len(), MAX_REPORTED_SYNC_ERROR_PATHS);
            assert_eq!(reported, &paths[..MAX_REPORTED_SYNC_ERROR_PATHS]);
            assert_eq!(total, paths.len());
        }
        other => panic!("expected AffectedPaths, got {other:?}"),
    }
}

/// A path count at or under the cap is carried through unchanged.
#[test]
fn runtime_error_detail_does_not_truncate_at_or_under_the_cap() {
    let paths = vec!["a.md".to_string(), "b.md".to_string()];
    let detail = VaultRuntimeErrorDetail::from(&VaultWorkErrorDetail::AffectedPaths(paths.clone()));
    assert_eq!(
        detail,
        VaultRuntimeErrorDetail::AffectedPaths {
            total: paths.len(),
            paths,
        }
    );
}

#[test]
fn runtime_error_detail_carries_the_local_commits_ahead_count_through_unbounded() {
    let detail = VaultRuntimeErrorDetail::from(&VaultWorkErrorDetail::LocalCommitsAhead(5));
    assert_eq!(
        detail,
        VaultRuntimeErrorDetail::LocalCommitsAhead { ahead: 5 }
    );
}

/// Issue #132's last acceptance criterion: "a dirty working copy and a
/// conflict both report their affected paths as data" — the actual wire
/// shape a caller receives (this is what `VaultSummary.git_error` and MCP
/// `list_vaults` both serialize verbatim, per `vault_summary`'s
/// `git_error: snapshot.git_error.clone()`). `detail` must be a tagged
/// object when present, and omitted — not serialized as `null` — for every
/// other code.
#[test]
fn runtime_error_detail_serializes_as_tagged_json_and_is_omitted_when_absent() {
    let with_paths = VaultRuntimeError {
        code: "managed_git_dirty_working_copy".to_string(),
        message: "x".to_string(),
        retryable: false,
        detail: Some(VaultRuntimeErrorDetail::AffectedPaths {
            paths: vec!["a.md".to_string()],
            total: 1,
        }),
    };
    let json = serde_json::to_value(&with_paths).expect("serialize");
    assert_eq!(
        json["detail"],
        serde_json::json!({"kind": "affected_paths", "paths": ["a.md"], "total": 1})
    );

    let with_count = VaultRuntimeError {
        code: "managed_git_pull_only_local_commits".to_string(),
        message: "x".to_string(),
        retryable: false,
        detail: Some(VaultRuntimeErrorDetail::LocalCommitsAhead { ahead: 4 }),
    };
    let json = serde_json::to_value(&with_count).expect("serialize");
    assert_eq!(
        json["detail"],
        serde_json::json!({"kind": "local_commits_ahead", "ahead": 4})
    );

    let without_detail = VaultRuntimeError {
        code: "managed_git_authentication_failed".to_string(),
        message: "x".to_string(),
        retryable: false,
        detail: None,
    };
    let json = serde_json::to_value(&without_detail).expect("serialize");
    assert!(
        json.get("detail").is_none(),
        "detail must be omitted, not serialized as null, for a code that carries none"
    );
}

fn local_source() -> VaultSource {
    VaultSource::Local {
        vault_path: PathBuf::from("/data/vault"),
    }
}

#[test]
fn startup_source_never_claims_a_git_capability() {
    // Git is per-Vault and derived from the registry definition; the process
    // source pulls and pushes nothing regardless of phase.
    let capabilities = VaultRuntime::ready(local_source()).snapshot().capabilities;
    assert!(capabilities.browse);
    assert!(capabilities.search);
    assert!(capabilities.mutate);
    assert!(!capabilities.pull);
    assert!(!capabilities.push);
}

#[test]
fn unavailable_state_has_no_ready_vault_capabilities() {
    let runtime = VaultRuntime::new(local_source());
    runtime.set_unavailable("not_acquired", "Vault has not been acquired");
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.phase, VaultPhase::Unavailable);
    assert!(!snapshot.capabilities.browse);
    assert!(!snapshot.capabilities.search);
    assert!(!snapshot.capabilities.mutate);
    assert!(!snapshot.capabilities.retry);
}

#[test]
fn local_history_ready_state_never_exposes_remote_capabilities() {
    let directory = tempdir().expect("temporary state directory");
    let repository_path = directory.path().join("repository");
    git2::Repository::init(&repository_path).expect("initialize repository");
    let vault_path = repository_path.join("notes");
    std::fs::create_dir(&vault_path).expect("create Vault subdirectory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let snapshot = registry
        .add(
            0,
            NewVaultDefinition {
                name: "Local history".to_string(),
                enabled: true,
                source: RegistryVaultSource::ExistingGit {
                    repository_path,
                    repository_url: None,
                    branch: None,
                    vault_subdirectory: Some(PathBuf::from("notes")),
                    mode: VaultGitMode::LocalHistory,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                },
                exclude_patterns: Vec::new(),
                https_credentials: None,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("add local-history Vault");
    let vault_id = vault_id_named(&snapshot, "Local history");
    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &snapshot);
    let runtime = collection.runtime(vault_id).expect("active runtime");

    runtime
        .set_git_status(VaultGitStatus::Ready, None)
        .expect("publish ready Git status");

    let capabilities = runtime.snapshot().capabilities;
    assert!(capabilities.mutate);
    assert!(!capabilities.pull);
    assert!(!capabilities.push);
}

fn add_local_vault(
    registry: &VaultRegistryStore,
    snapshot: &VaultRegistrySnapshot,
    name: &str,
    path: PathBuf,
) -> VaultRegistrySnapshot {
    registry
        .add(
            snapshot.revision(),
            NewVaultDefinition {
                name: name.to_string(),
                enabled: true,
                source: RegistryVaultSource::Local { path },
                exclude_patterns: Vec::new(),
                https_credentials: None,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("add local Vault")
}

fn ready_registry(registry: &VaultRegistryStore) -> VaultRegistrySnapshot {
    match registry.load().expect("load registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    }
}

fn vault_id_named(snapshot: &VaultRegistrySnapshot, name: &str) -> VaultId {
    snapshot
        .definitions()
        .find(|definition| definition.name() == name)
        .expect("named Vault definition")
        .vault_id()
}

#[test]
fn activates_zero_one_and_many_enabled_vaults_from_registry_snapshots() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => {
            panic!("new registry entered recovery")
        }
    };
    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &empty);
    assert!(collection.snapshot().vaults.is_empty());

    let first_path = directory.path().join("first");
    std::fs::create_dir_all(&first_path).expect("first Vault directory");
    let one = add_local_vault(&registry, &empty, "First", first_path);
    collection.reconcile(&registry, &one);
    assert_eq!(collection.snapshot().vaults.len(), 1);
    assert_eq!(collection.active_vault_ids().len(), 1);

    let second_path = directory.path().join("second");
    std::fs::create_dir_all(&second_path).expect("second Vault directory");
    let many = add_local_vault(&registry, &one, "Second", second_path);
    collection.reconcile(&registry, &many);
    assert_eq!(collection.snapshot().vaults.len(), 2);
    assert_eq!(collection.active_vault_ids().len(), 2);
    assert!(
        collection
            .snapshot()
            .vaults
            .values()
            .all(|vault| vault.capabilities.browse)
    );
}

#[test]
fn activation_failure_is_isolated_from_healthy_local_markdown() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let healthy_path = directory.path().join("healthy");
    std::fs::create_dir_all(&healthy_path).expect("healthy Vault directory");
    let one = add_local_vault(&registry, &empty, "Healthy", healthy_path);
    let two = registry
        .add(
            one.revision(),
            NewVaultDefinition {
                name: "Unavailable managed".to_string(),
                enabled: true,
                source: RegistryVaultSource::ManagedGit {
                    repository_url: "https://example.test/vault.git".to_string(),
                    branch: Some("main".to_string()),
                    vault_subdirectory: None,
                    mode: VaultGitMode::TwoWay,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                },
                exclude_patterns: Vec::new(),
                https_credentials: None,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("add managed Vault before acquisition");

    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &two);
    let snapshot = collection.snapshot();
    let healthy = &snapshot.vaults[&vault_id_named(&two, "Healthy")];
    let unavailable = &snapshot.vaults[&vault_id_named(&two, "Unavailable managed")];
    assert_eq!(healthy.activation, VaultActivationStatus::Active);
    assert!(healthy.capabilities.browse);
    assert_eq!(unavailable.activation, VaultActivationStatus::Unavailable);
    assert!(!unavailable.capabilities.browse);
    assert_eq!(
        unavailable
            .activation_error
            .as_ref()
            .map(|error| error.code.as_str()),
        Some("vault_path_unavailable")
    );
}

#[test]
fn read_only_and_stale_statuses_keep_usable_local_markdown_honest() {
    use std::os::unix::fs::PermissionsExt;

    // Root writes through the mode bits, so the folder would read as writable.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }

    let directory = tempdir().expect("temporary state directory");
    let vault_path = directory.path().join("read-only");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    let original_mode = std::fs::metadata(&vault_path)
        .expect("Vault metadata")
        .permissions()
        .mode();
    std::fs::set_permissions(&vault_path, std::fs::Permissions::from_mode(0o555))
        .expect("make Vault read-only");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let one = add_local_vault(&registry, &empty, "Read only", vault_path.clone());
    let vault_id = vault_id_named(&one, "Read only");
    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &one);
    let runtime = collection.runtime(vault_id).expect("enabled runtime");

    let read_only = runtime.snapshot();
    assert_eq!(read_only.local_content, LocalContentStatus::ReadOnly);
    assert!(read_only.capabilities.browse);
    assert!(!read_only.capabilities.mutate);
    assert!(!read_only.capabilities.search);

    runtime
        .set_search_status(VaultSearchStatus::Stale, None)
        .expect("publish stale search status");
    let stale = runtime.snapshot();
    assert_eq!(stale.search, VaultSearchStatus::Stale);
    assert!(stale.capabilities.browse);
    assert!(stale.capabilities.search);
    assert!(!stale.capabilities.mutate);

    runtime
        .set_git_status(
            VaultGitStatus::Unavailable,
            Some(VaultRuntimeError {
                code: "git_temporarily_unavailable".to_string(),
                message: "Git is temporarily unavailable".to_string(),
                retryable: true,
                detail: None,
            }),
        )
        .expect("publish unavailable Git status");
    let git_degraded = runtime.snapshot();
    assert!(git_degraded.capabilities.browse);
    assert!(git_degraded.capabilities.search);
    assert!(!git_degraded.capabilities.mutate);
    assert!(git_degraded.capabilities.retry);
    assert_eq!(
        git_degraded
            .git_error
            .as_ref()
            .map(|error| error.code.as_str()),
        Some("git_temporarily_unavailable")
    );
    assert!(git_degraded.search_error.is_none());

    std::fs::set_permissions(&vault_path, std::fs::Permissions::from_mode(original_mode))
        .expect("restore Vault permissions");
}

#[test]
fn set_local_content_status_makes_a_managed_vault_browsable_after_first_acquisition() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let committed = registry
        .add(
            empty.revision(),
            NewVaultDefinition {
                name: "Unacquired managed".to_string(),
                enabled: true,
                source: RegistryVaultSource::ManagedGit {
                    repository_url: "https://example.test/vault.git".to_string(),
                    branch: Some("main".to_string()),
                    vault_subdirectory: None,
                    mode: VaultGitMode::TwoWay,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                },
                exclude_patterns: Vec::new(),
                https_credentials: None,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("add managed Vault before acquisition");
    let vault_id = vault_id_named(&committed, "Unacquired managed");
    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &committed);
    let runtime = collection.runtime(vault_id).expect("active runtime");

    let before_acquisition = runtime.snapshot();
    assert_eq!(
        before_acquisition.activation,
        VaultActivationStatus::Unavailable
    );
    assert_eq!(
        before_acquisition.local_content,
        LocalContentStatus::Unavailable
    );
    assert!(!before_acquisition.capabilities.browse);

    // The Git lifecycle packet materializes the checkout at the path the
    // registry already resolved, then publishes it — no `reconcile()`
    // needed, since the definition itself never changed.
    let vault_path = registry.vault_path(runtime.definition());
    std::fs::create_dir_all(&vault_path).expect("acquired checkout Vault root");
    runtime
        .set_local_content_status(LocalContentStatus::ReadWrite, None)
        .expect("publish acquired local content");

    let acquired = runtime.snapshot();
    assert_eq!(acquired.activation, VaultActivationStatus::Active);
    assert_eq!(acquired.local_content, LocalContentStatus::ReadWrite);
    assert!(acquired.activation_error.is_none());
    assert!(acquired.capabilities.browse);
    // Git status is untouched by this seam — it remains whatever the Git
    // lifecycle packet last published (still `Pending` here).
    assert_eq!(acquired.git, VaultGitStatus::Pending);

    // A later lost checkout degrades local content independently again.
    runtime
        .set_local_content_status(
            LocalContentStatus::Unavailable,
            Some(VaultRuntimeError {
                code: "vault_path_unavailable".to_string(),
                message: "checkout directory disappeared".to_string(),
                retryable: true,
                detail: None,
            }),
        )
        .expect("publish lost local content");
    let lost = runtime.snapshot();
    assert_eq!(lost.activation, VaultActivationStatus::Unavailable);
    assert!(!lost.capabilities.browse);
    assert_eq!(
        lost.activation_error
            .as_ref()
            .map(|error| error.code.as_str()),
        Some("vault_path_unavailable")
    );
}

/// Closes a Spec-review finding on issue #97's reopening findings 1/2: an
/// in-place edit to a non-identity field (anything that does not require
/// disabling the Vault first — interval, name, exclude patterns, mode,
/// credentials) on an already-active managed-Git Vault constructs a fresh
/// `VaultControlBlock` (any definition change breaks `reconcile()`'s
/// ptr_eq retention), but must carry the *retiring* control block's actual
/// current Git status through to the replacement rather than resetting it
/// to `Pending`. Forcing `Pending` would make the active loop request an
/// immediate real Git turn regardless of an armed backoff or other real
/// status — silently bypassing finding 1's whole point. `Pending` remains
/// correct for a genuinely new Vault or a disabled-to-enabled transition;
/// see `disabling_and_reenabling_a_managed_git_vault_forces_a_fresh_pending_sync`
/// below for that complementary case.
#[test]
fn editing_a_non_identity_field_preserves_the_vaults_actual_prior_git_status() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let committed = registry
        .add(
            empty.revision(),
            NewVaultDefinition {
                name: "Remote notes".to_string(),
                enabled: true,
                source: RegistryVaultSource::ManagedGit {
                    repository_url: "https://example.test/owner/notes.git".to_string(),
                    branch: None,
                    vault_subdirectory: None,
                    mode: VaultGitMode::PullOnly,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                },
                exclude_patterns: Vec::new(),
                https_credentials: None,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("add managed Vault");
    let vault_id = vault_id_named(&committed, "Remote notes");
    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &committed);
    let runtime = collection.runtime(vault_id).expect("active runtime");
    assert_eq!(runtime.snapshot().git, VaultGitStatus::Pending);

    // A real turn moves the Vault to `Unavailable` mid-backoff from a
    // transient failure — exactly the status a benign edit below must not
    // silently discard.
    let transient_error = VaultRuntimeError {
        code: "managed_git_remote_unreachable".to_string(),
        message: "temporary DNS failure".to_string(),
        retryable: true,
        detail: None,
    };
    runtime
        .set_git_status(VaultGitStatus::Unavailable, Some(transient_error.clone()))
        .expect("publish a real transient Git failure");

    // Edit only the poll interval: a non-identity field, so the Vault stays
    // enabled and active with the same remote identity throughout.
    let edited = registry
        .edit(
            committed.revision(),
            vault_id,
            VaultDefinitionEdit {
                name: "Remote notes".to_string(),
                source: RegistryVaultSource::ManagedGit {
                    repository_url: "https://example.test/owner/notes.git".to_string(),
                    branch: None,
                    vault_subdirectory: None,
                    mode: VaultGitMode::PullOnly,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS * 2,
                },
                exclude_patterns: Vec::new(),
                https_credentials: HttpsCredentialUpdate::Keep,
                confirm_identity_change: false,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("edit only the poll interval");
    collection.reconcile(&registry, &edited);

    let after_edit = collection
        .runtime(vault_id)
        .expect("Vault remains active after a non-identity edit")
        .snapshot();
    assert_eq!(
        after_edit.git,
        VaultGitStatus::Unavailable,
        "a benign edit must not force the Git status back to Pending, \
         which would trigger an unwanted immediate resync"
    );
    assert_eq!(
        after_edit
            .git_error
            .as_ref()
            .map(|error| error.code.as_str()),
        Some("managed_git_remote_unreachable"),
        "the actual prior error must be carried over too, not just the status enum"
    );
}

/// Issue #249: an in-place edit rotates the control block, and the pending
/// write records describe writes that are already on disk and still
/// uncommitted. Dropping them on the rotation would lose exactly the commit
/// message lines the ledger exists to deliver, with nothing to say so.
#[test]
fn editing_a_non_identity_field_carries_the_vaults_pending_write_records_across() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let committed = registry
        .add(
            empty.revision(),
            NewVaultDefinition {
                name: "Remote notes".to_string(),
                enabled: true,
                source: RegistryVaultSource::ManagedGit {
                    repository_url: "https://example.test/owner/notes.git".to_string(),
                    branch: None,
                    vault_subdirectory: None,
                    mode: VaultGitMode::TwoWay,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                },
                exclude_patterns: Vec::new(),
                https_credentials: None,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("add managed Vault");
    let vault_id = vault_id_named(&committed, "Remote notes");
    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &committed);
    collection
        .runtime(vault_id)
        .expect("active runtime")
        .write_ledger()
        .record(crate::git::WriteRecord {
            op: "update".to_string(),
            target: "Home".to_string(),
            affected_paths: vec![std::path::PathBuf::from("/v/Home.md")],
            summary: Some("written before the edit".to_string()),
            origin: crate::git::WriteOrigin::web(),
            actor: crate::git::WriteActor::person("anna"),
        });

    let edited = registry
        .edit(
            committed.revision(),
            vault_id,
            VaultDefinitionEdit {
                name: "Renamed notes".to_string(),
                source: RegistryVaultSource::ManagedGit {
                    repository_url: "https://example.test/owner/notes.git".to_string(),
                    branch: None,
                    vault_subdirectory: None,
                    mode: VaultGitMode::TwoWay,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                },
                exclude_patterns: Vec::new(),
                https_credentials: HttpsCredentialUpdate::Keep,
                confirm_identity_change: false,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("rename the Vault");
    collection.reconcile(&registry, &edited);

    let batch = collection
        .runtime(vault_id)
        .expect("Vault remains active after a non-identity edit")
        .write_ledger()
        .take();
    assert_eq!(batch.len(), 1, "the pending write survived the rotation");
    assert_eq!(batch[0].summary.as_deref(), Some("written before the edit"));
}

/// Complements
/// `editing_a_non_identity_field_preserves_the_vaults_actual_prior_git_status`:
/// a Vault that goes disabled then re-enabled again is not an in-place edit
/// of a still-active Vault — it genuinely leaves and rejoins the active
/// collection — so it must still get a fresh `Pending` status (an
/// immediate first sync) exactly as a brand-new Vault does, regardless of
/// whatever Git status it had before being disabled.
#[test]
fn disabling_and_reenabling_a_managed_git_vault_forces_a_fresh_pending_sync() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let committed = registry
        .add(
            empty.revision(),
            NewVaultDefinition {
                name: "Remote notes".to_string(),
                enabled: true,
                source: RegistryVaultSource::ManagedGit {
                    repository_url: "https://example.test/owner/notes.git".to_string(),
                    branch: None,
                    vault_subdirectory: None,
                    mode: VaultGitMode::PullOnly,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                },
                exclude_patterns: Vec::new(),
                https_credentials: None,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("add managed Vault");
    let vault_id = vault_id_named(&committed, "Remote notes");
    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &committed);
    let runtime = collection.runtime(vault_id).expect("active runtime");
    runtime
        .set_git_status(
            VaultGitStatus::Unavailable,
            Some(VaultRuntimeError {
                code: "managed_git_remote_unreachable".to_string(),
                message: "x".to_string(),
                retryable: true,
                detail: None,
            }),
        )
        .expect("publish a real Git failure before disabling");

    let disabled = registry
        .disable(committed.revision(), vault_id)
        .expect("disable");
    collection.reconcile(&registry, &disabled);
    assert!(collection.runtime(vault_id).is_none());

    let reenabled = registry
        .enable(disabled.revision(), vault_id)
        .expect("enable");
    collection.reconcile(&registry, &reenabled);
    let runtime = collection.runtime(vault_id).expect("reenabled runtime");
    assert_eq!(
        runtime.snapshot().git,
        VaultGitStatus::Pending,
        "a Vault transitioning from disabled to enabled must get a fresh Pending \
         status and an immediate first sync, not whatever Git status it had before disabling"
    );
}

#[tokio::test]
async fn status_changes_advance_and_publish_collection_revisions() {
    let directory = tempdir().expect("temporary state directory");
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let one = add_local_vault(&registry, &empty, "Vault", vault_path);
    let vault_id = vault_id_named(&one, "Vault");
    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &one);
    let mut revisions = collection.subscribe_revisions();
    let before = collection.snapshot().collection_revision;

    collection
        .runtime(vault_id)
        .expect("enabled runtime")
        .set_search_status(VaultSearchStatus::Ready, None)
        .expect("publish ready search status");

    revisions.changed().await.expect("revision event");
    let after = collection.snapshot().collection_revision;
    assert_eq!(after, before + 1);
    let event = revisions.borrow_and_update().clone();
    assert_eq!(event.collection_revision, after);
    assert_eq!(event.vault_ids, vec![vault_id]);
    assert_eq!(event.category, VaultChangeCategory::Status);
    assert_eq!(collection.snapshot().registry_revision, one.revision());
}

#[tokio::test]
async fn reconcile_event_reports_only_the_vault_ids_that_actually_changed() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let first_path = directory.path().join("first");
    std::fs::create_dir_all(&first_path).expect("first Vault directory");
    let one = add_local_vault(&registry, &empty, "First", first_path);
    let first_id = vault_id_named(&one, "First");
    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &one);
    let mut revisions = collection.subscribe_revisions();
    revisions.borrow_and_update();

    let second_path = directory.path().join("second");
    std::fs::create_dir_all(&second_path).expect("second Vault directory");
    let two = add_local_vault(&registry, &one, "Second", second_path);
    let second_id = vault_id_named(&two, "Second");
    collection.reconcile(&registry, &two);

    revisions.changed().await.expect("definition event");
    let event = revisions.borrow_and_update().clone();
    assert_eq!(event.category, VaultChangeCategory::Definition);
    assert_eq!(event.vault_ids, vec![second_id]);
    assert!(!event.vault_ids.contains(&first_id));
}

#[tokio::test]
async fn disabled_runtime_rejects_operations_through_preexisting_handles() {
    let directory = tempdir().expect("temporary state directory");
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let one = add_local_vault(&registry, &empty, "Vault", vault_path);
    let vault_id = vault_id_named(&one, "Vault");
    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &one);
    let runtime = collection.runtime(vault_id).expect("enabled runtime");
    let mut cancellation = runtime.subscribe_cancellation();

    let disabled = registry
        .disable(one.revision(), vault_id)
        .expect("disable Vault");
    collection.reconcile(&registry, &disabled);

    cancellation.changed().await.expect("cancellation event");
    assert!(*cancellation.borrow_and_update());
    assert!(*runtime.subscribe_cancellation().borrow());
    assert!(!runtime.is_accepting_operations());
    assert_eq!(
        runtime
            .acquire_mutation()
            .await
            .expect_err("disabled runtime must reject mutation")
            .code,
        "vault_runtime_not_active"
    );
    assert_eq!(
        runtime
            .set_search_status(VaultSearchStatus::Ready, None)
            .expect_err("disabled runtime must reject status changes")
            .code,
        "vault_runtime_not_active"
    );
}

#[test]
fn unreadable_directory_is_not_reported_as_browseable() {
    use std::os::unix::fs::PermissionsExt;

    // Root reads through the mode bits, so the folder would read as browseable.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }

    let directory = tempdir().expect("temporary state directory");
    let vault_path = directory.path().join("unreadable");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let one = add_local_vault(&registry, &empty, "Unreadable", vault_path.clone());
    std::fs::set_permissions(&vault_path, std::fs::Permissions::from_mode(0o077))
        .expect("deny the owning process access after registration");
    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &one);
    let status = &collection.snapshot().vaults[&vault_id_named(&one, "Unreadable")];

    assert_eq!(status.local_content, LocalContentStatus::Unavailable);
    assert!(!status.capabilities.browse);
    std::fs::set_permissions(&vault_path, std::fs::Permissions::from_mode(0o700))
        .expect("restore Vault permissions");
}

#[tokio::test]
async fn disable_enable_and_disconnect_only_replace_the_target_runtime() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let first_path = directory.path().join("first");
    let second_path = directory.path().join("second");
    std::fs::create_dir_all(&first_path).expect("first Vault directory");
    std::fs::create_dir_all(&second_path).expect("second Vault directory");
    let one = add_local_vault(&registry, &empty, "First", first_path);
    let two = add_local_vault(&registry, &one, "Second", second_path);
    let first_id = vault_id_named(&two, "First");
    let second_id = vault_id_named(&two, "Second");
    let collection = VaultCollectionRuntime::with_watching(directory.path().join("cache.sqlite3"));
    collection.reconcile(&registry, &two);
    let first_runtime = collection.runtime(first_id).expect("first runtime");
    let first_lock = first_runtime.write_exclusion();
    let second_lock = collection
        .runtime(second_id)
        .expect("second runtime")
        .write_exclusion();
    assert!(!first_lock.is_same(&second_lock));
    assert_eq!(
        first_runtime.snapshot().watcher,
        VaultWatcherStatus::Running
    );

    let disabled = registry
        .disable(two.revision(), first_id)
        .expect("disable first Vault");
    collection.reconcile(&registry, &disabled);
    assert!(collection.runtime(first_id).is_none());
    assert!(first_runtime.watcher_cancelled());
    assert!(
        second_lock.is_same(
            &collection
                .runtime(second_id)
                .expect("second runtime retained")
                .write_exclusion()
        )
    );
    let disabled_status = &collection.snapshot().vaults[&first_id];
    assert_eq!(disabled_status.activation, VaultActivationStatus::Disabled);
    assert_eq!(disabled_status.watcher, VaultWatcherStatus::Disabled);
    assert_eq!(disabled_status.capabilities, VaultCapabilities::default());

    let enabled = registry
        .enable(disabled.revision(), first_id)
        .expect("enable first Vault");
    collection.reconcile(&registry, &enabled);
    assert!(collection.runtime(first_id).is_some());
    assert!(
        second_lock.is_same(
            &collection
                .runtime(second_id)
                .expect("second runtime still retained")
                .write_exclusion()
        )
    );

    let disconnected = registry
        .disconnect(enabled.revision(), first_id)
        .expect("disconnect first Vault");
    collection.reconcile(&registry, &disconnected);
    assert!(!collection.snapshot().vaults.contains_key(&first_id));
    assert!(
        second_lock.is_same(
            &collection
                .runtime(second_id)
                .expect("second runtime survives disconnect")
                .write_exclusion()
        )
    );
}

#[tokio::test]
async fn lifecycle_retirement_updates_only_the_target_published_snapshot() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let first_path = directory.path().join("first");
    let second_path = directory.path().join("second");
    for path in [&first_path, &second_path] {
        std::fs::create_dir_all(path).expect("Vault directory");
        std::fs::write(path.join("Home.md"), "# Home\n\nsearchable").expect("Vault note");
    }
    let one = add_local_vault(&registry, &empty, "First", first_path.clone());
    let two = add_local_vault(&registry, &one, "Second", second_path.clone());
    let first_id = vault_id_named(&two, "First");
    let second_id = vault_id_named(&two, "Second");
    let cache = Arc::new(SqliteCache::in_memory(384).expect("open shared cache"));
    let embedder = StubEmbedder::new(384);
    for (vault_id, path) in [(first_id, &first_path), (second_id, &second_path)] {
        cache
            .replace_vault_snapshot(
                vault_id,
                &crate::vault::VaultIndex::build(path).expect("build Vault index"),
                &embedder,
            )
            .expect("publish Vault snapshot");
    }
    let collection = VaultCollectionRuntime::with_watching_and_cache(
        directory.path().join("cache.sqlite3"),
        cache.clone(),
    );
    let (coordinator, _worker) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::without_durable_state(coordinator.clone());
    collection
        .reconcile_and_reconstruct(&registry, &two, &coordinator, &managed_git)
        .await;

    let disabled = registry
        .disable(two.revision(), first_id)
        .expect("disable first Vault");
    collection
        .reconcile_and_reconstruct(&registry, &disabled, &coordinator, &managed_git)
        .await;
    assert_eq!(
        cache.snapshot_status(first_id).expect("first status"),
        Some(VaultSnapshotStatus {
            participating: false,
            freshness: VaultSnapshotFreshness::Fresh,
            searchable: true,
        })
    );
    assert!(
        cache
            .snapshot_status(second_id)
            .expect("second status")
            .expect("second snapshot")
            .participating
    );

    let enabled = registry
        .enable(disabled.revision(), first_id)
        .expect("enable first Vault");
    collection
        .reconcile_and_reconstruct(&registry, &enabled, &coordinator, &managed_git)
        .await;
    assert!(
        !cache
            .snapshot_status(first_id)
            .expect("first status after re-enable")
            .expect("retained first snapshot")
            .participating,
        "re-enabling must wait for successful Index publication"
    );

    let disconnected = registry
        .disconnect(enabled.revision(), first_id)
        .expect("disconnect first Vault");
    collection
        .reconcile_and_reconstruct(&registry, &disconnected, &coordinator, &managed_git)
        .await;
    assert_eq!(cache.snapshot_status(first_id).expect("first status"), None);
    assert_eq!(
        cache.snapshot_note_count(second_id).expect("second notes"),
        1
    );
}

#[test]
fn an_older_registry_snapshot_cannot_replace_a_newer_live_collection() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let first_path = directory.path().join("first");
    let second_path = directory.path().join("second");
    std::fs::create_dir_all(&first_path).expect("first Vault directory");
    std::fs::create_dir_all(&second_path).expect("second Vault directory");
    let one = add_local_vault(&registry, &empty, "First", first_path);
    let two = add_local_vault(&registry, &one, "Second", second_path);
    let second_id = vault_id_named(&two, "Second");
    let collection = VaultCollectionRuntime::new();

    collection.reconcile(&registry, &one);
    collection.reconcile(&registry, &two);
    collection.reconcile(&registry, &one);

    let live = collection.snapshot();
    assert_eq!(live.registry_revision, two.revision());
    assert!(live.vaults.contains_key(&second_id));
}

/// Activating a control block stats its directory, reads SQLite and walks the
/// whole tree registering watches. None of that may happen under the
/// collection lock every HTTP and MCP read takes, or a registry mutation
/// freezes every read for the length of the walk (#326).
#[test]
fn reconcile_activates_control_blocks_without_holding_the_collection_lock() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let first_path = directory.path().join("first");
    std::fs::create_dir_all(&first_path).expect("first Vault directory");
    let one = add_local_vault(&registry, &empty, "First", first_path);
    let collection = VaultCollectionRuntime::new();

    let observed = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    ACTIVATION_OBSERVER.with(|observer| {
        let collection = collection.clone();
        let observed = observed.clone();
        *observer.borrow_mut() = Some(Box::new(move || {
            observed
                .borrow_mut()
                .push(collection.state.try_write().is_ok());
        }));
    });
    assert!(collection.reconcile(&registry, &one));
    ACTIVATION_OBSERVER.with(|observer| observer.borrow_mut().take());

    assert_eq!(
        *observed.borrow(),
        vec![true],
        "the collection lock is free while the control block activates"
    );
    assert_eq!(collection.active_vault_ids().len(), 1);
}

/// Building outside the lock opens a window in which another reconciliation
/// can install its revision. The one that finds the map moved on must not
/// install blocks built from what it saw before; it starts over from what is
/// live, and still converges on the newest revision.
#[test]
fn reconcile_that_loses_the_install_race_rebuilds_from_the_live_collection() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let first_path = directory.path().join("first");
    let second_path = directory.path().join("second");
    std::fs::create_dir_all(&first_path).expect("first Vault directory");
    std::fs::create_dir_all(&second_path).expect("second Vault directory");
    let one = add_local_vault(&registry, &empty, "First", first_path);
    let two = add_local_vault(&registry, &one, "Second", second_path);
    let first_id = vault_id_named(&two, "First");
    let collection = VaultCollectionRuntime::new();

    // While the newer reconciliation is activating, an older one installs.
    let interleaved: std::rc::Rc<std::cell::RefCell<Option<VaultControlBlock>>> =
        std::rc::Rc::default();
    let entered = std::rc::Rc::new(std::cell::Cell::new(false));
    ACTIVATION_OBSERVER.with(|observer| {
        let collection = collection.clone();
        let registry = registry.clone();
        let one = one.clone();
        let interleaved = interleaved.clone();
        let entered = entered.clone();
        *observer.borrow_mut() = Some(Box::new(move || {
            if !entered.replace(true) {
                assert!(collection.reconcile(&registry, &one));
                *interleaved.borrow_mut() = collection.runtime(first_id);
            }
        }));
    });
    assert!(collection.reconcile(&registry, &two));
    ACTIVATION_OBSERVER.with(|observer| observer.borrow_mut().take());
    let interleaved = interleaved
        .borrow_mut()
        .take()
        .expect("the older reconciliation installed the first Vault");

    let live = collection.snapshot();
    assert_eq!(live.registry_revision, two.revision());
    assert_eq!(live.vaults.len(), 2);
    let first = collection.runtime(first_id).expect("first Vault");
    assert!(
        Arc::ptr_eq(&first.snapshot, &interleaved.snapshot),
        "the first Vault keeps the block the interleaved install made, rather than one \
         built before it and never installed"
    );
    assert!(first.is_accepting_operations());
}

#[tokio::test]
async fn disabling_a_vault_waits_for_an_active_foreground_mutation_safe_boundary() {
    use crate::vault_work::VaultWorkCoordinator;

    let directory = tempdir().expect("temporary state directory");
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let enabled = add_local_vault(&registry, &empty, "Vault", vault_path);
    let vault_id = vault_id_named(&enabled, "Vault");
    let collection = VaultCollectionRuntime::new();
    let (coordinator, _) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::without_durable_state(coordinator.clone());
    collection
        .reconcile_and_reconstruct(&registry, &enabled, &coordinator, &managed_git)
        .await;
    let runtime = collection.runtime(vault_id).expect("enabled runtime");
    let mutation = runtime
        .acquire_mutation()
        .await
        .expect("foreground mutation acquires its Vault lock");
    let disabled = registry
        .disable(enabled.revision(), vault_id)
        .expect("disable Vault");

    let reconciliation =
        collection.reconcile_and_reconstruct(&registry, &disabled, &coordinator, &managed_git);
    tokio::pin!(reconciliation);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(25), &mut reconciliation)
            .await
            .is_err(),
        "disable waits for the active foreground mutation"
    );
    assert!(!runtime.is_accepting_operations());

    drop(mutation);
    reconciliation.await;
    assert!(collection.runtime(vault_id).is_none());
}

#[tokio::test]
async fn shutdown_waits_for_an_active_foreground_mutation_safe_boundary() {
    use crate::vault_work::VaultWorkCoordinator;

    let directory = tempdir().expect("temporary state directory");
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let enabled = add_local_vault(&registry, &empty, "Vault", vault_path);
    let vault_id = vault_id_named(&enabled, "Vault");
    let collection = VaultCollectionRuntime::new();
    let (coordinator, _) = VaultWorkCoordinator::new();
    collection.reconcile(&registry, &enabled);
    let runtime = collection.runtime(vault_id).expect("enabled runtime");
    let mutation = runtime
        .acquire_mutation()
        .await
        .expect("foreground mutation acquires its Vault lock");

    let shutdown = collection.shutdown(&coordinator);
    tokio::pin!(shutdown);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(25), &mut shutdown)
            .await
            .is_err(),
        "shutdown waits for the active foreground mutation"
    );
    assert!(!runtime.is_accepting_operations());

    drop(mutation);
    shutdown.await;
}

#[tokio::test]
async fn an_older_reconciliation_cannot_readmit_work_after_a_newer_snapshot_applies() {
    use crate::vault_work::{ScheduleResult, VaultWorkCoordinator, VaultWorkKind};

    let directory = tempdir().expect("temporary state directory");
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let enabled = add_local_vault(&registry, &empty, "Vault", vault_path.clone());
    let vault_id = vault_id_named(&enabled, "Vault");
    let collection = VaultCollectionRuntime::new();
    let (coordinator, _) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::without_durable_state(coordinator.clone());
    collection
        .reconcile_and_reconstruct(&registry, &enabled, &coordinator, &managed_git)
        .await;
    let original = collection.runtime(vault_id).expect("enabled runtime");
    let mutation = original
        .acquire_mutation()
        .await
        .expect("foreground mutation acquires its Vault lock");
    let replacement = registry
        .edit(
            enabled.revision(),
            vault_id,
            VaultDefinitionEdit {
                name: "Vault".to_string(),
                source: RegistryVaultSource::Local { path: vault_path },
                exclude_patterns: vec!["ignored/**".to_string()],
                https_credentials: HttpsCredentialUpdate::Keep,
                confirm_identity_change: false,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("replace enabled Vault definition");
    let older =
        collection.reconcile_and_reconstruct(&registry, &replacement, &coordinator, &managed_git);
    tokio::pin!(older);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(25), &mut older)
            .await
            .is_err(),
        "replacement waits at the old mutation boundary"
    );
    let disabled = registry
        .disable(replacement.revision(), vault_id)
        .expect("disable replacement Vault");
    // The newer snapshot's collection state is applied while the older
    // lifecycle is still parked; its own full lifecycle runs once the older
    // one has resumed and bailed. The two cannot be interleaved the other way
    // round any more: since #321 the replacement block shares the retiring
    // block's write exclusion, so both lifecycles wait at one lock, and a
    // suspended future that is handed that lock and never polled would hold
    // it. In the process both are polled tasks, so they serialize; here the
    // fence being tested is `registry_revision`, which this advances.
    collection.reconcile(&registry, &disabled);

    drop(mutation);
    older.await;

    // Assert on the older lifecycle's own resumption, before anything else
    // reconciles: a trailing full lifecycle would retire the Vault again and
    // so would hide a re-admission this test exists to catch.
    assert!(collection.runtime(vault_id).is_none());
    assert_eq!(
        coordinator.request(vault_id, VaultWorkKind::Index),
        ScheduleResult::Rejected,
        "the resumed older reconciliation cannot re-admit retired work"
    );

    // The newer snapshot's own full lifecycle can now run; it must agree.
    collection
        .reconcile_and_reconstruct(&registry, &disabled, &coordinator, &managed_git)
        .await;
    assert!(collection.runtime(vault_id).is_none());
    assert_eq!(
        coordinator.request(vault_id, VaultWorkKind::Index),
        ScheduleResult::Rejected,
        "the newer snapshot's lifecycle leaves the Vault retired"
    );
}

#[tokio::test]
async fn restart_reconstructs_index_work_for_each_enabled_vault_from_the_collection() {
    use crate::vault_work::{VaultWorkCoordinator, VaultWorkError, VaultWorkKind};

    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let first_path = directory.path().join("first");
    let second_path = directory.path().join("second");
    std::fs::create_dir_all(&first_path).expect("first Vault directory");
    std::fs::create_dir_all(&second_path).expect("second Vault directory");
    let one = add_local_vault(&registry, &empty, "First", first_path);
    let two = add_local_vault(&registry, &one, "Second", second_path);
    let mut expected = [
        vault_id_named(&two, "First"),
        vault_id_named(&two, "Second"),
    ];
    expected.sort();
    let collection = VaultCollectionRuntime::new();
    let (coordinator, mut worker) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::without_durable_state(coordinator.clone());

    collection
        .reconcile_and_reconstruct(&registry, &two, &coordinator, &managed_git)
        .await;

    let mut reconstructed = Vec::new();
    for _ in expected {
        let turn = worker
            .run_next(|_| async { Ok::<(), VaultWorkError>(()) })
            .await
            .expect("reconstructed turn");
        assert_eq!(turn.request.kind(), VaultWorkKind::Index);
        reconstructed.push(turn.request.vault_id());
    }
    assert_eq!(reconstructed, expected);
}

#[tokio::test]
async fn restart_reports_retained_cache_freshness_while_reconstructing_index_work() {
    use crate::vault_work::{VaultWorkCoordinator, VaultWorkError, VaultWorkKind};

    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let fresh_path = directory.path().join("fresh");
    let stale_path = directory.path().join("stale");
    let absent_path = directory.path().join("absent");
    for path in [&fresh_path, &stale_path, &absent_path] {
        std::fs::create_dir_all(path).expect("Vault directory");
        std::fs::write(path.join("Home.md"), "# Home\n\ncontent").expect("Vault note");
    }
    let one = add_local_vault(&registry, &empty, "Fresh", fresh_path.clone());
    let two = add_local_vault(&registry, &one, "Stale", stale_path.clone());
    let three = add_local_vault(&registry, &two, "Absent", absent_path);
    let fresh_id = vault_id_named(&three, "Fresh");
    let stale_id = vault_id_named(&three, "Stale");
    let absent_id = vault_id_named(&three, "Absent");

    let cache = Arc::new(SqliteCache::in_memory(384).expect("open shared cache"));
    let embedder = StubEmbedder::new(384);
    cache
        .replace_vault_snapshot(
            fresh_id,
            &crate::vault::VaultIndex::build(&fresh_path).expect("build fresh index"),
            &embedder,
        )
        .expect("publish fresh snapshot");
    cache
        .replace_vault_snapshot(
            stale_id,
            &crate::vault::VaultIndex::build(&stale_path).expect("build stale index"),
            &embedder,
        )
        .expect("publish stale snapshot");
    cache
        .mark_vault_snapshot_stale(stale_id)
        .expect("mark retained snapshot stale");

    let collection = VaultCollectionRuntime::with_watching_and_cache(
        directory.path().join("cache.sqlite3"),
        cache,
    );
    let (coordinator, mut worker) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::without_durable_state(coordinator.clone());
    collection
        .reconcile_and_reconstruct(&registry, &three, &coordinator, &managed_git)
        .await;

    let runtime = collection.snapshot();
    assert_eq!(runtime.vaults[&fresh_id].search, VaultSearchStatus::Ready);
    assert!(runtime.vaults[&fresh_id].capabilities.search);
    assert_eq!(runtime.vaults[&stale_id].search, VaultSearchStatus::Stale);
    assert!(runtime.vaults[&stale_id].capabilities.search);
    assert_eq!(
        runtime.vaults[&absent_id].search,
        VaultSearchStatus::Unavailable
    );
    assert!(!runtime.vaults[&absent_id].capabilities.search);

    let mut reconstructed = Vec::new();
    for _ in [fresh_id, stale_id, absent_id] {
        let turn = worker
            .run_next(|_| async { Ok::<(), VaultWorkError>(()) })
            .await
            .expect("reconstructed Index turn");
        assert_eq!(turn.request.kind(), VaultWorkKind::Index);
        reconstructed.push(turn.request.vault_id());
    }
    reconstructed.sort();
    let mut expected = vec![fresh_id, stale_id, absent_id];
    expected.sort();
    assert_eq!(reconstructed, expected);
}

/// A restart landing between a Vault's structure pass and its embedding pass
/// finds a participating, fresh, vectorless generation. Reading freshness alone
/// would reconstruct it as `Ready`, advertising a search capability that would
/// answer every query with nothing.
#[tokio::test]
async fn restart_reconstructs_a_structure_only_snapshot_as_browsable_not_ready() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let vault_path = directory.path().join("browsable");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    std::fs::write(vault_path.join("Home.md"), "# Home\n\ncontent").expect("Vault note");
    let added = add_local_vault(&registry, &empty, "Browsable", vault_path.clone());
    let browsable_id = vault_id_named(&added, "Browsable");

    let cache = Arc::new(SqliteCache::in_memory(384).expect("open shared cache"));
    let embedder = StubEmbedder::new(384);
    let published = cache
        .publish_vault_structure_snapshot(
            browsable_id,
            &crate::vault::VaultIndex::build(&vault_path).expect("build index"),
            &embedder,
            true,
        )
        .expect("publish structure-only snapshot");
    assert!(published);

    let collection = VaultCollectionRuntime::with_watching_and_cache(
        directory.path().join("cache.sqlite3"),
        cache,
    );
    let (coordinator, _worker) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::without_durable_state(coordinator.clone());
    collection
        .reconcile_and_reconstruct(&registry, &added, &coordinator, &managed_git)
        .await;

    let runtime = collection.snapshot();
    assert_eq!(
        runtime.vaults[&browsable_id].search,
        VaultSearchStatus::Browsable
    );
    assert!(
        !runtime.vaults[&browsable_id].capabilities.search,
        "a Vault with no vectors must not advertise search"
    );
    assert!(
        runtime.vaults[&browsable_id].capabilities.browse,
        "its Notes are published and readable"
    );
}

/// A structure pass that lands before its embedding pass fails leaves a
/// participating generation with no vectors. Reporting that `Stale` would
/// grant it the `search` capability, and semantic search would then answer
/// every query with nothing while claiming to be a working stale snapshot.
#[tokio::test]
async fn a_vectorless_generation_never_advertises_search_even_when_stale() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let vault_path = directory.path().join("browsable");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    std::fs::write(vault_path.join("Home.md"), "# Home\n\ncontent").expect("Vault note");
    let added = add_local_vault(&registry, &empty, "Browsable", vault_path.clone());
    let browsable_id = vault_id_named(&added, "Browsable");

    let cache = Arc::new(SqliteCache::in_memory(384).expect("open shared cache"));
    let embedder = StubEmbedder::new(384);
    cache
        .publish_vault_structure_snapshot(
            browsable_id,
            &crate::vault::VaultIndex::build(&vault_path).expect("build index"),
            &embedder,
            true,
        )
        .expect("publish structure-only snapshot");
    // What a failed embedding pass leaves behind.
    cache
        .mark_vault_snapshot_stale(browsable_id)
        .expect("mark the vectorless generation stale");

    let collection = VaultCollectionRuntime::with_watching_and_cache(
        directory.path().join("cache.sqlite3"),
        cache,
    );
    let (coordinator, _worker) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::without_durable_state(coordinator.clone());
    collection
        .reconcile_and_reconstruct(&registry, &added, &coordinator, &managed_git)
        .await;

    let runtime = collection.snapshot();
    assert_eq!(
        runtime.vaults[&browsable_id].search,
        VaultSearchStatus::Browsable,
        "vectorless outranks stale: a generation with no vectors is not a searchable one"
    );
    assert!(
        !runtime.vaults[&browsable_id].capabilities.search,
        "a Vault with no vectors must never advertise search"
    );
    assert!(runtime.vaults[&browsable_id].capabilities.browse);
}

#[tokio::test]
async fn disabling_a_vault_waits_for_its_active_work_safe_boundary() {
    use std::sync::Arc;

    use crate::vault_work::{ScheduleResult, VaultWorkCoordinator, VaultWorkError};

    let directory = tempdir().expect("temporary state directory");
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let enabled = add_local_vault(&registry, &empty, "Vault", vault_path);
    let vault_id = vault_id_named(&enabled, "Vault");
    let collection = VaultCollectionRuntime::new();
    let (coordinator, mut worker) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::without_durable_state(coordinator.clone());
    collection
        .reconcile_and_reconstruct(&registry, &enabled, &coordinator, &managed_git)
        .await;

    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let running = tokio::spawn({
        let started = started.clone();
        let release = release.clone();
        async move {
            worker
                .run_next(move |request| {
                    let started = started.clone();
                    let release = release.clone();
                    async move {
                        assert_eq!(request.vault_id(), vault_id);
                        started.notify_one();
                        release.notified().await;
                        Ok::<(), VaultWorkError>(())
                    }
                })
                .await
        }
    });
    started.notified().await;

    let disabled = registry
        .disable(enabled.revision(), vault_id)
        .expect("disable Vault");
    let reconciliation =
        collection.reconcile_and_reconstruct(&registry, &disabled, &coordinator, &managed_git);
    tokio::pin!(reconciliation);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(25), &mut reconciliation)
            .await
            .is_err(),
        "disable waits only for the Vault's active work"
    );
    assert_eq!(
        coordinator.request(vault_id, VaultWorkKind::Index),
        ScheduleResult::Rejected
    );

    release.notify_one();
    reconciliation.await;
    running
        .await
        .expect("worker task")
        .expect("active work completes")
        .result
        .expect("active work succeeds");
    assert!(collection.runtime(vault_id).is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disabling_after_an_admitted_index_retires_its_late_publication() {
    let directory = tempdir().expect("temporary state directory");
    let first_path = directory.path().join("first");
    let second_path = directory.path().join("second");
    for path in [&first_path, &second_path] {
        std::fs::create_dir_all(path).expect("Vault directory");
        std::fs::write(path.join("Home.md"), "# Home\n\nold").expect("Vault note");
    }
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let one = add_local_vault(&registry, &empty, "First", first_path.clone());
    let both = add_local_vault(&registry, &one, "Second", second_path.clone());
    let first = vault_id_named(&both, "First");
    let second = vault_id_named(&both, "Second");
    let cache = Arc::new(SqliteCache::in_memory(384).expect("cache"));
    let embedder: Arc<dyn Embedder> = Arc::new(StubEmbedder::new(384));
    for (id, path) in [(first, &first_path), (second, &second_path)] {
        cache
            .replace_vault_snapshot(
                id,
                &crate::vault::VaultIndex::build(path).expect("index"),
                embedder.as_ref(),
            )
            .expect("publish");
    }
    let collection = VaultCollectionRuntime::with_watching_and_cache(
        directory.path().join("cache.sqlite3"),
        cache.clone(),
    );
    let (coordinator, mut worker) = VaultWorkCoordinator::new();
    let managed_git = Arc::new(ManagedGitScheduler::without_durable_state(
        coordinator.clone(),
    ));
    collection
        .reconcile_and_reconstruct(&registry, &both, &coordinator, &managed_git)
        .await;
    // Drain reconstruction requests; snapshots above are the retained baseline.
    for _ in [first, second] {
        worker
            .run_next(|_| async { Ok::<(), VaultWorkError>(()) })
            .await
            .expect("turn");
    }
    std::fs::write(first_path.join("Home.md"), "# Home\n\nnew").expect("new note");
    coordinator.request(first, VaultWorkKind::Index);
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let running = tokio::spawn({
        let collection = collection.clone();
        let cache = cache.clone();
        let embedder = embedder.clone();
        let started = started.clone();
        let release = release.clone();
        async move {
            let first_collection = collection.clone();
            let first_cache = cache.clone();
            let first_embedder = embedder.clone();
            let outcome = worker
                .run_next(move |request| {
                    let started = started.clone();
                    let release = release.clone();
                    async move {
                        started.notify_one();
                        release.notified().await;
                        dispatch_vault_index_turn(
                            &first_collection,
                            first_cache,
                            first_embedder,
                            request,
                        )
                        .await
                    }
                })
                .await;
            let rerun = worker
                .run_next({
                    let collection = collection.clone();
                    let cache = cache.clone();
                    let embedder = embedder.clone();
                    move |request| async move {
                        dispatch_vault_index_turn(&collection, cache, embedder, request).await
                    }
                })
                .await;
            (worker, outcome, rerun)
        }
    });
    started.notified().await;
    let phase_entered = Arc::new(std::sync::Barrier::new(2));
    let release_phase = Arc::new(std::sync::Barrier::new(2));
    collection.set_after_reconcile_before_drain_hook(Some(Arc::new({
        let phase_entered = phase_entered.clone();
        let release_phase = release_phase.clone();
        move || {
            phase_entered.wait();
            release_phase.wait();
        }
    })));
    let disabled = registry.disable(both.revision(), first).expect("disable");
    let disable_reconcile = tokio::spawn({
        let collection = collection.clone();
        let registry = registry.clone();
        let coordinator = coordinator.clone();
        let managed_git = managed_git.clone();
        let disabled = disabled.clone();
        async move {
            collection
                .reconcile_and_reconstruct(&registry, &disabled, &coordinator, &managed_git)
                .await;
        }
    });
    tokio::task::spawn_blocking({
        let phase_entered = phase_entered.clone();
        move || phase_entered.wait()
    })
    .await
    .expect("disable reaches its reconcile phase");
    collection.set_after_reconcile_before_drain_hook(None);
    let enabled = registry.enable(disabled.revision(), first).expect("enable");
    let mut enable_reconcile = tokio::spawn({
        let collection = collection.clone();
        let registry = registry.clone();
        let coordinator = coordinator.clone();
        let managed_git = managed_git.clone();
        async move {
            collection
                .reconcile_and_reconstruct(&registry, &enabled, &coordinator, &managed_git)
                .await;
        }
    });
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(25), &mut enable_reconcile,)
            .await
            .is_err(),
        "newer enable waits until the older reconcile finishes its drain phase"
    );
    tokio::task::spawn_blocking(move || release_phase.wait())
        .await
        .expect("release disable reconcile phase");
    release.notify_one();
    disable_reconcile.await.expect("disable reconciliation");
    enable_reconcile.await.expect("enable reconciliation");
    let (_worker, outcome, rerun) = running.await.expect("worker");
    outcome.expect("turn").result.expect("index");
    rerun
        .expect("enabled Index")
        .result
        .expect("enabled publication");
    assert!(
        cache
            .snapshot_status(first)
            .expect("status")
            .expect("snapshot")
            .participating
    );
    assert!(
        cache
            .snapshot_status(second)
            .expect("status")
            .expect("snapshot")
            .participating
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reenable_waits_until_disable_finishes_cache_retirement() {
    let directory = tempdir().expect("temporary state directory");
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    std::fs::write(vault_path.join("Home.md"), "# Home\n\ncontent").expect("Vault note");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let enabled = add_local_vault(&registry, &empty, "Vault", vault_path.clone());
    let vault_id = vault_id_named(&enabled, "Vault");
    let cache = Arc::new(SqliteCache::in_memory(384).expect("cache"));
    let embedder: Arc<dyn Embedder> = Arc::new(StubEmbedder::new(384));
    cache
        .replace_vault_snapshot(
            vault_id,
            &crate::vault::VaultIndex::build(&vault_path).expect("index"),
            embedder.as_ref(),
        )
        .expect("publish retained snapshot");
    let collection = VaultCollectionRuntime::with_watching_and_cache(
        directory.path().join("cache.sqlite3"),
        cache.clone(),
    );
    let (coordinator, mut worker) = VaultWorkCoordinator::new();
    let managed_git = Arc::new(ManagedGitScheduler::without_durable_state(
        coordinator.clone(),
    ));
    collection
        .reconcile_and_reconstruct(&registry, &enabled, &coordinator, &managed_git)
        .await;
    worker
        .run_next(|_| async { Ok::<(), VaultWorkError>(()) })
        .await
        .expect("initial reconstruction turn");

    let retirement_entered = Arc::new(std::sync::Barrier::new(2));
    let release_retirement = Arc::new(std::sync::Barrier::new(2));
    collection.set_after_post_wait_before_retirement_hook(Some(Arc::new({
        let retirement_entered = retirement_entered.clone();
        let release_retirement = release_retirement.clone();
        move || {
            retirement_entered.wait();
            release_retirement.wait();
        }
    })));
    let disabled = registry
        .disable(enabled.revision(), vault_id)
        .expect("disable Vault");
    let disable_reconcile = tokio::spawn({
        let collection = collection.clone();
        let registry = registry.clone();
        let coordinator = coordinator.clone();
        let managed_git = managed_git.clone();
        let disabled = disabled.clone();
        async move {
            collection
                .reconcile_and_reconstruct(&registry, &disabled, &coordinator, &managed_git)
                .await;
        }
    });
    tokio::task::spawn_blocking({
        let retirement_entered = retirement_entered.clone();
        move || retirement_entered.wait()
    })
    .await
    .expect("disable reaches cache-retirement phase");
    collection.set_after_post_wait_before_retirement_hook(None);

    let reenabled = registry
        .enable(disabled.revision(), vault_id)
        .expect("re-enable Vault");
    let mut enable_reconcile = tokio::spawn({
        let collection = collection.clone();
        let registry = registry.clone();
        let coordinator = coordinator.clone();
        let managed_git = managed_git.clone();
        async move {
            collection
                .reconcile_and_reconstruct(&registry, &reenabled, &coordinator, &managed_git)
                .await;
        }
    });
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(25), &mut enable_reconcile)
            .await
            .is_err(),
        "re-enable waits until disable completes cache retirement"
    );
    tokio::task::spawn_blocking(move || release_retirement.wait())
        .await
        .expect("release cache-retirement phase");
    disable_reconcile.await.expect("disable reconciliation");
    enable_reconcile.await.expect("enable reconciliation");

    worker
        .run_next({
            let collection = collection.clone();
            let cache = cache.clone();
            let embedder = embedder.clone();
            move |request| async move {
                dispatch_vault_index_turn(&collection, cache, embedder, request).await
            }
        })
        .await
        .expect("re-enabled Index turn")
        .result
        .expect("re-enabled publication");
    assert!(collection.runtime(vault_id).is_some());
    assert!(
        cache
            .snapshot_status(vault_id)
            .expect("snapshot status")
            .expect("snapshot")
            .participating
    );
}

#[tokio::test]
async fn disconnecting_after_an_admitted_index_deletes_its_late_publication() {
    let directory = tempdir().expect("temporary state directory");
    let first_path = directory.path().join("first");
    let second_path = directory.path().join("second");
    for path in [&first_path, &second_path] {
        std::fs::create_dir_all(path).expect("Vault directory");
        std::fs::write(path.join("Home.md"), "# Home\n\nold").expect("Vault note");
    }
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let one = add_local_vault(&registry, &empty, "First", first_path.clone());
    let both = add_local_vault(&registry, &one, "Second", second_path.clone());
    let first = vault_id_named(&both, "First");
    let second = vault_id_named(&both, "Second");
    let cache = Arc::new(SqliteCache::in_memory(384).expect("cache"));
    let embedder: Arc<dyn Embedder> = Arc::new(StubEmbedder::new(384));
    for (id, path) in [(first, &first_path), (second, &second_path)] {
        cache
            .replace_vault_snapshot(
                id,
                &crate::vault::VaultIndex::build(path).expect("index"),
                embedder.as_ref(),
            )
            .expect("publish");
    }
    let collection = VaultCollectionRuntime::with_watching_and_cache(
        directory.path().join("cache.sqlite3"),
        cache.clone(),
    );
    let (coordinator, mut worker) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::without_durable_state(coordinator.clone());
    collection
        .reconcile_and_reconstruct(&registry, &both, &coordinator, &managed_git)
        .await;
    for _ in [first, second] {
        worker
            .run_next(|_| async { Ok::<(), VaultWorkError>(()) })
            .await
            .expect("turn");
    }
    coordinator.request(first, VaultWorkKind::Index);
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let running = tokio::spawn({
        let collection = collection.clone();
        let cache = cache.clone();
        let embedder = embedder.clone();
        let started = started.clone();
        let release = release.clone();
        async move {
            worker
                .run_next(move |request| {
                    let started = started.clone();
                    let release = release.clone();
                    async move {
                        started.notify_one();
                        release.notified().await;
                        dispatch_vault_index_turn(&collection, cache, embedder, request).await
                    }
                })
                .await
        }
    });
    started.notified().await;
    let disconnected = registry
        .disconnect(both.revision(), first)
        .expect("disconnect");
    let reconcile =
        collection.reconcile_and_reconstruct(&registry, &disconnected, &coordinator, &managed_git);
    tokio::pin!(reconcile);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(25), &mut reconcile)
            .await
            .is_err()
    );
    release.notify_one();
    reconcile.await;
    running
        .await
        .expect("worker")
        .expect("turn")
        .result
        .expect("index");
    assert_eq!(cache.snapshot_status(first).expect("status"), None);
    assert_eq!(cache.snapshot_note_count(first).expect("rows"), 0);
    assert!(
        cache
            .snapshot_status(second)
            .expect("status")
            .expect("snapshot")
            .participating
    );
}

#[tokio::test]
async fn disconnecting_a_disabled_vault_deletes_its_retained_snapshot() {
    let directory = tempdir().expect("temporary state directory");
    let first_path = directory.path().join("first");
    let second_path = directory.path().join("second");
    for path in [&first_path, &second_path] {
        std::fs::create_dir_all(path).expect("Vault directory");
        std::fs::write(path.join("Home.md"), "# Home\n\ncontent").expect("Vault note");
    }
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let one = add_local_vault(&registry, &empty, "First", first_path.clone());
    let both = add_local_vault(&registry, &one, "Second", second_path.clone());
    let first = vault_id_named(&both, "First");
    let second = vault_id_named(&both, "Second");
    let cache = Arc::new(SqliteCache::in_memory(384).expect("cache"));
    let embedder = StubEmbedder::new(384);
    for (id, path) in [(first, &first_path), (second, &second_path)] {
        cache
            .replace_vault_snapshot(
                id,
                &crate::vault::VaultIndex::build(path).expect("index"),
                &embedder,
            )
            .expect("publish");
    }
    let collection = VaultCollectionRuntime::with_watching_and_cache(
        directory.path().join("cache.sqlite3"),
        cache.clone(),
    );
    let (coordinator, _worker) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::without_durable_state(coordinator.clone());
    collection
        .reconcile_and_reconstruct(&registry, &both, &coordinator, &managed_git)
        .await;
    let disabled = registry.disable(both.revision(), first).expect("disable");
    collection
        .reconcile_and_reconstruct(&registry, &disabled, &coordinator, &managed_git)
        .await;
    assert!(
        !cache
            .snapshot_status(first)
            .expect("status")
            .expect("snapshot")
            .participating
    );
    let disconnected = registry
        .disconnect(disabled.revision(), first)
        .expect("disconnect");
    collection
        .reconcile_and_reconstruct(&registry, &disconnected, &coordinator, &managed_git)
        .await;
    assert_eq!(cache.snapshot_status(first).expect("status"), None);
    assert_eq!(cache.snapshot_note_count(first).expect("rows"), 0);
    assert!(
        cache
            .snapshot_status(second)
            .expect("status")
            .expect("snapshot")
            .participating
    );
}

#[tokio::test]
async fn restart_retries_a_failed_disconnect_retirement() {
    let directory = tempdir().expect("temporary state directory");
    let first_path = directory.path().join("first");
    let second_path = directory.path().join("second");
    for path in [&first_path, &second_path] {
        std::fs::create_dir_all(path).expect("dir");
        std::fs::write(path.join("Home.md"), "# Home").expect("note");
    }
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("recovery"),
    };
    let one = add_local_vault(&registry, &empty, "First", first_path.clone());
    let both = add_local_vault(&registry, &one, "Second", second_path.clone());
    let first = vault_id_named(&both, "First");
    let second = vault_id_named(&both, "Second");
    let cache = Arc::new(SqliteCache::in_memory(384).expect("cache"));
    let embedder = StubEmbedder::new(384);
    for (id, path) in [(first, &first_path), (second, &second_path)] {
        cache
            .replace_vault_snapshot(
                id,
                &crate::vault::VaultIndex::build(path).expect("index"),
                &embedder,
            )
            .expect("publish");
    }
    let collection = VaultCollectionRuntime::with_watching_and_cache(
        directory.path().join("cache.sqlite3"),
        cache.clone(),
    );
    let (coordinator, _worker) = VaultWorkCoordinator::new();
    let managed = ManagedGitScheduler::without_durable_state(coordinator.clone());
    collection
        .reconcile_and_reconstruct(&registry, &both, &coordinator, &managed)
        .await;
    cache.connection().expect("conn").execute_batch(&format!("CREATE TRIGGER fail_disconnect BEFORE DELETE ON vault_snapshots WHEN OLD.vault_id = '{}' BEGIN SELECT RAISE(ABORT, 'disconnect failed'); END;", first)).expect("trigger");
    let disconnected = registry
        .disconnect(both.revision(), first)
        .expect("disconnect");
    let (sender, receiver) = tokio::sync::oneshot::channel();
    collection
        .reconcile_and_reconstruct_and_wait_for_mutation_boundary(
            &registry,
            &disconnected,
            &coordinator,
            &managed,
            sender,
        )
        .await;
    assert!(receiver.await.expect("boundary").is_err());
    cache
        .connection()
        .expect("conn")
        .execute_batch("DROP TRIGGER fail_disconnect;")
        .expect("drop trigger");
    let restarted = VaultCollectionRuntime::with_watching_and_cache(
        directory.path().join("restart.sqlite3"),
        cache.clone(),
    );
    let (restart_work, _worker) = VaultWorkCoordinator::new();
    let restart_managed = ManagedGitScheduler::without_durable_state(restart_work.clone());
    restarted
        .reconcile_and_reconstruct(&registry, &disconnected, &restart_work, &restart_managed)
        .await;
    assert_eq!(cache.snapshot_status(first).expect("status"), None);
    assert_eq!(cache.snapshot_note_count(first).expect("rows"), 0);
    assert!(
        cache
            .snapshot_status(second)
            .expect("status")
            .expect("snapshot")
            .participating
    );
}

#[tokio::test]
async fn disable_reports_a_target_scoped_snapshot_retirement_failure() {
    let directory = tempdir().expect("temporary state directory");
    let first_path = directory.path().join("first");
    let second_path = directory.path().join("second");
    for path in [&first_path, &second_path] {
        std::fs::create_dir_all(path).expect("dir");
        std::fs::write(path.join("Home.md"), "# Home").expect("note");
    }
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("recovery"),
    };
    let one = add_local_vault(&registry, &empty, "First", first_path.clone());
    let both = add_local_vault(&registry, &one, "Second", second_path.clone());
    let first = vault_id_named(&both, "First");
    let second = vault_id_named(&both, "Second");
    let cache = Arc::new(SqliteCache::in_memory(384).expect("cache"));
    let embedder = StubEmbedder::new(384);
    for (id, path) in [(first, &first_path), (second, &second_path)] {
        cache
            .replace_vault_snapshot(
                id,
                &crate::vault::VaultIndex::build(path).expect("index"),
                &embedder,
            )
            .expect("publish");
    }
    let collection = VaultCollectionRuntime::with_watching_and_cache(
        directory.path().join("cache.sqlite3"),
        cache.clone(),
    );
    let (coordinator, _worker) = VaultWorkCoordinator::new();
    let managed = ManagedGitScheduler::without_durable_state(coordinator.clone());
    collection
        .reconcile_and_reconstruct(&registry, &both, &coordinator, &managed)
        .await;
    cache.connection().expect("conn").execute_batch(&format!("CREATE TRIGGER fail_disable BEFORE UPDATE OF participating ON vault_snapshots WHEN OLD.vault_id = '{}' BEGIN SELECT RAISE(ABORT, 'injected retirement failure'); END;", first)).expect("trigger");
    let disabled = registry
        .disable(both.revision(), first)
        .expect("disable committed");
    let (sender, receiver) = tokio::sync::oneshot::channel();
    collection
        .reconcile_and_reconstruct_and_wait_for_mutation_boundary(
            &registry,
            &disabled,
            &coordinator,
            &managed,
            sender,
        )
        .await;
    assert!(receiver.await.expect("boundary").is_err());
    assert!(!collection.snapshot().vaults[&first].enabled);
    assert!(
        cache
            .snapshot_status(second)
            .expect("status")
            .expect("snapshot")
            .participating
    );
    cache
        .connection()
        .expect("conn")
        .execute_batch("DROP TRIGGER fail_disable;")
        .expect("drop trigger");
    let (retry_sender, retry_receiver) = tokio::sync::oneshot::channel();
    collection
        .reconcile_and_reconstruct_and_wait_for_mutation_boundary(
            &registry,
            &disabled,
            &coordinator,
            &managed,
            retry_sender,
        )
        .await;
    assert!(retry_receiver.await.expect("retry boundary").is_ok());
    assert!(
        !cache
            .snapshot_status(first)
            .expect("status")
            .expect("snapshot")
            .participating
    );
    let enabled = registry
        .enable(disabled.revision(), first)
        .expect("enable committed");
    collection
        .reconcile_and_reconstruct(&registry, &enabled, &coordinator, &managed)
        .await;
    assert!(
        !cache
            .snapshot_status(first)
            .expect("status")
            .expect("snapshot")
            .participating,
        "re-enable must wait for a successful new Index publication"
    );
}

#[tokio::test]
async fn replacing_an_enabled_vault_waits_for_old_work_then_reconstructs_new_work() {
    use std::sync::Arc;

    use crate::vault_work::{ScheduleResult, VaultWorkCoordinator, VaultWorkError};

    let directory = tempdir().expect("temporary state directory");
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let enabled = add_local_vault(&registry, &empty, "Vault", vault_path.clone());
    let vault_id = vault_id_named(&enabled, "Vault");
    let collection = VaultCollectionRuntime::new();
    let (coordinator, mut worker) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::without_durable_state(coordinator.clone());
    collection
        .reconcile_and_reconstruct(&registry, &enabled, &coordinator, &managed_git)
        .await;

    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let running = tokio::spawn({
        let started = started.clone();
        let release = release.clone();
        async move {
            let outcome = worker
                .run_next(move |request| {
                    let started = started.clone();
                    let release = release.clone();
                    async move {
                        assert_eq!(request.vault_id(), vault_id);
                        started.notify_one();
                        release.notified().await;
                        Ok::<(), VaultWorkError>(())
                    }
                })
                .await;
            (worker, outcome)
        }
    });
    started.notified().await;

    let replacement = registry
        .edit(
            enabled.revision(),
            vault_id,
            VaultDefinitionEdit {
                name: "Vault".to_string(),
                source: RegistryVaultSource::Local { path: vault_path },
                exclude_patterns: vec!["ignored/**".to_string()],
                https_credentials: HttpsCredentialUpdate::Keep,
                confirm_identity_change: false,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("replace enabled Vault definition");
    let reconciliation =
        collection.reconcile_and_reconstruct(&registry, &replacement, &coordinator, &managed_git);
    tokio::pin!(reconciliation);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(25), &mut reconciliation)
            .await
            .is_err(),
        "replacement waits for the old control block's active work"
    );
    assert_eq!(
        coordinator.request(vault_id, VaultWorkKind::Index),
        ScheduleResult::Rejected
    );

    release.notify_one();
    reconciliation.await;
    let (mut worker, old_outcome) = running.await.expect("worker task");
    old_outcome
        .expect("old active work completes")
        .result
        .expect("old active work succeeds");
    let replacement_turn = worker
        .run_next(|_| async { Ok::<(), VaultWorkError>(()) })
        .await
        .expect("replacement work reconstructed");
    assert_eq!(replacement_turn.request.vault_id(), vault_id);
    assert_eq!(replacement_turn.request.kind(), VaultWorkKind::Index);
}

#[tokio::test]
async fn disconnecting_a_vault_discards_its_work_without_delaying_another_vault() {
    use crate::vault_work::{ScheduleResult, VaultWorkCoordinator, VaultWorkError};

    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let target_path = directory.path().join("target");
    let healthy_path = directory.path().join("healthy");
    std::fs::create_dir_all(&target_path).expect("target Vault directory");
    std::fs::create_dir_all(&healthy_path).expect("healthy Vault directory");
    let target = add_local_vault(&registry, &empty, "Target", target_path);
    let both = add_local_vault(&registry, &target, "Healthy", healthy_path);
    let target_id = vault_id_named(&both, "Target");
    let healthy_id = vault_id_named(&both, "Healthy");
    let collection = VaultCollectionRuntime::new();
    let (coordinator, mut worker) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::without_durable_state(coordinator.clone());
    collection
        .reconcile_and_reconstruct(&registry, &both, &coordinator, &managed_git)
        .await;

    let disconnected = registry
        .disconnect(both.revision(), target_id)
        .expect("disconnect target Vault");
    collection
        .reconcile_and_reconstruct(&registry, &disconnected, &coordinator, &managed_git)
        .await;

    assert!(collection.runtime(target_id).is_none());
    assert_eq!(
        coordinator.request(target_id, VaultWorkKind::Index),
        ScheduleResult::Rejected
    );
    let healthy_turn = worker
        .run_next(|_| async { Ok::<(), VaultWorkError>(()) })
        .await
        .expect("healthy Vault work remains runnable");
    assert_eq!(healthy_turn.request.vault_id(), healthy_id);
    assert_eq!(healthy_turn.request.kind(), VaultWorkKind::Index);
}

#[tokio::test]
async fn graceful_shutdown_revokes_vaults_and_discards_reconstructible_work() {
    use std::sync::Arc;

    use crate::vault_work::{ScheduleResult, VaultWorkCoordinator, VaultWorkError, VaultWorkKind};

    let directory = tempdir().expect("temporary state directory");
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let snapshot = add_local_vault(&registry, &empty, "Vault", vault_path);
    let vault_id = vault_id_named(&snapshot, "Vault");
    let collection = VaultCollectionRuntime::new();
    let (coordinator, mut worker) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::without_durable_state(coordinator.clone());
    collection
        .reconcile_and_reconstruct(&registry, &snapshot, &coordinator, &managed_git)
        .await;
    let runtime = collection.runtime(vault_id).expect("active runtime");
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let running = tokio::spawn({
        let started = started.clone();
        let release = release.clone();
        async move {
            let outcome = worker
                .run_next(move |request| {
                    let started = started.clone();
                    let release = release.clone();
                    async move {
                        assert_eq!(request.vault_id(), vault_id);
                        started.notify_one();
                        release.notified().await;
                        Ok::<(), VaultWorkError>(())
                    }
                })
                .await;
            (worker, outcome)
        }
    });
    started.notified().await;
    assert_eq!(
        coordinator.request(vault_id, VaultWorkKind::Git),
        ScheduleResult::Queued
    );

    let mut shutdown = Box::pin(tokio::spawn({
        let collection = collection.clone();
        let coordinator = coordinator.clone();
        async move { collection.shutdown(&coordinator).await }
    }));
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(25), &mut shutdown)
            .await
            .is_err(),
        "shutdown waits for active work instead of draining the queued rerun"
    );

    release.notify_one();
    shutdown.await.expect("shutdown task");
    let (mut worker, active_outcome) = running.await.expect("worker task");
    active_outcome
        .expect("active work completes")
        .result
        .expect("active work succeeds");

    assert!(!runtime.is_accepting_operations());
    assert_eq!(
        coordinator.request(vault_id, VaultWorkKind::Index),
        ScheduleResult::Rejected
    );
    assert!(
        worker
            .run_next(|_| async { Ok::<(), VaultWorkError>(()) })
            .await
            .is_none(),
        "queued work is reconstructed after restart instead of delaying shutdown"
    );
}

/// Restart reconstruction must arm managed-Git polling, not just Vault
/// activation: a Vault reconstructed from an existing on-disk registry is
/// registered with `ManagedGitScheduler` and due immediately, so
/// `spawn_scheduler_tick`'s first tick runs an initial sync and every later
/// re-arm keeps it on its configured interval. Nothing covered this before:
/// the scheduler's own tests activate it by hand, and
/// `vault_management.rs`'s cover only the *create* path, so a restart —
/// the one path every deployment takes on every deploy — reached the
/// scheduler through an untested branch of the activation loop.
///
/// A `Local` Vault in the same collection proves the other half: a source
/// with no remote is never tracked, so reconstruction cannot start polling
/// something that has nothing to poll.
#[tokio::test]
async fn restart_reconstruction_arms_managed_git_polling_and_leaves_local_vaults_alone() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let local_path = directory.path().join("local");
    std::fs::create_dir_all(&local_path).expect("local Vault directory");
    let one = add_local_vault(&registry, &empty, "Local notes", local_path);
    let committed = registry
        .add(
            one.revision(),
            NewVaultDefinition {
                name: "Managed".to_string(),
                enabled: true,
                source: RegistryVaultSource::ManagedGit {
                    repository_url: "https://example.test/vault.git".to_string(),
                    branch: Some("main".to_string()),
                    vault_subdirectory: None,
                    mode: VaultGitMode::PullOnly,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                },
                exclude_patterns: Vec::new(),
                https_credentials: None,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("add managed Vault");
    let managed_vault = vault_id_named(&committed, "Managed");
    let local_vault = vault_id_named(&committed, "Local notes");
    // The checkout this Vault already had before the restart.
    let vault_path = registry.vault_path(
        &committed
            .definitions()
            .find(|definition| definition.vault_id() == managed_vault)
            .expect("managed Vault definition"),
    );
    std::fs::create_dir_all(&vault_path).expect("existing checkout");
    std::fs::write(vault_path.join("Home.md"), "# Home").expect("note");

    // A fresh process: new collection runtime, coordinator, and scheduler,
    // reconstructing from the registry exactly as `server::start_instance` does.
    let collection = VaultCollectionRuntime::new();
    let (coordinator, _worker) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::without_durable_state(coordinator.clone());
    let reloaded = match registry.load().expect("reload registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    collection
        .reconcile_and_reconstruct(&registry, &reloaded, &coordinator, &managed_git)
        .await;

    assert_eq!(
        managed_git.poll_interval_for_test(managed_vault),
        Some(std::time::Duration::from_secs(
            DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS
        )),
        "restart reconstruction must register a managed-Git Vault with the scheduler"
    );
    assert!(
        managed_git
            .next_attempt_for_test(managed_vault)
            .expect("armed schedule")
            <= std::time::Instant::now(),
        "a reconstructed managed-Git Vault must be due immediately, not one interval out"
    );
    assert_eq!(
        managed_git.poll_interval_for_test(local_vault),
        None,
        "a Local Vault has no remote and must never be scheduled"
    );
}

/// Disconnecting a Vault removes it from the collection entirely, so the
/// durable record of its Git turns must go with it — otherwise reconnecting
/// the same Vault ID later would inherit a stale countdown from a Vault that
/// is, as far as the operator is concerned, gone. Disabling deliberately does
/// *not* forget: a Vault that comes back tomorrow should resume its schedule
/// rather than re-sync for having been paused.
#[tokio::test]
async fn disconnecting_a_vault_forgets_its_remembered_git_turn() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let committed = registry
        .add(
            empty.revision(),
            NewVaultDefinition {
                name: "Managed".to_string(),
                enabled: true,
                source: RegistryVaultSource::ManagedGit {
                    repository_url: "https://example.test/vault.git".to_string(),
                    branch: Some("main".to_string()),
                    vault_subdirectory: None,
                    mode: VaultGitMode::PullOnly,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                },
                exclude_patterns: Vec::new(),
                https_credentials: None,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("add managed Vault");
    let vault_id = vault_id_named(&committed, "Managed");
    let store = Arc::new(
        crate::vault_runtime_state::VaultRuntimeStateStore::beside_registry(registry.path()),
    );
    store
        .record_git_turn(
            vault_id,
            crate::vault_runtime_state::GitTurnRecord {
                completed_at: std::time::SystemTime::now(),
                outcome: crate::vault_runtime_state::GitTurnOutcome::UpToDate,
            },
        )
        .expect("remember a turn");

    let collection = VaultCollectionRuntime::new();
    let (coordinator, _worker) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::with_state_store(coordinator.clone(), store.clone());
    collection
        .reconcile_and_reconstruct(&registry, &committed, &coordinator, &managed_git)
        .await;

    let disconnected = registry
        .disconnect(committed.revision(), vault_id)
        .expect("disconnect the Vault");
    collection
        .reconcile_and_reconstruct(&registry, &disconnected, &coordinator, &managed_git)
        .await;

    assert_eq!(
        store.last_git_turn(vault_id),
        None,
        "a disconnected Vault must leave no remembered Git turn behind"
    );
}

/// The behavior the durable schedule exists to deliver, and the one the
/// scheduler alone cannot: reconstruction must not force a Git turn for a
/// Vault that is not due. Activation publishes a `Pending` Git status on
/// every fresh process, and requesting a turn on that alone is what made
/// every restart re-sync — which in turn re-armed the interval from the
/// restart, so a deployment redeployed more often than its poll interval
/// never reached a scheduled turn at all.
#[tokio::test]
async fn restart_reconstruction_does_not_re_sync_a_managed_git_vault_that_is_not_due() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let committed = registry
        .add(
            empty.revision(),
            NewVaultDefinition {
                name: "Managed".to_string(),
                enabled: true,
                source: RegistryVaultSource::ManagedGit {
                    repository_url: "https://example.test/vault.git".to_string(),
                    branch: Some("main".to_string()),
                    vault_subdirectory: None,
                    mode: VaultGitMode::PullOnly,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                },
                exclude_patterns: Vec::new(),
                https_credentials: None,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("add managed Vault");
    let vault_id = vault_id_named(&committed, "Managed");
    let vault_path = registry.vault_path(
        &committed
            .definitions()
            .find(|definition| definition.vault_id() == vault_id)
            .expect("managed Vault definition"),
    );
    std::fs::create_dir_all(&vault_path).expect("the checkout it already had");
    let store = Arc::new(
        crate::vault_runtime_state::VaultRuntimeStateStore::beside_registry(registry.path()),
    );
    store
        .record_git_turn(
            vault_id,
            crate::vault_runtime_state::GitTurnRecord {
                // An hour ago, against a 24h interval: nowhere near due.
                completed_at: std::time::SystemTime::now() - std::time::Duration::from_secs(3600),
                outcome: crate::vault_runtime_state::GitTurnOutcome::UpToDate,
            },
        )
        .expect("remember the previous process's turn");

    let collection = VaultCollectionRuntime::new();
    let (coordinator, _worker) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::with_state_store(coordinator.clone(), store);
    collection
        .reconcile_and_reconstruct(&registry, &committed, &coordinator, &managed_git)
        .await;

    assert!(
        !coordinator.has_work(vault_id, VaultWorkKind::Git),
        "a Vault an hour into a daily interval must not be re-synced just because Hatchdoor restarted"
    );
}

/// A restart must not make a failing Vault look merely `pending`. Activation
/// publishes `pending` on every fresh process, and now that a restart no
/// longer forces an immediate turn, nothing would re-publish the failure
/// until the Vault's next scheduled turn — up to a full poll interval of a
/// broken Vault reporting nothing wrong. The remembered outcome fills that
/// gap: it is the same failure the previous process published, carried
/// across the restart that would otherwise have erased it.
#[tokio::test]
async fn restart_reconstruction_republishes_a_remembered_git_failure() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let committed = registry
        .add(
            empty.revision(),
            NewVaultDefinition {
                name: "Managed".to_string(),
                enabled: true,
                source: RegistryVaultSource::ManagedGit {
                    repository_url: "https://example.test/vault.git".to_string(),
                    branch: Some("main".to_string()),
                    vault_subdirectory: None,
                    mode: VaultGitMode::PullOnly,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                },
                exclude_patterns: Vec::new(),
                https_credentials: None,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("add managed Vault");
    let vault_id = vault_id_named(&committed, "Managed");
    let vault_path = registry.vault_path(
        &committed
            .definitions()
            .find(|definition| definition.vault_id() == vault_id)
            .expect("managed Vault definition"),
    );
    std::fs::create_dir_all(&vault_path).expect("the checkout it already had");
    let store = Arc::new(
        crate::vault_runtime_state::VaultRuntimeStateStore::beside_registry(registry.path()),
    );
    store
        .record_git_turn(
            vault_id,
            crate::vault_runtime_state::GitTurnRecord {
                completed_at: std::time::SystemTime::now() - std::time::Duration::from_secs(3600),
                outcome: crate::vault_runtime_state::GitTurnOutcome::Failed {
                    code: "managed_git_authentication_failed".to_string(),
                    message: "the remote rejected the stored token".to_string(),
                },
            },
        )
        .expect("remember the failure the previous process published");

    let collection = VaultCollectionRuntime::new();
    let (coordinator, _worker) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::with_state_store(coordinator.clone(), store);
    collection
        .reconcile_and_reconstruct(&registry, &committed, &coordinator, &managed_git)
        .await;

    let snapshot = collection.snapshot();
    let vault = &snapshot.vaults[&vault_id];
    assert_eq!(
        vault.git,
        VaultGitStatus::Unavailable,
        "a Vault whose last turn failed must not report `pending` after a restart"
    );
    let error = vault.git_error.as_ref().expect("the remembered failure");
    assert_eq!(error.code, "managed_git_authentication_failed");
    assert_eq!(error.message, "the remote rejected the stored token");
    assert!(
        !error.retryable,
        "only non-retryable outcomes are remembered"
    );
}

/// The same carry-across applies to a healthy Vault: one whose last turn
/// succeeded reports `ready` after a restart rather than `pending`, so a
/// Vault that is simply waiting out its interval does not look like one
/// still working through its first sync.
#[tokio::test]
async fn restart_reconstruction_republishes_a_remembered_git_success() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let committed = registry
        .add(
            empty.revision(),
            NewVaultDefinition {
                name: "Managed".to_string(),
                enabled: true,
                source: RegistryVaultSource::ManagedGit {
                    repository_url: "https://example.test/vault.git".to_string(),
                    branch: Some("main".to_string()),
                    vault_subdirectory: None,
                    mode: VaultGitMode::PullOnly,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                },
                exclude_patterns: Vec::new(),
                https_credentials: None,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("add managed Vault");
    let vault_id = vault_id_named(&committed, "Managed");
    let vault_path = registry.vault_path(
        &committed
            .definitions()
            .find(|definition| definition.vault_id() == vault_id)
            .expect("managed Vault definition"),
    );
    std::fs::create_dir_all(&vault_path).expect("the checkout it already had");
    let store = Arc::new(
        crate::vault_runtime_state::VaultRuntimeStateStore::beside_registry(registry.path()),
    );
    store
        .record_git_turn(
            vault_id,
            crate::vault_runtime_state::GitTurnRecord {
                completed_at: std::time::SystemTime::now() - std::time::Duration::from_secs(3600),
                outcome: crate::vault_runtime_state::GitTurnOutcome::Synchronized,
            },
        )
        .expect("remember a healthy turn");

    let collection = VaultCollectionRuntime::new();
    let (coordinator, _worker) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::with_state_store(coordinator.clone(), store);
    collection
        .reconcile_and_reconstruct(&registry, &committed, &coordinator, &managed_git)
        .await;

    let snapshot = collection.snapshot();
    let vault = &snapshot.vaults[&vault_id];
    assert_eq!(vault.git, VaultGitStatus::Ready);
    assert!(vault.git_error.is_none());
}

/// The republish is guarded on the `Pending` only a fresh process publishes,
/// so it must not fire for an in-process definition edit. The remembered
/// record holds the last *interval-arming* turn, which is by definition older
/// than a transient failure's backoff: republishing it over a Vault that is
/// mid-backoff would report a healthy Vault that is in fact retrying, and
/// hand the active loop a status it treats as settled.
///
/// `editing_a_non_identity_field_preserves_the_vaults_actual_prior_git_status`
/// covers the same preservation through `reconcile` alone; this covers it
/// through the reconstruction path, where the remembered record is in play.
#[tokio::test]
async fn an_in_process_edit_keeps_a_backoff_status_instead_of_the_remembered_turn() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let source = |poll_interval_secs| RegistryVaultSource::ManagedGit {
        repository_url: "https://example.test/vault.git".to_string(),
        branch: Some("main".to_string()),
        vault_subdirectory: None,
        mode: VaultGitMode::PullOnly,
        poll_interval_secs,
    };
    let committed = registry
        .add(
            empty.revision(),
            NewVaultDefinition {
                name: "Managed".to_string(),
                enabled: true,
                source: source(DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS),
                exclude_patterns: Vec::new(),
                https_credentials: None,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("add managed Vault");
    let vault_id = vault_id_named(&committed, "Managed");
    let vault_path = registry.vault_path(
        &committed
            .definitions()
            .find(|definition| definition.vault_id() == vault_id)
            .expect("managed Vault definition"),
    );
    std::fs::create_dir_all(&vault_path).expect("the checkout it already had");

    // The remembered turn is a success: if the guard were missing, the edit
    // below would republish `ready` over the backoff.
    let store = Arc::new(
        crate::vault_runtime_state::VaultRuntimeStateStore::beside_registry(registry.path()),
    );
    store
        .record_git_turn(
            vault_id,
            crate::vault_runtime_state::GitTurnRecord {
                completed_at: std::time::SystemTime::now() - std::time::Duration::from_secs(3600),
                outcome: crate::vault_runtime_state::GitTurnOutcome::Synchronized,
            },
        )
        .expect("remember a healthy turn");

    let collection = VaultCollectionRuntime::new();
    let (coordinator, _worker) = VaultWorkCoordinator::new();
    let managed_git = ManagedGitScheduler::with_state_store(coordinator.clone(), store);
    collection
        .reconcile_and_reconstruct(&registry, &committed, &coordinator, &managed_git)
        .await;

    // A transient failure lands in this process, arming a backoff the
    // remembered record knows nothing about.
    let transient_error = VaultRuntimeError {
        code: "managed_git_remote_unreachable".to_string(),
        message: "temporary DNS failure".to_string(),
        retryable: true,
        detail: None,
    };
    collection
        .runtime(vault_id)
        .expect("active runtime")
        .set_git_status(VaultGitStatus::Unavailable, Some(transient_error))
        .expect("publish a real transient Git failure");

    let edited = registry
        .edit(
            committed.revision(),
            vault_id,
            VaultDefinitionEdit {
                name: "Managed".to_string(),
                source: source(DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS * 2),
                exclude_patterns: Vec::new(),
                https_credentials: HttpsCredentialUpdate::Keep,
                confirm_identity_change: false,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("edit only the poll interval");
    collection
        .reconcile_and_reconstruct(&registry, &edited, &coordinator, &managed_git)
        .await;

    let snapshot = collection.snapshot();
    let vault = &snapshot.vaults[&vault_id];
    assert_eq!(
        vault.git,
        VaultGitStatus::Unavailable,
        "an edit must not republish the older remembered turn over a live backoff"
    );
    let error = vault.git_error.as_ref().expect("the transient failure");
    assert_eq!(error.code, "managed_git_remote_unreachable");
    assert!(
        error.retryable,
        "the live transient failure must survive the edit, not be replaced by a \
         remembered non-retryable one"
    );
}

/// Issue #178: a Docker `:ro` bind mount answers the `W_OK` probe with `EROFS`,
/// not `EACCES`. Treating only `EACCES` as read-only made such a Vault fail
/// activation with `vault_path_unavailable`. Both errnos mean "present but not
/// writable"; anything else stays a genuine failure.
///
/// This drives the probe's own failure branch, so it covers the leg no other
/// test can reach: `read_only_and_stale_statuses_keep_usable_local_markdown_honest`
/// builds its fixture with `chmod 0555`, which only ever produces `EACCES`, and
/// a genuine `EROFS` needs a real read-only mount. That test carries the rest of
/// the chain - `Ok(false)` becoming a browsable `ReadOnly` Vault.
#[cfg(unix)]
#[test]
fn read_only_filesystem_is_a_read_only_vault_not_an_unavailable_one() {
    for not_writable in [libc::EROFS, libc::EACCES] {
        let writable =
            classify_write_probe_failure(&std::io::Error::from_raw_os_error(not_writable))
                .unwrap_or_else(|error| {
                    panic!("errno {not_writable} is browsable, not unavailable: {error:?}")
                });
        assert!(
            !writable,
            "errno {not_writable} must report a Vault that refuses writes"
        );
    }

    for genuinely_unavailable in [libc::ENOENT, libc::ENOTDIR, libc::EIO] {
        let error =
            classify_write_probe_failure(&std::io::Error::from_raw_os_error(genuinely_unavailable))
                .expect_err("an unreachable Vault path must not pass as merely read-only");
        assert_eq!(
            error.code, "vault_path_unavailable",
            "errno {genuinely_unavailable} must keep surfacing as an unavailable Vault"
        );
    }
}

/// Issue #321, acceptance 2: a Vault definition edit publishes a replacement
/// control block before the retiring one's in-flight work has finished, and
/// that replacement must not be a second way into the same Vault directory.
///
/// The write exclusion is carried across the rotation, so the guard an
/// in-flight write, Git turn or Index read phase already holds still excludes
/// a writer arriving through the replacement. The old behaviour minted a
/// fresh mutex here and the acquisition below returned immediately.
#[tokio::test]
async fn a_definition_edit_cannot_admit_a_second_writer_to_the_same_vault() {
    let directory = tempdir().expect("temporary state directory");
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let enabled = add_local_vault(&registry, &empty, "Vault", vault_path.clone());
    let vault_id = vault_id_named(&enabled, "Vault");
    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &enabled);
    let original = collection.runtime(vault_id).expect("enabled runtime");
    // An in-flight foreground write, holding the Vault the whole way through.
    let writing = original
        .acquire_mutation()
        .await
        .expect("foreground mutation acquires its Vault lock");

    // The most benign edit there is: one new exclude pattern, same path, same
    // source, Vault stays enabled. It still constructs a replacement block.
    let edited = registry
        .edit(
            enabled.revision(),
            vault_id,
            VaultDefinitionEdit {
                name: "Vault".to_string(),
                source: RegistryVaultSource::Local {
                    path: vault_path.clone(),
                },
                exclude_patterns: vec!["ignored/**".to_string()],
                https_credentials: HttpsCredentialUpdate::Keep,
                confirm_identity_change: false,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("edit the enabled Vault definition");
    collection.reconcile(&registry, &edited);
    let replacement = collection.runtime(vault_id).expect("replacement runtime");

    assert!(
        !Arc::ptr_eq(&original.snapshot, &replacement.snapshot),
        "the edit must actually have replaced the control block"
    );
    assert!(
        original
            .write_exclusion()
            .is_same(&replacement.write_exclusion()),
        "the replacement must inherit the retiring block's write exclusion"
    );
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(100),
            replacement.acquire_mutation(),
        )
        .await
        .is_err(),
        "a writer arriving through the replacement must wait for the in-flight write"
    );

    drop(writing);
    tokio::time::timeout(
        std::time::Duration::from_millis(500),
        replacement.acquire_mutation(),
    )
    .await
    .expect("the replacement admits a writer once the in-flight write finishes")
    .expect("the replacement is accepting operations");
}

/// The generation counter travels with the lock for the same reason: an Index
/// turn that reads it before a definition edit and compares after must be
/// comparing two readings of one counter, or every turn spanning an edit
/// would conclude a mutation had intervened and report itself stale (#223).
#[tokio::test]
async fn the_mutation_generation_survives_a_definition_edit() {
    let directory = tempdir().expect("temporary state directory");
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let enabled = add_local_vault(&registry, &empty, "Vault", vault_path.clone());
    let vault_id = vault_id_named(&enabled, "Vault");
    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &enabled);
    let original = collection.runtime(vault_id).expect("enabled runtime");
    drop(
        original
            .acquire_mutation()
            .await
            .expect("one foreground mutation"),
    );
    let (guard, generation) = original
        .acquire_mutation_for_index_reads()
        .await
        .expect("index read phase");
    drop(guard);
    assert_eq!(generation, 1);

    let edited = registry
        .edit(
            enabled.revision(),
            vault_id,
            VaultDefinitionEdit {
                name: "Renamed".to_string(),
                source: RegistryVaultSource::Local { path: vault_path },
                exclude_patterns: Vec::new(),
                https_credentials: HttpsCredentialUpdate::Keep,
                confirm_identity_change: false,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("rename the Vault");
    collection.reconcile(&registry, &edited);
    let replacement = collection.runtime(vault_id).expect("replacement runtime");
    let (_, after_edit) = replacement
        .acquire_mutation_for_index_reads()
        .await
        .expect("index read phase after the edit");

    assert_eq!(
        after_edit, generation,
        "a rename is not a mutation and must not look like one"
    );
}

/// Issue #549. A Git, commit or recovery turn takes the same lock a write
/// takes, and taking it is not rewriting Markdown: only a holder that says it
/// rewrote something moves the generation an Index turn compares.
#[tokio::test]
async fn a_git_turn_moves_the_mutation_generation_only_when_it_rewrote_markdown() {
    let directory = tempdir().expect("temporary state directory");
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let enabled = add_local_vault(&registry, &empty, "Vault", vault_path);
    let vault_id = vault_id_named(&enabled, "Vault");
    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &enabled);
    let control = collection.runtime(vault_id).expect("enabled runtime");
    let (guard, read_phase) = control
        .acquire_mutation_for_index_reads()
        .await
        .expect("index read phase");
    drop(guard);

    drop(
        control
            .acquire_mutation_for_git_turn()
            .await
            .expect("a turn that only commits"),
    );
    let (rewrote, guard) = tokio::task::spawn_blocking({
        let control = control.clone();
        move || control.blocking_retake_mutation_for_index(read_phase)
    })
    .await
    .expect("retake");
    drop(guard);
    assert!(!rewrote, "holding the guard is not a rewrite");

    let guard = control
        .acquire_mutation_for_git_turn()
        .await
        .expect("a sync that pulls");
    control.record_markdown_rewrite(&guard);
    drop(guard);
    let (rewrote, _guard) = tokio::task::spawn_blocking({
        let control = control.clone();
        move || control.blocking_retake_mutation_for_index(read_phase)
    })
    .await
    .expect("retake");
    assert!(rewrote, "a recorded rewrite is what an Index turn must see");
}

/// A managed Git Vault has no directory to probe when its runtime is first
/// established, because the checkout lands later. The report has to be made
/// again when the Vault becomes active, or a Vault provisioned from Git would
/// never say that its filesystem cannot compare-and-swap (#345).
#[test]
fn the_filesystem_report_speaks_only_for_a_directory_that_cannot_compare_and_swap() {
    let vault_id = VaultId::generate().expect("Vault ID");

    let ordinary = tempdir().expect("tempdir");
    assert!(
        !report_compare_and_swap_support(vault_id, ordinary.path()),
        "a filesystem that can exchange two names has nothing to report"
    );

    let absent = ordinary.path().join("not-yet-cloned");
    assert!(
        !report_compare_and_swap_support(vault_id, &absent),
        "a directory that does not exist yet is not a filesystem that cannot \
         compare-and-swap; a managed Git Vault looks exactly like this until \
         its checkout lands"
    );

    let hostile = tempdir().expect("tempdir");
    crate::rename_flags::force_unsupported_for_tests(hostile.path());
    assert!(
        report_compare_and_swap_support(vault_id, hostile.path()),
        "a filesystem that rejects the flag is reported"
    );

    let fat = tempdir().expect("tempdir");
    crate::rename_flags::force_misreported_folder_exchange_for_tests(fat.path());
    assert!(
        report_compare_and_swap_support(vault_id, fat.path()),
        "a filesystem whose moves go without the swap is reported, though its \
         saves keep theirs"
    );
}

/// Issue #324: a managed-Git Vault is activated before its checkout exists, so
/// activation has no directory to watch. The seam where its first Git turn
/// makes it Active must start the watcher activation could not, or the Vault
/// is writable with nothing watching it.
#[tokio::test]
async fn a_vault_that_becomes_active_after_activation_gets_a_watcher() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let committed = registry
        .add(
            empty.revision(),
            NewVaultDefinition {
                name: "Cloned later".to_string(),
                enabled: true,
                source: RegistryVaultSource::ManagedGit {
                    repository_url: "https://example.test/vault.git".to_string(),
                    branch: Some("main".to_string()),
                    vault_subdirectory: None,
                    mode: VaultGitMode::TwoWay,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                },
                exclude_patterns: Vec::new(),
                https_credentials: None,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("add managed Vault before its checkout exists");
    let vault_id = vault_id_named(&committed, "Cloned later");
    let collection = VaultCollectionRuntime::with_watching(directory.path().join("cache.sqlite3"));
    let mut changes = collection.subscribe_changes().expect("watched collection");
    collection.reconcile(&registry, &committed);
    let runtime = collection.runtime(vault_id).expect("active runtime");
    assert_eq!(runtime.snapshot().watcher, VaultWatcherStatus::Disabled);

    // What the first Git turn does: the clone lands, then the executor
    // publishes the checkout's local-content status.
    let vault_path = registry.vault_path(runtime.definition());
    std::fs::create_dir_all(&vault_path).expect("cloned checkout");
    runtime
        .set_local_content_status(LocalContentStatus::ReadWrite, None)
        .expect("publish the cloned checkout");
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.watcher, VaultWatcherStatus::Running);
    assert!(snapshot.watcher_error.is_none());

    std::fs::write(vault_path.join("Changed.md"), "# Changed\n").expect("write a note");
    let changed = tokio::time::timeout(std::time::Duration::from_secs(5), changes.recv())
        .await
        .expect("the late watcher must report the change")
        .expect("watcher change");
    assert_eq!(changed, vault_id);

    // The late watcher is the block's watcher like any other: retiring the
    // block stops it.
    runtime.revoke();
    assert!(runtime.watcher_cancelled());
}

/// Issue #324: the write path must not depend on a watcher to get its change
/// indexed and committed, nor let a collection read call the pre-write
/// generation fresh in the meantime. With the watcher gone, a write still
/// marks the published snapshot stale and reports the change on the intent
/// channel the server forwards as commit and Index requests. Both happen
/// before the write returns, well inside the watcher's own debounce window.
#[tokio::test]
async fn a_write_to_a_vault_without_a_watcher_marks_its_snapshot_stale_and_asks_for_turns() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    std::fs::write(vault_path.join("Home.md"), "# Home\n\ncontent").expect("Vault note");
    let committed = add_local_vault(&registry, &empty, "Unwatched", vault_path.clone());
    let vault_id = vault_id_named(&committed, "Unwatched");
    let cache = Arc::new(SqliteCache::in_memory(384).expect("open shared cache"));
    cache
        .replace_vault_snapshot(
            vault_id,
            &crate::vault::VaultIndex::build(&vault_path).expect("build Vault index"),
            &StubEmbedder::new(384),
        )
        .expect("publish Vault snapshot");
    let collection = VaultCollectionRuntime::with_watching_and_cache(
        directory.path().join("cache.sqlite3"),
        cache.clone(),
    );
    collection.reconcile(&registry, &committed);
    let runtime = collection.runtime(vault_id).expect("active runtime");
    if let Some(watcher) = runtime
        .watcher
        .write()
        .expect("Vault watcher handle poisoned")
        .take()
    {
        watcher.cancel();
    }
    let mut changes = collection.subscribe_changes().expect("watched collection");
    assert_eq!(
        cache
            .snapshot_status(vault_id)
            .expect("snapshot status")
            .expect("published snapshot")
            .freshness,
        VaultSnapshotFreshness::Fresh
    );

    crate::vault_mutation::VaultMutationCore::new(
        &cache,
        &collection,
        crate::runtime_config::RuntimeConfig::for_tests().snapshot(),
        crate::git::WriteOrigin::web(),
        VaultAccess::to_everything(),
    )
    .create_note(vault_id, "New.md", "# New\n", false)
    .await
    .expect("write a note");

    assert_eq!(
        cache
            .snapshot_status(vault_id)
            .expect("snapshot status")
            .expect("published snapshot")
            .freshness,
        VaultSnapshotFreshness::Stale,
        "a collection read after the write must not call the old generation fresh"
    );
    assert_eq!(
        changes
            .try_recv()
            .expect("the write must ask for its own turns"),
        vault_id
    );
}

/// A write refused before it touches the disk changed nothing, so it neither
/// stales the snapshot nor asks for turns.
#[tokio::test]
async fn a_refused_write_neither_stales_the_snapshot_nor_asks_for_turns() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    std::fs::write(vault_path.join("Home.md"), "# Home\n\ncontent").expect("Vault note");
    let committed = add_local_vault(&registry, &empty, "Refusing", vault_path.clone());
    let vault_id = vault_id_named(&committed, "Refusing");
    let cache = Arc::new(SqliteCache::in_memory(384).expect("open shared cache"));
    cache
        .replace_vault_snapshot(
            vault_id,
            &crate::vault::VaultIndex::build(&vault_path).expect("build Vault index"),
            &StubEmbedder::new(384),
        )
        .expect("publish Vault snapshot");
    let collection = VaultCollectionRuntime::with_watching_and_cache(
        directory.path().join("cache.sqlite3"),
        cache.clone(),
    );
    collection.reconcile(&registry, &committed);
    let mut changes = collection.subscribe_changes().expect("watched collection");

    crate::vault_mutation::VaultMutationCore::new(
        &cache,
        &collection,
        crate::runtime_config::RuntimeConfig::for_tests().snapshot(),
        crate::git::WriteOrigin::web(),
        VaultAccess::to_everything(),
    )
    .create_note(vault_id, "Home.md", "# Clobber\n", false)
    .await
    .expect_err("an existing note is not overwritten");

    assert_eq!(
        cache
            .snapshot_status(vault_id)
            .expect("snapshot status")
            .expect("published snapshot")
            .freshness,
        VaultSnapshotFreshness::Fresh
    );
    assert!(changes.try_recv().is_err());
}

/// A watched local Vault holding `Home.md` (linking to `Target`) and
/// `Target.md`, for the link-graph cache tests (#361).
struct LinkedVault {
    _directory: tempfile::TempDir,
    registry: VaultRegistryStore,
    committed: VaultRegistrySnapshot,
    cache: Arc<SqliteCache>,
    collection: VaultCollectionRuntime,
    vault_id: VaultId,
    vault_path: PathBuf,
}

fn watched_linked_vault() -> LinkedVault {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    std::fs::write(vault_path.join("Home.md"), "# Home\n\n[[Target]]").expect("home note");
    std::fs::write(vault_path.join("Target.md"), "# Target\n").expect("target note");
    let committed = add_local_vault(&registry, &empty, "Linked", vault_path.clone());
    let vault_id = vault_id_named(&committed, "Linked");
    let cache = Arc::new(SqliteCache::in_memory(384).expect("open shared cache"));
    let collection = VaultCollectionRuntime::with_watching_and_cache(
        directory.path().join("cache.sqlite3"),
        cache.clone(),
    );
    collection.reconcile(&registry, &committed);
    assert_eq!(
        collection
            .runtime(vault_id)
            .expect("active runtime")
            .snapshot()
            .watcher,
        VaultWatcherStatus::Running
    );
    LinkedVault {
        _directory: directory,
        registry,
        committed,
        cache,
        collection,
        vault_id,
        vault_path,
    }
}

fn outgoing_slugs(runtime: &VaultControlBlock, slug: &str) -> Vec<String> {
    runtime
        .linked_index()
        .expect("links index")
        .note_links(slug)
        .map(|links| links.outgoing.into_iter().map(|link| link.slug).collect())
        .unwrap_or_default()
}

#[tokio::test]
async fn a_second_links_read_of_an_unchanged_vault_reuses_its_link_graph() {
    let LinkedVault {
        _directory,
        collection,
        vault_id,
        ..
    } = watched_linked_vault();
    let runtime = collection.runtime(vault_id).expect("active runtime");

    assert_eq!(outgoing_slugs(&runtime, "home"), ["target"]);
    assert_eq!(outgoing_slugs(&runtime, "home"), ["target"]);
    assert_eq!(outgoing_slugs(&runtime, "target"), Vec::<String>::new());
    assert_eq!(runtime.full_index_builds(), 1);
}

#[tokio::test]
async fn a_vault_without_a_running_watcher_builds_its_link_graph_per_read() {
    let LinkedVault {
        _directory,
        collection,
        vault_id,
        ..
    } = watched_linked_vault();
    let runtime = collection.runtime(vault_id).expect("active runtime");
    if let Some(watcher) = runtime
        .watcher
        .write()
        .expect("Vault watcher handle poisoned")
        .take()
    {
        watcher.cancel();
    }

    outgoing_slugs(&runtime, "home");
    outgoing_slugs(&runtime, "home");
    assert_eq!(
        runtime.full_index_builds(),
        2,
        "nothing would report an outside edit, so no graph may be kept"
    );
}

#[test]
fn an_unwatched_collection_never_keeps_a_link_graph() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    std::fs::write(vault_path.join("Home.md"), "# Home\n").expect("home note");
    let committed = add_local_vault(&registry, &empty, "Plain", vault_path);
    let vault_id = vault_id_named(&committed, "Plain");
    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &committed);
    let runtime = collection.runtime(vault_id).expect("active runtime");

    outgoing_slugs(&runtime, "home");
    outgoing_slugs(&runtime, "home");
    assert_eq!(runtime.full_index_builds(), 2);
}

#[tokio::test]
async fn every_hatchdoor_write_shows_on_the_next_links_read() {
    let LinkedVault {
        _directory,
        cache,
        collection,
        vault_id,
        ..
    } = watched_linked_vault();
    let runtime = collection.runtime(vault_id).expect("active runtime");
    let writes = crate::vault_mutation::VaultMutationCore::new(
        &cache,
        &collection,
        crate::runtime_config::RuntimeConfig::for_tests().snapshot(),
        crate::git::WriteOrigin::web(),
        VaultAccess::to_everything(),
    );
    let hash_of = |slug: &str| {
        crate::vault_read::VaultReadCore::new(&cache, &collection, VaultAccess::to_everything())
            .exact_note(vault_id, slug)
            .expect("note read")
            .expect("note")
            .note
            .content_hash
    };
    let backlinks = |slug: &str| -> Vec<String> {
        runtime
            .linked_index()
            .expect("links index")
            .note_links(slug)
            .map(|links| links.backlinks.into_iter().map(|link| link.slug).collect())
            .unwrap_or_default()
    };
    assert_eq!(outgoing_slugs(&runtime, "home"), ["target"]);

    writes
        .create_note(vault_id, "Other.md", "# Other\n\n[[Target]]", false)
        .await
        .expect("create");
    assert_eq!(backlinks("target"), ["home", "other"]);

    writes
        .update_note(
            vault_id,
            "home",
            "# Home\n\nno links",
            &hash_of("home"),
            None,
        )
        .await
        .expect("edit");
    assert_eq!(outgoing_slugs(&runtime, "home"), Vec::<String>::new());

    writes
        .rename_note(vault_id, "other", "Renamed", &hash_of("other"))
        .await
        .expect("rename");
    assert_eq!(backlinks("target"), ["renamed"]);

    writes
        .move_note(vault_id, "renamed", "Archive", &hash_of("renamed"))
        .await
        .expect("move");
    let moved = runtime
        .linked_index()
        .expect("links index")
        .note_links("target")
        .expect("target links");
    assert_eq!(
        moved
            .backlinks
            .iter()
            .map(|link| link.relative_path.as_str())
            .collect::<Vec<_>>(),
        ["Archive/Renamed"]
    );

    writes
        .delete_note(vault_id, "renamed", &hash_of("renamed"))
        .await
        .expect("delete");
    assert_eq!(backlinks("target"), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_outside_edit_shows_in_links_once_the_watcher_reports_it() {
    let LinkedVault {
        _directory,
        collection,
        vault_id,
        vault_path,
        ..
    } = watched_linked_vault();
    let runtime = collection.runtime(vault_id).expect("active runtime");
    assert_eq!(outgoing_slugs(&runtime, "target"), Vec::<String>::new());
    assert_eq!(runtime.full_index_builds(), 1);

    std::fs::write(vault_path.join("Target.md"), "# Target\n\n[[Home]]").expect("outside edit");

    let deadline = std::time::Instant::now() + crate::vault_watcher::WATCH_MAX_DEBOUNCE * 3;
    while outgoing_slugs(&runtime, "target").is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "the watcher's report never reached the link graph"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(runtime.full_index_builds(), 2);
}

#[tokio::test]
async fn changing_exclude_patterns_or_reenabling_never_serves_the_old_graph() {
    let LinkedVault {
        _directory,
        registry,
        committed,
        collection,
        vault_id,
        vault_path,
        ..
    } = watched_linked_vault();
    let original = collection.runtime(vault_id).expect("active runtime");
    assert_eq!(outgoing_slugs(&original, "home"), ["target"]);

    // Excluding the target takes it out of the graph at once, with no
    // filesystem event to report it.
    let edited = registry
        .edit(
            committed.revision(),
            vault_id,
            VaultDefinitionEdit {
                name: "Linked".to_string(),
                source: RegistryVaultSource::Local {
                    path: vault_path.clone(),
                },
                exclude_patterns: vec!["Target.md".to_string()],
                https_credentials: HttpsCredentialUpdate::Keep,
                confirm_identity_change: false,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("edit exclude patterns");
    collection.reconcile(&registry, &edited);
    let replaced = collection.runtime(vault_id).expect("replaced runtime");
    assert_eq!(outgoing_slugs(&replaced, "home"), Vec::<String>::new());
    assert!(
        original.linked_index().is_err(),
        "the retired block must refuse rather than serve its graph"
    );

    // A link added while the Vault is disabled has no watcher to report it.
    let disabled = registry
        .disable(edited.revision(), vault_id)
        .expect("disable");
    collection.reconcile(&registry, &disabled);
    std::fs::write(vault_path.join("Home.md"), "# Home\n\n[[Fresh]]").expect("edit while off");
    std::fs::write(vault_path.join("Fresh.md"), "# Fresh\n").expect("add while off");
    let enabled = registry
        .enable(disabled.revision(), vault_id)
        .expect("enable");
    collection.reconcile(&registry, &enabled);
    let reenabled = collection.runtime(vault_id).expect("re-enabled runtime");
    assert_eq!(outgoing_slugs(&reenabled, "home"), ["fresh"]);
}

#[test]
fn a_lagged_change_channel_drops_the_kept_graph() {
    let other = || VaultId::generate().expect("Vault ID");
    let vault_id = other();
    let directory = tempdir().expect("empty Vault directory");
    let (sender, receiver) = tokio::sync::broadcast::channel(1);
    let mut cache = LinkGraphCache::new(Some(receiver));
    let index = Arc::new(crate::vault::VaultIndex::build(directory.path()).expect("empty index"));
    cache.built = Some((0, Arc::clone(&index)));

    let _ = sender.send(other());
    assert!(cache.take_changes(vault_id));
    assert!(cache.built.is_some(), "another Vault's change is not ours");

    let _ = sender.send(other());
    let _ = sender.send(other());
    assert!(cache.take_changes(vault_id));
    assert!(cache.built.is_none(), "lost reports may have been ours");

    cache.built = Some((0, index));
    drop(sender);
    assert!(!cache.take_changes(vault_id));
    assert!(cache.built.is_none());
}

/// One kept graph serves both surfaces, so the demo surface must still filter
/// what an operator's read left in it (#361).
#[tokio::test]
async fn a_kept_graph_still_hides_demoted_notes_on_the_demo_surface() {
    use crate::vault_read::{BrowseSurface, VaultReadCore};

    let LinkedVault {
        _directory,
        cache,
        collection,
        vault_id,
        vault_path,
        ..
    } = watched_linked_vault();
    std::fs::create_dir_all(vault_path.join("private")).expect("demoted folder");
    std::fs::write(vault_path.join("private/.hatchdoor-layer"), "private").expect("marker");
    std::fs::write(
        vault_path.join("private/Secret.md"),
        "# Secret\n\n[[Target]]",
    )
    .expect("demoted note");
    // The watcher reports these files; drop whatever graph that report would
    // retire before the reads under test, so they share one build.
    collection
        .runtime(vault_id)
        .expect("active runtime")
        .report_write();
    let operator = VaultReadCore::new(&cache, &collection, VaultAccess::to_everything());
    let demo = VaultReadCore::new(&cache, &collection, VaultAccess::to_everything())
        .on_surface(BrowseSurface::DefaultOnly);
    let backlinks = |reads: &VaultReadCore<'_>| -> Vec<String> {
        reads
            .exact_note_links(vault_id, "target")
            .expect("links read")
            .expect("target links")
            .backlinks
            .into_iter()
            .map(|link| link.link.slug)
            .collect()
    };

    assert_eq!(backlinks(&operator), ["home", "secret"]);
    assert_eq!(backlinks(&demo), ["home"]);
    assert!(
        demo.exact_note_links(vault_id, "secret")
            .expect("links read")
            .is_none(),
        "a demoted note reads as absent on the demo surface"
    );
    assert_eq!(backlinks(&operator), ["home", "secret"]);
    let builds = collection
        .runtime(vault_id)
        .expect("active runtime")
        .full_index_builds();
    assert!(
        builds <= 2,
        "the reads shared a kept graph, got {builds} builds"
    );
}

/// A Vault as a demo serves it: one asset in the default layer, one under a
/// demoted layer, and no Index turn run yet.
struct DemoAssetVault {
    _directory: tempfile::TempDir,
    registry: VaultRegistryStore,
    committed: VaultRegistrySnapshot,
    cache: Arc<SqliteCache>,
    collection: VaultCollectionRuntime,
    vault_id: VaultId,
    vault_path: PathBuf,
}

fn demo_asset_vault() -> DemoAssetVault {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(vault_path.join("sources")).expect("layer directory");
    std::fs::create_dir_all(vault_path.join("images")).expect("image directory");
    std::fs::write(vault_path.join("Home.md"), "# Home\n").expect("home note");
    std::fs::write(vault_path.join("images/visible.png"), b"visible").expect("visible asset");
    std::fs::write(vault_path.join("sources/.hatchdoor-layer"), "sources").expect("layer marker");
    std::fs::write(vault_path.join("sources/hidden.png"), b"hidden").expect("hidden asset");
    let committed = add_local_vault(&registry, &empty, "Demo", vault_path.clone());
    let vault_id = vault_id_named(&committed, "Demo");
    let cache = Arc::new(SqliteCache::in_memory(384).expect("open shared cache"));
    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &committed);
    DemoAssetVault {
        _directory: directory,
        registry,
        committed,
        cache,
        collection,
        vault_id,
        vault_path,
    }
}

impl DemoAssetVault {
    fn on_demo(&self, relative_path: &str) -> bool {
        crate::vault_read::VaultReadCore::new(
            &self.cache,
            &self.collection,
            VaultAccess::to_everything(),
        )
        .on_surface(crate::vault_read::BrowseSurface::DefaultOnly)
        .asset_on_surface(self.vault_id, relative_path)
        .expect("asset check")
    }

    async fn index_turn(&self) {
        let embedder: Arc<dyn Embedder> = Arc::new(StubEmbedder::new(384));
        dispatch_vault_index_turn(
            &self.collection,
            self.cache.clone(),
            embedder,
            crate::vault_work::VaultWorkRequest::for_tests(self.vault_id, VaultWorkKind::Index),
        )
        .await
        .expect("Index turn");
    }

    fn runtime(&self) -> VaultControlBlock {
        self.collection
            .runtime(self.vault_id)
            .expect("active runtime")
    }
}

#[test]
fn before_any_index_turn_a_demo_asset_check_walks_the_catalog_only() {
    let vault = demo_asset_vault();

    assert!(vault.on_demo("images/visible.png"));
    assert!(!vault.on_demo("sources/hidden.png"));
    assert!(!vault.on_demo("images/missing.png"));

    let runtime = vault.runtime();
    assert_eq!(runtime.full_index_builds(), 0, "no check may read notes");
    assert_eq!(runtime.catalog_builds(), 3, "each check walks the catalog");
}

#[tokio::test]
async fn an_indexed_vault_answers_demo_asset_checks_without_building_an_index() {
    let vault = demo_asset_vault();
    vault.index_turn().await;
    let runtime = vault.runtime();
    let (full, catalogs) = (runtime.full_index_builds(), runtime.catalog_builds());

    for _ in 0..10 {
        assert!(vault.on_demo("images/visible.png"));
        assert!(!vault.on_demo("sources/hidden.png"));
    }

    assert_eq!(runtime.full_index_builds(), full);
    assert_eq!(runtime.catalog_builds(), catalogs);
}

#[tokio::test]
async fn a_layer_marker_moves_a_demo_asset_off_the_surface_at_the_next_index_turn() {
    let vault = demo_asset_vault();
    vault.index_turn().await;
    assert!(vault.on_demo("images/visible.png"));

    let marker = vault.vault_path.join("images/.hatchdoor-layer");
    std::fs::write(&marker, "sources").expect("demote the image folder");
    vault.index_turn().await;
    assert!(!vault.on_demo("images/visible.png"));

    std::fs::remove_file(&marker).expect("restore the image folder");
    vault.index_turn().await;
    assert!(vault.on_demo("images/visible.png"));
}

#[tokio::test]
async fn a_new_asset_is_on_the_demo_surface_after_the_index_turn_that_follows_it() {
    let vault = demo_asset_vault();
    vault.index_turn().await;
    assert!(!vault.on_demo("images/new.png"));

    std::fs::write(vault.vault_path.join("images/new.png"), b"new").expect("add an asset");
    vault.index_turn().await;

    assert!(vault.on_demo("images/new.png"));
}

/// A definition edit builds a replacement control block, and a catalogue
/// scanned under the old exclusions must not answer for it.
#[tokio::test]
async fn a_definition_edit_drops_the_retained_asset_catalogue() {
    let vault = demo_asset_vault();
    vault.index_turn().await;
    assert!(vault.on_demo("images/visible.png"));

    let edited = vault
        .registry
        .edit(
            vault.committed.revision(),
            vault.vault_id,
            VaultDefinitionEdit {
                name: "Demo".to_string(),
                source: RegistryVaultSource::Local {
                    path: vault.vault_path.clone(),
                },
                exclude_patterns: vec!["images/".to_string()],
                https_credentials: HttpsCredentialUpdate::Keep,
                confirm_identity_change: false,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("exclude the image folder");
    vault.collection.reconcile(&vault.registry, &edited);

    assert!(vault.runtime().indexed_assets().is_none());
    assert!(!vault.on_demo("images/visible.png"));
}

/// #631: a record a dead process left is finished when its Vault is
/// activated, before the watcher starts or a write can reach it, and the
/// temporary files that process left are removed.
#[test]
fn activating_a_vault_finishes_the_write_a_dead_process_left() {
    use crate::cache::parse::content_hash;

    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("vault");
    // The rename had moved the note and rewritten one backlink of two.
    std::fs::write(vault_path.join("Hub Renamed.md"), "# Hub\n").expect("moved note");
    std::fs::write(vault_path.join("a.md"), "[[Hub Renamed]]\n").expect("rewritten");
    std::fs::write(vault_path.join("b.md"), "[[Hub]]\n").expect("not yet");
    let leftover = ".b.md.hatchdoor-tmp-0123456789abcdef0123456789abcdef";
    std::fs::write(vault_path.join(leftover), "[[Hub Renamed]]\n").expect("leftover");
    let one = add_local_vault(&registry, &empty, "Notes", vault_path.clone());
    let vault_id = vault_id_named(&one, "Notes");
    let record = directory
        .path()
        .join("state/write-intents")
        .join(format!("{vault_id}.json"));
    std::fs::create_dir_all(record.parent().expect("folder")).expect("folder");
    let rewrite = |path: &str, original: &str| {
        serde_json::json!({
            "path": path,
            "original_hash": content_hash(original),
            "applied_hash": content_hash("[[Hub Renamed]]\n"),
            "content": "[[Hub Renamed]]\n",
        })
    };
    std::fs::write(
        &record,
        serde_json::to_vec(&serde_json::json!({
            "schema_version": 1,
            "operation": "move note",
            "moves": [{"source": "Hub.md", "destination": "Hub Renamed.md"}],
            "rewrites": [rewrite("a.md", "[[Hub]]\n"), rewrite("b.md", "[[Hub]]\n")],
        }))
        .expect("record json"),
    )
    .expect("record");

    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &one);

    assert!(collection.runtime(vault_id).is_some());
    assert_eq!(
        std::fs::read_to_string(vault_path.join("b.md")).expect("b"),
        "[[Hub Renamed]]\n"
    );
    assert!(!record.exists(), "the record is removed once finished");
    assert!(!vault_path.join(leftover).exists());
}

/// An edit of a running Vault rotates its control block while a write of
/// the retiring block may still be in flight. That write's temporary files
/// and record are not leftovers, so the rotation repairs nothing.
#[test]
fn editing_a_running_vault_does_not_sweep_its_in_flight_files() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("vault");
    let one = add_local_vault(&registry, &empty, "Notes", vault_path.clone());
    let vault_id = vault_id_named(&one, "Notes");
    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &one);
    let in_flight = ".a.md.hatchdoor-tmp-0123456789abcdef0123456789abcdef";
    std::fs::write(vault_path.join(in_flight), "being written").expect("in flight");

    let edited = registry
        .edit(
            one.revision(),
            vault_id,
            VaultDefinitionEdit {
                name: "Renamed".to_string(),
                source: RegistryVaultSource::Local {
                    path: vault_path.clone(),
                },
                exclude_patterns: Vec::new(),
                https_credentials: HttpsCredentialUpdate::Keep,
                confirm_identity_change: false,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("rename the Vault");
    collection.reconcile(&registry, &edited);

    assert!(vault_path.join(in_flight).exists());
}

/// #640: a Resume that arrives while the Pause still waits for an old turn
/// holding the Vault's lock must not put a second lock on the directory. The
/// re-enabled block takes the retiring block's exclusion and write ledger,
/// so a write after the Resume waits for the old turn and its commit names
/// the write. Once the Pause has passed its boundary, a later re-enable
/// starts fresh again.
#[tokio::test]
async fn resuming_during_a_pending_pause_keeps_one_write_lock() {
    let directory = tempdir().expect("temporary state directory");
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let enabled = add_local_vault(&registry, &empty, "Vault", vault_path);
    let vault_id = vault_id_named(&enabled, "Vault");
    let collection = VaultCollectionRuntime::new();
    let (coordinator, _worker) = VaultWorkCoordinator::new();
    let managed_git = Arc::new(ManagedGitScheduler::without_durable_state(
        coordinator.clone(),
    ));
    collection
        .reconcile_and_reconstruct(&registry, &enabled, &coordinator, &managed_git)
        .await;
    let original = collection.runtime(vault_id).expect("enabled runtime");
    let old_turn = original
        .acquire_mutation_for_git_turn()
        .await
        .expect("the old Git turn holds the Vault's lock");

    let paused = registry
        .disable(enabled.revision(), vault_id)
        .expect("pause the Vault");
    let pause = tokio::spawn({
        let collection = collection.clone();
        let registry = registry.clone();
        let coordinator = coordinator.clone();
        let managed_git = managed_git.clone();
        async move {
            collection
                .reconcile_and_reconstruct(&registry, &paused, &coordinator, &managed_git)
                .await;
        }
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while collection.runtime(vault_id).is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the pause is installed while it waits for the old turn");

    let current = match registry.load().expect("load registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let resumed = registry
        .enable(current.revision(), vault_id)
        .expect("resume the Vault");
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        collection.reconcile_and_reconstruct(&registry, &resumed, &coordinator, &managed_git),
    )
    .await
    .expect("the resume does not wait for the old turn");
    let replacement = collection.runtime(vault_id).expect("resumed runtime");
    assert!(
        replacement
            .write_exclusion()
            .is_same(&original.write_exclusion()),
        "the resumed block shares the lock the old turn holds"
    );
    assert!(
        Arc::ptr_eq(&replacement.write_ledger(), &original.write_ledger()),
        "a write after the resume is recorded where the old turn's commit reads"
    );
    assert!(
        Arc::ptr_eq(&replacement.recent_deletes(), &original.recent_deletes()),
        "a delete made before the pause can still be undone"
    );
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(25),
            replacement.acquire_mutation()
        )
        .await
        .is_err(),
        "a write after the resume waits for the old turn"
    );

    drop(old_turn);
    tokio::time::timeout(std::time::Duration::from_secs(5), pause)
        .await
        .expect("the pause finishes once the old turn is done")
        .expect("pause task");

    // Past that boundary nothing holds the old lock, and a later pause and
    // resume starts a fresh one, as re-enabling always has.
    let current = match registry.load().expect("load registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let paused_again = registry
        .disable(current.revision(), vault_id)
        .expect("pause again");
    collection
        .reconcile_and_reconstruct(&registry, &paused_again, &coordinator, &managed_git)
        .await;
    let resumed_again = registry
        .enable(paused_again.revision(), vault_id)
        .expect("resume again");
    collection
        .reconcile_and_reconstruct(&registry, &resumed_again, &coordinator, &managed_git)
        .await;
    assert!(
        !collection
            .runtime(vault_id)
            .expect("resumed again")
            .write_exclusion()
            .is_same(&original.write_exclusion()),
        "a re-enable after the pause finished starts a fresh lock"
    );
}

/// #681: the Resume fix of #640 looks the retiring block up by Vault ID, so a
/// Vault paused while an old turn holds its lock, then disconnected, left a
/// new Vault added on the same folder with a lock of its own beside the old
/// turn's. The new Vault shares the old turn's lock until that turn ends,
/// while a Vault added on another folder meanwhile starts with a fresh one.
#[tokio::test]
async fn a_new_vault_on_the_folder_of_a_pausing_vault_waits_for_its_old_turn() {
    let directory = tempdir().expect("temporary state directory");
    let vault_path = directory.path().join("vault");
    let elsewhere = directory.path().join("elsewhere");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    std::fs::create_dir_all(&elsewhere).expect("other Vault directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let enabled = add_local_vault(
        &registry,
        &ready_registry(&registry),
        "Old",
        vault_path.clone(),
    );
    let old_id = vault_id_named(&enabled, "Old");
    let collection = VaultCollectionRuntime::new();
    let (coordinator, _worker) = VaultWorkCoordinator::new();
    let managed_git = Arc::new(ManagedGitScheduler::without_durable_state(
        coordinator.clone(),
    ));
    collection
        .reconcile_and_reconstruct(&registry, &enabled, &coordinator, &managed_git)
        .await;
    let original = collection.runtime(old_id).expect("enabled runtime");
    let old_turn = original
        .acquire_mutation_for_git_turn()
        .await
        .expect("the old Git turn holds the Vault's lock");

    let paused = registry
        .disable(enabled.revision(), old_id)
        .expect("pause the Vault");
    let pause = tokio::spawn({
        let collection = collection.clone();
        let registry = registry.clone();
        let coordinator = coordinator.clone();
        let managed_git = managed_git.clone();
        async move {
            collection
                .reconcile_and_reconstruct(&registry, &paused, &coordinator, &managed_git)
                .await;
        }
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while collection.runtime(old_id).is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the pause is installed while it waits for the old turn");

    let disconnected = registry
        .disconnect(ready_registry(&registry).revision(), old_id)
        .expect("disconnect the paused Vault");
    let added = add_local_vault(&registry, &disconnected, "New", vault_path);
    let new_id = vault_id_named(&added, "New");
    let added = add_local_vault(&registry, &added, "Elsewhere", elsewhere);
    let elsewhere_id = vault_id_named(&added, "Elsewhere");
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        collection.reconcile_and_reconstruct(&registry, &added, &coordinator, &managed_git),
    )
    .await
    .expect("adding the Vaults does not wait for the old turn");

    let new_vault = collection.runtime(new_id).expect("new Vault runtime");
    assert!(
        new_vault
            .write_exclusion()
            .is_same(&original.write_exclusion()),
        "the new Vault shares the lock the old turn holds on its folder"
    );
    assert!(
        !Arc::ptr_eq(&new_vault.write_ledger(), &original.write_ledger()),
        "the old Vault's pending commit lines stay its own"
    );
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(25),
            new_vault.acquire_mutation()
        )
        .await
        .is_err(),
        "a write to the new Vault waits for the old turn"
    );
    let other = collection
        .runtime(elsewhere_id)
        .expect("other Vault runtime");
    assert!(!other.write_exclusion().is_same(&original.write_exclusion()));
    tokio::time::timeout(std::time::Duration::from_secs(5), other.acquire_mutation())
        .await
        .expect("a Vault on another folder writes at once")
        .expect("other Vault write lock");

    drop(old_turn);
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        new_vault.acquire_mutation(),
    )
    .await
    .expect("the new Vault writes once the old turn is done")
    .expect("new Vault write lock");
    tokio::time::timeout(std::time::Duration::from_secs(5), pause)
        .await
        .expect("the pause finishes once the old turn is done")
        .expect("pause task");
}

/// #745: the folders of the Vaults `old_folders` names (relative to one
/// collection root) each get a Vault whose old Git turn holds its lock while
/// the Vault is paused and disconnected. Then a Vault is added on
/// `new_folder`, and another on a folder unrelated to all of them. Answers
/// whether a write to the new Vault waits for the old turns, and checks that
/// the unrelated Vault writes at once and the new one once the turns end.
async fn a_new_vault_waits_for_old_turns_on_overlapping_folders(
    old_folders: &[&str],
    new_folder: &str,
) {
    let directory = tempdir().expect("temporary state directory");
    let root = directory.path().join("vaults");
    let elsewhere = directory.path().join("elsewhere");
    for folder in old_folders.iter().chain([&new_folder]) {
        std::fs::create_dir_all(root.join(folder)).expect("Vault directory");
    }
    std::fs::create_dir_all(&elsewhere).expect("other Vault directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let mut snapshot = ready_registry(&registry);
    for (number, folder) in old_folders.iter().enumerate() {
        snapshot = add_local_vault(
            &registry,
            &snapshot,
            &format!("Old {number}"),
            root.join(folder),
        );
    }
    let old_ids: Vec<VaultId> = (0..old_folders.len())
        .map(|number| vault_id_named(&snapshot, &format!("Old {number}")))
        .collect();
    let collection = VaultCollectionRuntime::new();
    let (coordinator, _worker) = VaultWorkCoordinator::new();
    let managed_git = Arc::new(ManagedGitScheduler::without_durable_state(
        coordinator.clone(),
    ));
    collection
        .reconcile_and_reconstruct(&registry, &snapshot, &coordinator, &managed_git)
        .await;
    let mut old_turns = Vec::new();
    let mut pauses = Vec::new();
    for old_id in &old_ids {
        let original = collection.runtime(*old_id).expect("enabled runtime");
        old_turns.push(
            original
                .acquire_mutation_for_git_turn()
                .await
                .expect("the old Git turn holds the Vault's lock"),
        );
        let paused = registry
            .disable(ready_registry(&registry).revision(), *old_id)
            .expect("pause the Vault");
        pauses.push(tokio::spawn({
            let collection = collection.clone();
            let registry = registry.clone();
            let coordinator = coordinator.clone();
            let managed_git = managed_git.clone();
            async move {
                collection
                    .reconcile_and_reconstruct(&registry, &paused, &coordinator, &managed_git)
                    .await;
            }
        }));
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while collection.runtime(*old_id).is_some() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the pause is installed while it waits for the old turn");
    }

    let mut snapshot = ready_registry(&registry);
    for old_id in &old_ids {
        snapshot = registry
            .disconnect(snapshot.revision(), *old_id)
            .expect("disconnect the paused Vault");
    }
    let added = add_local_vault(&registry, &snapshot, "New", root.join(new_folder));
    let new_id = vault_id_named(&added, "New");
    let added = add_local_vault(&registry, &added, "Elsewhere", elsewhere);
    let elsewhere_id = vault_id_named(&added, "Elsewhere");
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        collection.reconcile_and_reconstruct(&registry, &added, &coordinator, &managed_git),
    )
    .await
    .expect("adding the Vaults does not wait for the old turns");

    let new_vault = collection.runtime(new_id).expect("new Vault runtime");
    let other = collection
        .runtime(elsewhere_id)
        .expect("other Vault runtime");
    assert!(
        other.write_exclusion().waits_for.is_empty()
            && !other
                .write_exclusion()
                .is_same(&new_vault.write_exclusion()),
        "a Vault on an unrelated folder gets a fresh exclusion of its own"
    );
    tokio::time::timeout(std::time::Duration::from_secs(5), other.acquire_mutation())
        .await
        .expect("a Vault on an unrelated folder writes at once")
        .expect("other Vault write lock");

    // Each old turn in turn ends; the write waits until the last one has.
    while let Some(old_turn) = old_turns.pop() {
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(25),
                new_vault.acquire_mutation()
            )
            .await
            .is_err(),
            "a write to the new Vault waits for every old turn on an overlapping folder"
        );
        drop(old_turn);
    }
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        new_vault.acquire_mutation(),
    )
    .await
    .expect("the new Vault writes once the old turns are done")
    .expect("new Vault write lock");
    for pause in pauses {
        tokio::time::timeout(std::time::Duration::from_secs(5), pause)
            .await
            .expect("the pause finishes once the old turn is done")
            .expect("pause task");
    }
}

#[tokio::test]
async fn a_new_vault_inside_the_folder_of_a_pausing_vault_waits_for_its_old_turn() {
    a_new_vault_waits_for_old_turns_on_overlapping_folders(&["vault"], "vault/sub").await;
}

#[tokio::test]
async fn a_new_vault_around_the_folder_of_a_pausing_vault_waits_for_its_old_turn() {
    a_new_vault_waits_for_old_turns_on_overlapping_folders(&["parent/vault"], "parent").await;
}

/// The brief's harder case: one new folder holding two paused Vaults with
/// different locks, which no single shared lock could cover.
#[tokio::test]
async fn a_new_vault_around_the_folders_of_pausing_vaults_waits_for_their_old_turns() {
    a_new_vault_waits_for_old_turns_on_overlapping_folders(&["parent/a", "parent/b"], "parent")
        .await;
}

/// #640: an edit retires the Vault's control block, and draining it used to
/// throw away work already acknowledged as queued. A Vault that stays
/// enabled gets its sync rerun and its recovery request back once the
/// replacement block is active.
#[tokio::test]
async fn an_edit_keeps_the_sync_and_recovery_work_already_queued() {
    let directory = tempdir().expect("temporary state directory");
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let enabled = add_local_vault(&registry, &empty, "Vault", vault_path.clone());
    let vault_id = vault_id_named(&enabled, "Vault");
    let collection = VaultCollectionRuntime::new();
    let (coordinator, mut worker) = VaultWorkCoordinator::new();
    let managed_git = Arc::new(ManagedGitScheduler::without_durable_state(
        coordinator.clone(),
    ));
    collection
        .reconcile_and_reconstruct(&registry, &enabled, &coordinator, &managed_git)
        .await;
    while coordinator.has_work(vault_id, VaultWorkKind::Index) {
        worker
            .run_next(|_| async { Ok::<(), VaultWorkError>(()) })
            .await
            .expect("activation turn");
    }

    assert_eq!(
        coordinator.request(vault_id, VaultWorkKind::Git),
        crate::vault_work::ScheduleResult::Queued
    );
    let sync = worker.next_turn().await.expect("the first sync runs");
    assert_eq!(sync.request().kind(), VaultWorkKind::Git);
    assert_eq!(
        coordinator.request(vault_id, VaultWorkKind::Git),
        crate::vault_work::ScheduleResult::Queued,
        "the second sync is acknowledged as queued"
    );
    assert_eq!(
        coordinator.request(vault_id, VaultWorkKind::Recovery),
        crate::vault_work::ScheduleResult::Queued
    );
    assert_eq!(
        coordinator.request(vault_id, VaultWorkKind::Commit),
        crate::vault_work::ScheduleResult::Queued
    );

    let renamed = registry
        .edit(
            enabled.revision(),
            vault_id,
            VaultDefinitionEdit {
                name: "Renamed".to_string(),
                source: RegistryVaultSource::Local { path: vault_path },
                exclude_patterns: Vec::new(),
                https_credentials: HttpsCredentialUpdate::Keep,
                confirm_identity_change: false,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("rename the Vault");
    let rename = tokio::spawn({
        let collection = collection.clone();
        let registry = registry.clone();
        let coordinator = coordinator.clone();
        let managed_git = managed_git.clone();
        async move {
            collection
                .reconcile_and_reconstruct(&registry, &renamed, &coordinator, &managed_git)
                .await;
        }
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while collection
            .runtime(vault_id)
            .is_some_and(|runtime| runtime.definition().name() == "Vault")
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the rename is installed while the first sync runs");
    drop(sync);
    tokio::time::timeout(std::time::Duration::from_secs(5), rename)
        .await
        .expect("the rename finishes once the first sync is done")
        .expect("rename task");

    assert!(
        coordinator.has_work(vault_id, VaultWorkKind::Git),
        "the second sync survives the rename"
    );
    assert!(
        coordinator.has_work(vault_id, VaultWorkKind::Recovery),
        "the recovery request survives the rename"
    );
    assert!(
        coordinator.has_work(vault_id, VaultWorkKind::Commit),
        "the queued commit survives the rename"
    );
}

/// #640: disabling a Vault still drops its queued work, and nothing of it
/// comes back when the Vault is re-enabled later.
#[tokio::test]
async fn disabling_drops_queued_sync_work_for_good() {
    let directory = tempdir().expect("temporary state directory");
    let vault_path = directory.path().join("vault");
    std::fs::create_dir_all(&vault_path).expect("Vault directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let enabled = add_local_vault(&registry, &empty, "Vault", vault_path);
    let vault_id = vault_id_named(&enabled, "Vault");
    let collection = VaultCollectionRuntime::new();
    let (coordinator, _worker) = VaultWorkCoordinator::new();
    let managed_git = Arc::new(ManagedGitScheduler::without_durable_state(
        coordinator.clone(),
    ));
    collection
        .reconcile_and_reconstruct(&registry, &enabled, &coordinator, &managed_git)
        .await;
    coordinator.request(vault_id, VaultWorkKind::Recovery);

    let disabled = registry
        .disable(enabled.revision(), vault_id)
        .expect("disable");
    collection
        .reconcile_and_reconstruct(&registry, &disabled, &coordinator, &managed_git)
        .await;
    let reenabled = registry
        .enable(disabled.revision(), vault_id)
        .expect("enable");
    collection
        .reconcile_and_reconstruct(&registry, &reenabled, &coordinator, &managed_git)
        .await;
    assert!(!coordinator.has_work(vault_id, VaultWorkKind::Recovery));
}

/// #640: an edit that waits for its Vault's old turn can be overtaken by an
/// edit to another Vault. The newer lifecycle sees the first Vault's new
/// block as already running, and the older one returns as superseded, so
/// unless the older one still starts the block it installed, that Vault is
/// left with no Index turn, which now stops at the drain, and loses the
/// recovery request it had queued.
#[tokio::test]
async fn an_edit_overtaken_by_another_vaults_edit_still_starts_its_vault() {
    let directory = tempdir().expect("temporary state directory");
    let first_path = directory.path().join("first");
    let second_path = directory.path().join("second");
    std::fs::create_dir_all(&first_path).expect("first Vault directory");
    std::fs::create_dir_all(&second_path).expect("second Vault directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let one = add_local_vault(&registry, &empty, "First", first_path.clone());
    let two = add_local_vault(&registry, &one, "Second", second_path.clone());
    let first = vault_id_named(&two, "First");
    let second = vault_id_named(&two, "Second");
    let collection = VaultCollectionRuntime::new();
    let (coordinator, mut worker) = VaultWorkCoordinator::new();
    let managed_git = Arc::new(ManagedGitScheduler::without_durable_state(
        coordinator.clone(),
    ));
    collection
        .reconcile_and_reconstruct(&registry, &two, &coordinator, &managed_git)
        .await;
    while coordinator.has_work(first, VaultWorkKind::Index)
        || coordinator.has_work(second, VaultWorkKind::Index)
    {
        worker
            .run_next(|_| async { Ok::<(), VaultWorkError>(()) })
            .await
            .expect("activation turn");
    }
    coordinator.request(first, VaultWorkKind::Recovery);
    let old_turn = collection
        .runtime(first)
        .expect("first runtime")
        .acquire_mutation_for_git_turn()
        .await
        .expect("an old turn holds the first Vault's lock");

    let rename = |snapshot: &VaultRegistrySnapshot, vault_id, name: &str, path: PathBuf| {
        registry
            .edit(
                snapshot.revision(),
                vault_id,
                VaultDefinitionEdit {
                    name: name.to_string(),
                    source: RegistryVaultSource::Local { path },
                    exclude_patterns: Vec::new(),
                    https_credentials: HttpsCredentialUpdate::Keep,
                    confirm_identity_change: false,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("rename")
    };
    let first_renamed = rename(&two, first, "First renamed", first_path);
    let older = tokio::spawn({
        let collection = collection.clone();
        let registry = registry.clone();
        let coordinator = coordinator.clone();
        let managed_git = managed_git.clone();
        let first_renamed = first_renamed.clone();
        async move {
            collection
                .reconcile_and_reconstruct(&registry, &first_renamed, &coordinator, &managed_git)
                .await;
        }
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while collection
            .runtime(first)
            .is_some_and(|runtime| runtime.definition().name() == "First")
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the first rename is installed while it waits");

    let second_renamed = rename(&first_renamed, second, "Second renamed", second_path);
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        collection.reconcile_and_reconstruct(
            &registry,
            &second_renamed,
            &coordinator,
            &managed_git,
        ),
    )
    .await
    .expect("the second rename runs to the end");
    drop(old_turn);
    tokio::time::timeout(std::time::Duration::from_secs(5), older)
        .await
        .expect("the overtaken rename returns")
        .expect("rename task");

    assert!(
        coordinator.has_work(first, VaultWorkKind::Index),
        "the first Vault's new block gets its Index turn"
    );
    assert!(
        coordinator.has_work(first, VaultWorkKind::Recovery),
        "and the recovery request its drain discarded"
    );
}

/// A Local Vault whose folder was missing at activation follows it once it
/// appears: the next probe makes it Active, readable and watched, and asks for
/// its first Index turn. Removing the folder again takes the Vault and its
/// watcher back down (#641).
#[tokio::test]
async fn reprobe_follows_a_local_folder_that_appears_and_disappears() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let path = directory.path().join("later");
    std::fs::create_dir_all(&path).expect("the folder exists when the Vault is added");
    let snapshot = add_local_vault(&registry, &empty, "Later", path.clone());
    let vault_id = vault_id_named(&snapshot, "Later");
    // Then goes away before this process activates the Vault.
    std::fs::remove_dir_all(&path).expect("the folder goes away");
    let collection = VaultCollectionRuntime::with_watching(directory.path().join("cache.sqlite3"));
    collection.reconcile(&registry, &snapshot);
    let (coordinator, _worker) = VaultWorkCoordinator::new();
    let runtime = collection.runtime(vault_id).expect("enabled runtime");

    let missing = runtime.snapshot();
    assert_eq!(missing.activation, VaultActivationStatus::Unavailable);
    assert_eq!(missing.watcher, VaultWatcherStatus::Disabled);
    assert!(!missing.capabilities.browse);
    assert!(missing.capabilities.retry);

    // Nothing changed on disk: the probe publishes nothing and queues nothing.
    let revision = collection.snapshot().collection_revision;
    collection.reprobe_local_vault(vault_id, &coordinator);
    assert_eq!(collection.snapshot().collection_revision, revision);
    assert!(!coordinator.has_work(vault_id, VaultWorkKind::Index));

    std::fs::create_dir_all(&path).expect("the folder appears");
    collection.reprobe_local_vault(vault_id, &coordinator);
    let found = runtime.snapshot();
    assert_eq!(found.activation, VaultActivationStatus::Active);
    assert_eq!(found.local_content, LocalContentStatus::ReadWrite);
    assert_eq!(found.activation_error, None);
    assert_eq!(found.watcher, VaultWatcherStatus::Running);
    assert!(found.capabilities.browse && found.capabilities.mutate);
    assert!(!found.capabilities.retry);
    assert!(coordinator.has_work(vault_id, VaultWorkKind::Index));
    assert!(collection.snapshot().collection_revision > revision);

    std::fs::remove_dir_all(&path).expect("the folder goes away");
    collection.reprobe_local_vault(vault_id, &coordinator);
    let gone = runtime.snapshot();
    assert_eq!(gone.activation, VaultActivationStatus::Unavailable);
    assert_eq!(gone.local_content, LocalContentStatus::Unavailable);
    assert_eq!(gone.watcher, VaultWatcherStatus::Disabled);
    assert!(!gone.capabilities.browse && !gone.capabilities.mutate);
    assert!(!gone.capabilities.search);
    assert_eq!(gone.search, VaultSearchStatus::Unavailable);
    assert!(!runtime.watcher_running());
}

/// A permission change on a Local Vault's folder moves it between
/// `read_write` and `read_only` on the next probe, and `mutate` with it, so a
/// write is refused as unavailable rather than failing on disk (#641).
#[cfg(unix)]
#[tokio::test]
async fn reprobe_follows_a_local_folders_permissions() {
    use std::os::unix::fs::PermissionsExt;

    // Root's permission bypass would make every folder writable.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let path = directory.path().join("notes");
    std::fs::create_dir_all(&path).expect("Vault directory");
    let snapshot = add_local_vault(&registry, &empty, "Notes", path.clone());
    let vault_id = vault_id_named(&snapshot, "Notes");
    let collection = VaultCollectionRuntime::new();
    collection.reconcile(&registry, &snapshot);
    let (coordinator, _worker) = VaultWorkCoordinator::new();
    let runtime = collection.runtime(vault_id).expect("enabled runtime");
    assert_eq!(
        runtime.snapshot().local_content,
        LocalContentStatus::ReadWrite
    );

    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o555))
        .expect("make the folder read-only");
    collection.reprobe_local_vault(vault_id, &coordinator);
    let read_only = runtime.snapshot();
    assert_eq!(read_only.activation, VaultActivationStatus::Active);
    assert_eq!(read_only.local_content, LocalContentStatus::ReadOnly);
    assert!(read_only.capabilities.browse);
    assert!(!read_only.capabilities.mutate);
    assert!(
        !coordinator.has_work(vault_id, VaultWorkKind::Index),
        "a Vault that stayed readable needs no fresh index"
    );

    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .expect("make the folder writable again");
    collection.reprobe_local_vault(vault_id, &coordinator);
    let writable = runtime.snapshot();
    assert_eq!(writable.local_content, LocalContentStatus::ReadWrite);
    assert!(writable.capabilities.mutate);
}

/// One Vault on an existing checkout, activated through the full
/// reconstruction path, whose Git mode the tests below switch while it stays
/// enabled (#968).
struct ModeSwitch {
    _directory: tempfile::TempDir,
    registry: VaultRegistryStore,
    collection: VaultCollectionRuntime,
    coordinator: VaultWorkCoordinator,
    _worker: crate::vault_work::VaultWorkWorker,
    managed_git: Arc<ManagedGitScheduler>,
    vault_id: VaultId,
    repository_path: PathBuf,
}

impl ModeSwitch {
    fn source(repository_path: &Path, mode: VaultGitMode) -> RegistryVaultSource {
        RegistryVaultSource::ExistingGit {
            repository_path: repository_path.to_path_buf(),
            repository_url: Some("https://example.test/vault.git".to_string()),
            branch: Some("main".to_string()),
            vault_subdirectory: None,
            mode,
            poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
        }
    }

    async fn new(mode: VaultGitMode) -> Self {
        let directory = tempdir().expect("temporary state directory");
        let repository_path = directory.path().join("vault");
        git2::Repository::init(&repository_path).expect("the operator's repository");
        let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
        let empty = match registry.load().expect("load empty registry") {
            crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
            crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
        };
        let committed = registry
            .add(
                empty.revision(),
                NewVaultDefinition {
                    name: "Notes".to_string(),
                    enabled: true,
                    source: Self::source(&repository_path, mode),
                    exclude_patterns: Vec::new(),
                    https_credentials: None,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("add the Vault");
        let vault_id = vault_id_named(&committed, "Notes");
        let store = Arc::new(
            crate::vault_runtime_state::VaultRuntimeStateStore::beside_registry(registry.path()),
        );
        let collection = VaultCollectionRuntime::new();
        let (coordinator, worker) = VaultWorkCoordinator::new();
        let managed_git = Arc::new(ManagedGitScheduler::with_state_store(
            coordinator.clone(),
            store,
        ));
        collection
            .reconcile_and_reconstruct(&registry, &committed, &coordinator, &managed_git)
            .await;
        coordinator.drain_vault(vault_id);
        coordinator.activate_vault(vault_id);
        Self {
            _directory: directory,
            registry,
            collection,
            coordinator,
            _worker: worker,
            managed_git,
            vault_id,
            repository_path,
        }
    }

    /// End the Vault's last turn the way the executor does: publish its
    /// status and, for a sync, tell the scheduler.
    fn last_turn(&self, result: Result<(), (&str, bool)>, was_sync: bool) {
        let runtime = self.collection.runtime(self.vault_id).expect("runtime");
        match result {
            Ok(()) => runtime.set_git_status(VaultGitStatus::Ready, None),
            Err((code, retryable)) => runtime.set_git_status(
                VaultGitStatus::Unavailable,
                Some(VaultRuntimeError {
                    code: code.to_string(),
                    message: "failed".to_string(),
                    retryable,
                    detail: None,
                }),
            ),
        }
        .expect("publish the turn's outcome");
        if was_sync {
            self.managed_git.record_outcome(
                self.vault_id,
                &result
                    .map(|()| crate::git::ManagedGitOutcome::UpToDate)
                    .map_err(|(code, retryable)| VaultWorkError::new(code, "failed", retryable)),
            );
        }
    }

    async fn switch_to(&self, mode: VaultGitMode) -> CollectionVaultSnapshot {
        self.edit("Notes", mode).await
    }

    async fn edit(&self, name: &str, mode: VaultGitMode) -> CollectionVaultSnapshot {
        let revision = match self.registry.load().expect("load registry") {
            crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot.revision(),
            crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
        };
        let edited = self
            .registry
            .edit(
                revision,
                self.vault_id,
                VaultDefinitionEdit {
                    name: name.to_string(),
                    source: Self::source(&self.repository_path, mode),
                    exclude_patterns: Vec::new(),
                    https_credentials: HttpsCredentialUpdate::Keep,
                    confirm_identity_change: false,
                    archive_folder: None,
                    commit_identity: None,
                },
            )
            .expect("switch the mode without a pause");
        self.collection
            .reconcile_and_reconstruct(
                &self.registry,
                &edited,
                &self.coordinator,
                &self.managed_git,
            )
            .await;
        self.collection
            .runtime(self.vault_id)
            .expect("still enabled")
            .snapshot()
    }

    fn has_work(&self, kind: VaultWorkKind) -> bool {
        self.coordinator.has_work(self.vault_id, kind)
    }
}

/// #968: Local history has no remote, so a sync that failed before the switch
/// says nothing about the Vault any more. Its first commit turn reports how
/// its own history is.
#[tokio::test]
async fn switching_to_local_history_drops_the_failure_and_recovery_report_of_the_remote() {
    for mode in [VaultGitMode::PullOnly, VaultGitMode::TwoWay] {
        for (code, retryable) in [
            ("managed_git_validation_failed", false),
            ("managed_git_authentication_failed", false),
            ("managed_git_remote_unreachable", true),
            ("managed_git_conflict", false),
        ] {
            let vault = ModeSwitch::new(mode).await;
            vault.last_turn(Err((code, retryable)), true);
            vault
                .collection
                .runtime(vault.vault_id)
                .expect("runtime")
                .set_recovery_branch(Some(RecoveryBranchStatus::default()))
                .expect("a recovery report");
            vault
                .coordinator
                .request(vault.vault_id, VaultWorkKind::Recovery);

            let switched = vault.switch_to(VaultGitMode::LocalHistory).await;

            assert_eq!(switched.git_error, None, "{mode:?}: {code}");
            assert_eq!(switched.git, VaultGitStatus::Pending, "{mode:?}: {code}");
            assert_eq!(switched.recovery_branch, None, "{mode:?}: {code}");
            assert!(vault.has_work(VaultWorkKind::Commit), "{mode:?}: {code}");
            assert!(!vault.has_work(VaultWorkKind::Recovery), "{mode:?}: {code}");
        }
    }
}

/// #968: a commit in Local history says nothing about the remote, so neither
/// its success nor its failure is the state of the sync just switched on. The
/// sync remembered from before Local history does not hold it back either.
#[tokio::test]
async fn switching_from_local_history_to_a_remote_syncs_at_once() {
    for mode in [VaultGitMode::PullOnly, VaultGitMode::TwoWay] {
        for commit in [
            Ok(()),
            Err(("existing_git_local_history_repository_missing", false)),
        ] {
            let vault = ModeSwitch::new(mode).await;
            vault.last_turn(Err(("managed_git_validation_failed", false)), true);
            vault.switch_to(VaultGitMode::LocalHistory).await;
            vault.last_turn(commit, false);

            let switched = vault.switch_to(mode).await;

            assert_eq!(switched.git, VaultGitStatus::Pending, "{mode:?}");
            assert_eq!(switched.git_error, None, "{mode:?}");
            assert!(vault.has_work(VaultWorkKind::Git), "{mode:?}");
        }
    }
}

/// #968: Pull-only refuses commits that Two-way pushes, and only Two-way can
/// be refused a push or offer a recovery branch, so a failure met in one mode
/// is not the other's. The next sync says which failure the new mode has.
#[tokio::test]
async fn switching_between_pull_only_and_two_way_syncs_again_after_a_failure() {
    for (before, after, code) in [
        (
            VaultGitMode::PullOnly,
            VaultGitMode::TwoWay,
            "managed_git_pull_only_local_commits",
        ),
        (
            VaultGitMode::PullOnly,
            VaultGitMode::TwoWay,
            "managed_git_dirty_working_copy",
        ),
        (
            VaultGitMode::TwoWay,
            VaultGitMode::PullOnly,
            "managed_git_push_rejected",
        ),
        (
            VaultGitMode::TwoWay,
            VaultGitMode::PullOnly,
            "managed_git_conflict",
        ),
    ] {
        let vault = ModeSwitch::new(before).await;
        vault.last_turn(Err((code, false)), true);

        let switched = vault.switch_to(after).await;

        assert_eq!(switched.git, VaultGitStatus::Pending, "{code}");
        assert_eq!(switched.git_error, None, "{code}");
        assert!(vault.has_work(VaultWorkKind::Git), "{code}");
    }
}

/// The other side of the rule above: a healthy sync is healthy in both
/// remote modes, so switching between them neither blanks it nor syncs.
#[tokio::test]
async fn switching_between_pull_only_and_two_way_keeps_a_healthy_status_and_schedule() {
    for (before, after) in [
        (VaultGitMode::PullOnly, VaultGitMode::TwoWay),
        (VaultGitMode::TwoWay, VaultGitMode::PullOnly),
    ] {
        let vault = ModeSwitch::new(before).await;
        vault.last_turn(Ok(()), true);

        let switched = vault.switch_to(after).await;

        assert_eq!(switched.git, VaultGitStatus::Ready, "{after:?}");
        assert!(!vault.has_work(VaultWorkKind::Git), "{after:?}");
    }
}

/// #968: building a replacement block can take seconds on a large Vault. A
/// sync that reports to the old block meanwhile is not lost with it.
#[tokio::test]
async fn a_status_published_while_an_edit_is_being_applied_reaches_the_edited_vault() {
    for (after, expected) in [
        (VaultGitMode::TwoWay, VaultGitStatus::Unavailable),
        (VaultGitMode::PullOnly, VaultGitStatus::Pending),
        (VaultGitMode::LocalHistory, VaultGitStatus::Pending),
    ] {
        let vault = ModeSwitch::new(VaultGitMode::TwoWay).await;
        vault.last_turn(Ok(()), true);
        let old = vault.collection.runtime(vault.vault_id).expect("runtime");
        ACTIVATION_OBSERVER.with(|observer| {
            *observer.borrow_mut() = Some(Box::new(move || {
                let _ = old.set_git_status(
                    VaultGitStatus::Unavailable,
                    Some(VaultRuntimeError {
                        code: "managed_git_push_rejected".to_string(),
                        message: "failed".to_string(),
                        retryable: false,
                        detail: None,
                    }),
                );
            }));
        });

        let edited = vault.edit("Renamed", after).await;

        ACTIVATION_OBSERVER.with(|observer| *observer.borrow_mut() = None);
        assert_eq!(edited.git, expected, "{after:?}");
        assert_eq!(
            edited.git_error.is_some(),
            expected == VaultGitStatus::Unavailable,
            "{after:?}"
        );
    }
}

/// #968: a managed Vault's folder is missing for two different reasons, and
/// `not_in_checkout` tells them apart: its repository is on disk without the
/// folder, or nothing was downloaded yet.
#[test]
fn a_missing_managed_folder_says_whether_its_repository_was_downloaded() {
    let directory = tempdir().expect("temporary state directory");
    let registry = VaultRegistryStore::new(directory.path().join("state/vaults.json"));
    let empty = match registry.load().expect("load empty registry") {
        crate::vault_registry::VaultRegistryState::Ready(snapshot) => snapshot,
        crate::vault_registry::VaultRegistryState::Recovery(_) => panic!("registry recovery"),
    };
    let committed = registry
        .add(
            empty.revision(),
            NewVaultDefinition {
                name: "Managed".to_string(),
                enabled: true,
                source: RegistryVaultSource::ManagedGit {
                    repository_url: "https://example.test/vault.git".to_string(),
                    branch: None,
                    vault_subdirectory: Some(PathBuf::from("team/notes")),
                    mode: VaultGitMode::PullOnly,
                    poll_interval_secs: DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS,
                },
                exclude_patterns: Vec::new(),
                https_credentials: None,
                archive_folder: None,
                commit_identity: None,
            },
        )
        .expect("add managed Vault");
    let vault_id = vault_id_named(&committed, "Managed");
    let activation_error = || {
        let collection = VaultCollectionRuntime::new();
        collection.reconcile(&registry, &committed);
        collection
            .runtime(vault_id)
            .expect("enabled runtime")
            .snapshot()
            .activation_error
            .expect("the folder is missing")
    };

    let nothing_downloaded = activation_error();
    assert_eq!(nothing_downloaded.code, "vault_path_unavailable");
    assert_eq!(nothing_downloaded.detail, None);

    // What a clone cut short leaves is not a download.
    let vault_directory = directory
        .path()
        .join("state/vaults")
        .join(vault_id.to_string());
    std::fs::create_dir_all(vault_directory.join("repository.acquiring-1")).expect("leftover");
    assert_eq!(activation_error().detail, None);

    std::fs::create_dir_all(vault_directory.join("repository")).expect("the checkout");
    let folder_gone = activation_error();
    assert_eq!(folder_gone.code, "vault_path_unavailable");
    assert_eq!(
        folder_gone.detail,
        Some(VaultRuntimeErrorDetail::NotInCheckout)
    );
    assert_eq!(
        serde_json::to_value(&folder_gone).expect("serialize")["detail"],
        serde_json::json!({ "kind": "not_in_checkout" })
    );

    // An error that does not say the folder is missing, here a loop of links.
    #[cfg(unix)]
    {
        let checkout = vault_directory.join("repository");
        std::os::unix::fs::symlink("team", checkout.join("team")).expect("a loop");
        let unreadable = activation_error();
        assert_eq!(unreadable.code, "vault_path_unreadable");
        assert_eq!(unreadable.detail, None);

        // Nor is a link by the checkout's name a download: a sync refuses it.
        let elsewhere = directory.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).expect("another folder");
        std::fs::remove_dir_all(&checkout).expect("move the checkout away");
        std::os::unix::fs::symlink(&elsewhere, &checkout).expect("a link");
        assert_eq!(activation_error().detail, None);
    }
}

/// The list has a Vault off before the collection knows. Whoever waits for its
/// last work is not let through in between, and another Vault is not held up.
#[tokio::test]
async fn whoever_waits_for_a_vault_that_leaves_waits_for_each_change_that_takes_it_out() {
    let vaults = VaultCollectionRuntime::new();
    let id = || VaultId::generate().expect("an ID");
    let (leaves, stays) = (id(), id());
    let moment = std::time::Duration::from_millis(50);
    let first = vaults.begin_leaving(leaves);
    let second = vaults.begin_leaving(leaves);
    let waits = vaults.wait_for_retired(leaves);
    tokio::pin!(waits);
    let other = tokio::time::timeout(moment, vaults.wait_for_retired(stays));
    assert!(other.await.is_ok());
    for leaving in [first, second] {
        assert!(tokio::time::timeout(moment, &mut waits).await.is_err());
        drop(leaving);
    }
    assert!(tokio::time::timeout(moment, &mut waits).await.is_ok());
}
