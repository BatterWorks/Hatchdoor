use super::*;
use std::fs;
use tempfile::tempdir;

#[test]
fn normalize_title_trims_and_lowercases() {
    assert_eq!(normalize_title("  My NOTE  "), "my note");
}

#[test]
fn strip_md_extension_only_removes_suffix() {
    assert_eq!(strip_md_extension("Note.md"), "Note");
    assert_eq!(strip_md_extension("Note.markdown"), "Note.markdown");
}

#[test]
fn slugify_reduces_symbols_to_clean_slug() {
    assert_eq!(slugify("  My Great_Note!!  "), "my-great-note");
}

#[test]
fn slugify_folds_accents_to_their_base_letter() {
    // #306: the accent used to be discarded, so correcting the spelling of a
    // title moved the note's address.
    assert_eq!(
        slugify("Olives & More - Gerard Veá Arbequina olive oil"),
        "olives-more-gerard-vea-arbequina-olive-oil"
    );
    assert_eq!(slugify("Café"), "cafe");
}

#[test]
fn slugify_reads_a_combining_accent_as_the_letter_it_sits_on() {
    // Same word, spelled precomposed and decomposed. Both address one note.
    assert_eq!(slugify("Cafe\u{301}"), slugify("Caf\u{e9}"));
}

#[test]
fn slugify_spells_european_letters_the_way_their_languages_do() {
    assert_eq!(slugify("Straße"), "strasse");
    assert_eq!(slugify("Æon"), "aeon");
    assert_eq!(slugify("œuf"), "oeuf");
    assert_eq!(slugify("Łódź"), "lodz");
    assert_eq!(slugify("Þing"), "thing");
    assert_eq!(slugify("Søren"), "soren");
}

#[test]
fn slugify_keeps_other_scripts_rather_than_romanising_them() {
    assert_eq!(slugify("資料 Обзор"), "資料-обзор");
    assert_eq!(slugify("हिन्दी"), "हिन्दी");
}

#[test]
fn slugify_still_empties_a_name_with_no_letters_in_it() {
    // The `untitled` fallback lives in the indexer and this is what reaches it.
    assert_eq!(slugify("!!! ??? ---"), "");
}

#[test]
fn normalize_link_target_strips_md_and_normalizes_separators() {
    assert_eq!(
        normalize_link_target(r"Folder\My Note.md"),
        "Folder/My Note"
    );
}

#[test]
fn build_indexes_markdown_files_only() {
    let dir = tempdir().expect("temp dir");
    fs::write(dir.path().join("Home.md"), "# Home").expect("write note");
    fs::write(dir.path().join("readme.txt"), "ignore").expect("write text");
    fs::create_dir_all(dir.path().join(".hatchdoor-trash")).expect("create trash");
    fs::write(dir.path().join(".hatchdoor-trash/Deleted.md"), "# Deleted").expect("write trash");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    assert_eq!(vault.total_notes(), 1);
    assert!(vault.resolve_wikilink("Home").is_some());
    let found = vault.find_by_slug("home").expect("home by slug");
    assert_eq!(found.relative_path, "Home");
}

#[test]
fn resolve_wikilink_supports_title_slug_and_md_suffix() {
    let dir = tempdir().expect("temp dir");
    fs::write(dir.path().join("Second Note.md"), "content").expect("write note");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    assert!(vault.resolve_wikilink("Second Note").is_some());
    assert!(vault.resolve_wikilink("second-note").is_some());
    assert!(vault.resolve_wikilink("Second Note.md").is_some());
}

#[test]
fn resolve_wikilink_strips_heading_and_block_anchors() {
    let dir = tempdir().expect("temp dir");
    fs::write(dir.path().join("My Quotes.md"), "content").expect("write note");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    let result = vault
        .resolve_wikilink("My Quotes#Marcus Aurelius")
        .expect("heading anchor should resolve to note");
    assert_eq!(result.slug, "my-quotes");

    let result = vault
        .resolve_wikilink("My Quotes^block-id")
        .expect("block anchor should resolve to note");
    assert_eq!(result.slug, "my-quotes");
}

#[test]
fn duplicate_titles_get_unique_slugs() {
    let dir = tempdir().expect("temp dir");
    fs::create_dir(dir.path().join("a")).expect("create dir a");
    fs::create_dir(dir.path().join("b")).expect("create dir b");
    fs::write(dir.path().join("a").join("Note.md"), "first").expect("write first");
    fs::write(dir.path().join("b").join("Note.md"), "second").expect("write second");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    assert!(vault.find_by_slug("note").is_some());
    assert!(vault.find_by_slug("note-2").is_some());
}

#[test]
fn resolve_wikilink_duplicate_title_uses_deterministic_first_path() {
    let dir = tempdir().expect("temp dir");
    fs::create_dir(dir.path().join("b")).expect("create dir b");
    fs::create_dir(dir.path().join("a")).expect("create dir a");
    fs::write(dir.path().join("b").join("Note.md"), "b").expect("write b");
    fs::write(dir.path().join("a").join("Note.md"), "a").expect("write a");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    let resolved = vault.resolve_wikilink("Note").expect("note exists");
    assert_eq!(resolved.path, dir.path().join("a").join("Note.md"));
}

#[test]
fn resolve_wikilink_supports_folder_qualified_targets() {
    let dir = tempdir().expect("temp dir");
    fs::create_dir(dir.path().join("folder")).expect("create folder");
    fs::write(dir.path().join("folder").join("Doc.md"), "content").expect("write doc");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    let resolved = vault
        .resolve_wikilink("folder/Doc")
        .expect("folder-qualified match");
    assert_eq!(resolved.path, dir.path().join("folder").join("Doc.md"));
}

#[test]
fn explorer_tree_preserves_folder_structure() {
    let dir = tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("projects/rust")).expect("create nested folders");
    fs::write(dir.path().join("Home.md"), "home").expect("write home");
    fs::write(dir.path().join("projects").join("Plan.md"), "plan").expect("write plan");
    fs::write(dir.path().join("projects/rust").join("Notes.md"), "notes").expect("write notes");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    let tree = vault.explorer_tree();

    assert_eq!(tree.name, "Vault");
    assert_eq!(tree.notes.len(), 1);
    assert_eq!(tree.notes[0].title, "Home");
    assert_eq!(tree.folders.len(), 1);
    assert_eq!(tree.folders[0].name, "projects");
    assert_eq!(tree.folders[0].notes[0].title, "Plan");
    assert_eq!(tree.folders[0].folders[0].name, "rust");
    assert_eq!(tree.folders[0].folders[0].notes[0].title, "Notes");
}

