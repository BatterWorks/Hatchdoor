//! A reference to a file keeps reaching it, in every form a reader follows
//! (#874).

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::super::types::{WriteError, WriteOutcome};
use super::super::undo::DeleteUndo;
use super::undo::{delete, files, read, undo, write};
use super::{
    archive_note, build, delete_attachment, move_attachment, move_or_rename_note, rename_attachment,
};
use crate::cache::parse::content_hash;
use crate::vault::markdown_links::percent_decode;

/// A Vault holding `files`. A picture's content is the name a test knows it by.
pub(super) fn vault(files: &[(&str, &str)]) -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    for (path, content) in files {
        write(tmp.path(), path, content);
    }
    tmp
}

/// The content of the file each embed of a note shows, read the way the web
/// app reads it: by the index, then from the note's own folder.
fn shown(root: &Path, note: &str) -> Vec<String> {
    let index = build(root);
    let folder = note.rsplit_once('/').map_or("", |(folder, _)| folder);
    let content = read(root, note);
    content
        .split('!')
        .skip(1)
        .map(|embed| {
            let target = if let Some(rest) = embed.strip_prefix("[[") {
                let body = rest.split_once("]]").expect("closed embed").0;
                body.split(['|', '#']).next().expect("target").to_string()
            } else {
                let rest = embed.strip_prefix("[](").expect("embed");
                let raw = match rest.strip_prefix('<') {
                    Some(rest) => rest.split_once('>').expect("closed").0,
                    None => {
                        let line = rest.lines().next().expect("line");
                        let end = line.find([' ', '#']).unwrap_or(line.len());
                        line[..end].trim_end_matches(')')
                    }
                };
                percent_decode(raw)
            };
            let path = match index.resolve_asset(&target, folder) {
                Some(path) => root.join(path),
                None => root.join(folder).join(&target),
            };
            fs::read_to_string(path).unwrap_or_else(|_| format!("nothing at {target}"))
        })
        .collect()
}

fn move_note(root: &Path, slug: &str, target: &str) -> Result<WriteOutcome, WriteError> {
    let index = build(root);
    let entry = index.find_by_slug(slug).expect("note").clone();
    let hash = content_hash(&fs::read_to_string(&entry.path).expect("read note"));
    move_or_rename_note(root, &index, &entry, target, &hash)
}

const OWNER: (&str, &str) = ("a/Owner.md", "![[root.png]]\n");
const PICTURE: (&str, &str) = ("a/root.png", "the picture");

#[test]
fn moving_a_note_keeps_every_form_of_a_reference_to_its_picture() {
    let shows = "![[a/root.png]] ![](/a/root.png) ![[/a/root.png|200]] ![](../a/root.png \"t\") \
                 ![[root.png]] ![](root.png)\n";
    let tmp = vault(&[OWNER, PICTURE, ("b/Shows.md", shows)]);
    let root = tmp.path();

    let outcome = move_note(root, "owner", "c/Owner.md").expect("move");

    assert_eq!((outcome.moved_assets, outcome.rewritten_notes), (1, 1));
    assert_eq!(
        read(root, "b/Shows.md"),
        "![[c/root.png]] ![](/c/root.png) ![[/c/root.png|200]] ![](../c/root.png \"t\") \
         ![[root.png]] ![](root.png)\n"
    );
    assert_eq!(shown(root, "b/Shows.md"), vec!["the picture"; 6]);
}

#[test]
fn archiving_a_note_keeps_every_form_of_a_reference_to_its_picture() {
    let shows = "![[a/root.png]] ![](/a/root.png) ![[root.png]]\n";
    let tmp = vault(&[OWNER, PICTURE, ("b/Shows.md", shows)]);
    let root = tmp.path();
    let index = build(root);
    let entry = index.find_by_slug("owner").expect("owner");

    archive_note(root, &index, entry, "90-archive", &content_hash(OWNER.1)).expect("archive");

    assert_eq!(
        read(root, "b/Shows.md"),
        "![[90-archive/root.png]] ![](/90-archive/root.png) ![[root.png]]\n"
    );
    assert_eq!(shown(root, "b/Shows.md"), ["the picture"; 3]);
}

/// The app looks up a Markdown link to a PDF, and a file named through a
/// definition, as it does a picture (#907).
#[test]
fn a_link_to_a_pdf_and_a_definition_are_followed_as_a_picture_is() {
    let files = [
        ("a/doc.pdf", "the document"),
        (
            "a/Links.md",
            "[Read](doc.pdf) [`a`](./doc.pdf#page=2) [![](doc.pdf)](doc.pdf) ![x][p]\n\n[p]: doc.pdf\n",
        ),
        ("Top.md", "[Read](a/doc.pdf) ![](a/doc.pdf)\n"),
        ("b/Named.md", "[Read](doc.pdf)\n"),
    ];
    let tmp = vault(&files);
    let root = tmp.path();
    move_attachment(root, &build(root), "a/doc.pdf", "c/doc.pdf").expect("move");
    assert_eq!(
        read(root, "a/Links.md"),
        "[Read](doc.pdf) [`a`](../c/doc.pdf#page=2) [![](doc.pdf)](doc.pdf) ![x][p]\n\n\
         [p]: doc.pdf\n"
    );
    assert_eq!(read(root, "b/Named.md"), "[Read](doc.pdf)\n");

    let tmp = vault(&files);
    let root = tmp.path();
    move_note(root, "top", "x/y/Top.md").expect("move");
    assert_eq!(
        read(root, "x/y/Top.md"),
        "[Read](a/doc.pdf) ![](a/doc.pdf)\n"
    );
}

