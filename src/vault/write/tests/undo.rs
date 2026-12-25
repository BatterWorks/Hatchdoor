//! Undoing a delete (#848, ADR-11).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::super::asset_reach::AssetReach;
use super::super::types::{MovedFile, WriteError, WriteOutcome};
use super::super::undo::{DeleteUndo, RecentDeletes, undo_delete_note};
use super::journaled::{TRIP, interrupted_at_every_step, trip_with_a_shared_picture};
use super::{build, delete_attachment, files_shown_by, move_attachment, move_or_rename_note};
use crate::cache::parse::content_hash;
use crate::vault::{ExcludeMatcher, VaultIndex, VaultScanConfig};

/// Every file under `root` by Vault-relative path. Folders are left out: a
/// delete leaves the ones it made in the trash.
pub(super) fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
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

pub(super) fn write(root: &Path, relative: &str, content: impl AsRef<[u8]>) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().expect("parent")).expect("folder");
    fs::write(path, content).expect("write");
}

pub(super) fn read(root: &Path, relative: &str) -> String {
    fs::read_to_string(root.join(relative)).expect("read")
}

/// Delete the note `name` resolves to and keep what its undo needs.
pub(super) fn delete(root: &Path, name: &str) -> DeleteUndo {
    let index = build(root);
    let entry = index.resolve_wikilink(name).expect("note").clone();
    let hash = content_hash(&fs::read_to_string(&entry.path).expect("read note"));
    super::super::delete_note(root, &index, &entry, &hash, None)
        .expect("delete")
        .1
}

pub(super) fn undo(root: &Path, record: &DeleteUndo) -> Result<WriteOutcome, WriteError> {
    undo_delete_note(root, &build(root), record, None).map(|(outcome, _)| outcome)
}

/// The deletes a Vault remembers, told what each write did as the mutation core
/// tells them.
struct Deletes<'a> {
    root: &'a Path,
    recent: RecentDeletes,
}

impl<'a> Deletes<'a> {
    fn of(root: &'a Path) -> Self {
        Self {
            root,
            recent: RecentDeletes::default(),
        }
    }

    fn after(&self, moved: &[MovedFile]) {
        self.recent.follow_moves(moved);
    }

    fn delete(&self, name: &str) {
        let index = build(self.root);
        let entry = index.resolve_wikilink(name).expect("note");
        let hash = content_hash(&fs::read_to_string(&entry.path).expect("read note"));
        let (outcome, record) =
            super::super::delete_note(self.root, &index, entry, &hash, None).expect("delete");
        self.recent.remember(record);
        self.after(&outcome.moved_files);
    }

    /// Undo the delete of `note`, a path without `.md`, and answer its warnings.
    fn undo(&self, note: &str) -> Vec<String> {
        let trashed = format!(".hatchdoor-trash/{note}");
        let record = self.recent.find(&trashed).expect("remembered");
        let (outcome, undone) =
            undo_delete_note(self.root, &build(self.root), &record, None).expect("undo");
        self.recent.mark_undone(&trashed, undone);
        self.after(&outcome.moved_files);
        outcome.quality_warnings
    }

    fn move_note(&self, name: &str, target: &str) {
        let index = build(self.root);
        let entry = index.resolve_wikilink(name).expect("note");
        let hash = content_hash(&fs::read_to_string(&entry.path).expect("read note"));
        let outcome =
            move_or_rename_note(self.root, &index, entry, target, &hash).expect("move note");
        self.after(&outcome.moved_files);
    }

    fn move_file(&self, from: &str, to: &str) {
        let outcome = move_attachment(self.root, &build(self.root), from, to).expect("move file");
        self.after(&outcome.moved_files);
    }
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
    // One retyped in another form, one saved in an old encoding by another
    // program.
    let latin1 = b"caf\xe9 ![](.hatchdoor-trash/Trips/photo.png)\n";
    write(root, "n0.md", "![](<.hatchdoor-trash/Trips/photo.png>)\n");
    write(root, "n1.md", latin1);

    let outcome = undo(root, &record).expect("undo");

