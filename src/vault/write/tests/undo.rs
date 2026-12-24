//! Undoing a delete (#848, ADR-11).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::super::types::{WriteError, WriteOutcome};
use super::super::undo::{DeleteUndo, RecentDeletes, undo_delete_note};
use super::journaled::{TRIP, interrupted_at_every_step, trip_with_a_shared_picture};
use super::{build, files_shown_by};
use crate::cache::parse::content_hash;
use crate::vault::{ExcludeMatcher, VaultIndex, VaultScanConfig};

/// Every file under `root` by Vault-relative path. Folders are left out: a
/// delete leaves the ones it made in the trash.
fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).expect("read folder").flatten() {
            let path = entry.path();
            if entry.file_type().expect("file type").is_dir() {
                folders.push(path);
            } else {
                let relative = path.strip_prefix(root).expect("inside").to_path_buf();
                found.insert(relative, fs::read(&path).expect("read file"));
            }
        }
    }
    found
}

fn write(root: &Path, relative: &str, content: impl AsRef<[u8]>) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().expect("parent")).expect("folder");
    fs::write(path, content).expect("write");
}

fn read(root: &Path, relative: &str) -> String {
    fs::read_to_string(root.join(relative)).expect("read")
}

/// Delete the note `name` resolves to and keep what its undo needs.
fn delete(root: &Path, name: &str) -> DeleteUndo {
    let index = build(root);
    let entry = index.resolve_wikilink(name).expect("note").clone();
    let hash = content_hash(&fs::read_to_string(&entry.path).expect("read note"));
    super::super::delete_note(root, &index, &entry, &hash, None)
        .expect("delete")
        .1
}

fn undo(root: &Path, record: &DeleteUndo) -> Result<WriteOutcome, WriteError> {
    undo_delete_note(root, &build(root), record, None)
}

fn trip_vault() -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    trip_with_a_shared_picture(tmp.path());
    tmp
}

#[test]
fn a_delete_counts_the_other_notes_it_repointed_and_not_its_own_copy() {
    let tmp = trip_vault();
    let root = tmp.path();
    let index = build(root);
    let entry = index.find_by_slug("trip").expect("trip");

    let (outcome, _) =
        super::super::delete_note(root, &index, entry, &content_hash(TRIP), None).expect("delete");

    assert_eq!(outcome.rewritten_notes, 3);
    let mut named = outcome.affected_paths.clone();
    named.sort();
    named.dedup();
    assert_eq!(named.len(), outcome.affected_paths.len(), "no path twice");
}

#[test]
fn undo_puts_the_note_its_picture_and_every_reference_back_byte_for_byte() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    write(
        root,
        "Notes/Plan v1.2.md",
        "# Plan\r\n[[ Plan v1.2 ]] ![](./photo.png) ![](../Cover.png)\r\n",
    );
    write(root, "Notes/photo.png", b"\x89PNG not text");
    write(root, "Cover.png", b"\x89PNG cover");
    write(
        root,
        "Other.md",
        "[[ Plan v1.2 |the plan]] ![[ Notes/photo.png |200]]\r\n![alt]( Notes/photo.png \"t\")\n",
    );
    let before = files(root);
    let record = delete(root, "Plan v1.2");
    assert_eq!(
        read(root, ".hatchdoor-trash/Notes/Plan v1.2.md"),
        "# Plan\r\n[[ Plan v1.2 ]] ![](./photo.png) ![](../../Cover.png)\r\n",
        "the trashed copy still shows the picture that went and the one that stayed"
    );
    assert_eq!(
        read(root, "Other.md"),
        "[[ Plan v1.2 |the plan]] ![[.hatchdoor-trash/Notes/photo.png|200]]\r\n\
         ![alt]( .hatchdoor-trash/Notes/photo.png \"t\")\n"
    );

    let outcome = undo(root, &record).expect("undo");

    assert_eq!(files(root), before);
    assert_eq!(outcome.slug.as_deref(), Some("plan-v12"));
    assert_eq!(outcome.relative_path.as_deref(), Some("Notes/Plan v1.2"));
    assert_eq!(
        outcome.content_hash,
        Some(content_hash(&read(root, "Notes/Plan v1.2.md")))
    );
    assert_eq!(outcome.moved_assets, 1);
    assert_eq!(outcome.rewritten_notes, 1, "the other note, not itself");
    assert_eq!(outcome.trashed_path, None);
    assert_eq!(outcome.quality_warnings, Vec::<String>::new());
}