/// The app looks up no other Markdown link, so one keeps the path that works in
/// a reader which takes it from the note's folder.
#[test]
fn a_markdown_link_to_another_file_goes_on_working_from_the_notes_folder() {
    let tmp = vault(&[
        ("a/pic.png", "the picture"),
        ("a/Links.md", "[See](pic.png)\n"),
        ("Top.md", "[See](a/pic.png)\n"),
    ]);
    let root = tmp.path();

    move_note(root, "top", "x/y/Top.md").expect("move the note");
    assert_eq!(read(root, "x/y/Top.md"), "[See](../../a/pic.png)\n");
    move_attachment(root, &build(root), "a/pic.png", "c/pic.png").expect("move the file");
    assert_eq!(read(root, "a/Links.md"), "[See](../c/pic.png)\n");
}

/// The app decodes `%23` and `%3F` before it looks the file up.
#[test]
fn a_file_with_a_hash_or_question_mark_in_its_name_is_followed() {
    let tmp = vault(&[
        ("a/take #2.pdf", "the document"),
        ("a/why?.pdf", "the question"),
        (
            "b/Links.md",
            "[Read](/a/take%20%232.pdf#page=3) ![](take%20%232.pdf) ![](../a/why%3F.pdf)\n",
        ),
    ]);
    let root = tmp.path();

    move_attachment(root, &build(root), "a/take #2.pdf", "c/take #2.pdf").expect("move");
    move_attachment(root, &build(root), "a/why?.pdf", "c/why?.pdf").expect("move");

    assert_eq!(
        read(root, "b/Links.md"),
        "[Read](/c/take%20%232.pdf#page=3) ![](take%20%232.pdf) ![](../c/why%3F.pdf)\n"
    );
}

/// A rename can turn a file the index does not list into one it does.
#[test]
fn a_file_the_app_starts_to_display_is_reckoned_with() {
    let tmp = vault(&[
        ("a/x.heic", "the photo"),
        ("a/Near.md", "![[x.png]]\n"),
        ("b/x.png", "another"),
        ("b/Root.md", "![](/a/x.heic)\n"),
    ]);
    let root = tmp.path();
    assert_eq!(shown(root, "a/Near.md"), ["another"]);

    rename_attachment(root, &build(root), "a/x.heic", "x.png").expect("rename");

    assert_eq!(read(root, "a/Near.md"), "![[../b/x.png]]\n");
    assert_eq!(read(root, "b/Root.md"), "![](/a/x.png)\n");
}

/// No reader finds a trashed file by name or from the Vault root, since the
/// index leaves the trash out, so a reference to one is written from the
/// note's folder.
#[test]
fn deleting_a_note_keeps_every_reference_to_its_picture_and_undo_restores_them() {
    let shows = "![[a/root.png]] ![](/a/root.png) ![[root.png|200]] ![]( root.png )\r\n";
    let tmp = vault(&[OWNER, PICTURE, ("b/Shows.md", shows)]);
    let root = tmp.path();
    let before = files(root);

    let record = delete(root, "Owner");

    assert_eq!(
        read(root, "b/Shows.md"),
        "![[../.hatchdoor-trash/a/root.png]] ![](../.hatchdoor-trash/a/root.png) \
         ![[../.hatchdoor-trash/a/root.png|200]] ![]( ../.hatchdoor-trash/a/root.png )\r\n"
    );
    undo(root, &record).expect("undo");
    assert_eq!(files(root), before);
}

/// The other `root.png` is what the bare name reaches while the picture is in
/// the trash, and the undo must not take that for the author's meaning.
#[test]
fn undo_restores_a_bare_name_that_a_namesake_answered_meanwhile() {
    let tmp = vault(&[
        OWNER,
        PICTURE,
        ("z/far/root.png", "a namesake"),
        ("b/Shows.md", "![[root.png]]\n"),
        ("z/Far.md", "![[root.png]]\n"),
    ]);
    let root = tmp.path();
    let before = files(root);
    assert_eq!(shown(root, "b/Shows.md"), ["the picture"]);
    assert_eq!(shown(root, "z/Far.md"), ["a namesake"]);

    let record = delete(root, "Owner");

    assert_eq!(shown(root, "b/Shows.md"), ["the picture"]);
    assert_eq!(read(root, "z/Far.md"), "![[root.png]]\n");
    undo(root, &record).expect("undo");
    assert_eq!(files(root), before);
}

#[test]
fn undo_follows_the_references_of_a_note_edited_since() {
    let tmp = vault(&[
        OWNER,
        PICTURE,
        ("b/Shows.md", "![[a/root.png]] ![](root.png)\n"),
    ]);
    let root = tmp.path();
    let record = delete(root, "Owner");
    let edited = format!(
        "Edited.\n{}![](<../.hatchdoor-trash/a/root.png>)\n",
        read(root, "b/Shows.md")
    );
    write(root, "b/Shows.md", edited);

    let outcome = undo(root, &record).expect("undo");

    assert_eq!(outcome.quality_warnings, Vec::<String>::new());
    assert_eq!(shown(root, "b/Shows.md"), vec!["the picture"; 3]);
    assert!(!read(root, "b/Shows.md").contains("trash"));
}

#[test]
fn the_attachment_tools_keep_every_form_of_a_reference() {
    let shows = "![[a/root.png]] ![](/a/root.png) ![[root.png]]\n";
    type Tool = fn(&Path);
    let tools: [(&str, Tool, &str); 3] = [
        (
            "move",
            |root| {
                move_attachment(root, &build(root), "a/root.png", "c d/root.png").expect("move");
            },
            "![[c d/root.png]] ![](/c%20d/root.png) ![[root.png]]\n",
        ),
        (
            "rename",
            |root| {
                rename_attachment(root, &build(root), "a/root.png", "new.png").expect("rename");
            },
            "![[a/new.png]] ![](/a/new.png) ![[new.png]]\n",
        ),
        (
            "delete",
            |root| {
                delete_attachment(root, &build(root), "a/root.png").expect("delete");
            },
            "![[../.hatchdoor-trash/a/root.png]] ![](../.hatchdoor-trash/a/root.png) \
             ![[../.hatchdoor-trash/a/root.png]]\n",
        ),
    ];
    for (name, tool, expected) in tools {
        let tmp = vault(&[PICTURE, ("b/Shows.md", shows)]);
        tool(tmp.path());
        assert_eq!(read(tmp.path(), "b/Shows.md"), expected, "{name}");
        assert_eq!(
            shown(tmp.path(), "b/Shows.md"),
            vec!["the picture"; 3],
            "{name}"
        );
    }
}