#[test]
fn read_note_by_slug_reads_existing_and_handles_missing() {
    let dir = tempdir().expect("temp dir");
    fs::write(dir.path().join("Home.md"), "hello").expect("write note");
    let vault = VaultIndex::build(dir.path()).expect("build vault");

    let note = vault
        .read_note_by_slug("home")
        .expect("read success")
        .expect("note exists");
    assert_eq!(note.title, "Home");
    assert_eq!(note.relative_path, "Home");
    assert_eq!(note.content, "hello");

    let missing = vault.read_note_by_slug("missing").expect("read success");
    assert!(missing.is_none());
}

#[test]
fn search_finds_title_and_path_matches() {
    let dir = tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("Projects")).expect("create dir");
    fs::write(dir.path().join("Projects").join("Plan.md"), "alpha").expect("write plan");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    let by_title = vault.search("plan", false, 10);
    assert_eq!(by_title.len(), 1);
    assert_eq!(by_title[0].match_kind, "title");

    let by_path = vault.search("projects", false, 10);
    assert_eq!(by_path.len(), 1);
    assert_eq!(by_path[0].match_kind, "path");
}

#[test]
fn search_content_extension_returns_snippet() {
    let dir = tempdir().expect("temp dir");
    fs::write(
        dir.path().join("Home.md"),
        "Line 1\nSecret token here\nLine 3",
    )
    .expect("write note");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    let hits = vault.search("token", true, 10);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].match_kind, "content");
    assert_eq!(hits[0].snippet.as_deref(), Some("Secret token here"));
}

#[test]
fn search_returns_empty_for_blank_query_and_zero_limit() {
    let dir = tempdir().expect("temp dir");
    fs::write(dir.path().join("Home.md"), "secret token").expect("write note");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    assert!(vault.search("   ", true, 10).is_empty());
    assert!(vault.search("token", true, 0).is_empty());
}

#[test]
fn search_content_snippet_truncates_long_lines() {
    let dir = tempdir().expect("temp dir");
    let long_line = format!("{} token", "A".repeat(220));
    fs::write(dir.path().join("Home.md"), long_line).expect("write note");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    let hits = vault.search("token", true, 10);
    assert_eq!(hits.len(), 1);
    let snippet = hits[0].snippet.clone().expect("snippet");
    assert!(snippet.ends_with("..."));
    assert_eq!(snippet.chars().count(), 180);
}

#[test]
fn explorer_tree_keeps_notes_with_case_only_path_differences() {
    let dir = tempdir().expect("temp dir");
    fs::write(dir.path().join("Foo.md"), "upper").expect("write upper");
    fs::write(dir.path().join("foo.md"), "lower").expect("write lower");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    let tree = vault.explorer_tree();

    assert_eq!(tree.notes.len(), 2);
    assert_eq!(tree.notes[0].title, "Foo");
    assert_eq!(tree.notes[1].title, "foo");
}

#[test]
fn note_links_returns_outgoing_and_backlinks() {
    let dir = tempdir().expect("temp dir");
    fs::write(
        dir.path().join("Home.md"),
        "[[Plan]]\n[[Docs/Guide]]\n![[Image.png]]",
    )
    .expect("write home");
    fs::write(dir.path().join("Plan.md"), "[[Home]]").expect("write plan");
    fs::create_dir_all(dir.path().join("Docs")).expect("create docs dir");
    fs::write(dir.path().join("Docs/Guide.md"), "Guide body").expect("write guide");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    let home_links = vault.note_links("home").expect("home links");

    assert_eq!(home_links.outgoing.len(), 2);
    assert_eq!(home_links.outgoing[0].slug, "guide");
    assert_eq!(home_links.outgoing[1].slug, "plan");
    assert_eq!(home_links.backlinks.len(), 1);
    assert_eq!(home_links.backlinks[0].slug, "plan");

    let guide_links = vault.note_links("guide").expect("guide links");
    assert_eq!(guide_links.backlinks.len(), 1);
    assert_eq!(guide_links.backlinks[0].slug, "home");
    assert!(vault.note_links("missing").is_none());
}

#[test]
fn note_links_ignore_wikilinks_in_fenced_and_inline_code() {
    let dir = tempdir().expect("temp dir");
    fs::write(
        dir.path().join("Home.md"),
        [
            "```md",
            "[[Plan]]",
            "```",
            "",
            "Inline `[[Plan]]` sample.",
            "",
            "Real [[Guide]] link.",
        ]
        .join("\n"),
    )
    .expect("write home");
    fs::write(dir.path().join("Plan.md"), "Plan body").expect("write plan");
    fs::write(dir.path().join("Guide.md"), "Guide body").expect("write guide");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    let home_links = vault.note_links("home").expect("home links");

    assert_eq!(home_links.outgoing.len(), 1);
    assert_eq!(home_links.outgoing[0].slug, "guide");

    let plan_links = vault.note_links("plan").expect("plan links");
    assert!(plan_links.backlinks.is_empty());
}

#[test]
fn note_links_dedup_targets_and_ignore_self_references() {
    let dir = tempdir().expect("temp dir");
    fs::write(
        dir.path().join("Home.md"),
        "[[Plan]]\n[[Plan#Heading]]\n[[Plan^block]]\n[[Home]]",
    )
    .expect("write home");
    fs::write(dir.path().join("Plan.md"), "plan").expect("write plan");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    let links = vault.note_links("home").expect("home links");
    assert_eq!(links.outgoing.len(), 1);
    assert_eq!(links.outgoing[0].slug, "plan");
}

#[test]
fn read_note_by_slug_surfaces_io_error_for_deleted_file() {
    let dir = tempdir().expect("temp dir");
    let note_path = dir.path().join("Home.md");
    fs::write(&note_path, "hello").expect("write note");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    fs::remove_file(note_path).expect("remove note");

    let result = vault.read_note_by_slug("home");
    assert!(result.is_err());
}

