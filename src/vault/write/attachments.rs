use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::Path;

use crate::vault::markdown_links::note_dir;
use crate::vault::types::{NoteEntry, VaultIndex};
use crate::vault::{BoundedReadError, LayerMap, open_without_blocking};

use super::asset_reach::AssetReach;
use super::assets::asset_reference_rewrite_plan;
use super::canvas::{SkippedCanvas, canvas_rewrite_plan, split_rewritten};
use super::fs_ops::{MutationJournal, atomic_create_bytes_with_before_commit, atomic_write_bytes};
use super::intent::IntentLog;
use super::paths::{
    create_parent_dir_inside_root, ensure_existing_path_inside_root,
    ensure_movable_attachment_path, ensure_uploadable_attachment_path,
    normalize_attachment_relative_path, normalize_staged_filename,
    resolve_existing_attachment_path, resolve_new_attachment_path,
    unique_trash_attachment_relative_path, vault_relative_file_path,
};
use super::rewrites::refuse_unrewritable;
use super::types::{
    AssetMove, AttachmentInfo, AttachmentOutcome, MutationPhase, WriteError, moved_files,
};

/// The existing attachments `content`, the text of the note `entry` names,
/// references, each once and found as the app finds it (#908). The caller reads
/// the note, so it decides the bound (#636).
pub fn list_note_attachments(
    vault_root: &Path,
    index: &VaultIndex,
    entry: &NoteEntry,
    content: &str,
) -> Result<Vec<AttachmentInfo>, WriteError> {
    let reach = AssetReach::new(vault_root, index, &[]);
    let mut attachments = Vec::new();
    let mut seen = HashSet::new();
    for file in reach.files_referenced_in(content, note_dir(&entry.relative_path)) {
        let path = vault_root.join(file);
        // The report below opens only a regular file (#736), so a reference
        // to a symbolic link, a FIFO or a folder is passed over, not refused.
        // One swapped for such a thing between here and the report fails the
        // listing as a conflict, which a retry answers.
        if !fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
            continue;
        }
        ensure_existing_path_inside_root(vault_root, &path)?;
        let Some(relative_path) = vault_relative_file_path(vault_root, &path)? else {
            continue;
        };
        if seen.insert(relative_path.clone()) {
            attachments.push(attachment_info(vault_root, &path, &index.layers)?);
        }
    }
    Ok(attachments)
}

/// `content`, the text of the note at `note_path`, with every link the app
/// shows or opens a file through made a Markdown link to the path `new_path`
/// answers for that file. `new_path` is given the file's Vault-relative path,
/// once for each link; on `None` the link stays as written. For a copy of the
/// note that leaves the Vault with its files (#908).
pub(crate) fn relink_note_files(
    vault_root: &Path,
    index: &VaultIndex,
    note_path: &str,
    content: &str,
    new_path: impl FnMut(&str) -> Option<String>,
) -> String {
    AssetReach::new(vault_root, index, &[]).relink(content, note_dir(note_path), new_path)
}

pub fn import_attachment_bytes(
    vault_root: &Path,
    target_relative_path: &str,
    bytes: &[u8],
    max_bytes: u64,
    overwrite: bool,
) -> Result<AttachmentOutcome, WriteError> {
    import_attachment_bytes_with_hook(
        vault_root,
        target_relative_path,
        bytes,
        max_bytes,
        overwrite,
        || {},
    )
}