/// The trash already holds that `foo.png`, so the note's own one becomes
/// `foo-2.png` there, a name its other picture must not be given too (#873).
#[test]
fn a_delete_gives_each_picture_its_own_name_in_the_trash_and_undo_puts_both_back() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    write(
        root,
        ".hatchdoor-trash/Notes/foo.png",
        "from an earlier delete",
    );
    write(root, "Notes/foo.png", "one");
    write(root, "Notes/foo-2.png", "two");
    write(root, "Notes/Note.md", "![](foo.png) ![](foo-2.png)\n");
    write(
        root,
        "Other.md",
        "![](Notes/foo.png) ![](Notes/foo-2.png)\n",
    );
    let before = files(root);

    let record = delete(root, "Note");

    let shown = vec![b"one".to_vec(), b"two".to_vec()];
    assert_eq!(
        files_shown_by(root, ".hatchdoor-trash/Notes/Note.md"),
        shown
    );
    assert_eq!(files_shown_by(root, "Other.md"), shown);
    assert_eq!(
        read(root, ".hatchdoor-trash/Notes/foo.png"),
        "from an earlier delete"
    );

    undo(root, &record).expect("undo");

    assert_eq!(files(root), before);
}

/// A plain space ends a Markdown destination, so a trashed path with one in
/// it is written encoded, and the undo reads it back (#873).
#[test]
fn a_picture_in_a_folder_with_a_space_keeps_its_links_through_a_delete_and_its_undo() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    write(root, "My (old) Trips/photo.png", "png");
    write(root, "My (old) Trips/Plan.md", "![](photo.png)\n");
    let other = "![](photo.png \"t\") ![[photo.png|200]]\n";
    write(root, "My (old) Trips/Other.md", other);

    let record = delete(root, "Plan");

    let repointed = read(root, "My (old) Trips/Other.md");
    assert_eq!(
        repointed,
        "![](../.hatchdoor-trash/My%20%28old%29%20Trips/photo.png \"t\") \
         ![[../.hatchdoor-trash/My (old) Trips/photo.png|200]]\n"
    );
    write(
        root,
        "My (old) Trips/Other.md",
        format!("Edited.\n{repointed}"),
    );

    let outcome = undo(root, &record).expect("undo");

    assert_eq!(outcome.quality_warnings, Vec::<String>::new());
    assert_eq!(
        read(root, "My (old) Trips/Other.md"),
        format!("Edited.\n{other}")
    );
}

#[test]
fn undo_changes_only_the_reference_in_a_note_edited_since() {
    let tmp = trip_vault();
    let root = tmp.path();
    let record = delete(root, "Trip");
    let edited = read(root, "n1.md").replace("# Note 1", "# Note one\nA new line,  spaced.");
    assert!(edited.contains(".hatchdoor-trash/Trips/photo.png"));
    write(root, "n1.md", &edited);

    let outcome = undo(root, &record).expect("undo");

    assert_eq!(
        read(root, "n1.md"),
        "# Note one\nA new line,  spaced.\n[[Trip]] ![[Trips/photo.png]]\n"
    );
    assert_eq!(outcome.rewritten_notes, 3);
    assert_eq!(outcome.quality_warnings, Vec::<String>::new());
}

#[test]
fn undo_follows_a_reference_into_a_note_renamed_since() {
    let tmp = trip_vault();
    let root = tmp.path();
    let record = delete(root, "Trip");
    fs::rename(root.join("n1.md"), root.join("Renamed.md")).expect("rename");

    let outcome = undo(root, &record).expect("undo");

    assert_eq!(
        read(root, "Renamed.md"),
        "# Note 1\n[[Trip]] ![[Trips/photo.png]]\n"
    );
    assert_eq!(outcome.quality_warnings, Vec::<String>::new());
}