#[test]
fn build_assigns_layers_and_skips_noise() {
    let dir = tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("sources")).expect("dirs");
    fs::create_dir_all(dir.path().join("wiki")).expect("dirs");
    fs::create_dir_all(dir.path().join(".obsidian")).expect("dirs");
    fs::write(dir.path().join("sources/.hatchdoor-layer"), "sources").expect("marker");
    fs::write(dir.path().join("sources/Clipping.md"), "# Clipping").expect("note");
    fs::write(dir.path().join("wiki/Topic.md"), "# Topic").expect("note");
    fs::write(dir.path().join(".obsidian/Plugin Notes.md"), "# Noise").expect("note");
    fs::write(dir.path().join("wiki/Scratch.tmp"), "ignored").expect("tmp");

    let index = VaultIndex::build(dir.path()).expect("index");

    let layer_of = |title: &str| {
        index
            .by_slug
            .values()
            .find(|entry| entry.title == title)
            .map(|entry| entry.layer.clone())
    };

    assert_eq!(layer_of("Clipping"), Some(Some("sources".to_string())));
    assert_eq!(layer_of("Topic"), Some(None));
    assert_eq!(layer_of("Plugin Notes"), None, "noise must not be indexed");
    assert_eq!(index.layers.layer_names(), vec!["sources".to_string()]);
}

#[test]
fn build_gives_the_unsuffixed_slug_to_the_default_surface() {
    // A compiled page named after the source it compiles is the normal case in
    // a layered vault, and `sources/` sorts before `wiki/`. Without precedence
    // every [[Melatonin]] would resolve to the clipping.
    let dir = tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("sources")).expect("dirs");
    fs::create_dir_all(dir.path().join("wiki")).expect("dirs");
    fs::write(dir.path().join("sources/.hatchdoor-layer"), "sources").expect("marker");
    fs::write(dir.path().join("sources/Melatonin.md"), "# Source").expect("note");
    fs::write(dir.path().join("wiki/Melatonin.md"), "# Compiled").expect("note");

    let index = VaultIndex::build(dir.path()).expect("index");

    let compiled = index.find_by_slug("melatonin").expect("slug melatonin");
    assert_eq!(compiled.relative_path, "wiki/Melatonin");
    assert_eq!(compiled.layer, None);

    let source = index.find_by_slug("melatonin-2").expect("slug melatonin-2");
    assert_eq!(source.relative_path, "sources/Melatonin");
    assert_eq!(source.layer.as_deref(), Some("sources"));

    assert_eq!(
        index.resolve_wikilink("Melatonin").map(|e| e.slug.as_str()),
        Some("melatonin")
    );
}

/// The layer guarantees the cache's retired resolver used to carry (#653),
/// now held by the one resolution rule.
#[test]
fn resolve_wikilink_prefers_the_default_surface_over_a_layered_namesake() {
    // `sources/` sorts before `wiki/`, and the link sits next to the clipping,
    // so neither path order nor folder distance may decide this tie.
    let dir = tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("sources")).expect("dirs");
    fs::create_dir_all(dir.path().join("wiki")).expect("dirs");
    fs::write(dir.path().join("sources/.hatchdoor-layer"), "sources").expect("marker");
    fs::write(
        dir.path().join("sources/Melatonin.md"),
        "# Melatonin\n\nraw clipping",
    )
    .expect("note");
    fs::write(
        dir.path().join("wiki/Melatonin.md"),
        "# Melatonin\n\ncompiled page",
    )
    .expect("note");

    let index = VaultIndex::build(dir.path()).expect("index");

    for note_dir in ["", "sources", "wiki"] {
        assert_eq!(
            index
                .resolve_wikilink_from("Melatonin", note_dir)
                .map(|entry| entry.relative_path.as_str()),
            Some("wiki/Melatonin"),
            "[[Melatonin]] linked from {note_dir:?} must reach the default-surface page"
        );
    }
}

#[test]
fn resolve_wikilink_still_reaches_a_note_that_lives_only_in_a_layer() {
    let dir = tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("sources")).expect("dirs");
    fs::create_dir_all(dir.path().join("wiki")).expect("dirs");
    fs::write(dir.path().join("sources/.hatchdoor-layer"), "sources").expect("marker");
    fs::write(
        dir.path().join("sources/Ashwagandha.md"),
        "# Ashwagandha\n\nraw clipping",
    )
    .expect("note");
    fs::write(
        dir.path().join("wiki/Page.md"),
        "# Page\n\nsee [[Ashwagandha]]",
    )
    .expect("note");

    let index = VaultIndex::build(dir.path()).expect("index");

    let resolved = index
        .resolve_wikilink_from("Ashwagandha", "wiki")
        .expect("a layered-only note still resolves");
    assert_eq!(resolved.relative_path, "sources/Ashwagandha");
    assert_eq!(resolved.layer.as_deref(), Some("sources"));
}

#[test]
fn build_with_config_honours_user_supplied_exclude_patterns() {
    let dir = tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("drafts")).expect("dirs");
    fs::create_dir_all(dir.path().join("wiki")).expect("dirs");
    fs::write(dir.path().join("drafts/Scratch.md"), "# Scratch").expect("note");
    fs::write(dir.path().join("wiki/Keep.md"), "# Keep").expect("note");

    let config = VaultScanConfig {
        exclude: ExcludeMatcher::new(&["drafts/".to_string()]).expect("valid pattern"),
    };

    let index = VaultIndex::build_with_config(dir.path(), &config).expect("index");

    assert!(
        index.find_by_slug("keep").is_some(),
        "Keep should be indexed"
    );
    assert!(
        index.find_by_slug("scratch").is_none(),
        "Scratch should be excluded"
    );
}

#[test]
fn resolve_asset_finds_a_bare_filename_anywhere_in_the_vault() {
    let dir = tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("97_Notes")).expect("dirs");
    fs::create_dir_all(dir.path().join("98_Attachments")).expect("dirs");
    fs::write(
        dir.path().join("97_Notes/Some note.md"),
        "![[Some document.pdf]]",
    )
    .expect("note");
    fs::write(dir.path().join("98_Attachments/Some document.pdf"), b"pdf").expect("asset");

    let index = VaultIndex::build(dir.path()).expect("index");

    assert_eq!(
        index.resolve_asset("Some document.pdf", "97_Notes"),
        Some("98_Attachments/Some document.pdf")
    );
}

#[test]
fn resolve_asset_prefers_the_notes_own_folder_over_a_distant_namesake() {
    let dir = tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("projects")).expect("dirs");
    fs::create_dir_all(dir.path().join("98_Attachments")).expect("dirs");
    fs::write(dir.path().join("projects/diagram.png"), b"near").expect("asset");
    fs::write(dir.path().join("98_Attachments/diagram.png"), b"far").expect("asset");

    let index = VaultIndex::build(dir.path()).expect("index");

    assert_eq!(
        index.resolve_asset("diagram.png", "projects"),
        Some("projects/diagram.png")
    );
    assert_eq!(
        index.resolve_asset("diagram.png", ""),
        Some("98_Attachments/diagram.png")
    );
}