/// The import, with a hook that runs after the existence check and before
/// the commit, where a test stands in for Obsidian or Syncthing creating the
/// file. Without `overwrite` it fires once the bytes are prepared beside the
/// target, the narrowest form of that window.
fn import_attachment_bytes_with_hook(
    vault_root: &Path,
    target_relative_path: &str,
    bytes: &[u8],
    max_bytes: u64,
    overwrite: bool,
    before_commit: impl FnOnce(),
) -> Result<AttachmentOutcome, WriteError> {
    let target_path = resolve_new_attachment_path(vault_root, target_relative_path)?;
    ensure_uploadable_attachment_path(&target_path)?;
    create_parent_dir_inside_root(vault_root, &target_path, "attachment")?;

    let size = bytes.len().min(u64::MAX as usize) as u64;
    if size > max_bytes {
        return Err(WriteError::InvalidInput(format!(
            "attachment exceeds max size: {size} > {max_bytes}",
        )));
    }
    ensure_import_target_free(&target_path, target_relative_path, overwrite)?;

    // Resolve markers before mutating the filesystem. A malformed marker must
    // fail this request atomically rather than leaving a persisted attachment
    // behind after the response reports an error.
    let layers = LayerMap::collect(vault_root).map_err(WriteError::Io)?;

    if overwrite {
        before_commit();
        atomic_write_bytes(&target_path, bytes)?;
    } else {
        // The check above is a fast answer only. A file created at this
        // name since then, by anything outside Hatchdoor, is refused at the
        // commit itself rather than replaced, as `create_note` does (#630).
        atomic_create_bytes_with_before_commit(&target_path, bytes, before_commit).map_err(
            |error| match error {
                WriteError::Conflict(_) => already_exists(target_relative_path),
                other => other,
            },
        )?;
    }

    // No caller-supplied index here (imports do not rebuild one), so use the
    // marker snapshot collected before the write to report the new asset's layer.
    Ok(AttachmentOutcome {
        attachment: attachment_info(vault_root, &target_path, &layers)?,
        rewritten_notes: 0,
        trashed_path: None,
        cleanup_warning: None,
        moved_files: Vec::new(),
        affected_paths: vec![target_path],
    })
}

/// The refusals [`import_attachment_bytes`] can make before it has the bytes:
/// an invalid or escaping target, a disallowed extension, and an existing
/// file that may not be replaced. Writes nothing, so an upload link can be
/// refused when it is minted rather than after the agent has sent the file.
/// The import itself checks again, since the Vault may change in between.
pub fn check_attachment_import_target(
    vault_root: &Path,
    target_relative_path: &str,
    overwrite: bool,
) -> Result<(), WriteError> {
    let target_path = resolve_new_attachment_path(vault_root, target_relative_path)?;
    ensure_uploadable_attachment_path(&target_path)?;
    ensure_import_target_free(&target_path, target_relative_path, overwrite)
}

fn ensure_import_target_free(
    target_path: &Path,
    target_relative_path: &str,
    overwrite: bool,
) -> Result<(), WriteError> {
    if target_path.exists() && !overwrite {
        return Err(already_exists(target_relative_path));
    }
    Ok(())
}

fn already_exists(target_relative_path: &str) -> WriteError {
    match normalize_attachment_relative_path(target_relative_path) {
        Ok(normalized) => WriteError::Conflict(format!("Attachment already exists: {normalized}")),
        Err(error) => error,
    }
}

pub fn move_attachment(
    vault_root: &Path,
    index: &VaultIndex,
    source_relative_path: &str,
    target_relative_path: &str,
    intent_log: Option<&IntentLog>,
) -> Result<AttachmentOutcome, WriteError> {
    move_attachment_with_hook(
        vault_root,
        index,
        source_relative_path,
        target_relative_path,
        intent_log,
        |_| Ok(()),
    )
}

fn move_attachment_with_hook(
    vault_root: &Path,
    index: &VaultIndex,
    source_relative_path: &str,
    target_relative_path: &str,
    intent_log: Option<&IntentLog>,
    after_phase: impl FnMut(MutationPhase) -> Result<(), WriteError>,
) -> Result<AttachmentOutcome, WriteError> {
    let source_path = resolve_existing_attachment_path(vault_root, source_relative_path)?;
    let target_path = resolve_new_attachment_path(vault_root, target_relative_path)?;
    move_attachment_by_paths_with_hook(
        vault_root,
        index,
        &source_path,
        &target_path,
        None,
        intent_log,
        after_phase,
    )
}