#[test]
fn of_two_files_with_one_name_only_references_to_the_moved_one_change() {
    let near_other = "![[root.png]] ![[b/root.png]] ![](/b/root.png) ![](./root.png)\n";
    let tmp = vault(&[
        PICTURE,
        ("b/root.png", "the other"),
        ("b/Other.md", near_other),
        ("a/Shows.md", "![[root.png]]\n"),
    ]);
    let root = tmp.path();

    move_attachment(root, &build(root), "a/root.png", "c/deep/root.png").expect("move");

    assert_eq!(read(root, "b/Other.md"), near_other);
    assert_eq!(shown(root, "a/Shows.md"), ["the picture"]);
}

/// The moved file lands nearer the note than the one its bare name shows, so
/// the name would change hands. Wikilinks to notes are pinned the same way
/// (#626).
#[test]
fn a_bare_name_the_moved_file_would_take_over_is_pinned_to_its_own_file() {
    let tmp = vault(&[
        PICTURE,
        ("far/away/root.png", "the other"),
        ("far/Shows.md", "![[root.png]]\n"),
    ]);
    let root = tmp.path();
    assert_eq!(shown(root, "far/Shows.md"), ["the other"]);

    move_attachment(root, &build(root), "a/root.png", "far/root.png").expect("move");

    assert_eq!(shown(root, "far/Shows.md"), ["the other"]);
    assert_eq!(read(root, "far/Shows.md"), "![[away/root.png]]\n");
}

#[test]
fn a_moved_notes_own_references_still_reach_what_they_showed() {
    let tmp = vault(&[
        (
            "a/Note.md",
            "![[pic.png]] ![[b/pic.png]] ![](/b/pic.png) ![](../b/pic.png)\n",
        ),
        ("b/pic.png", "the shared one"),
        ("c/pic.png", "a namesake"),
        ("c/b/pic.png", "another namesake"),
    ]);
    let root = tmp.path();
    assert_eq!(shown(root, "a/Note.md"), ["the shared one"; 4]);

    move_note(root, "note", "c/Note.md").expect("move");

    assert_eq!(shown(root, "c/Note.md"), ["the shared one"; 4]);
    assert_eq!(
        read(root, "c/Note.md"),
        "![[../b/pic.png]] ![[/b/pic.png]] ![](/b/pic.png) ![](../b/pic.png)\n"
    );
}

#[test]
fn a_moved_note_still_shows_a_picture_that_is_in_the_trash() {
    let tmp = vault(&[OWNER, PICTURE, ("a/Second.md", "![](root.png)\n")]);
    let root = tmp.path();
    let record = delete(root, "Owner");

    move_note(root, "second", "x/y/z/Second.md").expect("move");

    assert_eq!(shown(root, "x/y/z/Second.md"), ["the picture"]);
    let outcome = undo(root, &record).expect("undo");
    assert_eq!(outcome.quality_warnings, Vec::<String>::new());
    assert_eq!(shown(root, "x/y/z/Second.md"), ["the picture"]);
    assert!(!read(root, "x/y/z/Second.md").contains("trash"));
}

/// A picture in the trash with the note it belonged to, and the note at
/// `second` still showing it: five embeds and a plain link, which is followed
/// by rules of its own.
fn picture_trashed_with_its_owner(second: &str) -> (TempDir, DeleteUndo) {
    let beside = if second.contains('/') { "" } else { "a/" };
    let shows = format!(
        "![]({beside}my%20root.png) ![](<./{beside}my root.png>) ![[my root.png|200]] \
         ![[a/my root.png]] ![](/a/my%20root.png)\n[Read]({beside}my%20root.png)\n"
    );
    let tmp = vault(&[
        ("a/Owner.md", "![[my root.png]]\n"),
        ("a/my root.png", "the picture"),
        (second, &shows),
    ]);
    let record = delete(tmp.path(), "Owner");
    assert_eq!(shown(tmp.path(), second), ["the picture"; 5]);
    (tmp, record)
}

/// A note at the top of the Vault has the trash inside its own folder, so
/// only there would the picture travel along.
const SECOND_NOTES: [&str; 2] = ["a/Second.md", "Second.md"];

#[test]
fn an_archived_note_still_shows_a_picture_that_is_in_the_trash() {
    for second in SECOND_NOTES {
        let (tmp, record) = picture_trashed_with_its_owner(second);
        let root = tmp.path();
        let index = build(root);
        let entry = index.find_by_slug("second").expect("second");
        let hash = content_hash(&read(root, second));

        let outcome = archive_note(root, &index, entry, "old/90-archive", &hash).expect("archive");

        assert_eq!(outcome.moved_assets, 0, "{second}: the picture stays");
        let archived = "old/90-archive/Second.md";
        assert_eq!(shown(root, archived), ["the picture"; 5], "{second}");
        assert!(
            read(root, archived).ends_with("\n[Read](../../.hatchdoor-trash/a/my%20root.png)\n")
        );

        let undone = undo(root, &record).expect("undo");
        assert_eq!(undone.quality_warnings, Vec::<String>::new());
        assert_eq!(shown(root, archived), ["the picture"; 5], "{second}");
        assert!(read(root, archived).ends_with("\n[Read](../../a/my%20root.png)\n"));
        assert!(!read(root, archived).contains("trash"));
    }
}