#[test]
fn resolve_asset_reads_a_leading_slash_as_vault_root_relative() {
    let dir = tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("a/b/98_Attachments")).expect("dirs");
    fs::create_dir_all(dir.path().join("98_Attachments")).expect("dirs");
    fs::write(dir.path().join("98_Attachments/plan.pdf"), b"root").expect("asset");
    // A namesake the note-relative reading would reach first, so the assertion
    // fails if the leading slash is not honoured.
    fs::write(dir.path().join("a/b/98_Attachments/plan.pdf"), b"near").expect("asset");

    let index = VaultIndex::build(dir.path()).expect("index");

    assert_eq!(
        index.resolve_asset("/98_Attachments/plan.pdf", "a/b"),
        Some("98_Attachments/plan.pdf")
    );
}

#[test]
fn resolve_asset_still_honours_relative_paths_written_for_hatchdoor() {
    let dir = tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("97_Notes/inline")).expect("dirs");
    fs::create_dir_all(dir.path().join("inline")).expect("dirs");
    fs::create_dir_all(dir.path().join("98_Attachments")).expect("dirs");
    fs::write(dir.path().join("98_Attachments/shot.png"), b"png").expect("asset");
    // Same relative path from the note's folder and from the Vault root, so the
    // note's own folder has to win for the first assertion to hold.
    fs::write(dir.path().join("97_Notes/inline/near.png"), b"near").expect("asset");
    fs::write(dir.path().join("inline/near.png"), b"root").expect("asset");

    let index = VaultIndex::build(dir.path()).expect("index");

    assert_eq!(
        index.resolve_asset("inline/near.png", "97_Notes"),
        Some("97_Notes/inline/near.png")
    );
    assert_eq!(
        index.resolve_asset("../98_Attachments/shot.png", "97_Notes"),
        Some("98_Attachments/shot.png")
    );
    assert_eq!(
        index.resolve_asset("98_Attachments/shot.png", "97_Notes"),
        Some("98_Attachments/shot.png")
    );
}

#[test]
fn resolve_asset_rejects_targets_that_escape_the_vault_root() {
    let dir = tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("notes")).expect("dirs");
    fs::write(dir.path().join("notes/secret.png"), b"png").expect("asset");

    let index = VaultIndex::build(dir.path()).expect("index");

    assert_eq!(index.resolve_asset("../../notes/secret.png", "notes"), None);
}

#[test]
fn resolve_asset_returns_none_for_an_absent_or_unservable_target() {
    let dir = tempdir().expect("temp dir");
    fs::write(dir.path().join("notes.txt"), b"text").expect("file");
    fs::write(dir.path().join("demo.mp4"), b"video").expect("file");

    let index = VaultIndex::build(dir.path()).expect("index");

    assert_eq!(index.resolve_asset("missing.png", ""), None);
    assert_eq!(index.resolve_asset("notes.txt", ""), None);
    // The asset name index still holds only servable types, so a video the
    // attachment tools now manage never resolves as a wikilink (#247).
    assert_eq!(index.resolve_asset("demo.mp4", ""), None);
}

#[test]
fn resolve_asset_ignores_anchors_and_query_suffixes_on_the_target() {
    let dir = tempdir().expect("temp dir");
    fs::write(dir.path().join("plan.pdf"), b"pdf").expect("asset");

    let index = VaultIndex::build(dir.path()).expect("index");

    assert_eq!(index.resolve_asset("plan.pdf#page=3", ""), Some("plan.pdf"));
}

/// A Markdown path writes the sign as `%23`, which arrives here decoded (#907).
#[test]
fn resolve_asset_finds_a_file_with_a_hash_or_question_mark_in_its_name() {
    let dir = tempdir().expect("temp dir");
    fs::create_dir(dir.path().join("enc")).expect("folder");
    fs::write(dir.path().join("enc/take #2.pdf"), b"pdf").expect("asset");
    fs::write(dir.path().join("enc/why?.png"), b"png").expect("asset");

    let index = VaultIndex::build(dir.path()).expect("index");

    for target in ["/enc/take #2.pdf", "take #2.pdf"] {
        assert_eq!(
            index.resolve_asset(target, "notes"),
            Some("enc/take #2.pdf")
        );
    }
    assert_eq!(
        index.resolve_asset("why?.png", "notes"),
        Some("enc/why?.png")
    );
}

#[test]
fn split_wikilink_body_reads_an_escaped_alias_pipe_as_syntax() {
    use super::paths::{split_wikilink_asset_body, split_wikilink_note_body};

    // #252: the backslash belongs to the suffix, so a rewriter hands it back
    // and the table cell it protects stays valid Markdown.
    assert_eq!(
        split_wikilink_note_body(r"Some Note\|alias"),
        ("Some Note", r"\|alias")
    );
    assert_eq!(
        split_wikilink_note_body("Some Note|alias"),
        ("Some Note", "|alias")
    );
    assert_eq!(
        split_wikilink_note_body(r"folder/Old#Heading\|alias"),
        ("folder/Old", r"#Heading\|alias")
    );
    // A backslash that is a path separator rather than an escape stays put.
    assert_eq!(
        split_wikilink_note_body(r"folder\Some Note"),
        (r"folder\Some Note", "")
    );
    assert_eq!(split_wikilink_note_body(r"\|alias"), ("", r"\|alias"));
    // An embed's `#page=3` addresses the viewer, so only `|` closes a target.
    assert_eq!(
        split_wikilink_asset_body(r"image.png\|200"),
        ("image.png", r"\|200")
    );
    assert_eq!(
        split_wikilink_asset_body("Plan.pdf#page=3"),
        ("Plan.pdf#page=3", "")
    );
}

#[test]
fn link_graph_records_a_link_whose_alias_pipe_is_escaped() {
    let dir = tempdir().expect("temp dir");
    let root = dir.path();
    fs::write(root.join("Target.md"), "body").expect("target");
    fs::write(
        root.join("Backlink.md"),
        "| port | host |\n| --- | --- |\n| 80 | [[Target\\|alias]] |\n",
    )
    .expect("backlink");

    let vault = VaultIndex::build(root).expect("build vault");

    assert_eq!(vault.outgoing_by_slug["backlink"], vec!["target"]);
    assert_eq!(vault.backlinks_by_slug["target"], vec!["backlink"]);
}