pub fn rename_attachment(
    vault_root: &Path,
    index: &VaultIndex,
    source_relative_path: &str,
    new_filename: &str,
    intent_log: Option<&IntentLog>,
) -> Result<AttachmentOutcome, WriteError> {
    let source_path = resolve_existing_attachment_path(vault_root, source_relative_path)?;
    let filename = normalize_staged_filename(new_filename)?;
    let target_path = source_path.parent().unwrap_or(vault_root).join(filename);
    move_attachment_by_paths_with_hook(
        vault_root,
        index,
        &source_path,
        &target_path,
        None,
        intent_log,
        |_| Ok(()),
    )
}

pub fn delete_attachment(
    vault_root: &Path,
    index: &VaultIndex,
    source_relative_path: &str,
    intent_log: Option<&IntentLog>,
) -> Result<AttachmentOutcome, WriteError> {
    let source_path = resolve_existing_attachment_path(vault_root, source_relative_path)?;
    // Checked before the trash path is derived from it, so a refusal never
    // creates a trash folder for a file that is not going there.
    ensure_movable_attachment_path(vault_root, &source_path)?;
    let trash_relative = unique_trash_attachment_relative_path(
        vault_root,
        &normalize_attachment_relative_path(source_relative_path)?,
        &[],
    );
    // The trash folder is created by the move once its plan stands, so a
    // refused delete leaves none behind either (#360).
    let trash_path = vault_root.join(&trash_relative);
    move_attachment_by_paths_with_hook(
        vault_root,
        index,
        &source_path,
        &trash_path,
        Some(trash_relative),
        intent_log,
        |_| Ok(()),
    )
}

fn move_attachment_by_paths_with_hook(
    vault_root: &Path,
    index: &VaultIndex,
    source_path: &Path,
    target_path: &Path,
    trashed_path: Option<String>,
    intent_log: Option<&IntentLog>,
    mut after_phase: impl FnMut(MutationPhase) -> Result<(), WriteError>,
) -> Result<AttachmentOutcome, WriteError> {
    if target_path.exists() {
        let target = target_path
            .strip_prefix(vault_root)
            .unwrap_or(target_path)
            .display();
        return Err(WriteError::Conflict(format!(
            "Destination attachment already exists: {}",
            target
        )));
    }
    ensure_existing_path_inside_root(vault_root, source_path)?;
    ensure_movable_attachment_path(vault_root, source_path)?;
    ensure_movable_attachment_path(vault_root, target_path)?;
    let mut unrewritable = Vec::new();
    let moves = [AssetMove {
        source: source_path.to_path_buf(),
        destination: target_path.to_path_buf(),
    }];
    let mut rewrites = asset_reference_rewrite_plan(
        &AssetReach::new(vault_root, index, &moves),
        index,
        |_| false,
        &[],
        &mut unrewritable,
    );
    refuse_unrewritable(unrewritable)?;
    // A move or rename repairs the canvases that name the attachment. A
    // delete, the one caller with a trash path, leaves them as written
    // (ADR-53).
    let mut cleanup_warning = None;
    if trashed_path.is_none() {
        let plan = canvas_rewrite_plan(vault_root, index, &[(source_path, target_path)]);
        if !plan.skipped.is_empty() {
            let warnings = plan.skipped.iter().map(SkippedCanvas::warning);
            cleanup_warning = Some(warnings.collect::<Vec<_>>().join(". "));
        }
        rewrites.extend(plan.rewrites);
    }
    create_parent_dir_inside_root(vault_root, target_path, "attachment")?;
    let mut journal = MutationJournal::new(vault_root, intent_log);
    if let Err(error) = journal.begin("move attachment", &[(source_path, target_path)], &rewrites) {
        return Err(journal.rollback(error));
    }
    if let Err(error) = journal.move_file(MutationPhase::Asset, source_path, target_path) {
        return Err(journal.rollback(error));
    }
    if let Err(error) = after_phase(MutationPhase::Asset) {
        return Err(journal.rollback(error));
    }

    let had_rewrites = !rewrites.is_empty();
    let rewritten = match journal.apply_rewrites(rewrites) {
        Ok(rewritten) => rewritten,
        Err(error) => return Err(journal.rollback(error)),
    };
    if had_rewrites && let Err(error) = after_phase(MutationPhase::Rewrite) {
        return Err(journal.rollback(error));
    }
    let (mut affected_paths, rewritten_canvases) = split_rewritten(rewritten);
    let rewritten_notes = affected_paths.len();
    affected_paths.extend(rewritten_canvases);
    let attachment = match attachment_info(vault_root, target_path, &index.layers) {
        Ok(attachment) => attachment,
        Err(error) => return Err(journal.rollback(error)),
    };
    journal.finish();
    affected_paths.push(source_path.to_path_buf());
    affected_paths.push(target_path.to_path_buf());
    Ok(AttachmentOutcome {
        attachment,
        rewritten_notes,
        trashed_path,
        cleanup_warning,
        moved_files: moved_files(vault_root, &moves),
        affected_paths,
    })
}