#[test]
fn undo_restores_the_note_and_names_a_note_it_cannot_repoint() {
    let tmp = trip_vault();
    let root = tmp.path();
    let record = delete(root, "Trip");
    // Retyped in a form the rewrite does not read, and saved in an old
    // encoding by another program.
    let escaped = "![](<.hatchdoor-trash/Trips/photo.png>)\n";
    let latin1 = b"caf\xe9 ![](.hatchdoor-trash/Trips/photo.png)\n";
    write(root, "n0.md", escaped);
    write(root, "n1.md", latin1);

    let outcome = undo(root, &record).expect("undo");

    assert_eq!(read(root, "Trips/Trip.md"), TRIP);
    assert_eq!(read(root, "n0.md"), escaped);
    assert_eq!(fs::read(root.join("n1.md")).expect("n1"), latin1);
    assert_eq!(
        read(root, "n2.md"),
        "# Note 2\n[[Trip]] ![[Trips/photo.png]]\n"
    );
    assert_eq!(outcome.rewritten_notes, 1);
    assert_eq!(
        outcome.quality_warnings,
        vec![
            "'n0' was left as it is: it still points at the trashed copy of a restored file.",
            "'n1' was left as it is: it still points at the trashed copy of a restored file.",
        ]
    );
}

/// Undo after `meddle` must be refused with nothing changed on disk.
fn refused(meddle: impl Fn(&Path)) -> WriteError {
    let tmp = trip_vault();
    let root = tmp.path();
    let record = delete(root, "Trip");
    meddle(root);
    let before = files(root);
    let error = undo(root, &record).expect_err("undo must be refused");
    assert_eq!(files(root), before, "nothing changed on disk");
    error
}

#[test]
fn undo_refuses_an_occupied_old_path_and_names_it() {
    type Meddle = fn(&Path);
    let cases: [(&str, Meddle); 4] = [
        ("Trips/Trip.md", |root| write(root, "Trips/Trip.md", "new")),
        ("Trips/Trip.MD", |root| write(root, "Trips/Trip.MD", "new")),
        ("Trips/photo.png", |root| {
            write(root, "Trips/photo.png", "new")
        }),
        ("Trips", |root| {
            fs::remove_dir(root.join("Trips")).expect("empty folder");
            write(root, "Trips", "a file now");
        }),
    ];
    for (taken, meddle) in cases {
        assert_eq!(
            refused(meddle),
            WriteError::Conflict(format!(
                "Nothing was changed: something else is at '{taken}' now. \
                 The deleted note is still in the trash at '.hatchdoor-trash/Trips/Trip.md'."
            ))
        );
    }
}

#[test]
fn undo_is_unavailable_once_the_trash_no_longer_holds_what_the_delete_put_there() {
    let gone = refused(|root| {
        fs::remove_file(root.join(".hatchdoor-trash/Trips/Trip.md")).expect("empty the trash");
    });
    let changed = refused(|root| write(root, ".hatchdoor-trash/Trips/Trip.md", "edited"));
    let picture = refused(|root| {
        fs::remove_file(root.join(".hatchdoor-trash/Trips/photo.png")).expect("remove picture");
    });
    let another_picture = refused(|root| {
        write(
            root,
            ".hatchdoor-trash/Trips/photo.png",
            "some other picture",
        )
    });
    for (error, named) in [
        (
            another_picture,
            "'.hatchdoor-trash/Trips/photo.png' was changed in the trash",
        ),
        (gone, "'.hatchdoor-trash/Trips/Trip.md' is not in the trash"),
        (changed, "'.hatchdoor-trash/Trips/Trip.md' was changed"),
        (
            picture,
            "'.hatchdoor-trash/Trips/photo.png' is not in the trash",
        ),
    ] {
        let WriteError::UndoUnavailable(message) = error else {
            panic!("expected undo to be unavailable, got {error:?}");
        };
        assert!(message.contains(named), "{message}");
        assert!(
            message.contains("'.hatchdoor-trash/Trips/Trip.md'"),
            "every refusal says where the note is: {message}"
        );
    }
}

#[test]
fn undo_makes_the_notes_folder_again_when_it_is_gone() {
    let tmp = trip_vault();
    let root = tmp.path();
    let before = files(root);
    let record = delete(root, "Trip");
    fs::remove_dir(root.join("Trips")).expect("the delete left it empty");

    undo(root, &record).expect("undo");

    assert_eq!(files(root), before);
}