#[test]
fn deleting_a_note_that_shows_a_trashed_picture_leaves_the_picture_where_it_is() {
    for second in SECOND_NOTES {
        let (tmp, _) = picture_trashed_with_its_owner(second);
        let root = tmp.path();

        delete(root, "Second");

        let trashed = format!(".hatchdoor-trash/{second}");
        let mut expected = [
            ".hatchdoor-trash/a/Owner.md",
            ".hatchdoor-trash/a/my root.png",
            &trashed,
        ]
        .map(PathBuf::from);
        expected.sort();
        assert_eq!(files(root).into_keys().collect::<Vec<_>>(), expected);
        assert_eq!(shown(root, &trashed), ["the picture"; 5], "{second}");
    }
}

#[test]
fn a_reference_is_followed_however_markdown_spells_it() {
    let shows = "![](</a/my pic (1).png>) ![](/a/my%20pic%20(1).png#x \"t\")\n\
                 [![](/a/my%20pic%20%281%29.png)](https://example.com)\n\
                 [read][doc]\n\n[doc]: ../a/my%20pic%20(1).png 'title'\r\n\
                 ![[a/my pic (1).png#page=3|200]] | ![[a/my pic (1).png\\|200]] |\n";
    let tmp = vault(&[("a/my pic (1).png", "the picture"), ("b/Shows.md", shows)]);
    let root = tmp.path();

    move_attachment(root, &build(root), "a/my pic (1).png", "c/my pic (1).png").expect("move");

    assert_eq!(
        read(root, "b/Shows.md"),
        "![](</c/my pic (1).png>) ![](/c/my%20pic%20%281%29.png#x \"t\")\n\
         [![](/c/my%20pic%20%281%29.png)](https://example.com)\n\
         [read][doc]\n\n[doc]: ../c/my%20pic%20%281%29.png 'title'\r\n\
         ![[c/my pic (1).png#page=3|200]] | ![[c/my pic (1).png\\|200]] |\n"
    );
}

#[test]
fn what_only_looks_like_a_reference_is_left_alone() {
    let shows = "`![[a/root.png]]` https://example.com/a/root.png ![](https://a/root.png) ![](//a/root.png)\n\
                 ```\n![[a/root.png]]\n```\n![[x/root.png]] ![[a/root.png.bak]] [[a/root]]\n";
    let tmp = vault(&[PICTURE, ("b/Shows.md", shows)]);
    let root = tmp.path();

    move_attachment(root, &build(root), "a/root.png", "c/root.png").expect("move");

    assert_eq!(read(root, "b/Shows.md"), shows);
}

/// The app decodes a Markdown path, so `my%20pic.png` shows `my pic.png` even
/// beside a file whose name holds the `%20` itself.
#[test]
fn a_file_named_like_an_encoded_path_does_not_take_a_reference() {
    let vault = || {
        vault(&[
            ("a/my pic.png", "the picture"),
            ("a/my%20pic.png", "the odd one"),
            ("a/Shows.md", "![](./my%20pic.png)\n"),
        ])
    };
    let tmp = vault();
    let root = tmp.path();
    move_attachment(root, &build(root), "a/my%20pic.png", "c/odd.png").expect("move");
    assert_eq!(read(root, "a/Shows.md"), "![](./my%20pic.png)\n");

    let tmp = vault();
    let root = tmp.path();
    move_attachment(root, &build(root), "a/my pic.png", "c/my pic.png").expect("move");
    assert_eq!(read(root, "a/Shows.md"), "![](../c/my%20pic.png)\n");
}

/// Some tools keep a note per picture, named after it. A plain wikilink opens
/// that note, so it is no reference to the picture.
#[test]
fn a_link_that_opens_a_note_named_like_the_picture_is_left_alone() {
    let shows = "[[root.png]] ![[root.png]]\n";
    let tmp = vault(&[
        PICTURE,
        ("notes/root.png.md", "# About the picture\n"),
        ("b/Shows.md", shows),
    ]);
    let root = tmp.path();

    rename_attachment(root, &build(root), "a/root.png", "new.png").expect("rename");

    assert_eq!(read(root, "b/Shows.md"), "[[root.png]] ![[new.png]]\n");
}

/// The index lists no video, so only a path reaches one.
#[test]
fn a_path_from_the_vault_root_follows_a_file_the_app_does_not_display() {
    let tmp = vault(&[
        ("a/clip.mp4", "the clip"),
        ("b/Shows.md", "[[a/clip.mp4]] ![](/a/clip.mp4)\n"),
        ("a/Beside.md", "![[clip.mp4]]\n"),
    ]);
    let root = tmp.path();

    move_attachment(root, &build(root), "a/clip.mp4", "c/clip.mp4").expect("move");

    assert_eq!(
        read(root, "b/Shows.md"),
        "[[c/clip.mp4]] ![](/c/clip.mp4)\n"
    );
    assert_eq!(read(root, "a/Beside.md"), "![[../c/clip.mp4]]\n");
}

#[test]
fn a_name_a_link_cannot_carry_in_its_path_falls_back_to_the_bare_name() {
    let tmp = vault(&[PICTURE, ("b/Shows.md", "![[a/root.png]]\n")]);
    let root = tmp.path();

    move_attachment(root, &build(root), "a/root.png", "C#/root.png").expect("move");

    assert_eq!(read(root, "b/Shows.md"), "![[root.png]]\n");
}

#[test]
fn a_non_utf8_note_refuses_a_move_only_when_its_reference_would_change() {
    for (reference, refused) in [("a/root.png", true), ("root.png", false)] {
        let tmp = vault(&[PICTURE]);
        let root = tmp.path();
        write(
            root,
            "b/Old.md",
            [b"caf\xe9 ![[".as_slice(), reference.as_bytes(), b"]]\n"].concat(),
        );
        let before = files(root);

        let result = move_attachment(root, &build(root), "a/root.png", "c/root.png");

        assert_eq!(
            matches!(&result, Err(WriteError::LinkRewriteUnsupported(notes)) if notes[0].relative_path == "b/Old"),
            refused,
            "{reference}: {result:?}"
        );
        assert_eq!(files(root) == before, refused);
    }
}

