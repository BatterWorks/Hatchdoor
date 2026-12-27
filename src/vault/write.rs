mod asset_reach;
mod assets;
mod attachments;
mod canvas;
mod frontmatter;
mod fs_ops;
mod intent;
mod notes;
mod paths;
mod rewrites;
mod tags;
mod types;
mod undo;

#[cfg(test)]
mod tests;

pub(crate) use attachments::relink_note_files;
pub use attachments::{
    check_attachment_import_target, delete_attachment, import_attachment_bytes,
    list_note_attachments, move_attachment, rename_attachment,
};
pub use intent::IntentLog;
pub(crate) use intent::repair_interrupted_writes;
pub use notes::{
    NoteTarget, SectionMode, append_note, archive_note, check_note_content_hash, create_note,
    delete_note, edit_note, move_or_rename_note, note_exists_conflict, note_target,
    replace_section, update_note, update_note_frontmatter,
};
pub use paths::allowed_attachment_extensions;
pub(crate) use paths::{normalize_attachment_relative_path, normalize_note_relative_path};
pub use tags::{
    NestedTag, TagDelete, TagDeleteError, TagDeleteNote, TagRename, TagRenameError, TagRenameNote,
    UnsupportedTagNote, delete_tag, rename_tag,
};
pub use types::{
    AttachmentInfo, AttachmentOutcome, MovedFile, UnrewritableNote, WriteError, WriteOutcome,
};
pub use undo::{DeleteUndo, RecentDeletes, UndoneDelete, undo_delete_note};