#[cfg(test)]
pub(super) fn move_attachment_with_failure(
    vault_root: &Path,
    index: &VaultIndex,
    source_relative_path: &str,
    target_relative_path: &str,
    after_phase: impl FnMut(MutationPhase) -> Result<(), WriteError>,
) -> Result<AttachmentOutcome, WriteError> {
    move_attachment_with_hook(
        vault_root,
        index,
        source_relative_path,
        target_relative_path,
        None,
        after_phase,
    )
}

fn attachment_info(
    vault_root: &Path,
    path: &Path,
    layers: &LayerMap,
) -> Result<AttachmentInfo, WriteError> {
    let relative_path = vault_relative_file_path(vault_root, path)?.ok_or_else(|| {
        WriteError::InvalidInput("attachment path cannot escape the vault".to_string())
    })?;
    let (size_bytes, content_hash) = size_and_hash(path).map_err(|error| match error {
        // The caller found a regular file here, so something swapped it
        // since: a move or rename rolls back, as on any failure after it.
        BoundedReadError::NotRegular => WriteError::Conflict(format!(
            "attachment '{relative_path}' changed while it was read: it is no longer a regular file"
        )),
        other => WriteError::Io(format!(
            "failed to read attachment '{}': {other}",
            path.display()
        )),
    })?;
    // An asset's layer is its containing folder's layer — the same longest-prefix
    // resolution the index uses for notes. Reported, never filtered on: an
    // embedded image in a demoted note must stay fetchable.
    let layer = layers.layer_for(&relative_path).map(str::to_string);
    Ok(AttachmentInfo {
        relative_path,
        size_bytes,
        content_hash,
        layer,
    })
}

/// Read in fixed-size chunks rather than slurping the file. The set of files
/// this describes used to be images and PDFs; since #247 it includes whatever
/// else a Vault holds, and `list_note_attachments` describes every attachment
/// one note references in a single call, so a note embedding a few multi-gigabyte
/// recordings would otherwise pull all of them into memory at once. The hash is
/// the same value the whole-buffer version produced: FNV-1a folds byte by byte,
/// so where the chunk boundaries fall makes no difference.
fn size_and_hash(path: &Path) -> Result<(u64, String), BoundedReadError> {
    const CHUNK_BYTES: usize = 64 * 1024;
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;

    let mut file = open_regular_attachment(path)?;
    let mut buffer = vec![0u8; CHUNK_BYTES];
    let mut size: u64 = 0;
    let mut hash = FNV_OFFSET;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        size = size.saturating_add(read as u64);
        for byte in &buffer[..read] {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
    }
    Ok((size, format!("fnv1a64:{hash:016x}")))
}

