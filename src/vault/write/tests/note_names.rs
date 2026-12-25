//! Links to a note whose name or folder a wikilink cannot carry (#982).

use super::*;

/// Moves the note at `from` to `to` (both with `.md`) as a rename or a move
/// does.
fn relocate(root: &Path, from: &str, to: &str) {
    let index = build(root);
    let entry = index
        .ordered_entries()
        .into_iter()
        .find(|entry| format!("{}.md", entry.relative_path) == from)
        .expect("the note to move");
    let hash = content_hash(&read(root, from));
    move_or_rename_note(root, &index, &entry, to, &hash).expect("move");
}

fn vault(notes: &[(&str, &str)]) -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    for (path, content) in notes {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().expect("folder")).expect("folder");
        fs::write(path, content).expect("note");
    }
    dir
}

/// The paths, without `.md`, of the notes the note at `path` links to.
fn linked_from(root: &Path, path: &str) -> Vec<String> {
    let index = build(root);
    let source = index
        .ordered_entries()
        .into_iter()
        .find(|entry| format!("{}.md", entry.relative_path) == path)
        .expect("the linking note");
    index
        .note_links(&source.slug)
        .expect("links")
        .outgoing
        .iter()
        .map(|note| note.relative_path.clone())
        .collect()
}

#[test]
fn a_link_follows_a_note_to_a_name_no_wikilink_can_carry() {
    for (name, encoded, text) in [
        ("C# tips", "C%23%20tips", "C\\# tips"),
        ("a^b", "a^b", "a\\^b"),
        ("^b", "^b", "\\^b"),
        ("a|b", "a%7Cb", "a\\|b"),
        ("a [b", "a%20%5Bb", "a \\[b"),
        ("a] b", "a%5D%20b", "a\\] b"),
    ] {
        let tmp = vault(&[
            ("nn/Named.md", "# Part one\n"),
            (
                "nn/Ref.md",
                "[[Named]] [[nn/Named|the *text*]] [[Named#Part one]] [[Named^id]]\n\n\
                 | [[Named#Part one\\|cell]] |\n",
            ),
        ]);
        let root = tmp.path();

        relocate(root, "nn/Named.md", &format!("nn/{name}.md"));

        assert_eq!(
            read(root, "nn/Ref.md"),
            format!(
                "[{text}]({encoded}.md) [the \\*text\\*](nn/{encoded}.md) \
                 [{text}]({encoded}.md#Part%20one) [{text}]({encoded}.md#^id)\n\n\
                 | [cell]({encoded}.md#Part%20one) |\n"
            )
        );
        assert_eq!(linked_from(root, "nn/Ref.md"), [format!("nn/{name}")]);

        // A link that became a Markdown one still follows the next rename.
        relocate(root, &format!("nn/{name}.md"), "nn/Plain.md");
        assert_eq!(linked_from(root, "nn/Ref.md"), ["nn/Plain"], "{name}");
    }
}

#[test]
fn a_link_follows_a_note_into_a_folder_no_wikilink_can_carry() {
    let tmp = vault(&[
        ("nn/Named.md", "[[/nn/Named]] [[#Own]]\n"),
        (
            "Ref.md",
            "[[Named]] [[nn/Named]] [[/nn/Named|it]] [n](nn/Named.md)\n",
        ),
    ]);
    let root = tmp.path();

    relocate(root, "nn/Named.md", "C#/x/Named.md");

    assert_eq!(
        read(root, "Ref.md"),
        "[[Named]] [Named](C%23/x/Named.md) [it](/C%23/x/Named.md) [n](C%23/x/Named.md)\n",
        "a name a wikilink can carry keeps its wikilink"
    );
    assert_eq!(
        read(root, "C#/x/Named.md"),
        "[Named](/C%23/x/Named.md) [[#Own]]\n",
        "the note's link to itself"
    );
    assert_eq!(linked_from(root, "Ref.md"), ["C#/x/Named"]);
}

/// A new note name can take over a link to another note, which then has to be
/// pinned to that note's path (#626), whatever the path holds.
#[test]
fn a_link_pinned_to_another_note_reaches_it_in_a_folder_no_wikilink_can_carry() {
    let tmp = vault(&[
        ("C#/Plan.md", "the plan\n"),
        ("a/Other.md", "other\n"),
        ("a/Ref.md", "[[Plan|p]] and [[plan]]\n"),
    ]);
    let root = tmp.path();

    relocate(root, "a/Other.md", "a/Plan.md");

    assert_eq!(linked_from(root, "a/Ref.md"), ["C#/Plan"]);
    assert_eq!(
        read(root, "a/Ref.md"),
        "[p](../C%23/Plan.md) and [Plan](../C%23/Plan.md)\n"
    );
}

/// A Markdown link cannot draw a note, so an embed goes by the note's slug.
#[test]
fn an_embed_stays_one_when_no_wikilink_can_carry_the_name() {
    let tmp = vault(&[
        ("Named.md", "# Part\n"),
        ("Ref.md", "![[Named]] ![[Named#Part|x]]\n"),
    ]);
    let root = tmp.path();
    relocate(root, "Named.md", "C# tips.md");
    assert_eq!(read(root, "Ref.md"), "![[c-tips]] ![[c-tips#Part|x]]\n");
    let index = build(root);
    let reached = index.resolve_wikilink("c-tips").expect("the note");
    assert_eq!(reached.relative_path, "C# tips");

    relocate(root, "C# tips.md", "Plain.md");
    assert_eq!(read(root, "Ref.md"), "![[Plain]] ![[Plain#Part|x]]\n");

    // Another note of the same slug: its folder tells them apart, and with
    // nothing left to tell them apart a link is better than another note.
    let tmp = vault(&[
        ("C++ tips.md", "x\n"),
        ("b/Named.md", "x\n"),
        ("Ref.md", "![[Named]]\n"),
    ]);
    let root = tmp.path();
    relocate(root, "b/Named.md", "b/C# tips.md");
    assert_eq!(read(root, "Ref.md"), "![[b/c-tips]]\n");
    relocate(root, "b/C# tips.md", "C# tips.md");
    assert_eq!(read(root, "Ref.md"), "[C\\# tips](C%23%20tips.md)\n");
}

/// A property is YAML, which a bare Markdown link breaks.
#[test]
fn a_link_in_a_property_still_reads_as_yaml() {
    let tmp = vault(&[
        ("Named.md", "x\n"),
        (
            "Ref.md",
            "---\nup: \"[[Named]]\"\nboth: ['[[Named#P|it''s]]', \"[[Named|a [b]\"]\n\
             text: see [[Named]] now\nlist:\n  - [[Named]]\n---\n",
        ),
    ]);
    let root = tmp.path();

    relocate(root, "Named.md", "\"C#\" [it's].md");

    let content = read(root, "Ref.md");
    let metadata = crate::cache::parse::parse_frontmatter_metadata(&content).expect("YAML");
    assert_eq!(
        metadata.properties["up"],
        "[C# its](%22C%23%22%20%5Bit%27s%5D.md)"
    );
    assert_eq!(metadata.properties["text"], "see [[c-its]] now");
    assert_eq!(
        metadata.properties["list"],
        serde_json::json!([[["c-its"]]])
    );
    assert_eq!(linked_from(root, "Ref.md"), ["\"C#\" [it's]"]);
}