#[test]
fn link_graph_still_ignores_an_escaped_link_inside_code() {
    let dir = tempdir().expect("temp dir");
    let root = dir.path();
    fs::write(root.join("Target.md"), "body").expect("target");
    fs::write(
        root.join("Backlink.md"),
        "inline `[[Target\\|alias]]`\n```\n[[Target\\|alias]]\n```\n",
    )
    .expect("backlink");

    let vault = VaultIndex::build(root).expect("build vault");

    assert!(vault.outgoing_by_slug["backlink"].is_empty());
}

#[test]
fn resolve_wikilink_resolves_an_escaped_alias_pipe_like_the_unescaped_form() {
    let dir = tempdir().expect("temp dir");
    let root = dir.path();
    fs::write(root.join("Some Note.md"), "body").expect("note");

    let vault = VaultIndex::build(root).expect("build vault");
    let expected = vault.resolve_wikilink("Some Note").expect("plain target");

    assert_eq!(
        vault
            .resolve_wikilink(r"Some Note\|alias")
            .expect("escaped body")
            .slug,
        expected.slug
    );
    assert_eq!(
        vault
            .resolve_wikilink("Some Note|alias")
            .expect("unescaped body")
            .slug,
        expected.slug
    );
}

/// A small Vault shaped like the #293 report: an inbox note linking into a
/// projects folder, plus two notes named Plan in different folders.
fn markdown_link_vault(home: &str) -> tempfile::TempDir {
    let dir = tempdir().expect("temp dir");
    let root = dir.path();
    for folder in ["00-inbox", "20-projects", "a", "b"] {
        fs::create_dir_all(root.join(folder)).expect("folder");
    }
    fs::write(root.join("00-inbox/Home.md"), home).expect("home");
    fs::write(root.join("20-projects/Beacon Launch.md"), "# Beacon").expect("beacon");
    fs::write(root.join("a/Plan.md"), "a plan").expect("a plan");
    fs::write(root.join("b/Plan.md"), "b plan").expect("b plan");
    dir
}

fn outgoing_slugs(vault: &VaultIndex, slug: &str) -> Vec<String> {
    vault
        .note_links(slug)
        .expect("links")
        .outgoing
        .into_iter()
        .map(|link| link.slug)
        .collect()
}

#[test]
fn markdown_note_links_resolve_by_path_in_every_spelling() {
    let dir = markdown_link_vault("");
    let vault = VaultIndex::build(dir.path()).expect("build vault");

    for written in [
        "../20-projects/Beacon%20Launch.md",
        "/20-projects/Beacon%20Launch.md",
        "../20-projects/Beacon Launch.md",
        "20-projects/Beacon%20Launch.md",
        "Beacon%20Launch.md",
        "../20-projects/Beacon%20Launch.md#Goals",
    ] {
        assert_eq!(
            vault
                .resolve_note_link(written, "00-inbox")
                .map(|note| note.slug.as_str()),
            Some("beacon-launch"),
            "{written}"
        );
    }
    assert!(vault.resolve_note_link("Nope.md", "00-inbox").is_none());
    assert!(vault.resolve_note_link("report.pdf", "00-inbox").is_none());
    assert!(
        vault
            .resolve_note_link("https://example.com/Beacon%20Launch.md", "00-inbox")
            .is_none()
    );
}

#[test]
fn a_markdown_path_never_falls_back_to_a_namesake_title() {
    let dir = markdown_link_vault("");
    let vault = VaultIndex::build(dir.path()).expect("build vault");

    // The wikilink rule would answer `../b/Plan.md` with whichever Plan came
    // first; the path names b's, and a path to nowhere names nothing.
    assert_eq!(
        vault
            .resolve_note_link("../b/Plan.md", "a")
            .unwrap()
            .relative_path,
        "b/Plan"
    );
    assert_eq!(
        vault
            .resolve_note_link("../a/Plan.md", "b")
            .unwrap()
            .relative_path,
        "a/Plan"
    );
    assert!(vault.resolve_note_link("../c/Plan.md", "a").is_none());
    // A bare name picks the nearest namesake.
    assert_eq!(
        vault
            .resolve_note_link("Plan.md", "b")
            .unwrap()
            .relative_path,
        "b/Plan"
    );
}

#[test]
fn a_bare_percent_in_a_markdown_link_is_literal() {
    let dir = tempdir().expect("temp dir");
    fs::write(dir.path().join("Save 20% now.md"), "sale").expect("sale");
    let vault = VaultIndex::build(dir.path()).expect("build vault");

    for written in [
        "Save%2020%%20now.md",
        "Save%2020%25%20now.md",
        "Save 20% now.md",
    ] {
        assert!(vault.resolve_note_link(written, "").is_some(), "{written}");
    }
}

#[test]
fn markdown_note_links_count_as_links_alongside_wikilinks() {
    let dir = markdown_link_vault(concat!(
        "[x](../20-projects/Beacon%20Launch.md) and [[Beacon Launch]]\n",
        "[plan][p] but not ![img](../a/Plan.md) or [pdf](x.pdf)\n",
        "`[code](../b/Plan.md)`\n",
        "```\n[fenced](../b/Plan.md)\n```\n",
        "[p]: ../a/Plan.md\n",
        "[unused]: ../b/Plan.md\n",
    ));
    let vault = VaultIndex::build(dir.path()).expect("build vault");

    assert_eq!(
        outgoing_slugs(&vault, "home"),
        vec!["beacon-launch".to_string(), "plan".to_string()],
        "a wikilink and a Markdown link to one note count once; only a used definition counts"
    );
    let beacon = vault.note_links("beacon-launch").expect("beacon links");
    assert_eq!(beacon.backlinks.len(), 1);
    assert_eq!(beacon.backlinks[0].slug, "home");
    let b_plan = vault
        .by_slug
        .values()
        .find(|entry| entry.relative_path == "b/Plan")
        .expect("b plan");
    assert!(
        vault.note_links(&b_plan.slug).unwrap().backlinks.is_empty(),
        "links in code and unused definitions are not links"
    );
}