/// Opens the attachment at `path` without following a final symbolic link
/// and without waiting for a FIFO's writer, and refuses anything that is not
/// a regular file before a byte is read (#736). A move or rename reports the
/// attachment after its rewrites and before its journal finishes, so a sync
/// tool that swaps the file for a FIFO there would otherwise hold the Vault's
/// mutation guard until a writer appeared, and a device behind a swapped-in
/// link would be read for ever. Attachments have no size bound, so once the
/// handle is known to be a regular file the non-blocking flag is cleared: a
/// network filesystem that honours it would otherwise fail a long read with
/// `EAGAIN` part way through.
fn open_regular_attachment(path: &Path) -> Result<fs::File, BoundedReadError> {
    use std::os::fd::AsRawFd;

    let file = open_without_blocking(path)?;
    if !file.metadata()?.file_type().is_file() {
        return Err(BoundedReadError::NotRegular);
    }
    // SAFETY: `file` owns an open descriptor for the length of both calls.
    let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    if flags < 0
        || unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFL, flags & !libc::O_NONBLOCK) } < 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn the_attachment_report_refuses_a_fifo_and_a_symbolic_link_without_blocking() {
        let vault = tempdir().expect("vault");
        let fifo = vault.path().join("pipe.png");
        crate::vault::make_fifo(&fifo);
        let link = vault.path().join("link.png");
        std::os::unix::fs::symlink("/dev/zero", &link).expect("link");

        for path in [&fifo, &link] {
            let error = size_and_hash(path).expect_err("not a regular file");
            assert!(
                matches!(error, BoundedReadError::NotRegular),
                "expected a refusal, got {error:?}"
            );
        }
    }

    #[test]
    fn import_attachment_rejects_a_malformed_marker_before_writing() {
        let vault = tempdir().expect("vault");
        let sources = vault.path().join("sources");
        fs::create_dir_all(&sources).expect("sources directory");
        fs::write(sources.join(".hatchdoor-layer"), "name: all\n").expect("marker");

        let target = "sources/image.png";
        let error = import_attachment_bytes(vault.path(), target, b"image", 1024, false)
            .expect_err("malformed marker must reject the import");

        assert!(matches!(error, WriteError::Io(_)));
        assert!(
            !vault.path().join(target).exists(),
            "a failed import must not leave an attachment on disk"
        );
    }

    /// #630: the import checked the name was free, then committed with a
    /// plain rename, so a file Obsidian or Syncthing created in between was
    /// silently replaced.
    #[test]
    fn an_import_refuses_a_file_created_after_its_existence_check() {
        let vault = tempdir().expect("vault");
        let target = vault.path().join("image.png");

        let error = import_attachment_bytes_with_hook(
            vault.path(),
            "image.png",
            b"imported",
            1024,
            false,
            || fs::write(&target, b"synced meanwhile").expect("racing file"),
        )
        .expect_err("a file that appeared after the check must not be replaced");

        assert!(
            matches!(&error, WriteError::Conflict(message) if message == "Attachment already exists: image.png"),
            "got {error:?}"
        );
        assert_eq!(fs::read(&target).unwrap(), b"synced meanwhile");
        let leftovers: Vec<_> = fs::read_dir(vault.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().starts_with('.'))
            .collect();
        assert!(leftovers.is_empty(), "no sidecar may remain: {leftovers:?}");
    }

    #[test]
    fn an_overwriting_import_onto_a_folder_is_refused_without_a_sidecar() {
        let vault = tempdir().expect("vault");
        fs::create_dir(vault.path().join("trap.png")).expect("folder");

        let error = import_attachment_bytes(vault.path(), "trap.png", b"image", 1024, true)
            .expect_err("a folder is not an attachment to replace");

        assert!(
            matches!(error, WriteError::InvalidInput(_)),
            "got {error:?}"
        );
        let names: Vec<_> = fs::read_dir(vault.path())
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("trap.png")]);
    }
}