/// `a/media/my pic (1).png` in each form the app shows it in, as a note in
/// `a/` or below it writes it. The ones with a `[p]` go through a definition,
/// which `shown` does not read.
const NAMED_FROM_ITS_FOLDER: [&str; 11] = [
    "![[a/media/my pic (1).png]]",
    "![[/a/media/my pic (1).png|200]]",
    "![](/a/media/my%20pic%20(1).png)",
    "![[my pic (1).png]]",
    "![](my%20pic%20(1).png)",
    "![[media/my pic (1).png#page=3]]",
    "![](<media/my pic (1).png>)",
    "![](media/my%20pic%20(1).png \"t\")",
    "![t][p]\n\n[p]: media/my%20pic%20(1).png",
    "![t][p]\n\n[p]: /a/media/my%20pic%20(1).png",
    "![t][p]\n\n[p]: my%20pic%20(1).png",
];

fn vault_naming_its_picture(form: &str) -> TempDir {
    vault(&[
        ("a/Note.md", &format!("{form}\n")),
        ("a/media/my pic (1).png", "the picture"),
    ])
}

/// What travels with a note is decided from where the file is, not from how
/// the note writes its path (#905).
#[test]
fn a_picture_travels_with_its_note_however_the_note_names_it() {
    for form in NAMED_FROM_ITS_FOLDER {
        let tmp = vault_naming_its_picture(form);
        let root = tmp.path();
        // Folders of another depth each time, so a path that was only right
        // from the first one shows.
        for (from, to) in [("a", "x/y/z"), ("x/y/z", "b")] {
            let outcome = move_note(root, "note", &format!("{to}/Note.md")).expect("move");

            assert_eq!(outcome.moved_assets, 1, "{form} to {to}");
            assert!(!root.join(from).join("media/my pic (1).png").exists());
            assert_eq!(
                read(root, &format!("{to}/media/my pic (1).png")),
                "the picture",
                "{form}"
            );
            if !form.contains("[p]") {
                assert_eq!(
                    shown(root, &format!("{to}/Note.md")),
                    ["the picture"],
                    "{form}"
                );
            }
        }
    }
}

#[test]
fn a_picture_goes_to_the_trash_and_back_with_its_note_however_the_note_names_it() {
    for form in NAMED_FROM_ITS_FOLDER {
        let tmp = vault_naming_its_picture(form);
        let root = tmp.path();
        let before = files(root);

        let record = delete(root, "Note");

        assert!(
            root.join(".hatchdoor-trash/a/media/my pic (1).png")
                .exists(),
            "{form}"
        );
        if !form.contains("[p]") {
            assert_eq!(
                shown(root, ".hatchdoor-trash/a/Note.md"),
                ["the picture"],
                "{form}"
            );
        }
        undo(root, &record).expect("undo");
        assert_eq!(files(root), before, "{form}");
    }
}

/// The case #874 made common: the bare name still works after the picture
/// moved down a folder, so the note keeps it.
#[test]
fn archiving_a_note_takes_a_picture_named_alone_from_a_subfolder() {
    let tmp = vault(&[
        ("a/Note.md", "![](pic.png)\n"),
        ("a/pic.png", "the picture"),
    ]);
    let root = tmp.path();
    move_attachment(root, &build(root), "a/pic.png", "a/media/pic.png").expect("move");
    let index = build(root);
    let entry = index.find_by_slug("note").expect("note");

    let outcome = archive_note(
        root,
        &index,
        entry,
        "90-archive",
        &content_hash("![](pic.png)\n"),
    )
    .expect("archive");

    assert_eq!(outcome.moved_assets, 1);
    assert_eq!(read(root, "90-archive/media/pic.png"), "the picture");
    assert_eq!(read(root, "90-archive/Note.md"), "![](pic.png)\n");
}

#[test]
fn a_picture_kept_outside_the_notes_folder_stays_however_the_note_names_it() {
    let tmp = vault(&[
        (
            "a/Note.md",
            "![[pic.png]] ![[shared/pic.png]] ![](/shared/pic.png) ![](<../shared/pic.png>)\n",
        ),
        ("shared/pic.png", "the shared one"),
    ]);
    let root = tmp.path();

    let outcome = move_note(root, "note", "x/y/Note.md").expect("move");

    assert_eq!(outcome.moved_assets, 0);
    assert_eq!(read(root, "shared/pic.png"), "the shared one");
    assert_eq!(shown(root, "x/y/Note.md"), ["the shared one"; 4]);
}

#[test]
fn a_bare_name_still_shows_its_own_picture_where_a_namesake_already_is() {
    let tmp = vault(&[
        ("a/Note.md", "![](media/pic.png) ![[pic.png]]\n"),
        ("a/media/pic.png", "the picture"),
        ("b/pic.png", "a namesake"),
    ]);
    let root = tmp.path();

    move_note(root, "note", "b/Note.md").expect("move");

    assert_eq!(shown(root, "b/Note.md"), ["the picture"; 2]);
    assert_eq!(read(root, "b/pic.png"), "a namesake");
}

/// The index can miss a file written a moment ago, and answers a bare name
/// with a namesake elsewhere.
#[test]
fn a_picture_the_index_has_not_seen_yet_travels_from_beside_its_note() {
    let tmp = vault(&[
        ("a/Note.md", "![[pic.png]]\n"),
        ("a/z/pic.png", "a namesake"),
    ]);
    let root = tmp.path();
    let index = build(root);
    write(root, "a/pic.png", "the picture");
    let entry = index.find_by_slug("note").expect("note");

    move_or_rename_note(
        root,
        &index,
        entry,
        "b/Note.md",
        &content_hash("![[pic.png]]\n"),
    )
    .expect("move");

    assert_eq!(read(root, "b/pic.png"), "the picture");
    assert_eq!(read(root, "a/z/pic.png"), "a namesake");
}