#[test]
fn note_links_and_embeds_are_counted_by_form_for_the_link_style() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    fs::create_dir_all(root.join("Attachments")).expect("attachments");
    fs::write(root.join("Attachments/pic.png"), b"png").expect("asset");
    fs::write(root.join("Other.md"), "# Other").expect("note");
    let home = root.join("Home.md");
    fs::write(
        &home,
        "[[Other]] and ![[pic.png]]\n\
         [md](Other.md) ![](Attachments/pic.png) ![](pic.png)\n\
         ![remote](https://example.com/x.png) [site](https://example.com)\n\
         `[[Code]]` and `[code](Code.md)`\n\
         ```\n[[Fenced]] [f](Fenced.md) ![](fenced.png)\n```\n",
    )
    .expect("note");

    let counts = super::links::note_link_forms(&fs::read_to_string(&home).expect("note"));

    assert_eq!(counts.wikilinks, 2);
    assert_eq!(counts.markdown, 3);
}

/// ADR-33's inserts, byte for byte what the editor's `noteLinkText` writes
/// for each path form, resolve through ADR-28 and count as backlinks.
#[test]
fn markdown_links_in_each_inserted_path_form_resolve_and_count_as_backlinks() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    fs::create_dir_all(root.join("Projects")).expect("projects");
    fs::create_dir_all(root.join("Archive")).expect("archive");
    fs::write(root.join("Projects/Plan (v2) #1 [draft].md"), "plan").expect("target");
    fs::write(root.join("Projects/日本語 ノート.md"), "jp").expect("target");
    fs::write(
        root.join("Archive/Home.md"),
        "[Plan (v2) #1 \\[draft\\]](../Projects/Plan%20%28v2%29%20%231%20%5Bdraft%5D.md)\n",
    )
    .expect("relative");
    fs::write(
        root.join("Archive/Abs.md"),
        "[Plan (v2) #1 \\[draft\\]](/Projects/Plan%20%28v2%29%20%231%20%5Bdraft%5D.md)\n",
    )
    .expect("absolute");
    fs::write(
        root.join("Archive/Short.md"),
        "[Plan (v2) #1 \\[draft\\]](Plan%20%28v2%29%20%231%20%5Bdraft%5D.md) [日本語 ノート](日本語%20ノート.md)\n",
    )
    .expect("shortest");

    let index = VaultIndex::build(root).expect("index");
    let slug_at = |path: &str| {
        index
            .ordered_entries()
            .into_iter()
            .find(|entry| entry.relative_path == path)
            .expect("note")
            .slug
    };
    let plan = slug_at("Projects/Plan (v2) #1 [draft]");
    let backlinks: Vec<String> = index
        .note_links(&plan)
        .expect("links")
        .backlinks
        .into_iter()
        .map(|link| link.relative_path)
        .collect();
    assert_eq!(backlinks, ["Archive/Abs", "Archive/Home", "Archive/Short"]);

    let japanese = slug_at("Projects/日本語 ノート");
    let backlinks = index.note_links(&japanese).expect("links").backlinks;
    assert_eq!(backlinks.len(), 1);
    assert_eq!(backlinks[0].relative_path, "Archive/Short");
}

// #626: a wikilink names the note its author meant, or none at all.

fn duplicate_name_vault() -> tempfile::TempDir {
    let dir = tempdir().expect("temp dir");
    let root = dir.path();
    fs::create_dir_all(root.join("links/a")).expect("create a");
    fs::create_dir_all(root.join("links/b")).expect("create b");
    fs::write(root.join("links/a/Duplicate Name.md"), "a").expect("write a");
    fs::write(root.join("links/b/Duplicate Name.md"), "b").expect("write b");
    fs::write(
        root.join("links/ambiguous links.md"),
        "[[a/Duplicate Name]] [[b/Duplicate Name]] [[links/b/Duplicate Name]]",
    )
    .expect("write ambiguous links");
    dir
}

#[test]
fn resolve_wikilink_matches_a_partial_folder_path_as_a_suffix() {
    let dir = duplicate_name_vault();
    let vault = VaultIndex::build(dir.path()).expect("build vault");

    let b = vault
        .resolve_wikilink("b/Duplicate Name")
        .expect("b resolves");
    assert_eq!(b.relative_path, "links/b/Duplicate Name");
    let a = vault
        .resolve_wikilink("a/Duplicate Name")
        .expect("a resolves");
    assert_eq!(a.relative_path, "links/a/Duplicate Name");
    let full = vault
        .resolve_wikilink("links/b/Duplicate Name")
        .expect("full path resolves");
    assert_eq!(full.relative_path, "links/b/Duplicate Name");
}

#[test]
fn link_graph_gives_each_qualified_link_its_own_edge() {
    let dir = duplicate_name_vault();
    let vault = VaultIndex::build(dir.path()).expect("build vault");
    let source = vault.resolve_wikilink("ambiguous links").expect("source");
    let a = vault.resolve_wikilink("a/Duplicate Name").expect("a");
    let b = vault.resolve_wikilink("b/Duplicate Name").expect("b");

    assert_eq!(
        vault.outgoing_by_slug[&source.slug],
        vec![a.slug.clone(), b.slug.clone()]
    );
}

#[test]
fn resolve_wikilink_prefers_an_exact_case_title() {
    let dir = tempdir().expect("temp dir");
    fs::write(dir.path().join("UPPER lower MiXeD.md"), "first").expect("write");
    fs::write(dir.path().join("upper LOWER mixed.md"), "second").expect("write");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    let resolved = vault
        .resolve_wikilink("upper LOWER mixed")
        .expect("resolves");
    assert_eq!(resolved.relative_path, "upper LOWER mixed");
    let resolved = vault
        .resolve_wikilink("UPPER lower MiXeD")
        .expect("resolves");
    assert_eq!(resolved.relative_path, "UPPER lower MiXeD");
    // A case-folded match still resolves when no exact one exists.
    assert!(vault.resolve_wikilink("upper lower mixed").is_some());
}

#[test]
fn resolve_wikilink_ignores_a_generated_suffix_slug() {
    let dir = duplicate_name_vault();
    let vault = VaultIndex::build(dir.path()).expect("build vault");

    assert!(vault.find_by_slug("duplicate-name-2").is_some());
    assert!(vault.resolve_wikilink("Duplicate Name 2").is_none());
    assert!(vault.resolve_wikilink("duplicate-name-2").is_none());
    // A note's own slug still reaches it.
    assert!(vault.resolve_wikilink("duplicate-name").is_some());
}