    assert_eq!(read(root, "Trips/Trip.md"), TRIP);
    assert_eq!(read(root, "n0.md"), "![](<Trips/photo.png>)\n");
    assert_eq!(fs::read(root.join("n1.md")).expect("n1"), latin1);
    assert_eq!(
        read(root, "n2.md"),
        "# Note 2\n[[Trip]] ![[Trips/photo.png]]\n"
    );
    assert_eq!(outcome.rewritten_notes, 2);
    assert_eq!(
        outcome.quality_warnings,
        vec![
            "'n1' was left as it is: a link in it to a restored file, or to one of the same name, could not be updated.",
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
        let deletes = Deletes::of(root);
        deletes.delete("Trip");
        assert!(read(root, &second).contains(".hatchdoor-trash/Trips/photo.png"));
        deletes.delete("Second");

        for note in ["Trips/Trip", second.trim_end_matches(".md")] {
            assert_eq!(deletes.undo(note), Vec::<String>::new());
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

    let (outcome, _) = undo_delete_note(root, &index, &record, None).expect("undo");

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

/// Every way a note names a picture kept beside it, and one it reaches from
/// another folder.
const BESIDE: &str = "![](pic.png) ![[pic.png|200]] ![](/a/pic.png) ![[a/pic.png]] ![](<./pic.png>)\n\n\
                      > [p]: pic.png\n";
const ELSEWHERE: &str = "![[pic.png]] ![](/a/pic.png) ![[a/pic.png|200]] ![](../a/pic.png \"t\")\n";

/// `A` owns `a/pic.png`, and the note at `second` shows it too.
fn picture_of_two(second: &str, shows: &str) -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "a/A.md", "![[pic.png]]\n");
    write(tmp.path(), "a/pic.png", "the picture");
    write(tmp.path(), second, shows);
    tmp
}

/// #970: the picture came back through another undo and moved on before this
/// one.
#[test]
fn an_undone_note_shows_a_returned_picture_where_it_has_moved_to() {
    type Moves = fn(&Deletes<'_>);
    let ways: [(&str, Moves); 5] = [
        ("c/pic.png", |deletes| deletes.move_note("A", "c/A.md")),
        ("d/pic.png", |deletes| {
            deletes.move_file("a/pic.png", "d/pic.png")
        }),
        ("a/new name.png", |deletes| {
            deletes.move_file("a/pic.png", "a/new name.png")
        }),
        ("d#/e/last.png", |deletes| {
            deletes.move_note("A", "c/A.md");
            deletes.move_file("c/pic.png", "d#/e/last.png");
        }),
        ("a/pic.png", |deletes| {
            deletes.move_file("a/pic.png", "d/pic.png");
            deletes.move_file("d/pic.png", "a/pic.png");
        }),
    ];
    for (second, shows) in [("a/B.md", BESIDE), ("b/B.md", ELSEWHERE)] {
        for (now, moves) in ways {
            let tmp = picture_of_two(second, shows);
            let root = tmp.path();
            let deletes = Deletes::of(root);
            deletes.delete("A");
            deletes.delete("B");
            assert_eq!(deletes.undo("a/A"), Vec::<String>::new());
            moves(&deletes);

            let warnings = deletes.undo(second.trim_end_matches(".md"));

            let text = read(root, second);
            assert_eq!(warnings, Vec::<String>::new(), "{now}: {text}");
            assert!(!text.contains("trash"), "{now}: {text}");
            let index = build(root);
            let folder = second.split_once('/').expect("folder").0;
            let mut shown = AssetReach::new(root, &index, &[]).files_referenced_in(&text, folder);
            shown.dedup();
            assert_eq!(shown, [now], "{text}");
            if now == "a/pic.png" {
                assert_eq!(text, shows);
            }
        }
    }
}

/// The same holds for a picture that was never in the trash.
#[test]
fn an_undone_note_follows_any_file_that_moved_while_it_was_in_the_trash() {
    let tmp = picture_of_two("b/B.md", ELSEWHERE);
    let root = tmp.path();
    let deletes = Deletes::of(root);
    deletes.delete("B");
    deletes.move_file("a/pic.png", "a/other.png");

    assert_eq!(deletes.undo("b/B"), Vec::<String>::new());

    assert_eq!(
        read(root, "b/B.md"),
        "![[other.png]] ![](/a/other.png) ![[a/other.png|200]] ![](../a/other.png \"t\")\n"
    );
}

#[test]
fn an_undo_warns_when_a_file_its_note_shows_is_gone() {
    for shows in ["![](pic.png)\n", "![[a/pic.png]] and [[pic.pdf]]\n"] {
        let tmp = picture_of_two("a/B.md", shows);
        let root = tmp.path();
        let deletes = Deletes::of(root);
        deletes.delete("A");
        deletes.delete("B");
        deletes.undo("a/A");
        // Renamed outside Hatchdoor.
        fs::rename(root.join("a/pic.png"), root.join("a/elsewhere.png")).expect("rename");

        assert_eq!(
            deletes.undo("a/B"),
            ["'a/B' is back, but a link in it leads nowhere: 'a/pic.png' is gone."]
        );
        assert_eq!(read(root, "a/B.md"), shows, "the text it had");
    }
}

/// A move outside Hatchdoor that a name alone still survives is no loss.
#[test]
fn an_undo_does_not_warn_about_a_name_that_still_finds_its_picture() {
    let tmp = picture_of_two("b/B.md", "![[pic.png]]\n");
    let root = tmp.path();
    let deletes = Deletes::of(root);
    deletes.delete("B");
    fs::create_dir(root.join("z")).expect("folder");
    fs::rename(root.join("a/pic.png"), root.join("z/pic.png")).expect("move");

    assert_eq!(deletes.undo("b/B"), Vec::<String>::new());
    assert_eq!(read(root, "b/B.md"), "![[pic.png]]\n");
}

#[test]
fn an_undone_note_still_shows_a_picture_that_went_to_the_trash_on_its_own() {
    let tmp = picture_of_two("b/B.md", "![[pic.png]]\n");
    let root = tmp.path();
    let deletes = Deletes::of(root);
    deletes.delete("B");
    let outcome = delete_attachment(root, &build(root), "a/pic.png").expect("delete file");
    deletes.after(&outcome.moved_files);

    assert_eq!(deletes.undo("b/B"), Vec::<String>::new());
    assert_eq!(read(root, "b/B.md"), "![[../.hatchdoor-trash/a/pic.png]]\n");
}

#[test]
fn undoing_two_deletes_in_either_order_restores_every_file_byte_for_byte() {
    for (second, shows) in [("a/B.md", BESIDE), ("b/B.md", ELSEWHERE)] {
        for deleted in [["A", "B"], ["B", "A"]] {
            for undone in [["A", "B"], ["B", "A"]] {
                let tmp = picture_of_two(second, shows);
                let root = tmp.path();
                let before = files(root);
                let deletes = Deletes::of(root);
                for note in deleted {
                    deletes.delete(note);
                }
                for note in undone {
                    let path = if note == "A" {
                        "a/A"
                    } else {
                        second.trim_end_matches(".md")
                    };
                    assert_eq!(deletes.undo(path), Vec::<String>::new());
                }
                assert_eq!(
                    files(root),
                    before,
                    "{second}: deleted {deleted:?}, undone {undone:?}"
                );
            }
        }
    }
}

/// `A`, `B` and `C` each own a picture that two other notes show: `S` from the
/// same folder, which no wikilink can name, and `T` from outside it.
fn three_pictures_shown_by_all() -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("C#")).expect("folder");
    fs::create_dir_all(root.join("t")).expect("folder");
    for name in ["A", "B", "C"] {
        let picture = name.to_lowercase();
        fs::write(root.join(format!("C#/{picture}.png")), name).expect("picture");
        fs::write(
            root.join(format!("C#/{name}.md")),
            format!("![[{picture}.png]]\n"),
        )
        .expect("note");
    }
    let shared = "![[a.png|200]] ![[b.png]] ![](/C%23/c.png)\n";
    fs::write(root.join("C#/S.md"), shared).expect("note");
    fs::write(root.join("t/T.md"), shared).expect("note");
    tmp
}

#[test]
fn undoing_deletes_in_any_order_restores_a_note_they_all_repointed() {
    fn orders(items: &[&'static str]) -> Vec<Vec<&'static str>> {
        if items.is_empty() {
            return vec![Vec::new()];
        }
        let mut all = Vec::new();
        for (at, first) in items.iter().enumerate() {
            let mut rest = items.to_vec();
            rest.remove(at);
            for mut order in orders(&rest) {
                order.insert(0, first);
                all.push(order);
            }
        }
        all
    }

    for deletable in [["A", "B", "C"], ["A", "B", "S"], ["A", "S", "T"]] {
        for deleted in orders(&deletable) {
            for undone in orders(&deletable) {
                let tmp = three_pictures_shown_by_all();
                let root = tmp.path();
                let before = files(root);
                let deletes = Deletes::of(root);
                for note in &deleted {
                    deletes.delete(note);
                }
                for note in &undone {
                    let folder = if *note == "T" { "t" } else { "C#" };
                    deletes.undo(&format!("{folder}/{note}"));
                }
                assert_eq!(
                    files(root),
                    before,
                    "deleted {deleted:?}, undone {undone:?}"
                );
            }
        }
    }
}

#[test]
fn a_delete_between_two_undos_leaves_every_note_its_own_text() {
    for steps in [
        ["-S", "-B", "-C", "+S", "-S", "+B", "+S", "+C"],
        ["-S", "-A", "-B", "+S", "-C", "+A", "+C", "+B"],
    ] {
        let tmp = three_pictures_shown_by_all();
        let root = tmp.path();
        let before = files(root);
        let deletes = Deletes::of(root);
        for step in steps {
            let (undo, note) = (step.starts_with('+'), &step[1..]);
            if undo {
                deletes.undo(&format!("C#/{note}"));
            } else {
                deletes.delete(note);
            }
        }
        assert_eq!(files(root), before, "{steps:?}");
    }
}