#[test]
fn a_video_named_from_the_vault_root_travels_with_its_note() {
    let tmp = vault(&[
        ("a/Note.md", "![](/a/clips/clip.mp4#t=10)\n"),
        ("a/clips/clip.mp4", "the clip"),
    ]);
    let root = tmp.path();

    let outcome = move_note(root, "note", "b/c/Note.md").expect("move");

    assert_eq!(outcome.moved_assets, 1);
    assert_eq!(read(root, "b/c/Note.md"), "![](/b/c/clips/clip.mp4#t=10)\n");
    assert_eq!(read(root, "b/c/clips/clip.mp4"), "the clip");
}

/// A link the app does not open is no reason to take a file from elsewhere
/// along, which for a top-level note would be any file in the Vault.
#[test]
fn a_file_stays_when_the_app_does_not_open_the_link_that_names_it() {
    for link in [
        "[See](photo.png)",
        "[See](/Trips/photo.png)",
        "[[photo.png]]",
        "[[Trips.png]]",
    ] {
        let tmp = vault(&[
            ("Top.md", &format!("{link}\n")),
            ("Trips/photo.png", "the photo"),
            ("Trips/Trips.png", "the map"),
            ("notes/Trips.png.md", "# About the map\n"),
        ]);
        let root = tmp.path();

        delete(root, "Top");

        for (file, content) in [
            ("Trips/photo.png", "the photo"),
            ("Trips/Trips.png", "the map"),
        ] {
            assert_eq!(read(root, file), content, "{link}");
        }
    }
}

#[test]
fn a_pdf_travels_for_the_links_the_app_opens_it_from() {
    for link in [
        "[[report.pdf#page=3]]",
        "[Read](media/report.pdf#page=3)",
        "[Read](<media/report.pdf>)",
        "[Read](report.pdf)",
        "[Read][r]\n\n[r]: report.pdf",
    ] {
        let tmp = vault(&[
            ("a/Note.md", &format!("{link}\n")),
            ("a/media/report.pdf", "the report"),
        ]);
        let root = tmp.path();

        move_note(root, "note", "b/c/Note.md").expect("move");

        assert_eq!(read(root, "b/c/media/report.pdf"), "the report", "{link}");
        assert_eq!(read(root, "b/c/Note.md"), format!("{link}\n"));
    }
}

/// A top-level note leaves a picture another note uses (#701), in every form
/// that would have made it travel.
#[test]
fn a_top_level_notes_picture_stays_for_every_form_another_note_names_it_in() {
    for form in NAMED_FROM_ITS_FOLDER {
        let other = format!("{form}\n");
        let tmp = vault(&[
            ("Top.md", "![[my pic (1).png]]\n"),
            ("a/Other.md", &other),
            ("a/media/my pic (1).png", "the picture"),
        ]);
        let root = tmp.path();

        let outcome = move_note(root, "top", "b/Top.md").expect("move");

        assert_eq!(outcome.moved_assets, 0, "{form}");
        assert_eq!(read(root, "a/Other.md"), other);
        assert_eq!(shown(root, "b/Top.md"), ["the picture"], "{form}");
    }

    let tmp = vault(&[("Top.md", "![[root.png]]\n"), PICTURE]);
    let root = tmp.path();
    let outcome = move_note(root, "top", "b/Top.md").expect("move");
    assert_eq!(outcome.moved_assets, 1, "nothing else uses it");
    assert_eq!(read(root, "b/a/root.png"), "the picture");
}

/// Reading more forms must not make a note that could be moved stuck in its
/// folder.
#[test]
fn a_file_that_cannot_travel_does_not_refuse_the_move_for_a_newly_read_form() {
    let outside = vault(&[("pic.png", "outside"), ("plan.pdf", "outside")]);
    for body in [
        "![t][p]\n\n[p]: ../../outside.png\n",
        "![t][p]\n\n[p]: ext/pic.png\n",
        "![](<ext/pic.png>)\n",
        "![[ext/plan.pdf#page=3]]\n",
        "![](<within/shared.png>)\n",
        "![t][p]\n\n[p]: link.png\n",
    ] {
        let tmp = vault(&[("a/Note.md", body), ("shared/shared.png", "shared")]);
        let root = tmp.path();
        for (target, link) in [
            (outside.path(), "a/ext"),
            (Path::new("../shared"), "a/within"),
            (Path::new("../shared/shared.png"), "a/link.png"),
        ] {
            std::os::unix::fs::symlink(target, root.join(link)).expect("link");
        }

        let outcome = move_note(root, "note", "b/Note.md").expect(body);

        assert_eq!(outcome.moved_assets, 0, "{body}");
        assert_eq!(read(outside.path(), "pic.png"), "outside");
        assert_eq!(read(root, "shared/shared.png"), "shared");
    }
}

/// A picture that goes to the trash with its note, and back, in a note of
/// another folder that names it in each form of #905.
#[test]
fn undo_restores_every_form_in_another_note() {
    let shows = "![[a/my pic (1).png]] ![](/a/my%20pic%20(1).png) ![](<../../a/my pic (1).png>) \
                 ![[../../a/my pic (1).png#page=3]] ![](../../a/my%20pic%20(1).png)\n";
    let tmp = vault(&[
        ("a/Owner.md", "![[my pic (1).png]]\n"),
        ("a/my pic (1).png", "the picture"),
        ("j/k/Shows.md", shows),
    ]);
    let root = tmp.path();
    let before = files(root);

    let record = delete(root, "Owner");

    assert_eq!(shown(root, "j/k/Shows.md"), ["the picture"; 5]);
    assert_ne!(read(root, "j/k/Shows.md"), shows);
    undo(root, &record).expect("undo");
    assert_eq!(files(root), before);
}