#[test]
fn resolve_wikilink_reaches_a_decomposed_filename_from_a_composed_link() {
    use unicode_normalization::UnicodeNormalization;

    let dir = tempdir().expect("temp dir");
    let korean_nfd: String = "한국어".nfd().collect();
    let kana_nfd: String = "がっこう".nfd().collect();
    assert_ne!(korean_nfd, "한국어");
    fs::write(dir.path().join(format!("{korean_nfd}.md")), "k").expect("write korean");
    fs::write(dir.path().join(format!("{kana_nfd}.md")), "j").expect("write kana");
    fs::write(dir.path().join("Linker.md"), "[[한국어]] [[がっこう]]").expect("write linker");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    let korean = vault.resolve_wikilink("한국어").expect("korean resolves");
    assert_eq!(korean.title, korean_nfd);
    assert_eq!(korean.slug, "한국어");
    assert!(vault.resolve_wikilink("がっこう").is_some());
    assert_eq!(vault.outgoing_by_slug["linker"].len(), 2);
}

#[test]
fn resolve_wikilink_from_a_folder_prefers_the_nearest_namesake() {
    let dir = duplicate_name_vault();
    fs::write(dir.path().join("links/b/Sibling.md"), "[[Duplicate Name]]").expect("write");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    let sibling = vault.resolve_wikilink("Sibling").expect("sibling");
    let b = vault.resolve_wikilink("b/Duplicate Name").expect("b");
    assert_eq!(vault.outgoing_by_slug[&sibling.slug], vec![b.slug.clone()]);
}

#[test]
fn resolve_wikilink_by_slug_keeps_the_folder_qualifier() {
    let dir = tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("a")).expect("a");
    fs::create_dir_all(dir.path().join("b")).expect("b");
    fs::write(dir.path().join("a/11 - Used.md"), "a").expect("a");
    fs::write(dir.path().join("b/11 - Used.md"), "b").expect("b");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    let found = vault
        .resolve_wikilink_match("b/11 — Used", "")
        .expect("punctuation-drifted link resolves");
    assert_eq!(found.entry.relative_path, "b/11 - Used");
    assert!(found.unique);
    let from_b = vault
        .resolve_wikilink_match("11 — Used", "b")
        .expect("resolves from b");
    assert_eq!(from_b.entry.relative_path, "b/11 - Used");
    // From the root the two are equally near: a tie, not a unique match.
    let tie = vault.resolve_wikilink_match("11 — Used", "").expect("tie");
    assert!(!tie.unique);
}

#[test]
fn resolve_wikilink_by_slug_reaches_a_note_that_lost_its_slug_to_a_counter() {
    let dir = tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("a")).expect("a");
    fs::create_dir_all(dir.path().join("b")).expect("b");
    fs::write(dir.path().join("a/Meeting.md"), "a").expect("a");
    fs::write(dir.path().join("b/Meeting.md"), "b").expect("b");
    fs::create_dir_all(dir.path().join("z")).expect("z");
    fs::write(dir.path().join("z/Meeting 2.md"), "z").expect("z");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    let owner = vault.resolve_wikilink("Meeting 2").expect("title");
    assert_eq!(owner.relative_path, "z/Meeting 2");
    assert_ne!(owner.slug, "meeting-2");
    let by_slug = vault.resolve_wikilink("meeting-2").expect("slug");
    assert_eq!(by_slug.relative_path, "z/Meeting 2");
}

#[test]
fn resolve_wikilink_reads_a_leading_slash_as_the_vault_root() {
    let dir = tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("a/b")).expect("a/b");
    fs::create_dir_all(dir.path().join("b")).expect("b");
    fs::write(dir.path().join("Plan.md"), "root").expect("root");
    fs::write(dir.path().join("a/Plan.md"), "a").expect("a");
    fs::write(dir.path().join("b/Plan.md"), "b").expect("b");
    fs::write(dir.path().join("a/b/Plan.md"), "ab").expect("ab");

    let vault = VaultIndex::build(dir.path()).expect("build vault");
    let root = vault.resolve_wikilink_from("/Plan", "a").expect("root");
    assert_eq!(root.relative_path, "Plan");
    let anchored = vault
        .resolve_wikilink_from("/b/Plan", "a")
        .expect("anchored");
    assert_eq!(anchored.relative_path, "b/Plan");
    // Unanchored, a full path still beats a nearer suffix match.
    let full = vault.resolve_wikilink_from("b/Plan", "a").expect("full");
    assert_eq!(full.relative_path, "b/Plan");
    let suffix = vault.resolve_wikilink_from("a/b/Plan", "").expect("suffix");
    assert_eq!(suffix.relative_path, "a/b/Plan");
}

/// Whether this process ignores file permissions, as root does: a test that
/// takes a folder's permissions away proves nothing then.
#[cfg(unix)]
fn permissions_are_ignored() -> bool {
    // SAFETY: `geteuid` reads the process's effective user and cannot fail.
    unsafe { libc::geteuid() == 0 }
}

/// Puts a folder's permissions back when dropped, so a failed assertion still
/// lets the temporary directory be removed.
#[cfg(unix)]
struct LockedFolder(std::path::PathBuf);

#[cfg(unix)]
impl LockedFolder {
    fn lock(path: std::path::PathBuf) -> Self {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).expect("lock folder");
        Self(path)
    }
}

#[cfg(unix)]
impl Drop for LockedFolder {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
    }
}

/// One unreadable folder, even an excluded one the layer-marker walk still
/// enters, used to fail the whole build and take the Vault offline (#637).
#[cfg(unix)]
#[test]
fn an_unreadable_folder_costs_only_itself() {
    if permissions_are_ignored() {
        return;
    }
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("Home.md"), "# Home\n").expect("note");
    fs::create_dir_all(dir.path().join(".trash/private")).expect("trash");
    fs::create_dir_all(dir.path().join("Shared/locked")).expect("shared");
    fs::write(dir.path().join("Shared/Open.md"), "# Open\n").expect("note");
    fs::write(dir.path().join("Shared/locked/Hidden.md"), "# Hidden\n").expect("note");
    let _trash = LockedFolder::lock(dir.path().join(".trash/private"));
    let _shared = LockedFolder::lock(dir.path().join("Shared/locked"));

    let index = VaultIndex::build(dir.path()).expect("the rest of the Vault still builds");

    assert!(index.find_by_slug("home").is_some());
    assert!(index.find_by_slug("open").is_some());
    assert!(index.find_by_slug("hidden").is_none());
}

#[test]
fn an_unreadable_root_still_fails_the_build() {
    let dir = tempdir().expect("tempdir");
    assert!(VaultIndex::build(dir.path().join("missing")).is_err());
}