#[test]
fn two_deletes_undone_in_either_order_leave_the_vault_as_it_was() {
    for first_undone in [0, 1] {
        let tmp = trip_vault();
        let root = tmp.path();
        write(root, "Trips/Second.md", "![](map.png)\n");
        write(root, "Trips/map.png", "map");
        write(
            root,
            "Both.md",
            "![](Trips/photo.png) and ![](Trips/map.png)\n",
        );
        let before = files(root);
        let records = [delete(root, "Trip"), delete(root, "Second")];

        undo(root, &records[first_undone]).expect("first undo");
        undo(root, &records[1 - first_undone]).expect("second undo");

        assert_eq!(files(root), before);
    }
}

#[test]
fn an_undo_stopped_at_any_step_is_finished_by_the_repair() {
    // Each run deletes in its setup, and its undo takes that run's record.
    let record = RefCell::new(None);
    let setup = |root: &Path| {
        trip_with_a_shared_picture(root);
        record.replace(Some(delete(root, "Trip")));
    };
    interrupted_at_every_step(&setup, &|vault, intent_log| {
        let record = record.borrow();
        let record = record.as_ref().expect("deleted in the setup");
        undo_delete_note(vault, &build(vault), record, Some(intent_log)).expect("undo");
        assert_eq!(read(vault, "Trips/Trip.md"), TRIP);
    });
}

#[test]
fn a_note_deleted_after_another_still_shows_the_picture_both_had() {
    for (shows, untouched) in [("![](photo.png)", false), ("![](../Trips/photo.png)", true)] {
        let tmp = trip_vault();
        let root = tmp.path();
        let folder = if untouched { "Elsewhere" } else { "Trips" };
        let second = format!("{folder}/Second.md");
        write(root, &second, format!("# Second\n{shows}\n"));
        let before = files(root);
        let deletes = RecentDeletes::default();
        deletes.remember(delete(root, "Trip"));
        assert!(read(root, &second).contains(".hatchdoor-trash/Trips/photo.png"));
        deletes.remember(delete(root, "Second"));

        for trashed in ["Trips/Trip", second.trim_end_matches(".md")] {
            let trashed = format!(".hatchdoor-trash/{trashed}");
            let record = deletes.find(&trashed).expect("remembered");
            let outcome = undo(root, &record).expect("undo");
            assert_eq!(outcome.quality_warnings, Vec::<String>::new());
            deletes.mark_undone(&trashed);
        }

        assert_eq!(files(root), before);
    }
}

#[test]
fn undo_does_not_warn_about_text_that_only_mentions_the_trashed_path() {
    let tmp = trip_vault();
    let root = tmp.path();
    let record = delete(root, "Trip");
    write(
        root,
        "About.md",
        "The file .hatchdoor-trash/Trips/photo.png and `![](.hatchdoor-trash/Trips/photo.png)`.\n\n\
         ```\n![](.hatchdoor-trash/Trips/photo.png)\n```\n\n![](.hatchdoor-trash/Trips/photo.png.bak)\n",
    );

    let outcome = undo(root, &record).expect("undo");

    assert_eq!(outcome.quality_warnings, Vec::<String>::new());
}

#[test]
fn undo_answers_the_notes_own_slug_where_the_trash_is_indexed() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    write(root, "Notes/Plan.md", "# Plan\n");
    let record = delete(root, "Plan");
    let exclude = ExcludeMatcher::new(&["!.hatchdoor-trash/".to_string()]).expect("pattern");
    let index = VaultIndex::build_with_config(root, &VaultScanConfig { exclude })
        .expect("index with the trash");
    assert!(index.find_by_slug("plan").is_some(), "the trash is indexed");

    let outcome = undo_delete_note(root, &index, &record, None).expect("undo");

    assert_eq!(outcome.slug.as_deref(), Some("plan"));
}

#[test]
fn a_delete_given_its_hash_with_spaces_around_it_can_be_undone() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    write(root, "Plan.md", "# Plan\n");
    let index = build(root);
    let entry = index.find_by_slug("plan").expect("plan");
    let hash = format!(" {}\n", content_hash("# Plan\n"));
    let (_, record) = super::super::delete_note(root, &index, entry, &hash, None).expect("delete");

    undo(root, &record).expect("undo");

    assert_eq!(read(root, "Plan.md"), "# Plan\n");
}