/// Every form of #905 in a note of another folder, through each attachment
/// tool in turn on one Vault, so each tool also reads what the last one wrote.
#[test]
fn one_file_can_be_moved_renamed_and_deleted_in_turn_without_losing_a_reference() {
    let shows = "![[a/my pic (1).png]] ![](/a/my%20pic%20(1).png) ![](<../../a/my pic (1).png>) \
                 ![[../../a/my pic (1).png#page=3]] ![](../../a/my%20pic%20(1).png) \
                 ![[my pic (1).png]]\n";
    let tmp = vault(&[("a/my pic (1).png", "the picture"), ("j/k/Shows.md", shows)]);
    let root = tmp.path();
    let expect_shown = |step: &str| {
        assert_eq!(shown(root, "j/k/Shows.md"), ["the picture"; 6], "{step}");
        assert!(
            read(root, "j/k/Shows.md").contains("#page=3]]"),
            "{step} keeps the page"
        );
    };
    expect_shown("before");
    move_attachment(root, &build(root), "a/my pic (1).png", "c/d/my pic (1).png").expect("move");
    expect_shown("move");
    rename_attachment(root, &build(root), "c/d/my pic (1).png", "new (2) pic.png").expect("rename");
    expect_shown("rename");
    move_note(root, "shows", "s/Shows.md").expect("move the note up");
    move_note(root, "shows", "j/k/Shows.md").expect("move the note down");
    expect_shown("two note moves");
    delete_attachment(root, &build(root), "c/d/new (2) pic.png").expect("delete");
    expect_shown("delete");
}

/// #970: a definition counts wherever its line sits, and in code it is text.
#[test]
fn a_definition_in_a_quote_a_callout_or_a_list_item_is_followed() {
    let shows = "> [x][a]\n>\n> [a]: pic.png \"t\"\n\n- [b]: pic.png\n- item\n\n  [c]: <pic.png>\n\
                 \t[d]: pic.png\n1. > [!note] y\n   >\n   >   [e]: pic.png\r\n\n\
                 > ```\n> [f]: pic.png\n> ![[pic.png]] ![](pic.png)\n> ```\n\n\
                 - x\n\n      [g]: pic.png\n\ntext\n\n    [h]: pic.png\n\t![](pic.png)\n";
    let tmp = vault(&[("q/pic.png", "the picture"), ("q/Quote.md", shows)]);
    let root = tmp.path();

    move_note(root, "quote", "r/s/Quote.md").expect("move the note");
    assert_eq!(read(root, "r/s/pic.png"), "the picture", "it travels");
    assert_eq!(read(root, "r/s/Quote.md"), shows);

    move_attachment(root, &build(root), "r/s/pic.png", "q2/renamed.png").expect("move");
    let (prose, code) = shows.split_at(shows.find("> ```").expect("code"));
    let followed = format!("{}{code}", prose.replace("pic.png", "renamed.png"));
    assert_eq!(read(root, "r/s/Quote.md"), followed, "a name stays a name");

    write(root, "r/Path.md", "> [a]: ../q2/renamed.png\n");
    move_attachment(root, &build(root), "q2/renamed.png", "q3/pic.png").expect("move");
    assert_eq!(read(root, "r/Path.md"), "> [a]: ../q3/pic.png\n");
}

/// #970: `C#` in a path ends it for a reader of wikilinks, as each other
/// character here does.
#[test]
fn a_file_no_wikilink_can_reach_is_named_by_a_markdown_link() {
    for (folder, encoded) in [
        ("C#", "C%23"),
        ("why?", "why%3F"),
        ("a|b", "a%7Cb"),
        ("[old]", "%5Bold%5D"),
    ] {
        let shows = "![[pic.png]] ![[pic.png|200]] [[doc.pdf#page=3]] ![[doc.pdf#page=3|the plan]] \
                     [[b.canvas]] ![[b.canvas]]\n\n| ![[pic.png\\|a_b]] |\n";
        let owner = format!("{folder}/Owner.md");
        let second = format!("{folder}/Second.md");
        let tmp = vault(&[
            (&owner, "![[pic.png]] [[doc.pdf]] [[b.canvas]]\n"),
            (&second, shows),
            (&format!("{folder}/pic.png"), "the picture"),
            (&format!("{folder}/doc.pdf"), "the document"),
            (&format!("{folder}/b.canvas"), "{}"),
        ]);
        let root = tmp.path();
        let before = files(root);
        let named = |up: &str, trash: &str| {
            let to = |file: &str| format!("{up}{trash}{encoded}/{file}");
            format!(
                "![pic\\.png]({pic}) ![200]({pic}) [doc\\.pdf\\#page=3]({doc}#page=3) \
                 ![the plan]({doc}#page=3) [b\\.canvas]({canvas}) ![b\\.canvas]({canvas})\n\n\
                 | ![a\\_b]({pic}) |\n",
                pic = to("pic.png"),
                doc = to("doc.pdf"),
                canvas = to("b.canvas"),
            )
        };

        let record = delete(root, "Owner");
        assert_eq!(read(root, &second), named("../", ".hatchdoor-trash/"));
        undo(root, &record).expect("undo");
        assert_eq!(files(root), before, "{folder}: every byte is back");

        let record = delete(root, "Owner");
        move_note(root, "second", "x/y/Second.md").expect("move");
        assert_eq!(
            read(root, "x/y/Second.md"),
            named("../../", ".hatchdoor-trash/")
        );
        undo(root, &record).expect("undo");
        assert_eq!(read(root, "x/y/Second.md"), named("../../", ""));
    }
}

/// #997: right behind a bracket, a link whose text the note defines as a label
/// would read as a reference to that label.
#[test]
fn a_file_link_behind_a_bracket_is_written_apart_from_it() {
    let tmp = vault(&[
        ("doc.pdf", "the document"),
        (
            "Shows.md",
            "[1][[doc.pdf|x]] [2][[doc.pdf|y]] [[1](Shows.md)] [[doc.pdf|z]][[doc.pdf|x]]\n\n[x]: https://example.com\n",
        ),
    ]);
    let root = tmp.path();

    move_attachment(root, &build(root), "doc.pdf", "C# doc.pdf").expect("move");

    assert_eq!(
        read(root, "Shows.md"),
        "[1] [x](C%23%20doc.pdf) [2][y](C%23%20doc.pdf) [[1](Shows.md)] [z](C%23%20doc.pdf)[x](C%23%20doc.pdf)\n\n[x]: https://example.com\n"
    );
}