/// A path that is not UTF-8 used to become `Untitled` at the root, sharing
/// that name with every other such note and with a real `Untitled.md` (#637).
#[cfg(unix)]
#[test]
fn a_note_path_that_is_not_utf8_is_left_out() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("Untitled.md"), "# Untitled\n").expect("note");
    fs::write(dir.path().join(OsStr::from_bytes(b"bad\xffname.md")), "x").expect("note");
    let folder = dir.path().join(OsStr::from_bytes(b"dir\xfe"));
    fs::create_dir_all(&folder).expect("folder");
    fs::write(folder.join(OsStr::from_bytes(b"n\xffx.md")), "x").expect("note");
    // A layer marker there has no folder path to name either.
    fs::write(folder.join(MARKER_FILE_NAME), "layer: raw\n").expect("marker");

    let index = VaultIndex::build(dir.path()).expect("build");

    assert_eq!(index.total_notes(), 1);
    let note = index.find_by_slug("untitled").expect("Untitled.md stays");
    assert_eq!(note.relative_path, "Untitled");
    assert!(note.path.ends_with("Untitled.md"));
    assert!(index.layers.layer_names().is_empty());
}

/// A Markdown link written `.MD` is a note link like one written `.md`
/// (#675).
#[test]
fn a_markdown_link_ending_upper_case_md_counts() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("Upper.MD"), "# Upper\n").expect("note");
    fs::write(
        dir.path().join("Linker.md"),
        "# Linker\n\n[up](Upper.MD) and [ref][r]\n\n[r]: Upper.Md#Top\n",
    )
    .expect("note");

    let vault = VaultIndex::build(dir.path()).expect("build vault");

    assert_eq!(outgoing_slugs(&vault, "linker"), vec!["upper".to_string()]);
    let upper = vault.note_links("upper").expect("upper links");
    assert_eq!(upper.backlinks.len(), 1);
    assert_eq!(upper.backlinks[0].slug, "linker");
}

/// `.MD` was invisible to the index while the write layer called it a note
/// (#247, #637).
#[test]
fn an_upper_case_extension_is_a_note() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("Upper.MD"), "# Upper\n").expect("note");
    fs::write(dir.path().join("Mixed.Md"), "# Mixed\n").expect("note");
    fs::write(dir.path().join("Readme.mdx"), "not a note").expect("file");

    let index = VaultIndex::build(dir.path()).expect("build");

    let upper = index.find_by_slug("upper").expect("Upper.MD is a note");
    assert_eq!(upper.title, "Upper");
    assert_eq!(upper.relative_path, "Upper");
    assert!(index.find_by_slug("mixed").is_some());
    assert_eq!(index.total_notes(), 2);
    assert_eq!(
        index
            .read_note_by_slug("upper")
            .expect("read")
            .expect("note")
            .content,
        "# Upper\n"
    );
}

#[test]
fn strip_md_extension_matches_any_case() {
    assert_eq!(strip_md_extension("Note.MD"), "Note");
    assert_eq!(strip_md_extension("a/Note.Md"), "a/Note");
    assert_eq!(strip_md_extension("Note.mdx"), "Note.mdx");
    assert_eq!(strip_md_extension("é.MD"), "é");
    assert_eq!(strip_md_extension("md"), "md");
}

/// `.git/` was walked on every exact read and served as Vault content (#637).
#[test]
fn a_git_folder_is_not_content_unless_re_included() {
    let dir = tempdir().expect("tempdir");
    fs::write(dir.path().join("Home.md"), "# Home\n").expect("note");
    fs::create_dir_all(dir.path().join(".git/objects/ab")).expect("git");
    fs::write(dir.path().join(".git/hooks-readme.md"), "# Hooks\n").expect("note");
    fs::write(dir.path().join(".git/objects/ab/cdef"), "blob").expect("object");
    // A marker there must not classify anything either.
    fs::write(dir.path().join(".git/.hatchdoor-layer"), "layer: raw\n").expect("marker");

    let index = VaultIndex::build(dir.path()).expect("build");
    assert!(index.find_by_slug("hooks-readme").is_none());
    assert_eq!(index.total_notes(), 1);
    assert!(index.layers.layer_names().is_empty());

    let reinstated = VaultScanConfig {
        exclude: ExcludeMatcher::new(&["!.git/".to_string()]).expect("patterns"),
    };
    let index = VaultIndex::build_with_config(dir.path(), &reinstated).expect("build");
    assert!(index.find_by_slug("hooks-readme").is_some());
}

/// `Twin.md` and `Twin.MD` in one folder would share one relative path, so
/// one note address. The lower-case one is kept (#637).
#[test]
fn extension_case_twins_keep_the_lower_case_note() {
    let dir = tempdir().expect("tempdir");
    for name in ["Twin.MD", "Twin.Md", "Twin.md"] {
        fs::write(dir.path().join(name), format!("# {name}\n")).expect("note");
    }
    fs::write(dir.path().join("Solo.MD"), "# Solo\n").expect("note");

    let index = VaultIndex::build(dir.path()).expect("build");

    assert_eq!(index.total_notes(), 2);
    let twin = index.find_by_slug("twin").expect("one twin");
    assert!(twin.path.ends_with("Twin.md"));
    assert!(index.find_by_slug("twin-2").is_none());
    assert_eq!(note_file_name(dir.path(), "Twin"), "Twin.md");
    assert_eq!(note_file_name(dir.path(), "Solo"), "Solo.MD");
    assert_eq!(note_file_name(dir.path(), "Gone"), "Gone.md");
}

/// #1004: a backtick that nothing closes is text, and so is the link behind it.
#[test]
fn note_links_list_a_wikilink_behind_a_lone_backtick() {
    let dir = tempdir().expect("temp dir");
    for (name, content) in [
        ("Target.md", "Target body"),
        ("Other.md", "Other body"),
        ("Lone.md", "A ` then [[Target]] here."),
        ("Code.md", "A `code\n[[Target]] more` and [[Other]]"),
    ] {
        fs::write(dir.path().join(name), content).expect("write note");
    }
    let vault = VaultIndex::build(dir.path()).expect("build vault");

    let outgoing = |slug: &str| {
        let links = vault.note_links(slug).expect("links");
        links
            .outgoing
            .into_iter()
            .map(|link| link.slug)
            .collect::<Vec<_>>()
    };
    assert_eq!(outgoing("lone"), ["target"]);
    assert_eq!(outgoing("code"), ["other"]);
}
