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
fn vault(files: &[(&str, &str)]) -> TempDir {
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

/// The app opens a Markdown link to a file, and a picture named through a
/// definition, from the note's folder and nowhere else, so a name that still
/// finds the file elsewhere in the Vault does not do.
#[test]
fn a_markdown_link_read_from_the_notes_folder_goes_on_working_from_there() {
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
        "[Read](../c/doc.pdf) [`a`](../c/doc.pdf#page=2) [![](doc.pdf)](../c/doc.pdf) ![x][p]\n\n\
         [p]: ../c/doc.pdf\n"
    );
    assert_eq!(read(root, "b/Named.md"), "[Read](doc.pdf)\n");

    let tmp = vault(&files);
    let root = tmp.path();
    move_note(root, "top", "x/y/Top.md").expect("move");
    assert_eq!(
        read(root, "x/y/Top.md"),
        "[Read](../../a/doc.pdf) ![](a/doc.pdf)\n"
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