/// White space at either end of a wikilink's path is dropped, and a colon can
/// make a Markdown path look like an address.
#[test]
fn a_path_that_would_read_as_something_else_is_written_so_that_it_does_not() {
    let tmp = vault(&[
        (" in/one.png", "one"),
        ("in/two.png", "two"),
        ("z/one.png", "a namesake"),
        ("Shows.md", "![[one.png]] ![](in/two.png)\n"),
    ]);
    let root = tmp.path();

    move_attachment(root, &build(root), "in/two.png", "Re: x/two.png").expect("move");
    move_attachment(root, &build(root), "z/one.png", "one.png").expect("move");

    assert_eq!(
        read(root, "Shows.md"),
        "![[/ in/one.png]] ![](Re%3A%20x/two.png)\n"
    );
}

/// #982: a property is YAML, which a bare Markdown link breaks, so there only a
/// whole quoted value can become one.
#[test]
fn a_property_naming_a_file_no_wikilink_can_reach_still_reads_as_yaml() {
    let tmp = vault(&[
        (
            "Shows.md",
            "---\ntags: [kept]\ncover: \"[[pic_1.png]]\"\nshown: '![[pic_1.png|it''s]]'\n\
             bare: [[pic_1.png]]\n---\n![[pic_1.png]]\n",
        ),
        ("a/pic_1.png", "the picture"),
    ]);
    let root = tmp.path();

    move_attachment(root, &build(root), "a/pic_1.png", "C#/it's #1.png").expect("move");

    let content = read(root, "Shows.md");
    let metadata = crate::cache::parse::parse_frontmatter_metadata(&content).expect("YAML");
    assert_eq!(metadata.tags, ["kept"]);
    assert_eq!(
        metadata.properties["cover"],
        "[pic_1.png](C%23/it%27s%20%231.png)"
    );
    assert_eq!(
        metadata.properties["shown"],
        "![it's](C%23/it%27s%20%231.png)"
    );
    assert_eq!(
        metadata.properties["bare"],
        serde_json::json!([["pic_1.png"]])
    );
    assert!(content.ends_with("---\n![pic\\_1\\.png](C%23/it's%20%231.png)\n"));
}

/// Each form that names a file on another line than the one its link opens on
/// (#1004).
const WRAPPED: [&str; 6] = [
    "![p][d]\n\n[d]:\npic.png\n",
    "![p](\npic.png)\n",
    "![p](\r\n  pic.png \"t\"\r\n) end\r\n",
    "> ![p\n> q](\n> <pic.png>)\n>\n> [d]:\n>   pic.png 'ti\n> tle'\n",
    "- ![p][d] ` lone\n  ![q](\n  pic.png#x)\n\n  [d]:\n  pic.png\n",
    "[r]:\npic.png\n[s]:\npic.png\nand ![p][r]\n",
];

#[test]
fn a_file_named_on_the_line_after_its_link_opens_is_followed() {
    let names: Vec<String> = (0..WRAPPED.len()).map(|n| format!("b/{n}.md")).collect();
    let mut notes = vec![("b/pic.png", "the picture")];
    notes.extend(names.iter().map(String::as_str).zip(WRAPPED));
    let tmp = vault(&notes);
    let root = tmp.path();
    let expect = |path: &str| {
        for (name, content) in names.iter().zip(WRAPPED) {
            assert_eq!(read(root, name), content.replace("pic.png", path));
        }
    };

    let renamed = rename_attachment(root, &build(root), "b/pic.png", "photo.png").expect("rename");
    assert_eq!(renamed.rewritten_notes, WRAPPED.len());
    expect("photo.png");

    write(root, "a/photo.png", "a namesake");
    let moved = move_attachment(root, &build(root), "b/photo.png", "c/d/photo.png").expect("move");
    assert_eq!(moved.rewritten_notes, WRAPPED.len());
    expect("../c/d/photo.png");

    let deleted = delete_attachment(root, &build(root), "c/d/photo.png").expect("delete");
    assert_eq!(deleted.rewritten_notes, WRAPPED.len());
    expect("../.hatchdoor-trash/c/d/photo.png");
}

#[test]
fn a_file_named_on_the_line_after_its_link_opens_travels_with_its_note() {
    for content in WRAPPED {
        let tmp = vault(&[("b/pic.png", "the picture"), ("b/Note.md", content)]);
        let root = tmp.path();

        let outcome = move_note(root, "note", "c/Note.md").expect("move");

        assert_eq!(outcome.moved_assets, 1, "{content:?}");
        assert_eq!(read(root, "c/pic.png"), "the picture");
        assert_eq!(read(root, "c/Note.md"), content);
    }
}

/// #1004: code can run over a line end, and what stands in it stays as written.
#[test]
fn a_file_named_in_code_over_two_lines_is_left_alone() {
    let shows = "A `code\n![](pic.png) ![[pic.png]]` ![](pic.png)\n\n\
                 A ` lone ![[pic.png]]\n\n| ` | ![](pic.png) |\n|---|---|\n| ` | ![[pic.png]] |\n";
    let definition = "A `code\n[d]: pic.png\nand` more\n";
    let tmp = vault(&[
        ("pic.png", "the picture"),
        ("Note.md", shows),
        ("Definition.md", definition),
    ]);
    let root = tmp.path();

    rename_attachment(root, &build(root), "pic.png", "photo.png").expect("rename");

    let (code, rest) = shows.split_at(shows.find("` ![](").expect("code"));
    assert_eq!(
        read(root, "Note.md"),
        format!("{code}{}", rest.replace("pic.png", "photo.png"))
    );
    assert_eq!(read(root, "Definition.md"), definition);
}
