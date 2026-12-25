//! Links to a note whose name or folder a wikilink cannot carry (#982).

use super::asset_links::vault;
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
        "[\"C#\" it's](%22C%23%22%20%5Bit%27s%5D.md)"
    );
    assert_eq!(metadata.properties["text"], "see [[c-its]] now");
    assert_eq!(
        metadata.properties["list"],
        serde_json::json!([[["c-its"]]])
    );
    assert_eq!(linked_from(root, "Ref.md"), ["\"C#\" [it's]"]);
}

/// Every form a property can hold survives the renames that follow, and a name
/// with a quote in it.
#[test]
fn a_property_reads_as_yaml_after_every_rename() {
    let tmp = vault(&[
        ("Named.md", "x\n"),
        ("a/pic.png", "x"),
        (
            "Ref.md",
            "---\ntags: [kept]\nsingle: '[[Named]]'\ndouble: \"[[Named#The \\\"big\\\" one]]\"\n\
             inside: say \"[[Named]]\" now\ncover: '[[a/pic.png]]'\n---\n",
        ),
    ]);
    let root = tmp.path();
    let properties = |path: &str| {
        crate::cache::parse::parse_frontmatter_metadata(&read(root, path))
            .expect("YAML")
            .properties
    };

    relocate(root, "Named.md", "Issue #1.md");
    let now = properties("Ref.md");
    assert_eq!(now["single"], "[Issue #1](Issue%20%231.md)");
    assert_eq!(
        now["double"],
        "[Issue #1](Issue%20%231.md#The%20%22big%22%20one)"
    );
    assert_eq!(now["inside"], "say \"[[issue-1]]\" now");

    relocate(root, "Issue #1.md", "x/it's \"2\".md");
    move_attachment(root, &build(root), "a/pic.png", "it's/pic.png").expect("move");
    relocate(root, "Ref.md", "y/Ref.md");
    let now = properties("y/Ref.md");
    assert_eq!(now["single"], "[Issue #1](it%27s%20%222%22.md)");
    assert_eq!(now["cover"], "[a/pic.png](it%27s/pic.png)");
    move_attachment(root, &build(root), "y/it's/pic.png", "y/it's/2.png").expect("move");
    assert_eq!(properties("y/Ref.md")["cover"], "[a/pic.png](it%27s/2.png)");
    assert_eq!(linked_from(root, "y/Ref.md"), ["x/it's \"2\""]);
}

/// The link counts from both sides, and archiving moves a note as a rename does.
#[test]
fn an_archived_note_keeps_its_backlink_in_a_folder_no_wikilink_can_carry() {
    let tmp = vault(&[("a/Named.md", "x\n"), ("Ref.md", "[[a/Named|n]]\n")]);
    let root = tmp.path();
    let index = build(root);
    let entry = index.find_by_slug("named").expect("note");
    archive_note(root, &index, entry, "Old #1/", &content_hash("x\n")).expect("archive");

    assert_eq!(read(root, "Ref.md"), "[n](Old%20%231/Named.md)\n");
    let index = build(root);
    let backlinks = &index.note_links("named").expect("links").backlinks;
    assert_eq!(backlinks.len(), 1);
    assert_eq!(backlinks[0].relative_path, "Ref");
}

/// Whether a link's own quotes close the value it stands in cannot always be
/// told from its line, so there it only takes what every value can hold.
#[test]
fn a_link_inside_a_longer_property_leaves_the_block_readable() {
    let content = "---\ntags: [kept]\nsingle: 'see [[Named]] now'\n\
                   double: \"[[Named]], [[a/pic.png]]\"\n\
                   nested: 'Blocked by: \"[[Named]]\", then more'\nplain: see [[Named]] now\n\
                   escaped: \"[[Named#Caf\\u00e9|Caf\\xE9]]\"\n\"[[Named]]\": key\n---\n";
    for (name, slug) in [
        ("it's \"x\"", "its-x"),
        ("it's #1", "its-1"),
        ("Re: trip", "re-trip"),
    ] {
        let tmp = vault(&[("Named.md", "x\n"), ("a/pic.png", "x"), ("Ref.md", content)]);
        let root = tmp.path();
        relocate(root, "Named.md", &format!("{name}.md"));
        move_attachment(root, &build(root), "a/pic.png", &format!("{name}/pic.png")).expect("move");
        let read = read(root, "Ref.md");
        let now = crate::cache::parse::parse_frontmatter_metadata(&read).expect(&read);
        assert_eq!(now.tags, ["kept"]);
        assert_eq!(now.properties["single"], format!("see [[{slug}]] now"));
        assert_eq!(
            now.properties["nested"],
            format!("Blocked by: \"[[{slug}]]\", then more")
        );
        assert_eq!(now.properties["plain"], format!("see [[{slug}]] now"));
        assert_eq!(linked_from(root, "Ref.md"), [name]);
        let escaped = now.properties["escaped"].as_str().expect("text");
        assert!(escaped.contains("Café") && escaped.contains("Caf\u{e9}"));
    }

    // Two notes with the slug: the link stays as it is rather than break.
    let tmp = vault(&[
        ("It's.md", "x\n"),
        ("Named.md", "x\n"),
        ("Ref.md", "---\nup: '[[Named]]'\nin: 'see [[Named]]'\n---\n"),
    ]);
    let root = tmp.path();
    relocate(root, "Named.md", "it's.md");
    crate::cache::parse::parse_frontmatter_metadata(&read(root, "Ref.md")).expect("YAML");
}
