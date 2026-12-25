use std::fs;
use std::path::Path;

use tempfile::TempDir;

use super::*;
use crate::cache::parse::{content_hash, extract_tags};
use crate::vault::types::{VaultIndex, VaultScanConfig};

mod asset_links;
mod canvas;
mod journaled;
mod note_names;
mod undo;

// The multi-note writes take the Vault's intent log as their last argument
// (#631). These tests exercise what the writes do, not the record, so they
// call them without one through these wrappers; `journaled.rs` covers the
// record and the repair.

fn move_or_rename_note(
    vault_root: &Path,
    index: &VaultIndex,
    entry: &crate::vault::types::NoteEntry,
    target_relative_path: &str,
    expected_content_hash: &str,
) -> Result<WriteOutcome, WriteError> {
    super::move_or_rename_note(
        vault_root,
        index,
        entry,
        target_relative_path,
        expected_content_hash,
        None,
    )
}

fn archive_note(
    vault_root: &Path,
    index: &VaultIndex,
    entry: &crate::vault::types::NoteEntry,
    archive_prefix: &str,
    expected_content_hash: &str,
) -> Result<WriteOutcome, WriteError> {
    super::archive_note(
        vault_root,
        index,
        entry,
        archive_prefix,
        expected_content_hash,
        None,
    )
}

fn delete_note(
    vault_root: &Path,
    index: &VaultIndex,
    entry: &crate::vault::types::NoteEntry,
    expected_content_hash: &str,
) -> Result<WriteOutcome, WriteError> {
    super::delete_note(vault_root, index, entry, expected_content_hash, None)
        .map(|(outcome, _undo)| outcome)
}

fn move_attachment(
    vault_root: &Path,
    index: &VaultIndex,
    source_relative_path: &str,
    target_relative_path: &str,
) -> Result<AttachmentOutcome, WriteError> {
    super::move_attachment(
        vault_root,
        index,
        source_relative_path,
        target_relative_path,
        None,
    )
}

fn rename_attachment(
    vault_root: &Path,
    index: &VaultIndex,
    source_relative_path: &str,
    new_filename: &str,
) -> Result<AttachmentOutcome, WriteError> {
    super::rename_attachment(vault_root, index, source_relative_path, new_filename, None)
}

fn delete_attachment(
    vault_root: &Path,
    index: &VaultIndex,
    source_relative_path: &str,
) -> Result<AttachmentOutcome, WriteError> {
    super::delete_attachment(vault_root, index, source_relative_path, None)
}

fn rename_tag(
    vault_root: &Path,
    index: &VaultIndex,
    old_tag: &str,
    new_tag: &str,
    expected_plan_hash: Option<&str>,
) -> Result<TagRename, TagRenameError> {
    super::rename_tag(
        vault_root,
        index,
        old_tag,
        new_tag,
        expected_plan_hash,
        None,
    )
}

fn delete_tag(
    vault_root: &Path,
    index: &VaultIndex,
    tag: &str,
    expected_plan_hash: Option<&str>,
) -> Result<TagDelete, TagDeleteError> {
    super::delete_tag(vault_root, index, tag, expected_plan_hash, None)
}

fn build(root: &Path) -> VaultIndex {
    VaultIndex::build(root).expect("build index")
}

fn build_catalog(root: &Path) -> VaultIndex {
    VaultIndex::build_catalog_with_config(root, &VaultScanConfig::default()).expect("build catalog")
}

#[test]
fn list_note_attachments_reports_the_containing_folders_layer() {
    let dir = TempDir::new().expect("temp dir");
    let root = dir.path();
    fs::create_dir_all(root.join("sources")).expect("sources dir");
    fs::write(
        root.join("sources/.hatchdoor-layer"),
        "name: sources\ndescription: Raw clippings.\n",
    )
    .expect("marker");
    fs::write(root.join("sources/Clip.md"), "# Clip\n![](diagram.png)").expect("clip");
    fs::write(root.join("sources/diagram.png"), "png").expect("asset");
    fs::write(root.join("Wiki.md"), "# Wiki\n![](wiki.png)").expect("wiki");
    fs::write(root.join("wiki.png"), "png").expect("default asset");

    let index = build(root);

    let clip = index.find_by_slug("clip").expect("clip entry").clone();
    let clip_assets = list_note_attachments(root, &index, &clip, &note_text(&clip))
        .expect("list clip attachments");
    assert_eq!(clip_assets.len(), 1);
    assert_eq!(
        clip_assets[0].layer.as_deref(),
        Some("sources"),
        "an asset in a demoted folder must report that folder's layer"
    );

    let wiki = index.find_by_slug("wiki").expect("wiki entry").clone();
    let wiki_assets = list_note_attachments(root, &index, &wiki, &note_text(&wiki))
        .expect("list wiki attachments");
    assert_eq!(wiki_assets.len(), 1);
    assert_eq!(
        wiki_assets[0].layer, None,
        "a default-surface asset reports a null layer"
    );
}

#[test]
fn create_note_rejects_traversal_and_writes_markdown() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let catalog = build(root);
    assert!(matches!(
        create_note(root, "../Escape.md", "no", false, &catalog),
        Err(WriteError::InvalidInput(_))
    ));
    create_note(root, "Projects/New", "# New", false, &catalog).expect("create");
    assert_eq!(
        fs::read_to_string(root.join("Projects/New.md")).expect("read"),
        "# New\n"
    );
}

/// `create_note "Upper.MD"` wrote `Upper.MD.md` while the index ignored
/// `.MD` (#637): the extension now counts in any case on both sides.
#[test]
fn create_note_keeps_an_upper_case_extension() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let outcome = create_note(root, "Upper.MD", "# Upper", false, &build(root)).expect("create");
    assert!(root.join("Upper.MD").exists());
    assert!(!root.join("Upper.MD.md").exists());
    assert_eq!(outcome.relative_path.as_deref(), Some("Upper"));
    assert_eq!(outcome.slug.as_deref(), Some("upper"));
    assert!(build(root).find_by_slug("upper").is_some());

    // Overwriting addresses the same file rather than writing a twin.
    create_note(root, "Upper.MD", "# Again", true, &build(root)).expect("overwrite");
    assert_eq!(
        fs::read_to_string(root.join("Upper.MD")).expect("read"),
        "# Again\n"
    );
    for empty in [".MD", "Folder/.Md"] {
        assert!(matches!(
            create_note(root, empty, "x", false, &build(root)),
            Err(WriteError::InvalidInput(_))
        ));
    }
}

/// A name that differs from an existing note only in its extension's case
/// names that note: on a case-sensitive filesystem a second file there would
/// be hidden by the index's twin rule, and the reply would name the other
/// note's slug (#637).
#[test]
fn an_extension_case_variant_names_the_existing_note() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("Report.md"), "# Report\n").expect("note");
    fs::write(root.join("Other.md"), "# Other\n").expect("note");

    assert!(matches!(
        create_note(root, "Report.MD", "# Twin", false, &build(root)),
        Err(WriteError::Conflict(_))
    ));
    let outcome =
        create_note(root, "Report.MD", "# Replaced", true, &build(root)).expect("overwrite");
    assert_eq!(outcome.slug.as_deref(), Some("report"));
    assert!(!root.join("Report.MD").exists(), "no twin written");
    assert_eq!(
        fs::read_to_string(root.join("Report.md")).expect("read"),
        "# Replaced\n"
    );

    let index = build(root);
    let other = index.find_by_slug("other").expect("other");
    let hash = content_hash(&fs::read_to_string(&other.path).expect("read"));
    assert!(matches!(
        move_or_rename_note(root, &index, other, "Report.Md", &hash),
        Err(WriteError::Conflict(_))
    ));
    assert!(root.join("Other.md").exists());
}

#[test]
fn create_note_computes_its_slug_from_a_metadata_only_catalog() {
    // issue #101: the write API must fill in a create response's slug from
    // the pre-write catalog it already fetched, not a second full index
    // rescan after the write. A metadata-only catalog build never reads a
    // note's *content* (no `build_link_graph` pass) — proving create_note's
    // slug computation works from one anyway is proof it never needed the
    // content-reading pass that made the old post-write rescan expensive.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("Existing.md"), "# Existing\n[[Existing]]").expect("write");
    let catalog = build_catalog(root);
    assert!(
        catalog.outgoing_by_slug.is_empty() && catalog.backlinks_by_slug.is_empty(),
        "a catalog build must not populate the wikilink graph"
    );

    let outcome =
        create_note(root, "Projects/New Note", "# New\n", false, &catalog).expect("create");
    assert_eq!(outcome.slug.as_deref(), Some("new-note"));
    assert_eq!(outcome.relative_path.as_deref(), Some("Projects/New Note"));
}

#[test]
fn create_note_disambiguates_a_slug_collision_against_the_pre_write_catalog() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("Home.md"), "# Home").expect("write");
    let catalog = build_catalog(root);

    let outcome =
        create_note(root, "Other/Home", "# Other Home\n", false, &catalog).expect("create");
    assert_eq!(outcome.slug.as_deref(), Some("home-2"));
}

#[test]
fn move_or_rename_note_keeps_its_own_slug_when_the_new_title_slugifies_to_the_same_value() {
    // A rename that only changes case ("Home" -> "home") slugifies to the
    // same value as the note's own pre-existing slug. The note's own entry
    // is still sitting in the pre-write catalog's `by_slug` under that slug;
    // without excluding it from the collision check this would wrongly
    // disambiguate to "home-2" against itself.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("Home.md"), "# Home").expect("write");
    let index = build(root);
    let entry = index.find_by_slug("home").expect("home");

    let outcome = move_or_rename_note(root, &index, entry, "home.md", &content_hash("# Home"))
        .expect("rename");
    assert_eq!(outcome.slug.as_deref(), Some("home"));
}

#[test]
fn move_or_rename_note_disambiguates_a_slug_collision_against_a_different_note() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("Home.md"), "# Home").expect("write");
    fs::create_dir_all(root.join("Projects")).expect("mkdir");
    fs::write(root.join("Projects/Other.md"), "# Other").expect("write");
    let index = build(root);
    let entry = index.find_by_slug("other").expect("other");

    // "Home@" slugifies to "home", the same slug already held by the
    // *different*, still-present "Home.md" note. "Home@.md" sorts *after*
    // "Home.md" as an extension-bearing path (`@` 0x40 > `.` 0x2E — verified
    // with `PathBuf::from("Home@.md").cmp(&PathBuf::from("Home.md"))` ==
    // `Greater`), so in true build order "Home.md" is processed first and
    // keeps "home": a genuine collision that must still disambiguate the
    // moved note, unlike the self-collision case above.
    let outcome = move_or_rename_note(root, &index, entry, "Home@.md", &content_hash("# Other"))
        .expect("rename");
    assert_eq!(outcome.slug.as_deref(), Some("home-2"));

    // Ground truth: a real rebuild of the resulting vault state must agree,
    // not just this function's own self-consistency.
    let rebuilt = build(root);
    assert_eq!(
        rebuilt
            .find_by_slug("home")
            .map(|entry| entry.relative_path.as_str()),
        Some("Home")
    );
    assert_eq!(
        rebuilt
            .find_by_slug("home-2")
            .map(|entry| entry.relative_path.as_str()),
        Some("Home@")
    );
}

#[test]
fn move_or_rename_note_wins_a_slug_collision_when_it_sorts_before_the_existing_note() {
    // Regression test: a prior version of `slug_priority` compared
    // extension-*stripped* paths ("Home!!" > "Home" as strings/paths) instead
    // of the extension-*bearing* paths the real build's `markdown_paths.sort()`
    // actually sorts ("Home!!.md" < "Home.md", since `!` 0x21 sorts before
    // `.` 0x2E — verified with
    // `PathBuf::from("Home!!.md").cmp(&PathBuf::from("Home.md"))` == `Less`).
    // That reversed which note wins: the moved note must claim "home" here,
    // not the pre-existing "Home.md".
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("Home.md"), "# Home").expect("write");
    fs::create_dir_all(root.join("Projects")).expect("mkdir");
    fs::write(root.join("Projects/Other.md"), "# Other").expect("write");
    let index = build(root);
    let entry = index.find_by_slug("other").expect("other");

    let outcome = move_or_rename_note(root, &index, entry, "Home!!.md", &content_hash("# Other"))
        .expect("rename");
    assert_eq!(
        outcome.slug.as_deref(),
        Some("home"),
        "\"Home!!.md\" sorts before \"Home.md\" as an extension-bearing path, so it wins the slug"
    );

    // Ground truth: a real rebuild of the resulting vault state must agree —
    // this is the assertion that would have failed against the old,
    // extension-stripped comparison (which predicted the opposite winner).
    let rebuilt = build(root);
    assert_eq!(
        rebuilt
            .find_by_slug("home")
            .map(|entry| entry.relative_path.as_str()),
        Some("Home!!")
    );
    assert_eq!(
        rebuilt
            .find_by_slug("home-2")
            .map(|entry| entry.relative_path.as_str()),
        Some("Home")
    );
}

#[test]
fn create_note_claims_a_contested_slug_ahead_of_an_existing_layered_note() {
    // A plain occupancy check against the pre-write catalog would see "home"
    // as already taken by the layered note and bump the new note to
    // "home-2". A true full rebuild processes default-surface notes before
    // layered ones on a title collision (`vault/index.rs`'s
    // `sort_by_cached_key(is_layered)`, "default-surface notes claim their
    // slugs first"), so the new default-surface note must claim "home"
    // outright, matching what a real rebuild would assign it.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("sources")).expect("mkdir");
    fs::write(root.join("sources/.hatchdoor-layer"), "name: sources\n").expect("marker");
    fs::write(root.join("sources/Home.md"), "# Home").expect("write");
    let catalog = build_catalog(root);
    assert_eq!(
        catalog
            .find_by_slug("home")
            .map(|entry| entry.relative_path.as_str()),
        Some("sources/Home"),
        "the only existing note holds \"home\" uncontested before the write"
    );

    let outcome = create_note(root, "Home", "# Root Home\n", false, &catalog).expect("create");
    assert_eq!(
        outcome.slug.as_deref(),
        Some("home"),
        "a new default-surface note must claim the contested slug ahead of an existing layered one"
    );
}

#[test]
fn move_or_rename_note_claims_a_contested_slug_ahead_of_an_existing_layered_note() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("sources")).expect("mkdir");
    fs::write(root.join("sources/.hatchdoor-layer"), "name: sources\n").expect("marker");
    fs::write(root.join("sources/Home.md"), "# Home").expect("write");
    fs::create_dir_all(root.join("Projects")).expect("mkdir");
    fs::write(root.join("Projects/Other.md"), "# Other").expect("write");
    let index = build(root);
    let entry = index.find_by_slug("other").expect("other");
    assert_eq!(
        index
            .find_by_slug("home")
            .map(|entry| entry.relative_path.as_str()),
        Some("sources/Home"),
        "the only existing note holds \"home\" uncontested before the write"
    );

    // Moving "Other" to the vault root makes it a default-surface note
    // contesting the layered note's "home" slug; the moved note must win.
    let outcome = move_or_rename_note(root, &index, entry, "Home.md", &content_hash("# Other"))
        .expect("rename");
    assert_eq!(
        outcome.slug.as_deref(),
        Some("home"),
        "a note moved onto the default surface must claim the contested slug ahead of an existing layered one"
    );
}

#[test]
fn update_note_requires_matching_hash() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("Home.md");
    fs::write(&path, "old").expect("write");
    let index = build(tmp.path());
    let entry = index.find_by_slug("home").expect("home");
    assert!(matches!(
        update_note(entry, "new", "fnv1a64:deadbeef"),
        Err(WriteError::Conflict(_))
    ));
    update_note(entry, "new", &content_hash("old")).expect("update");
    assert_eq!(fs::read_to_string(path).expect("read"), "new\n");
}

/// Every edit, move or delete of a note over `MAX_NOTE_BYTES` is refused
/// before the note is read whole, as invalid input a retry cannot fix, and
/// the file is left as it was (#670).
#[test]
fn edits_to_an_oversized_note_are_refused_unread() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("Home.md");
    fs::write(&path, "# Home\nbody\n").expect("write");
    let index = build(tmp.path());
    let entry = index.find_by_slug("home").expect("home");
    let oversized = crate::vault::MAX_NOTE_BYTES + 1;
    crate::vault::grow_past_note_bound(&path);
    let hash = content_hash("# Home\nbody\n");
    let frontmatter = || serde_json::from_value(serde_json::json!({"status": "new"})).unwrap();

    let attempts: [(&str, Result<WriteOutcome, WriteError>); 7] = [
        ("update_note", update_note(entry, "new", &hash)),
        ("append_note", append_note(entry, "more", &hash)),
        ("edit_note", edit_note(entry, "body", "text", &hash, false)),
        (
            "replace_section",
            replace_section(entry, "# Home", SectionMode::Replace, "# Home\n", &hash),
        ),
        (
            "update_note_frontmatter",
            update_note_frontmatter(entry, frontmatter(), &hash),
        ),
        (
            "move_or_rename_note",
            move_or_rename_note(tmp.path(), &index, entry, "Moved.md", &hash),
        ),
        ("delete_note", delete_note(tmp.path(), &index, entry, &hash)),
    ];
    for (name, attempt) in attempts {
        assert!(
            matches!(&attempt, Err(WriteError::InvalidInput(message)) if message.contains("8 MiB")),
            "{name}: {attempt:?}"
        );
        assert_eq!(
            fs::metadata(&path).expect("stat").len(),
            oversized,
            "{name}"
        );
    }
}

/// A Vault-wide rewrite skips a note over `MAX_NOTE_BYTES` the way the link
/// graph does, instead of reading it whole to plan a rewrite of it (#670).
#[test]
fn a_rename_skips_an_oversized_note_that_links_to_it() {
    let tmp = TempDir::new().expect("tempdir");
    fs::write(tmp.path().join("Plan.md"), "# Plan\n").expect("write");
    let big = tmp.path().join("Big.md");
    fs::write(&big, "[[Plan]]\n").expect("write");
    let index = build(tmp.path());
    let oversized = crate::vault::MAX_NOTE_BYTES + 1;
    crate::vault::grow_past_note_bound(&big);
    let entry = index.find_by_slug("plan").expect("plan");

    move_or_rename_note(
        tmp.path(),
        &index,
        entry,
        "Roadmap.md",
        &content_hash("# Plan\n"),
    )
    .expect("the rename goes ahead");

    assert!(tmp.path().join("Roadmap.md").exists());
    assert_eq!(fs::metadata(&big).expect("stat").len(), oversized);
    let mut start = [0u8; 9];
    std::io::Read::read_exact(&mut fs::File::open(&big).expect("open"), &mut start).expect("read");
    assert_eq!(
        &start, b"[[Plan]]\n",
        "the oversized note is left as it was"
    );
}

fn frontmatter_entry(
    root: &Path,
    content: &str,
    name: &str,
) -> (VaultIndex, crate::vault::NoteEntry) {
    fs::write(root.join(format!("{name}.md")), content).expect("write note");
    let index = build(root);
    let entry = index
        .find_by_slug(&crate::vault::slugify(name))
        .unwrap_or_else(|| panic!("{} entry", crate::vault::slugify(name)))
        .clone();
    (index, entry)
}

#[test]
fn frontmatter_updates_refuse_oversized_yaml_before_parsing() {
    let tmp = TempDir::new().unwrap();
    let original = format!("\u{feff}---\nx: {}\n---\nBody\n", "[".repeat(40_000));
    fs::write(tmp.path().join("Home.md"), &original).unwrap();
    let index =
        VaultIndex::build_catalog_with_config(tmp.path(), &VaultScanConfig::default()).unwrap();
    let entry = index.find_by_slug("home").unwrap().clone();
    let updates = serde_json::from_value(serde_json::json!({"status": "new"})).unwrap();
    let start = std::time::Instant::now();
    let error = update_note_frontmatter(&entry, updates, &content_hash(&original)).unwrap_err();
    assert!(format!("{error:?}").contains("16384"), "{error:?}");
    assert!(start.elapsed() < std::time::Duration::from_secs(1));
    assert_eq!(fs::read_to_string(&entry.path).unwrap(), original);
}

#[test]
fn frontmatter_create_edit_and_remove_keep_a_leading_bom() {
    let tmp = TempDir::new().unwrap();
    let original = "\u{feff}# Body\n";
    let (_, entry) = frontmatter_entry(tmp.path(), original, "Home");
    let updates = serde_json::from_value(serde_json::json!({"tags": ["bomtag"]})).unwrap();
    update_note_frontmatter(&entry, updates, &content_hash(original)).unwrap();
    let created = fs::read_to_string(&entry.path).unwrap();
    assert_eq!(created, "\u{feff}---\ntags: [bomtag]\n---\n# Body\n");
    let updates = serde_json::from_value(serde_json::json!({"tags": ["edited"]})).unwrap();
    update_note_frontmatter(&entry, updates, &content_hash(&created)).unwrap();
    let edited = fs::read_to_string(&entry.path).unwrap();
    assert_eq!(edited, "\u{feff}---\ntags: [edited]\n---\n# Body\n");
    let updates = serde_json::from_value(serde_json::json!({"tags": null})).unwrap();
    update_note_frontmatter(&entry, updates, &content_hash(&edited)).unwrap();
    assert_eq!(fs::read_to_string(&entry.path).unwrap(), original);
}

#[test]
fn update_note_frontmatter_merges_top_level_keys_and_keeps_the_body_byte_for_byte() {
    let tmp = TempDir::new().expect("tempdir");
    let original = "---\ntitle: Home\ntags:\n  - alpha\nnested:\n  keep: me\n---\n\n# Body\nsecret body text\n";
    let (_index, entry) = frontmatter_entry(tmp.path(), original, "Home");
    let mut updates = serde_json::Map::new();
    updates.insert("status".to_string(), serde_json::json!("active"));
    updates.insert(
        "nested".to_string(),
        serde_json::json!({"replaced": "wholesale"}),
    );

    let outcome = update_note_frontmatter(&entry, updates, &content_hash(original))
        .expect("frontmatter update");

    let updated = fs::read_to_string(entry.path).expect("read");
    // ADR-22: only the named keys move. `title` and `tags` keep their place and
    // their block-list style; `nested` is replaced wholesale in its own; the new
    // `status` lands after the last existing key.
    assert_eq!(
        updated,
        "---\ntitle: Home\ntags:\n  - alpha\nnested:\n  replaced: wholesale\nstatus: active\n---\n\n# Body\nsecret body text\n"
    );
    assert!(updated.ends_with("secret body text\n"), "body is unchanged");
    assert_eq!(
        outcome.content_hash.as_deref(),
        Some(content_hash(&updated).as_str())
    );
    assert_eq!(outcome.slug.as_deref(), Some("home"));
    assert_eq!(outcome.relative_path.as_deref(), Some("Home"));
}

#[test]
fn update_note_frontmatter_null_deletes_and_unmentioned_keys_survive() {
    let tmp = TempDir::new().expect("tempdir");
    let original = "---\nkeep: yes\ndrop: me\n---\nbody stays\n";
    let (_index, entry) = frontmatter_entry(tmp.path(), original, "Home");
    let mut updates = serde_json::Map::new();
    updates.insert("drop".to_string(), serde_json::Value::Null);
    updates.insert("added".to_string(), serde_json::json!(2));

    update_note_frontmatter(&entry, updates, &content_hash(original)).expect("update");

    let updated = fs::read_to_string(&entry.path).expect("read");
    assert!(updated.contains("added: 2"));
    assert!(updated.contains("keep: yes"));
    assert!(
        !updated.contains("drop"),
        "explicit null deletes the key: {updated}"
    );
    assert!(updated.ends_with("body stays\n"));
}

#[test]
fn update_note_frontmatter_creates_a_block_on_a_note_without_one() {
    let tmp = TempDir::new().expect("tempdir");
    let original = "# Body only\nplain body\n";
    let (_index, entry) = frontmatter_entry(tmp.path(), original, "Home");
    let mut updates = serde_json::Map::new();
    updates.insert("tags".to_string(), serde_json::json!(["one", "two"]));

    update_note_frontmatter(&entry, updates, &content_hash(original)).expect("update");

    let updated = fs::read_to_string(&entry.path).expect("read");
    assert!(
        updated.starts_with("---\ntags: [one, two]\n---\n"),
        "frontmatter block created, new list on one line: {updated}"
    );
    assert!(
        updated.ends_with("# Body only\nplain body\n"),
        "original content preserved as the body: {updated}"
    );
}

#[test]
fn update_note_frontmatter_strips_the_block_when_the_last_keys_are_deleted() {
    let tmp = TempDir::new().expect("tempdir");
    let original = "---\nonly: key\n---\n\nremaining body\n";
    let (_index, entry) = frontmatter_entry(tmp.path(), original, "Home");
    let mut updates = serde_json::Map::new();
    updates.insert("only".to_string(), serde_json::Value::Null);

    update_note_frontmatter(&entry, updates, &content_hash(original)).expect("update");

    // The whole block goes, closing marker and its newline included. Asserting
    // the exact bytes rather than `ends_with` is what catches the block leaving
    // a blank first line behind, which is what it used to do.
    assert_eq!(
        fs::read_to_string(&entry.path).expect("read"),
        "\nremaining body\n"
    );
}

#[test]
fn update_note_frontmatter_strips_the_block_without_prepending_a_blank_line() {
    let tmp = TempDir::new().expect("tempdir");
    let original = "---\nonly: key\n---\nbody starts here\n";
    let (_index, entry) = frontmatter_entry(tmp.path(), original, "Home");
    let mut updates = serde_json::Map::new();
    updates.insert("only".to_string(), serde_json::Value::Null);

    update_note_frontmatter(&entry, updates, &content_hash(original)).expect("update");

    assert_eq!(
        fs::read_to_string(&entry.path).expect("read"),
        "body starts here\n"
    );
}

#[test]
fn update_note_frontmatter_keeps_a_crlf_note_on_crlf_throughout() {
    // `update_frontmatter` never runs content through the whole-note line
    // ending normalisation, so a CRLF note reaches this primitive as it is
    // written on disk and has to leave as it arrived: creating a block,
    // editing one, and stripping one.
    let tmp = TempDir::new().expect("tempdir");
    let original = "# Body only\r\nplain body\r\n";
    let (_index, entry) = frontmatter_entry(tmp.path(), original, "Home");

    let mut created = serde_json::Map::new();
    created.insert("tags".to_string(), serde_json::json!(["one", "two"]));
    update_note_frontmatter(&entry, created, &content_hash(original)).expect("create");
    let updated = fs::read_to_string(&entry.path).expect("read");
    assert_eq!(
        updated,
        "---\r\ntags: [one, two]\r\n---\r\n# Body only\r\nplain body\r\n"
    );

    let mut edited = serde_json::Map::new();
    edited.insert("status".to_string(), serde_json::json!("active"));
    update_note_frontmatter(&entry, edited, &content_hash(&updated)).expect("edit");
    let updated = fs::read_to_string(&entry.path).expect("read");
    assert_eq!(
        updated,
        "---\r\ntags: [one, two]\r\nstatus: active\r\n---\r\n# Body only\r\nplain body\r\n"
    );

    let mut stripped = serde_json::Map::new();
    stripped.insert("tags".to_string(), serde_json::Value::Null);
    stripped.insert("status".to_string(), serde_json::Value::Null);
    update_note_frontmatter(&entry, stripped, &content_hash(&updated)).expect("strip");
    assert_eq!(
        fs::read_to_string(&entry.path).expect("read"),
        original,
        "stripping the block leaves the note exactly as it started"
    );
}

#[test]
fn update_note_frontmatter_strips_a_block_whose_marker_line_has_trailing_spaces() {
    let tmp = TempDir::new().expect("tempdir");
    let original = "---\nonly: key\n---  \nbody starts here\n";
    let (_index, entry) = frontmatter_entry(tmp.path(), original, "Home");
    let mut updates = serde_json::Map::new();
    updates.insert("only".to_string(), serde_json::Value::Null);

    update_note_frontmatter(&entry, updates, &content_hash(original)).expect("update");

    assert_eq!(
        fs::read_to_string(&entry.path).expect("read"),
        "body starts here\n",
        "the whole marker line goes, trailing spaces included"
    );
}

#[test]
fn update_note_frontmatter_strips_a_block_that_ends_the_file() {
    let tmp = TempDir::new().expect("tempdir");
    // No newline after the closing marker, so there is none to drop.
    let original = "---\nonly: key\n---";
    let (_index, entry) = frontmatter_entry(tmp.path(), original, "Home");
    let mut updates = serde_json::Map::new();
    updates.insert("only".to_string(), serde_json::Value::Null);

    update_note_frontmatter(&entry, updates, &content_hash(original)).expect("update");

    assert_eq!(fs::read_to_string(&entry.path).expect("read"), "");
}

#[test]
fn update_note_frontmatter_rejects_empty_updates_and_all_null_creation() {
    let tmp = TempDir::new().expect("tempdir");
    let plain = "just a body\n";
    let (_index, entry) = frontmatter_entry(tmp.path(), plain, "Home");
    assert!(matches!(
        update_note_frontmatter(&entry, serde_json::Map::new(), &content_hash(plain)),
        Err(WriteError::InvalidInput(_))
    ));

    let mut nulls = serde_json::Map::new();
    nulls.insert("ghost".to_string(), serde_json::Value::Null);
    assert!(
        matches!(
            update_note_frontmatter(&entry, nulls, &content_hash(plain)),
            Err(WriteError::InvalidInput(_))
        ),
        "creating a frontmatter block from deletes-only is refused"
    );
}

#[test]
fn update_note_frontmatter_warns_when_duplicate_keys_are_collapsed() {
    let tmp = TempDir::new().expect("tempdir");
    // serde_yaml_ng parses this last-wins, so `keep: second` silently replaces
    // `keep: first` — surfaced as a quality warning like sibling primitives.
    let original = "---\nkeep: first\nkeep: second\n---\nbody\n";
    let (_index, entry) = frontmatter_entry(tmp.path(), original, "Home");
    let mut updates = serde_json::Map::new();
    updates.insert("added".to_string(), serde_json::json!(1));

    let outcome =
        update_note_frontmatter(&entry, updates, &content_hash(original)).expect("update");

    assert!(
        outcome
            .quality_warnings
            .iter()
            .any(|warning| warning.contains("duplicate key")),
        "duplicate-key collapse is warned about: {:?}",
        outcome.quality_warnings
    );
}

#[test]
fn update_note_frontmatter_round_trips_edge_case_values_without_changing_their_types() {
    // Since ADR-22 an untouched value makes no round trip at all: its bytes are
    // copied. This test keeps checking the parsed values as well as the bytes,
    // because both are promises and the byte assertion alone would not say that
    // the note still means what it did.
    let tmp = TempDir::new().expect("tempdir");
    let original = concat!(
        "---\n",
        "quoted_number: \"123\"\n",
        "bare_number: 123\n",
        "quoted_bool: \"true\"\n",
        "float: 1.50\n",
        "date: 2026-08-29\n",
        "unicode: \"réseau — 日本語 🌱\"\n",
        "colon_in_value: \"key: value\"\n",
        "multiline: |\n",
        "  first line\n",
        "  second line\n",
        "nested:\n",
        "  keep: me\n",
        "  deeper:\n",
        "    count: 2\n",
        "    label: \"2\"\n",
        // tags and aliases are the two keys the parser lifts out of
        // `properties`, so they need asserting separately from the loop below.
        "tags:\n",
        "  - alpha\n",
        "aliases:\n",
        "  - Alt Name\n",
        "---\n",
        "\n",
        "body text\n",
    );
    let (_index, entry) = frontmatter_entry(tmp.path(), original, "Home");
    let before = crate::cache::parse::parse_frontmatter_metadata(original)
        .expect("original frontmatter parses");

    let mut updates = serde_json::Map::new();
    updates.insert("status".to_string(), serde_json::json!("active"));
    update_note_frontmatter(&entry, updates, &content_hash(original)).expect("frontmatter update");

    let updated = fs::read_to_string(&entry.path).expect("read");
    let after =
        crate::cache::parse::parse_frontmatter_metadata(&updated).expect("updated frontmatter");

    for (key, value) in &before.properties {
        assert_eq!(
            after.properties.get(key),
            Some(value),
            "{key} changed across the merge round trip: {updated}"
        );
    }
    assert_eq!(after.tags, before.tags, "tags survive: {updated}");
    assert_eq!(after.aliases, before.aliases, "aliases survive: {updated}");
    assert_eq!(
        after.properties.get("status"),
        Some(&serde_json::json!("active")),
        "the merged key is present: {updated}"
    );

    // The old canary here pinned the emitter's canonical output, because the
    // whole block used to be re-emitted. Nothing is re-emitted now, so the
    // stronger assertion is available: the original bytes, plus the one line
    // the caller asked for. `float: 1.50` and `quoted_number: "123"` are the
    // two that a round trip through any YAML emitter would quietly rewrite.
    assert_eq!(
        updated,
        original.replace("---\n\nbody text\n", "status: active\n---\n\nbody text\n"),
        "every unnamed key keeps the bytes its author wrote"
    );
    assert!(
        updated.contains("float: 1.50\n") && updated.contains("quoted_number: \"123\"\n"),
        "value style survives verbatim: {updated}"
    );
}

#[test]
fn update_note_frontmatter_leaves_an_obsidian_style_block_alone_apart_from_the_named_key() {
    // The reproduction from #257, end to end through the write primitive.
    let tmp = TempDir::new().expect("tempdir");
    let original = concat!(
        "---\n",
        "tags: [type/project, status/active, domain/plans, topic/kids]\n",
        "# when this project started\n",
        "created: 2026-03-18\n",
        "---\n",
        "body\n",
    );
    let (_index, entry) = frontmatter_entry(tmp.path(), original, "Home");
    let mut updates = serde_json::Map::new();
    updates.insert("status".to_string(), serde_json::json!("active"));

    update_note_frontmatter(&entry, updates, &content_hash(original)).expect("update");

    let updated = fs::read_to_string(&entry.path).expect("read");
    assert_eq!(
        updated,
        original.replace("---\nbody\n", "status: active\n---\nbody\n"),
        "the added key is the only difference, comment included: {updated}"
    );
}

#[test]
fn update_note_frontmatter_deletes_only_the_lines_the_key_owned() {
    let tmp = TempDir::new().expect("tempdir");
    let original = concat!(
        "---\n",
        "title: Home\n",
        "tags:\n",
        "  - alpha\n",
        "  - beta\n",
        "\n",
        "# survives the delete above it\n",
        "created: 2026-03-18\n",
        "---\n",
        "body\n",
    );
    let (_index, entry) = frontmatter_entry(tmp.path(), original, "Home");
    let mut updates = serde_json::Map::new();
    updates.insert("tags".to_string(), serde_json::Value::Null);

    update_note_frontmatter(&entry, updates, &content_hash(original)).expect("update");

    assert_eq!(
        fs::read_to_string(&entry.path).expect("read"),
        concat!(
            "---\n",
            "title: Home\n",
            "\n",
            "# survives the delete above it\n",
            "created: 2026-03-18\n",
            "---\n",
            "body\n",
        )
    );
}

#[test]
fn update_note_frontmatter_refuses_a_named_duplicate_key_by_name_without_touching_the_file() {
    let tmp = TempDir::new().expect("tempdir");
    let original = "---\nkeep: first\nkeep: second\nother: value\n---\nbody\n";
    let (_index, entry) = frontmatter_entry(tmp.path(), original, "Home");
    let mut updates = serde_json::Map::new();
    updates.insert("keep".to_string(), serde_json::json!("third"));

    let error = update_note_frontmatter(&entry, updates, &content_hash(original))
        .expect_err("a duplicated key cannot be edited unambiguously");
    let WriteError::InvalidInput(message) = error else {
        panic!("expected an invalid-input refusal, got {error:?}");
    };
    assert!(
        message.contains("'keep'") && message.contains("ambiguous"),
        "the refusal names the key and says why: {message}"
    );
    assert_eq!(
        fs::read_to_string(&entry.path).expect("read"),
        original,
        "a refused call writes nothing"
    );

    // The same note still takes an edit to a key that is not ambiguous, and
    // still reports the duplicate as a quality warning.
    let mut other = serde_json::Map::new();
    other.insert("other".to_string(), serde_json::json!("changed"));
    let outcome =
        update_note_frontmatter(&entry, other, &content_hash(original)).expect("unambiguous key");
    assert!(
        outcome
            .quality_warnings
            .iter()
            .any(|warning| warning.contains("duplicate key")),
        "the duplicate is still warned about: {:?}",
        outcome.quality_warnings
    );
    assert_eq!(
        fs::read_to_string(&entry.path).expect("read"),
        "---\nkeep: first\nkeep: second\nother: changed\n---\nbody\n"
    );
}

#[test]
fn update_note_frontmatter_requires_matching_hash() {
    let tmp = TempDir::new().expect("tempdir");
    let original = "---\na: b\n---\nbody\n";
    let (_index, entry) = frontmatter_entry(tmp.path(), original, "Home");
    let mut updates = serde_json::Map::new();
    updates.insert("a".to_string(), serde_json::json!("c"));
    assert!(matches!(
        update_note_frontmatter(&entry, updates.clone(), "fnv1a64:deadbeef"),
        Err(WriteError::Conflict(_))
    ));
    update_note_frontmatter(&entry, updates, &content_hash(original))
        .expect("stale hash rejected, fresh accepted");
}

#[test]
fn update_note_frontmatter_refuses_invalid_existing_yaml_without_touching_it() {
    let tmp = TempDir::new().expect("tempdir");
    let original = "---\ntags: [broken\n---\nbody\n";
    let (_index, entry) = frontmatter_entry(tmp.path(), original, "Home");
    let mut updates = serde_json::Map::new();
    updates.insert("a".to_string(), serde_json::json!(1));
    let error = update_note_frontmatter(&entry, updates, &content_hash(original))
        .expect_err("malformed existing frontmatter must fail loudly");
    assert!(
        matches!(error, WriteError::InvalidInput(_)),
        "got {error:?}"
    );
    assert_eq!(fs::read_to_string(&entry.path).expect("read"), original);
}

#[cfg(unix)]
#[test]
fn attachment_overwrite_rejects_a_symlink_destination_without_touching_its_target() {
    use std::os::unix::fs::symlink;

    let vault = TempDir::new().expect("vault");
    let sentinel = vault.path().join("outside.txt");
    fs::write(&sentinel, "do not change").expect("sentinel");
    symlink(&sentinel, vault.path().join("image.png")).expect("attachment link");

    let error = import_attachment_bytes(vault.path(), "image.png", b"new image", 1024, true)
        .expect_err("an overwrite must not follow a symlink destination");

    assert!(
        matches!(error, WriteError::InvalidInput(_)),
        "got {error:?}"
    );
    assert_eq!(fs::read_to_string(&sentinel).unwrap(), "do not change");
}

#[test]
fn write_quality_normalizes_safe_markdown_formatting() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let catalog = build(root);
    let outcome =
        create_note(root, "Quality", "# Quality\r\nBody", false, &catalog).expect("create");

    assert_eq!(
        fs::read_to_string(root.join("Quality.md")).expect("read"),
        "# Quality\nBody\n"
    );
    assert_eq!(
        outcome.quality_warnings,
        vec![
            "normalized CRLF/CR line endings to LF".to_string(),
            "added final newline".to_string()
        ]
    );
    assert_eq!(
        outcome.content_hash,
        Some(content_hash("# Quality\nBody\n"))
    );
}

#[test]
fn write_quality_reports_frontmatter_warnings() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let catalog = build(root);
    let outcome = create_note(
        root,
        "Quality",
        "---\ntags: [a]\ntags: [b]\n# Missing close\n",
        false,
        &catalog,
    )
    .expect("create");

    assert_eq!(
        outcome.quality_warnings,
        vec![
            "frontmatter has duplicate key: tags".to_string(),
            "frontmatter opening marker has no closing marker".to_string(),
        ]
    );
}

#[test]
fn write_quality_rejects_nul_bytes() {
    let tmp = TempDir::new().expect("tempdir");
    let catalog = build(tmp.path());
    assert!(matches!(
        create_note(tmp.path(), "Bad", "hello\0world", false, &catalog),
        Err(WriteError::InvalidInput(message)) if message.contains("NUL")
    ));
    assert!(!tmp.path().join("Bad.md").exists());
}

#[test]
fn edit_note_replaces_unique_string() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("Home.md");
    fs::write(&path, "alpha beta gamma").expect("write");
    let index = build(tmp.path());
    let entry = index.find_by_slug("home").expect("home");

    let outcome = edit_note(
        entry,
        "beta",
        "BETA",
        &content_hash("alpha beta gamma"),
        false,
    )
    .expect("edit");

    // The note had no final newline and the edit did not touch its end, so it
    // still has none (ADR-22, #316).
    assert_eq!(fs::read_to_string(&path).expect("read"), "alpha BETA gamma");
    assert_eq!(outcome.content_hash, Some(content_hash("alpha BETA gamma")));
    assert!(outcome.quality_warnings.is_empty());
}

#[test]
fn edit_note_rejects_missing_string() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("Home.md");
    fs::write(&path, "alpha").expect("write");
    let index = build(tmp.path());
    let entry = index.find_by_slug("home").expect("home");

    assert!(matches!(
        edit_note(entry, "missing", "x", &content_hash("alpha"), false),
        Err(WriteError::InvalidInput(_))
    ));
    assert_eq!(fs::read_to_string(&path).expect("read"), "alpha");
}

#[test]
fn edit_note_rejects_ambiguous_match_without_replace_all() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("Home.md");
    fs::write(&path, "x and x").expect("write");
    let index = build(tmp.path());
    let entry = index.find_by_slug("home").expect("home");

    assert!(matches!(
        edit_note(entry, "x", "y", &content_hash("x and x"), false),
        Err(WriteError::Conflict(_))
    ));
    assert_eq!(fs::read_to_string(&path).expect("read"), "x and x");
}

#[test]
fn edit_note_replace_all_replaces_every_occurrence() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("Home.md");
    fs::write(&path, "x x x").expect("write");
    let index = build(tmp.path());
    let entry = index.find_by_slug("home").expect("home");

    edit_note(entry, "x", "y", &content_hash("x x x"), true).expect("edit");

    assert_eq!(fs::read_to_string(&path).expect("read"), "y y y");
}

#[test]
fn edit_note_requires_matching_hash() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("Home.md");
    fs::write(&path, "alpha").expect("write");
    let index = build(tmp.path());
    let entry = index.find_by_slug("home").expect("home");

    assert!(matches!(
        edit_note(entry, "alpha", "beta", "fnv1a64:deadbeef", false),
        Err(WriteError::Conflict(_))
    ));
    assert_eq!(fs::read_to_string(&path).expect("read"), "alpha");
}

#[test]
fn replace_section_replaces_heading_and_body() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("Home.md");
    let body = "# Title\n\n## One\nfirst\n\n## Two\nsecond\n";
    fs::write(&path, body).expect("write");
    let index = build(tmp.path());
    let entry = index.find_by_slug("home").expect("home");

    replace_section(
        entry,
        "## One",
        SectionMode::Replace,
        "## One\nNEW\n",
        &content_hash(body),
    )
    .expect("replace");

    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "# Title\n\n## One\nNEW\n## Two\nsecond\n"
    );
}

#[test]
fn replace_section_before_inserts_above_heading() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("Home.md");
    let body = "## One\nfirst\n## Two\nsecond\n";
    fs::write(&path, body).expect("write");
    let index = build(tmp.path());
    let entry = index.find_by_slug("home").expect("home");

    replace_section(
        entry,
        "## Two",
        SectionMode::Before,
        "## Inserted\nx\n",
        &content_hash(body),
    )
    .expect("replace");

    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "## One\nfirst\n## Inserted\nx\n## Two\nsecond\n"
    );
}

#[test]
fn replace_section_after_inserts_below_section() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("Home.md");
    let body = "## One\nfirst\n## Two\nsecond\n";
    fs::write(&path, body).expect("write");
    let index = build(tmp.path());
    let entry = index.find_by_slug("home").expect("home");

    replace_section(
        entry,
        "## One",
        SectionMode::After,
        "## Inserted\nx\n",
        &content_hash(body),
    )
    .expect("replace");

    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "## One\nfirst\n## Inserted\nx\n## Two\nsecond\n"
    );
}

#[test]
fn replace_section_ignores_heading_inside_code_fence() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("Home.md");
    let body = "## Real\nbefore\n```\n## Fake\n```\nafter\n## Next\nx\n";
    fs::write(&path, body).expect("write");
    let index = build(tmp.path());
    let entry = index.find_by_slug("home").expect("home");

    replace_section(
        entry,
        "## Real",
        SectionMode::Replace,
        "## Real\nNEW\n",
        &content_hash(body),
    )
    .expect("replace");

    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "## Real\nNEW\n## Next\nx\n"
    );
}

#[test]
fn replace_section_rejects_missing_heading() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("Home.md");
    let body = "## One\nfirst\n";
    fs::write(&path, body).expect("write");
    let index = build(tmp.path());
    let entry = index.find_by_slug("home").expect("home");

    assert!(matches!(
        replace_section(
            entry,
            "## Missing",
            SectionMode::Replace,
            "x",
            &content_hash(body),
        ),
        Err(WriteError::HeadingNotFound(_))
    ));
    assert_eq!(fs::read_to_string(&path).expect("read"), body);
}

#[test]
fn replace_section_never_targets_a_frontmatter_comment() {
    for mode in [
        SectionMode::Replace,
        SectionMode::Before,
        SectionMode::After,
    ] {
        let body = "---\ntitle: W\n# status: draft\ntags: [a]\n---\nIntro\n\n## Log\nMonday\n";
        let (tmp, path, entry) = partial_write_note(body);
        let error = replace_section(
            &entry,
            "# status: draft",
            mode,
            "# status: draft\nnew\n",
            &content_hash(body),
        )
        .expect_err("YAML comment is not a section");
        assert!(matches!(error, WriteError::HeadingNotFound(_)));
        assert_eq!(fs::read(&path).expect("read"), body.as_bytes());
        drop(tmp);
    }
}

#[test]
fn replace_section_edits_only_the_body_when_yaml_has_the_same_heading() {
    for ending in ["\n", "\r\n"] {
        for (mode, expected_section) in [
            (SectionMode::Replace, "# Tasks\nnew\n"),
            (SectionMode::Before, "# Tasks\nnew\n# Tasks\nold\n"),
            (SectionMode::After, "# Tasks\nold\n# Tasks\nnew\n"),
        ] {
            let prefix = "---\ntitle: W\n# Tasks\n# ```\ntags: [a]\n---\nIntro\n\n";
            let suffix = "# Later\nkeep";
            let body = format!("{prefix}# Tasks\nold\n{suffix}").replace('\n', ending);
            let (_tmp, path, entry) = partial_write_note(&body);
            replace_section(
                &entry,
                "# Tasks",
                mode,
                "# Tasks\nnew\n",
                &content_hash(&body),
            )
            .expect("only the body heading matches");
            assert_eq!(
                fs::read(&path).expect("read"),
                format!("{prefix}{expected_section}{suffix}")
                    .replace('\n', ending)
                    .as_bytes()
            );
        }
    }
}

#[test]
fn replace_section_keeps_indented_code_with_the_section_it_replaces() {
    let body = "# Setup\n\nRun this:\n\n    # install the deps\n\t# tabbed code\n    ```sh\n    echo done\n\n   # Usage\nkeep\n";
    let (_tmp, path, entry) = partial_write_note(body);
    replace_section(
        &entry,
        "# Setup",
        SectionMode::Replace,
        "# Setup\nnew\n",
        &content_hash(body),
    )
    .expect("replace the entire section including its code");
    assert_eq!(
        fs::read(&path).expect("read"),
        b"# Setup\nnew\n   # Usage\nkeep\n"
    );
}

#[test]
fn replace_section_rejects_duplicate_heading() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("Home.md");
    let body = "## Dup\na\n## Dup\nb\n";
    fs::write(&path, body).expect("write");
    let index = build(tmp.path());
    let entry = index.find_by_slug("home").expect("home");

    assert!(matches!(
        replace_section(
            entry,
            "## Dup",
            SectionMode::Replace,
            "x",
            &content_hash(body),
        ),
        Err(WriteError::Conflict(_))
    ));
    assert_eq!(fs::read_to_string(&path).expect("read"), body);
}

/// A CRLF note used by the partial-write line-ending tests (#316).
const CRLF_NOTE: &str =
    "# Title\r\nline one\r\n\r\n## Section\r\nold body\r\n\r\n## Last\r\nend\r\n";

/// Write `body` as `Home.md` in a fresh Vault and return the tempdir, the
/// note's path, and its entry.
fn partial_write_note(body: &str) -> (TempDir, std::path::PathBuf, crate::vault::NoteEntry) {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("Home.md");
    fs::write(&path, body).expect("write");
    let index = build(tmp.path());
    let entry = index.find_by_slug("home").expect("home").clone();
    (tmp, path, entry)
}

#[test]
fn edit_note_on_a_crlf_note_swaps_only_the_replaced_text() {
    let (_tmp, path, entry) = partial_write_note(CRLF_NOTE);

    let outcome = edit_note(
        &entry,
        "line one",
        "line ONE\nline two",
        &content_hash(CRLF_NOTE),
        false,
    )
    .expect("edit");

    let expected = CRLF_NOTE.replace("line one", "line ONE\r\nline two");
    assert_eq!(fs::read_to_string(&path).expect("read"), expected);
    assert_eq!(outcome.content_hash, Some(content_hash(&expected)));
    assert_eq!(
        outcome.quality_warnings,
        vec!["converted line endings in the supplied text to CRLF to match the note".to_string()]
    );
}

#[test]
fn edit_note_without_line_breaks_in_the_new_text_reports_nothing() {
    let (_tmp, path, entry) = partial_write_note(CRLF_NOTE);

    let outcome = edit_note(
        &entry,
        "old body",
        "new body",
        &content_hash(CRLF_NOTE),
        false,
    )
    .expect("edit");

    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        CRLF_NOTE.replace("old body", "new body")
    );
    assert!(outcome.quality_warnings.is_empty());
}

#[test]
fn replace_section_on_a_crlf_note_leaves_every_byte_outside_the_section() {
    let cases = [
        (
            SectionMode::Replace,
            "# Title\r\nline one\r\n\r\n## Section\r\nnew body\r\n## Last\r\nend\r\n",
        ),
        (
            SectionMode::Before,
            "# Title\r\nline one\r\n\r\n## Section\r\nnew body\r\n## Section\r\nold body\r\n\r\n## Last\r\nend\r\n",
        ),
        (
            SectionMode::After,
            "# Title\r\nline one\r\n\r\n## Section\r\nold body\r\n\r\n## Section\r\nnew body\r\n## Last\r\nend\r\n",
        ),
    ];
    for (mode, expected) in cases {
        let (_tmp, path, entry) = partial_write_note(CRLF_NOTE);

        let outcome = replace_section(
            &entry,
            "## Section",
            mode,
            "## Section\nnew body\n",
            &content_hash(CRLF_NOTE),
        )
        .expect("replace");

        assert_eq!(
            fs::read_to_string(&path).expect("read"),
            expected,
            "{mode:?}"
        );
        assert_eq!(
            outcome.content_hash,
            Some(content_hash(expected)),
            "{mode:?}"
        );
        assert_eq!(
            outcome.quality_warnings,
            vec![
                "converted line endings in the supplied text to CRLF to match the note".to_string()
            ],
            "{mode:?}"
        );
    }
}

#[test]
fn append_note_on_a_crlf_note_keeps_the_existing_bytes_and_appends_in_crlf() {
    let (_tmp, path, entry) = partial_write_note(CRLF_NOTE);

    let outcome = append_note(&entry, "more\nlines\n", &content_hash(CRLF_NOTE)).expect("append");

    let written = fs::read_to_string(&path).expect("read");
    assert_eq!(written, format!("{CRLF_NOTE}more\r\nlines\r\n"));
    assert_eq!(outcome.content_hash, Some(content_hash(&written)));
    assert_eq!(
        outcome.quality_warnings,
        vec!["converted line endings in the supplied text to CRLF to match the note".to_string()]
    );
}

#[test]
fn partial_writes_on_an_earlier_part_leave_a_missing_final_newline_missing() {
    let body = "## One\nfirst\n## Two\nsecond";

    let (_tmp, path, entry) = partial_write_note(body);
    let outcome = edit_note(&entry, "first", "FIRST", &content_hash(body), false).expect("edit");
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "## One\nFIRST\n## Two\nsecond"
    );
    assert!(outcome.quality_warnings.is_empty());

    let (_tmp, path, entry) = partial_write_note(body);
    let outcome = replace_section(
        &entry,
        "## One",
        SectionMode::Replace,
        "## One\nNEW\n",
        &content_hash(body),
    )
    .expect("replace");
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "## One\nNEW\n## Two\nsecond"
    );
    assert!(outcome.quality_warnings.is_empty());
}

#[test]
fn append_note_reports_the_separator_and_final_line_ending_it_adds() {
    let body = "# Note\nlast line";
    let (_tmp, path, entry) = partial_write_note(body);

    let outcome = append_note(&entry, "appended", &content_hash(body)).expect("append");

    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "# Note\nlast line\nappended\n"
    );
    assert_eq!(
        outcome.quality_warnings,
        vec![
            "added a line break before the supplied text".to_string(),
            "added a line break after the supplied text".to_string(),
        ]
    );
}

#[test]
fn append_note_to_an_empty_note_adds_no_separator() {
    let (_tmp, path, entry) = partial_write_note("");

    let outcome = append_note(&entry, "first\n", &content_hash("")).expect("append");

    assert_eq!(fs::read_to_string(&path).expect("read"), "first\n");
    assert!(outcome.quality_warnings.is_empty());
}

#[test]
fn replace_section_reports_the_line_break_it_adds_after_the_supplied_text() {
    let body = "## One\nfirst\n## Two\nsecond\n";
    let (_tmp, path, entry) = partial_write_note(body);

    let outcome = replace_section(
        &entry,
        "## One",
        SectionMode::Replace,
        "## One\nNEW",
        &content_hash(body),
    )
    .expect("replace");

    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "## One\nNEW\n## Two\nsecond\n"
    );
    assert_eq!(
        outcome.quality_warnings,
        vec!["added a line break after the supplied text".to_string()]
    );
}

#[test]
fn replace_section_at_the_end_keeps_whether_the_note_ended_with_a_line_break() {
    let body = "## One\nfirst\n## Two\nsecond\n";
    let (_tmp, path, entry) = partial_write_note(body);
    replace_section(
        &entry,
        "## Two",
        SectionMode::Replace,
        "## Two\nNEW",
        &content_hash(body),
    )
    .expect("replace");
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "## One\nfirst\n## Two\nNEW\n"
    );

    let body = "## One\nfirst\n## Two\nsecond";
    let (_tmp, path, entry) = partial_write_note(body);
    let outcome = replace_section(
        &entry,
        "## Two",
        SectionMode::Replace,
        "## Two\nNEW",
        &content_hash(body),
    )
    .expect("replace");
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "## One\nfirst\n## Two\nNEW"
    );
    assert!(outcome.quality_warnings.is_empty());
}

#[test]
fn partial_writes_on_an_lf_note_convert_crlf_input_to_lf() {
    let body = "# Title\nline one\n## Section\nold\n";

    let (_tmp, path, entry) = partial_write_note(body);
    let outcome =
        edit_note(&entry, "line one", "a\r\nb", &content_hash(body), false).expect("edit");
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "# Title\na\nb\n## Section\nold\n"
    );
    assert_eq!(
        outcome.quality_warnings,
        vec!["converted line endings in the supplied text to LF to match the note".to_string()]
    );

    let (_tmp, path, entry) = partial_write_note(body);
    replace_section(
        &entry,
        "## Section",
        SectionMode::Replace,
        "## Section\r\nnew\r\n",
        &content_hash(body),
    )
    .expect("replace");
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "# Title\nline one\n## Section\nnew\n"
    );

    let (_tmp, path, entry) = partial_write_note(body);
    append_note(&entry, "x\r\ny\r", &content_hash(body)).expect("append");
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        format!("{body}x\ny\n")
    );
}

#[test]
fn partial_writes_on_a_mixed_note_keep_untouched_endings_and_follow_the_majority() {
    // Two CRLF breaks against one lone LF: CRLF is the majority.
    let body = "one\r\ntwo\nthree\r\n";
    let (_tmp, path, entry) = partial_write_note(body);
    edit_note(&entry, "two", "2a\n2b", &content_hash(body), false).expect("edit");
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "one\r\n2a\r\n2b\nthree\r\n"
    );

    // One CRLF against two lone LFs: LF is the majority.
    let body = "one\ntwo\r\nthree\n";
    let (_tmp, path, entry) = partial_write_note(body);
    append_note(&entry, "four\r\nfive\r\n", &content_hash(body)).expect("append");
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "one\ntwo\r\nthree\nfour\nfive\n"
    );

    // A tie means LF.
    let body = "one\r\ntwo\nthree";
    let (_tmp, path, entry) = partial_write_note(body);
    edit_note(&entry, "three", "3a\r\n3b", &content_hash(body), false).expect("edit");
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "one\r\ntwo\n3a\n3b"
    );
}

#[test]
fn partial_writes_leave_a_stray_lone_cr_outside_the_replaced_text() {
    let body = "keep\rthis\r\nchange me\r\n";
    let (_tmp, path, entry) = partial_write_note(body);
    edit_note(&entry, "change me", "changed", &content_hash(body), false).expect("edit");
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "keep\rthis\r\nchanged\r\n"
    );
}

#[test]
fn append_note_adds_no_separator_after_a_last_line_ending_in_a_lone_cr() {
    let body = "# Note\nlast\r";
    let (_tmp, path, entry) = partial_write_note(body);

    let outcome = append_note(&entry, "more\n", &content_hash(body)).expect("append");

    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "# Note\nlast\rmore\n"
    );
    assert!(outcome.quality_warnings.is_empty());
}

#[test]
fn replace_section_before_and_after_at_the_end_of_a_note_with_no_final_newline() {
    let body = "## One\nfirst\n## Two\nsecond";

    let (_tmp, path, entry) = partial_write_note(body);
    let outcome = replace_section(
        &entry,
        "## Two",
        SectionMode::After,
        "## Three\nthird",
        &content_hash(body),
    )
    .expect("after");
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "## One\nfirst\n## Two\nsecond\n## Three\nthird"
    );
    assert_eq!(
        outcome.quality_warnings,
        vec!["added a line break before the supplied text".to_string()]
    );

    let (_tmp, path, entry) = partial_write_note(body);
    replace_section(
        &entry,
        "## Two",
        SectionMode::Before,
        "## Inserted\nx\n",
        &content_hash(body),
    )
    .expect("before");
    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "## One\nfirst\n## Inserted\nx\n## Two\nsecond"
    );
}

#[test]
fn edit_note_replace_all_on_a_crlf_note_writes_every_replacement_in_crlf() {
    let body = "x\r\nmid\r\nx\r\n";
    let (_tmp, path, entry) = partial_write_note(body);

    edit_note(&entry, "x", "a\nb", &content_hash(body), true).expect("edit");

    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "a\r\nb\r\nmid\r\na\r\nb\r\n"
    );
}

#[test]
fn replace_section_on_a_mixed_note_keeps_untouched_endings() {
    // Three CRLF breaks against two lone LFs: CRLF is the majority.
    let body = "# T\r\nintro\n## S\r\nold\n## Next\r\nend";
    let (_tmp, path, entry) = partial_write_note(body);

    replace_section(
        &entry,
        "## S",
        SectionMode::Replace,
        "## S\nnew\n",
        &content_hash(body),
    )
    .expect("replace");

    assert_eq!(
        fs::read_to_string(&path).expect("read"),
        "# T\r\nintro\n## S\r\nnew\r\n## Next\r\nend"
    );
}

#[test]
fn replace_section_with_empty_content_removes_the_section_and_adds_nothing() {
    let body = "## One\nfirst\n## Two\nsecond\n";
    let (_tmp, path, entry) = partial_write_note(body);

    let outcome = replace_section(
        &entry,
        "## One",
        SectionMode::Replace,
        "",
        &content_hash(body),
    )
    .expect("replace");

    assert_eq!(fs::read_to_string(&path).expect("read"), "## Two\nsecond\n");
    assert!(outcome.quality_warnings.is_empty());
}

#[test]
fn create_note_still_normalises_the_whole_note() {
    let tmp = TempDir::new().expect("tempdir");
    let catalog = build(tmp.path());

    let outcome = create_note(tmp.path(), "Fresh", "a\r\nb\rc", false, &catalog).expect("create");

    assert_eq!(
        fs::read_to_string(tmp.path().join("Fresh.md")).expect("read"),
        "a\nb\nc\n"
    );
    assert_eq!(
        outcome.quality_warnings,
        vec![
            "normalized CRLF/CR line endings to LF".to_string(),
            "added final newline".to_string()
        ]
    );
}

#[test]
fn partial_writes_refuse_nul_bytes_in_the_supplied_text() {
    let body = "## One\nfirst\n";
    let (_tmp, path, entry) = partial_write_note(body);
    let hash = content_hash(body);

    for result in [
        edit_note(&entry, "first", "a\0b", &hash, false),
        replace_section(&entry, "## One", SectionMode::Replace, "a\0b", &hash),
        append_note(&entry, "a\0b", &hash),
    ] {
        assert!(matches!(
            result,
            Err(WriteError::InvalidInput(message)) if message.contains("NUL")
        ));
    }
    assert_eq!(fs::read_to_string(&path).expect("read"), body);
}

#[test]
fn partial_writes_on_a_crlf_note_still_report_frontmatter_warnings() {
    let body = "---\r\ntags: [a]\r\ntags: [b]\r\n---\r\nbody\r\n";
    let (_tmp, _path, entry) = partial_write_note(body);

    let outcome = edit_note(&entry, "body", "text", &content_hash(body), false).expect("edit");

    assert_eq!(
        outcome.quality_warnings,
        vec!["frontmatter has duplicate key: tags".to_string()]
    );
}

#[test]
fn update_note_still_normalises_the_whole_note() {
    let (_tmp, path, entry) = partial_write_note(CRLF_NOTE);

    let outcome = update_note(&entry, "# New\r\nbody", &content_hash(CRLF_NOTE)).expect("update");

    assert_eq!(fs::read_to_string(&path).expect("read"), "# New\nbody\n");
    assert_eq!(
        outcome.quality_warnings,
        vec![
            "normalized CRLF/CR line endings to LF".to_string(),
            "added final newline".to_string()
        ]
    );
}

#[test]
fn move_note_rewrites_backlinks_and_moves_referenced_assets() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes")).expect("mkdir");
    fs::write(root.join("Notes/Target.md"), "body\n![](image.png)").expect("target");
    fs::write(root.join("Notes/image.png"), "png").expect("asset");
    fs::create_dir_all(root.join("Other")).expect("other dir");
    fs::write(
        root.join("Backlink.md"),
        "[[Target|Alias]] and ![](Notes/image.png) and `[[Target]]`\n```\n[[Target]]\n![](Notes/image.png)\n```",
    )
    .expect("backlink");
    fs::write(
        root.join("Other/Shared.md"),
        "shared ![](../Notes/image.png) and `![](../Notes/image.png)`",
    )
    .expect("shared");
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");

    let outcome = move_or_rename_note(
        root,
        &index,
        entry,
        "Archive/Renamed.md",
        &content_hash("body\n![](image.png)"),
    )
    .expect("move");

    assert_eq!(outcome.rewritten_notes, 2);
    assert_eq!(outcome.moved_assets, 1);
    assert!(root.join("Archive/Renamed.md").exists());
    assert!(root.join("Archive/image.png").exists());
    let backlink = fs::read_to_string(root.join("Backlink.md")).expect("read");
    assert!(backlink.contains("[[Renamed|Alias]]"));
    assert!(backlink.contains("![](Archive/image.png)"));
    assert!(backlink.contains("`[[Target]]`"));
    assert!(backlink.contains("```\n[[Target]]\n![](Notes/image.png)\n```"));
    let shared = fs::read_to_string(root.join("Other/Shared.md")).expect("shared");
    assert!(shared.contains("![](../Archive/image.png)"));
    assert!(shared.contains("`![](../Notes/image.png)`"));
}

#[test]
fn archive_note_moves_to_archive_prefix_and_leaves_a_bare_title_backlink_bare() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("40-reference")).expect("mkdir");
    fs::write(root.join("40-reference/Idea.md"), "body").expect("target");
    fs::write(root.join("Backlink.md"), "See [[Idea]]").expect("backlink");
    let index = build(root);
    let entry = index.find_by_slug("idea").expect("idea");

    let outcome =
        archive_note(root, &index, entry, "90-archive/", &content_hash("body")).expect("archive");

    assert_eq!(outcome.relative_path, Some("90-archive/Idea".to_string()));
    // The note keeps its title, so the bare-title link already reads true and
    // no note needs rewriting at all (#235).
    assert_eq!(outcome.rewritten_notes, 0);
    assert!(!root.join("40-reference/Idea.md").exists());
    assert!(root.join("90-archive/Idea.md").exists());
    assert_eq!(
        fs::read_to_string(root.join("Backlink.md")).expect("backlink"),
        "See [[Idea]]"
    );
}

#[test]
fn archive_note_rewrites_a_path_qualified_backlink_to_the_archived_path() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("40-reference")).expect("mkdir");
    fs::write(root.join("40-reference/Idea.md"), "body").expect("target");
    fs::write(root.join("Backlink.md"), "See [[40-reference/Idea]]").expect("backlink");
    let index = build(root);
    let entry = index.find_by_slug("idea").expect("idea");

    let outcome =
        archive_note(root, &index, entry, "90-archive/", &content_hash("body")).expect("archive");

    assert_eq!(outcome.rewritten_notes, 1);
    assert_eq!(
        fs::read_to_string(root.join("Backlink.md")).expect("backlink"),
        "See [[90-archive/Idea]]"
    );
}

#[test]
fn delete_note_moves_note_and_assets_to_trash_and_leaves_backlinks() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("Target.md"), "body ![](asset.pdf)").expect("target");
    fs::write(root.join("asset.pdf"), "pdf").expect("asset");
    // Backlink names the note but not its asset: a root note's asset that
    // another note uses stays put (#701), which the root-note tests below
    // cover.
    fs::write(root.join("Backlink.md"), "before [[Target]] after").expect("backlink");
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");

    let outcome =
        delete_note(root, &index, entry, &content_hash("body ![](asset.pdf)")).expect("delete");

    let trash = outcome.trashed_path.expect("trash path");
    assert!(!root.join("Target.md").exists());
    assert!(root.join(format!("{trash}.md")).exists());
    assert!(root.join(".hatchdoor-trash/asset.pdf").exists());
    let backlink = fs::read_to_string(root.join("Backlink.md")).expect("backlink");
    assert_eq!(backlink, "before [[Target]] after");
    assert_eq!(outcome.rewritten_notes, 0);
}

/// ADR-11 as amended in #848: a delete leaves links to the note as written.
#[test]
fn delete_leaves_every_kind_of_link_to_the_note_byte_for_byte() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let target = "body ![](image.png)";
    fs::create_dir_all(root.join("Notes")).expect("notes");
    fs::write(root.join("Notes/Plan v1.2.md"), target).expect("target");
    fs::write(root.join("Notes/image.png"), "png").expect("asset");
    let linker = concat!(
        "[[Plan v1.2]] and [[ Plan v1.2 |the plan]] and [[Notes/Plan v1.2#Goals]]\r\n",
        "![[Plan v1.2]] and ![[ Plan v1.2 ]]\n",
        "[the plan](Notes/Plan%20v1.2.md \"t\") and [again][p]\n",
        "| [[Plan v1.2\\|cell]] |\n",
        "[p]: <Notes/Plan v1.2.md>\n",
    );
    fs::write(root.join("Linker.md"), linker).expect("linker");
    let index = build(root);
    let entry = index.resolve_wikilink("Plan v1.2").expect("target entry");

    let outcome = delete_note(root, &index, entry, &content_hash(target)).expect("delete");

    // The asset that travels makes the planner read every other note.
    assert_eq!(outcome.moved_assets, 1);
    assert_eq!(outcome.rewritten_notes, 0);
    assert_eq!(
        fs::read_to_string(root.join("Linker.md")).expect("linker"),
        linker
    );
}

#[test]
fn delete_note_does_not_move_already_trashed_attachment_again() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes/Media")).expect("media");
    fs::write(root.join("Notes/Target.md"), "body ![](Media/image.png)").expect("target");
    fs::write(root.join("Notes/Media/image.png"), "png").expect("asset");

    let index = build(root);
    delete_attachment(root, &index, "Notes/Media/image.png").expect("delete attachment");
    let rewritten = fs::read_to_string(root.join("Notes/Target.md")).expect("target");
    assert!(rewritten.contains("![](../.hatchdoor-trash/Notes/Media/image.png)"));

    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");
    let outcome = delete_note(root, &index, entry, &content_hash(&rewritten)).expect("delete note");

    assert_eq!(outcome.moved_assets, 0);
    assert!(root.join(".hatchdoor-trash/Notes/Media/image.png").exists());
    assert!(
        !root
            .join(".hatchdoor-trash/.hatchdoor-trash/Notes/Media/image.png")
            .exists()
    );
    assert!(root.join(".hatchdoor-trash/Notes/Target.md").exists());
}

/// A short JPEG header followed by bytes that are not valid UTF-8, standing in
/// for a real image the way the ASCII `"png"` fixtures never did (#220). Shared
/// with the `fs_ops` tests so both levels exercise the same bytes.
pub(super) const BINARY_ASSET: &[u8] = &[
    0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0xFE, 0xFF, 0x80,
];

#[test]
fn move_attachment_carries_bytes_that_are_not_valid_utf8() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Media")).expect("media");
    fs::write(root.join("Media/photo.jpg"), BINARY_ASSET).expect("asset");
    fs::write(root.join("Note.md"), "![](Media/photo.jpg)").expect("note");
    let index = build(root);

    move_attachment(root, &index, "Media/photo.jpg", "Archive/photo.jpg").expect("move attachment");

    assert!(!root.join("Media/photo.jpg").exists());
    assert_eq!(
        fs::read(root.join("Archive/photo.jpg")).expect("moved asset"),
        BINARY_ASSET
    );
    assert_eq!(
        fs::read_to_string(root.join("Note.md")).expect("note"),
        "![](Archive/photo.jpg)"
    );
}

#[test]
fn rename_attachment_keeps_bytes_that_are_not_valid_utf8() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Media")).expect("media");
    fs::write(root.join("Media/photo.jpg"), BINARY_ASSET).expect("asset");
    fs::write(root.join("Note.md"), "![](Media/photo.jpg)").expect("note");
    let index = build(root);

    rename_attachment(root, &index, "Media/photo.jpg", "cover.jpg").expect("rename attachment");

    assert!(!root.join("Media/photo.jpg").exists());
    assert_eq!(
        fs::read(root.join("Media/cover.jpg")).expect("renamed asset"),
        BINARY_ASSET
    );
    assert_eq!(
        fs::read_to_string(root.join("Note.md")).expect("note"),
        "![](Media/cover.jpg)"
    );
}

#[test]
fn delete_attachment_trashes_bytes_that_are_not_valid_utf8() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Media")).expect("media");
    fs::write(root.join("Media/photo.jpg"), BINARY_ASSET).expect("asset");
    fs::write(root.join("Note.md"), "![](Media/photo.jpg)").expect("note");
    let index = build(root);

    let outcome = delete_attachment(root, &index, "Media/photo.jpg").expect("delete attachment");

    let trashed = outcome.trashed_path.expect("trash path");
    assert!(!root.join("Media/photo.jpg").exists());
    assert_eq!(
        fs::read(root.join(&trashed)).expect("trashed asset"),
        BINARY_ASSET
    );
}

#[test]
fn move_note_carries_a_sibling_asset_whose_bytes_are_not_valid_utf8() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes")).expect("notes");
    fs::write(root.join("Notes/Target.md"), "body\n![](photo.jpg)").expect("target");
    fs::write(root.join("Notes/photo.jpg"), BINARY_ASSET).expect("asset");
    fs::write(root.join("Backlink.md"), "![](Notes/photo.jpg) [[Target]]").expect("backlink");
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");

    let outcome = move_or_rename_note(
        root,
        &index,
        entry,
        "Archive/Renamed.md",
        &content_hash("body\n![](photo.jpg)"),
    )
    .expect("move a note holding a binary attachment");

    assert_eq!(outcome.moved_assets, 1);
    assert!(root.join("Archive/Renamed.md").exists());
    assert_eq!(
        fs::read(root.join("Archive/photo.jpg")).expect("moved asset"),
        BINARY_ASSET
    );
    let backlink = fs::read_to_string(root.join("Backlink.md")).expect("backlink");
    assert!(backlink.contains("![](Archive/photo.jpg)"));
    assert!(backlink.contains("[[Renamed]]"));
}

/// A note in `Notes/` holding one attachment whose bytes are not valid UTF-8.
fn note_with_a_binary_asset(root: &Path) {
    fs::create_dir_all(root.join("Notes")).expect("notes");
    fs::write(root.join("Notes/Target.md"), BINARY_ASSET_NOTE).expect("target");
    fs::write(root.join("Notes/photo.jpg"), BINARY_ASSET).expect("asset");
}

const BINARY_ASSET_NOTE: &str = "body ![](photo.jpg)";

#[test]
fn archive_note_carries_an_asset_whose_bytes_are_not_valid_utf8() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    note_with_a_binary_asset(root);
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");

    archive_note(
        root,
        &index,
        entry,
        "90-archive/",
        &content_hash(BINARY_ASSET_NOTE),
    )
    .expect("archive a note holding a binary attachment");

    assert!(!root.join("Notes/photo.jpg").exists());
    assert_eq!(
        fs::read(root.join("90-archive/photo.jpg")).expect("archived asset"),
        BINARY_ASSET
    );
}

#[test]
fn delete_note_trashes_an_asset_whose_bytes_are_not_valid_utf8() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    note_with_a_binary_asset(root);
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");

    delete_note(root, &index, entry, &content_hash(BINARY_ASSET_NOTE))
        .expect("delete a note holding a binary attachment");

    assert!(!root.join("Notes/photo.jpg").exists());
    assert_eq!(
        fs::read(root.join(".hatchdoor-trash/Notes/photo.jpg")).expect("trashed asset"),
        BINARY_ASSET
    );
}

#[test]
fn move_note_reports_a_stale_hash_as_a_changed_note_not_an_unsafe_source() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes")).expect("notes");
    fs::write(root.join("Notes/Target.md"), "body").expect("target");
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");

    let error = move_or_rename_note(
        root,
        &index,
        entry,
        "Archive/Target.md",
        &content_hash("something else"),
    )
    .expect_err("a stale hash must refuse the move");

    let WriteError::Conflict(message) = error else {
        panic!("expected a conflict");
    };
    assert!(
        message.contains("note changed since it was read"),
        "the optimistic-concurrency failure must stay distinct from an unsafe source: {message}"
    );
    assert!(root.join("Notes/Target.md").exists());
    assert!(!root.join("Archive/Target.md").exists());
}

#[test]
fn note_move_compensates_failures_after_every_completed_phase() {
    use super::types::MutationPhase;

    for failed_phase in [
        MutationPhase::Note,
        MutationPhase::Asset,
        MutationPhase::Rewrite,
    ] {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path();
        fs::create_dir_all(root.join("Notes")).expect("notes");
        fs::write(root.join("Notes/Target.md"), "body\n![](image.png)").expect("target");
        fs::write(root.join("Notes/image.png"), "original asset").expect("asset");
        fs::write(
            root.join("Backlink.md"),
            "See [[Target]] and ![](Notes/image.png)",
        )
        .expect("backlink");
        let index = build(root);
        let entry = index.find_by_slug("target").expect("target");

        let error = super::notes::move_or_rename_note_with_failure(
            root,
            &index,
            entry,
            "Archive/Target.md",
            &content_hash("body\n![](image.png)"),
            |completed| {
                if completed == failed_phase {
                    Err(WriteError::Io(format!(
                        "injected failure after {completed:?} phase"
                    )))
                } else {
                    Ok(())
                }
            },
        )
        .expect_err("injected phase failure must abort the mutation");

        let WriteError::Io(message) = error else {
            panic!("expected injected I/O error");
        };
        assert!(message.contains("rollback succeeded"));
        assert_eq!(
            fs::read_to_string(root.join("Notes/Target.md")).expect("restored note"),
            "body\n![](image.png)"
        );
        assert_eq!(
            fs::read_to_string(root.join("Notes/image.png")).expect("restored asset"),
            "original asset"
        );
        assert_eq!(
            fs::read_to_string(root.join("Backlink.md")).expect("restored backlink"),
            "See [[Target]] and ![](Notes/image.png)"
        );
        assert!(!root.join("Archive/Target.md").exists());
        assert!(!root.join("Archive/image.png").exists());
    }
}

#[test]
fn attachment_move_compensates_failures_after_every_completed_phase() {
    use super::types::MutationPhase;

    for failed_phase in [MutationPhase::Asset, MutationPhase::Rewrite] {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path();
        fs::create_dir_all(root.join("Media")).expect("media");
        fs::write(root.join("Media/image.png"), "original asset").expect("asset");
        fs::write(root.join("Note.md"), "![](Media/image.png)").expect("note");
        let index = build(root);

        let error = super::attachments::move_attachment_with_failure(
            root,
            &index,
            "Media/image.png",
            "Archive/image.png",
            |completed| {
                if completed == failed_phase {
                    Err(WriteError::Io(format!(
                        "injected failure after {completed:?} phase"
                    )))
                } else {
                    Ok(())
                }
            },
        )
        .expect_err("injected phase failure must abort the mutation");

        let WriteError::Io(message) = error else {
            panic!("expected injected I/O error");
        };
        assert!(message.contains("rollback succeeded"));
        assert_eq!(
            fs::read_to_string(root.join("Media/image.png")).expect("restored asset"),
            "original asset"
        );
        assert_eq!(
            fs::read_to_string(root.join("Note.md")).expect("restored reference"),
            "![](Media/image.png)"
        );
        assert!(!root.join("Archive/image.png").exists());
    }
}

#[test]
fn note_delete_compensates_a_failure_after_rewrites() {
    use super::types::MutationPhase;

    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes")).expect("notes");
    fs::write(root.join("Notes/Target.md"), "body ![](asset.pdf)").expect("target");
    fs::write(root.join("Notes/asset.pdf"), "original asset").expect("asset");
    fs::write(
        root.join("Backlink.md"),
        "before [[Target]] after ![](Notes/asset.pdf)",
    )
    .expect("backlink");
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");

    let error = super::notes::delete_note_with_failure(
        root,
        &index,
        entry,
        &content_hash("body ![](asset.pdf)"),
        |completed| {
            if completed == MutationPhase::Rewrite {
                Err(WriteError::Io(
                    "injected failure after delete rewrites".to_string(),
                ))
            } else {
                Ok(())
            }
        },
    )
    .expect_err("late delete failure must abort");

    let WriteError::Io(message) = error else {
        panic!("expected injected I/O error");
    };
    assert!(message.contains("rollback succeeded"));
    assert_eq!(
        fs::read_to_string(root.join("Notes/Target.md")).expect("restored note"),
        "body ![](asset.pdf)"
    );
    assert_eq!(
        fs::read_to_string(root.join("Notes/asset.pdf")).expect("restored asset"),
        "original asset"
    );
    assert_eq!(
        fs::read_to_string(root.join("Backlink.md")).expect("restored backlink"),
        "before [[Target]] after ![](Notes/asset.pdf)"
    );
    assert!(!root.join(".hatchdoor-trash/Notes/Target.md").exists());
    assert!(!root.join(".hatchdoor-trash/Notes/asset.pdf").exists());
}

#[test]
fn compensation_failure_surfaces_bounded_recovery_details_and_continues_rollback() {
    use super::types::MutationPhase;

    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes")).expect("notes");
    fs::write(root.join("Notes/Target.md"), "body\n![](image.png)").expect("target");
    fs::write(root.join("Notes/image.png"), "original asset").expect("asset");
    fs::write(
        root.join("Backlink.md"),
        "See [[Target]] and ![](Notes/image.png)",
    )
    .expect("backlink");
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");
    let backlink = root.join("Backlink.md");

    let error = super::notes::move_or_rename_note_with_failure(
        root,
        &index,
        entry,
        "Archive/Target.md",
        &content_hash("body\n![](image.png)"),
        |completed| {
            if completed == MutationPhase::Rewrite {
                fs::write(&backlink, "manual concurrent edit")
                    .expect("simulate external replacement");
                Err(WriteError::Io(
                    "injected failure after rewrite phase".to_string(),
                ))
            } else {
                Ok(())
            }
        },
    )
    .expect_err("incomplete compensation must be reported");

    let WriteError::Io(message) = error else {
        panic!("expected recovery-required I/O error");
    };
    assert!(message.contains("recovery required"));
    assert!(message.contains("Backlink.md"));
    assert!(message.contains("restore rewritten note"));
    assert!(
        !message.contains(&root.display().to_string()),
        "adapter-visible details must not contain the absolute vault root: {message}"
    );

    assert_eq!(
        fs::read_to_string(root.join("Notes/Target.md")).expect("restored note"),
        "body\n![](image.png)"
    );
    assert_eq!(
        fs::read_to_string(root.join("Notes/image.png")).expect("restored asset"),
        "original asset"
    );
    assert!(!root.join("Archive/Target.md").exists());
    assert!(!root.join("Archive/image.png").exists());
    assert_eq!(
        fs::read_to_string(backlink).expect("manual edit preserved"),
        "manual concurrent edit",
        "compensation must not overwrite a concurrent manual edit"
    );
}

/// A vault laid out the way Obsidian's default "keep attachments in one place"
/// setting produces: a shared `_system/` folder holding the image, and a note
/// elsewhere embedding it through a parent-relative reference (#225).
fn vault_with_a_shared_attachments_folder(root: &Path) -> String {
    let body = "# B\n![](../_system/image.png)\n";
    fs::create_dir_all(root.join("_system")).expect("system dir");
    fs::write(root.join("_system/image.png"), BINARY_ASSET).expect("asset");
    fs::create_dir_all(root.join("folder-x")).expect("folder-x");
    fs::write(root.join("folder-x/B.md"), body).expect("note");
    body.to_string()
}

/// A note that keeps its picture in a subfolder of its own folder - the layout
/// a rename could not survive before #238.
fn vault_with_an_asset_beside_its_note(root: &Path) -> String {
    let body = "# B\n![](./media/own.png)\n";
    fs::create_dir_all(root.join("folder-x/media")).expect("media dir");
    fs::write(root.join("folder-x/media/own.png"), BINARY_ASSET).expect("own asset");
    fs::write(root.join("folder-x/B.md"), body).expect("note");
    body.to_string()
}

/// Resolve a note's asset reference the way the app does, by the index and then
/// from the note's own folder, so a test asserts the link still points at a
/// real file rather than just matching the string a particular implementation
/// happens to emit.
fn embedded_asset_resolves_to(root: &Path, note_relative_path: &str, asset_relative_path: &str) {
    let note = root.join(note_relative_path);
    let content = fs::read_to_string(&note).expect("read note for reference check");
    let target = content
        .split_once("![](")
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(target, _)| target.to_string())
        .unwrap_or_else(|| panic!("note '{note_relative_path}' has no markdown embed: {content}"));
    let folder = note_relative_path
        .rsplit_once('/')
        .map_or("", |(folder, _)| folder);
    let index = build(root);
    let resolved = index
        .resolve_asset(&target, folder)
        .map_or_else(|| root.join(folder).join(&target), |path| root.join(path))
        .canonicalize()
        .unwrap_or_else(|error| panic!("embed '{target}' does not resolve: {error}"));
    assert_eq!(
        resolved,
        root.join(asset_relative_path)
            .canonicalize()
            .expect("expected asset"),
        "embed '{target}' in '{note_relative_path}' must resolve to '{asset_relative_path}'"
    );
}

#[test]
fn move_note_leaves_an_asset_outside_its_folder_in_place_and_repoints_its_own_reference() {
    // #225: an asset the note merely references must not be dragged along by
    // an ordinary move, and the move must not fail either. Every destination
    // depth is covered because each computes a different relative reference.
    for target in [
        "folder-z/B.md",
        "folder-x/deeper/B.md",
        "B.md",
        "_system/B.md",
    ] {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path();
        let body = vault_with_a_shared_attachments_folder(root);
        let index = build(root);
        let entry = index.find_by_slug("b").expect("b");

        let outcome = move_or_rename_note(root, &index, entry, target, &content_hash(&body))
            .unwrap_or_else(|error| panic!("move to '{target}' must succeed: {error:?}"));

        assert_eq!(
            outcome.moved_assets, 0,
            "an asset outside the note's folder must not travel to '{target}'"
        );
        assert_eq!(
            fs::read(root.join("_system/image.png")).expect("asset stays put"),
            BINARY_ASSET
        );
        embedded_asset_resolves_to(root, target, "_system/image.png");
    }
}

#[test]
fn archive_note_leaves_an_asset_outside_its_folder_in_place() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = vault_with_a_shared_attachments_folder(root);
    let index = build(root);
    let entry = index.find_by_slug("b").expect("b");

    let outcome = archive_note(root, &index, entry, "90-archive/", &content_hash(&body))
        .expect("archive must succeed");

    assert_eq!(outcome.moved_assets, 0);
    assert!(root.join("_system/image.png").exists());
    embedded_asset_resolves_to(root, "90-archive/B.md", "_system/image.png");
}

#[test]
fn delete_note_leaves_an_asset_outside_its_folder_in_place_and_repoints_the_trashed_copy() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = vault_with_a_shared_attachments_folder(root);
    let index = build(root);
    let entry = index.find_by_slug("b").expect("b");

    let outcome = delete_note(root, &index, entry, &content_hash(&body)).expect("delete");

    assert_eq!(outcome.moved_assets, 0);
    assert!(root.join("_system/image.png").exists());
    let trashed = format!("{}.md", outcome.trashed_path.expect("trash path"));
    embedded_asset_resolves_to(root, &trashed, "_system/image.png");
}

#[test]
fn a_note_whose_reference_an_earlier_move_rewrote_can_still_be_moved_archived_and_deleted() {
    // The reporter's chain from #225: A and B share a sibling asset, A moves
    // away and takes the asset with it, and B is left pointing over the folder
    // boundary. B must stay fully mutable from there.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let a_body = "# A\n![](image.png)\n";
    let b_body = "# B\n![](./image.png)\n";
    fs::create_dir_all(root.join("folder-x")).expect("folder-x");
    fs::write(root.join("folder-x/A.md"), a_body).expect("a");
    fs::write(root.join("folder-x/B.md"), b_body).expect("b");
    fs::write(root.join("folder-x/image.png"), BINARY_ASSET).expect("asset");

    let index = build(root);
    let a = index.find_by_slug("a").expect("a").clone();
    let moved_a = move_or_rename_note(root, &index, &a, "folder-y/A.md", &content_hash(a_body))
        .expect("moving A must still carry its sibling asset");
    assert_eq!(moved_a.moved_assets, 1);
    let rewritten_b = fs::read_to_string(root.join("folder-x/B.md")).expect("b");
    assert!(
        rewritten_b.contains("![](../folder-y/image.png)"),
        "B's reference must be repointed at the moved asset: {rewritten_b}"
    );

    let index = build(root);
    let b = index.find_by_slug("b").expect("b").clone();
    move_or_rename_note(
        root,
        &index,
        &b,
        "folder-z/B.md",
        &content_hash(&rewritten_b),
    )
    .expect("B must be movable after the rewrite");
    embedded_asset_resolves_to(root, "folder-z/B.md", "folder-y/image.png");

    let moved_b = fs::read_to_string(root.join("folder-z/B.md")).expect("b");
    let index = build(root);
    let b = index.find_by_slug("b").expect("b").clone();
    archive_note(root, &index, &b, "90-archive/", &content_hash(&moved_b))
        .expect("B must be archivable");
    embedded_asset_resolves_to(root, "90-archive/B.md", "folder-y/image.png");

    let archived_b = fs::read_to_string(root.join("90-archive/B.md")).expect("b");
    let index = build(root);
    let b = index.find_by_slug("b").expect("b").clone();
    let deleted =
        delete_note(root, &index, &b, &content_hash(&archived_b)).expect("B must be deletable");
    assert!(
        root.join("folder-y/image.png").exists(),
        "deleting B must not trash an asset it only references"
    );
    let trashed = format!("{}.md", deleted.trashed_path.expect("trash path"));
    embedded_asset_resolves_to(root, &trashed, "folder-y/image.png");
}

#[test]
fn move_note_carries_an_asset_held_in_a_subfolder_of_its_own_folder() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = "# Target\n![](media/image.png)\n";
    fs::create_dir_all(root.join("Notes/media")).expect("media dir");
    fs::write(root.join("Notes/Target.md"), body).expect("target");
    fs::write(root.join("Notes/media/image.png"), BINARY_ASSET).expect("asset");
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");

    let outcome = move_or_rename_note(
        root,
        &index,
        entry,
        "Archive/Target.md",
        &content_hash(body),
    )
    .expect("move");

    assert_eq!(outcome.moved_assets, 1);
    assert!(!root.join("Notes/media/image.png").exists());
    assert_eq!(
        fs::read(root.join("Archive/media/image.png")).expect("asset travelled"),
        BINARY_ASSET
    );
    embedded_asset_resolves_to(root, "Archive/Target.md", "Archive/media/image.png");
}

#[test]
fn move_note_refuses_an_asset_reference_that_escapes_the_vault() {
    let tmp = TempDir::new().expect("tempdir");
    let outside = tmp.path().join("outside");
    let root = tmp.path().join("vault");
    fs::create_dir_all(&outside).expect("outside dir");
    fs::create_dir_all(root.join("folder-x/media")).expect("folder-x");
    fs::write(outside.join("image.png"), BINARY_ASSET).expect("outside asset");
    fs::write(root.join("folder-x/media/own.png"), BINARY_ASSET).expect("own asset");
    // The travelling reference comes first, so the refusal has to be reached
    // before its destination folder would otherwise have been created.
    let body = "# B\n![](media/own.png)\n![](../../outside/image.png)\n";
    fs::write(root.join("folder-x/B.md"), body).expect("note");
    let index = build(&root);
    let entry = index.find_by_slug("b").expect("b");

    let error = move_or_rename_note(&root, &index, entry, "folder-z/B.md", &content_hash(body))
        .expect_err("a reference pointing out of the vault must be refused");

    assert!(
        matches!(&error, WriteError::InvalidInput(message) if message.contains("outside the vault")),
        "expected an invalid-input refusal, got {error:?}"
    );
    assert!(
        root.join("folder-x/B.md").exists(),
        "the note must not move"
    );
    assert!(
        !root.join("folder-z").exists(),
        "a refused plan must not create any part of the destination"
    );
    assert!(
        root.join("folder-x/media/own.png").exists(),
        "the note's own asset must not move either"
    );
    assert_eq!(
        fs::read(outside.join("image.png")).expect("outside asset untouched"),
        BINARY_ASSET
    );
}

/// A root note `B.md` embedding `_system/image.png` by path, plus, when
/// `other` is given, a second note at that path holding that body. The whole
/// Vault is a root note's own folder, so whether the picture travels with B
/// turns on whether another note uses it (#701).
fn root_note_with_a_picture(root: &Path, other: Option<(&str, &str)>) -> String {
    let body = "# B\n![](_system/image.png)\n";
    fs::create_dir_all(root.join("_system")).expect("system dir");
    fs::write(root.join("_system/image.png"), BINARY_ASSET).expect("asset");
    fs::write(root.join("B.md"), body).expect("note");
    if let Some((path, other_body)) = other {
        if let Some(parent) = Path::new(path).parent() {
            fs::create_dir_all(root.join(parent)).expect("other note's folder");
        }
        fs::write(root.join(path), other_body).expect("other note");
    }
    body.to_string()
}

/// The ways another note can use the root note's picture, each of which must
/// keep it in place: a path-form embed, a bare-name embed Obsidian resolves by
/// filename anywhere in the Vault, and a plain Markdown link.
const OTHER_NOTES_USING_THE_PICTURE: [(&str, &str); 4] = [
    ("Other.md", "![](_system/image.png)\n"),
    ("folder-x/Other.md", "![](../_system/image.png)\n"),
    ("folder-x/Other.md", "![[image.png]]\n"),
    ("folder-x/Other.md", "[the picture](../_system/image.png)\n"),
];

/// What a root note's delete, move and archive must all leave alone when
/// another note uses its picture: the picture where it was, the other note
/// byte for byte.
fn assert_shared_picture_stayed(root: &Path, outcome: &WriteOutcome, other: (&str, &str)) {
    assert_eq!(outcome.moved_assets, 0, "a shared picture must not travel");
    assert_eq!(
        fs::read(root.join("_system/image.png")).expect("shared picture stays put"),
        BINARY_ASSET
    );
    assert_eq!(
        fs::read_to_string(root.join(other.0)).expect("other note"),
        other.1,
        "the other note's reference must be left untouched"
    );
}

#[test]
fn deleting_a_root_note_leaves_a_picture_another_note_uses() {
    for other in OTHER_NOTES_USING_THE_PICTURE {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path();
        let body = root_note_with_a_picture(root, Some(other));
        let index = build(root);
        let entry = index.find_by_slug("b").expect("b");

        let outcome = delete_note(root, &index, entry, &content_hash(&body)).expect("delete");

        assert_shared_picture_stayed(root, &outcome, other);
        assert!(!root.join(".hatchdoor-trash/_system/image.png").exists());
        let trashed = format!("{}.md", outcome.trashed_path.expect("trash path"));
        embedded_asset_resolves_to(root, &trashed, "_system/image.png");
    }
}

#[test]
fn deleting_a_root_note_trashes_a_picture_no_other_note_uses() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    // Another note that names the root note, not its picture, counts for
    // nothing.
    let body = root_note_with_a_picture(root, Some(("Other.md", "See [[B]]\n")));
    let index = build(root);
    let entry = index.find_by_slug("b").expect("b");

    let outcome = delete_note(root, &index, entry, &content_hash(&body)).expect("delete");

    assert_eq!(outcome.moved_assets, 1);
    assert!(!root.join("_system/image.png").exists());
    assert_eq!(
        fs::read(root.join(".hatchdoor-trash/_system/image.png")).expect("trashed picture"),
        BINARY_ASSET
    );
}

#[test]
fn a_bare_name_embed_in_another_note_keeps_a_root_notes_picture_in_place() {
    // Named on its own because nothing in the other note spells the
    // picture's folder: only resolving the name the way Obsidian does finds it.
    let other = ("folder-x/Other.md", "![[image.png|300]]\n");
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = root_note_with_a_picture(root, Some(other));
    let index = build(root);
    let entry = index.find_by_slug("b").expect("b");

    let outcome = move_or_rename_note(root, &index, entry, "folder-z/B.md", &content_hash(&body))
        .expect("move");

    assert_shared_picture_stayed(root, &outcome, other);
    embedded_asset_resolves_to(root, "folder-z/B.md", "_system/image.png");
}

#[test]
fn moving_a_root_note_leaves_a_picture_another_note_uses() {
    for other in OTHER_NOTES_USING_THE_PICTURE {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path();
        let body = root_note_with_a_picture(root, Some(other));
        let index = build(root);
        let entry = index.find_by_slug("b").expect("b");

        let outcome =
            move_or_rename_note(root, &index, entry, "folder-z/B.md", &content_hash(&body))
                .expect("move");

        assert_shared_picture_stayed(root, &outcome, other);
        assert!(!root.join("folder-z/_system").exists());
        embedded_asset_resolves_to(root, "folder-z/B.md", "_system/image.png");
    }
}

#[test]
fn moving_a_root_note_carries_a_picture_no_other_note_uses() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = root_note_with_a_picture(root, None);
    let index = build(root);
    let entry = index.find_by_slug("b").expect("b");

    let outcome = move_or_rename_note(root, &index, entry, "folder-z/B.md", &content_hash(&body))
        .expect("move");

    assert_eq!(outcome.moved_assets, 1);
    assert!(!root.join("_system/image.png").exists());
    assert_eq!(
        fs::read(root.join("folder-z/_system/image.png")).expect("asset travelled"),
        BINARY_ASSET
    );
    embedded_asset_resolves_to(root, "folder-z/B.md", "folder-z/_system/image.png");
}

#[test]
fn archiving_a_root_note_leaves_a_picture_another_note_uses() {
    for other in OTHER_NOTES_USING_THE_PICTURE {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path();
        let body = root_note_with_a_picture(root, Some(other));
        let index = build(root);
        let entry = index.find_by_slug("b").expect("b");

        let outcome = archive_note(root, &index, entry, "90-archive/", &content_hash(&body))
            .expect("archive");

        assert_shared_picture_stayed(root, &outcome, other);
        assert!(!root.join("90-archive/_system").exists());
        embedded_asset_resolves_to(root, "90-archive/B.md", "_system/image.png");
    }
}

#[test]
fn archiving_a_root_note_carries_a_picture_no_other_note_uses() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = root_note_with_a_picture(root, None);
    let index = build(root);
    let entry = index.find_by_slug("b").expect("b");

    let outcome =
        archive_note(root, &index, entry, "90-archive/", &content_hash(&body)).expect("archive");

    assert_eq!(outcome.moved_assets, 1);
    assert!(!root.join("_system/image.png").exists());
    embedded_asset_resolves_to(root, "90-archive/B.md", "90-archive/_system/image.png");
}

#[test]
fn every_path_a_planned_asset_move_hands_the_filesystem_is_accepted_by_the_move_primitive() {
    // #225's failure was a planned path the filesystem layer refuses: the
    // primitives walk a path one plain name at a time, so a `..` anywhere in a
    // plan makes it unexecutable. Asserting the plan's own paths are free of
    // `..` proves that structurally; driving each of them through the primitive
    // proves it against the thing that actually rejects them.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("_system")).expect("system dir");
    fs::write(root.join("_system/shared.png"), BINARY_ASSET).expect("shared asset");
    fs::create_dir_all(root.join("folder-x/media")).expect("media dir");
    fs::write(root.join("folder-x/media/own.png"), BINARY_ASSET).expect("own asset");
    fs::write(
        root.join("folder-x/B.md"),
        "![](../_system/shared.png)\n![](./media/own.png)\n",
    )
    .expect("note");

    let index = build(root);
    let entry = index.find_by_slug("b").expect("b").clone();
    let destination = root.join("deeper/nest/B.md");
    let (moves, _rewrites) = super::assets::asset_move_plan(
        root,
        &index,
        &entry,
        &destination,
        false,
        &[],
        &mut Vec::new(),
    )
    .expect("plan");

    assert_eq!(moves.len(), 1, "only the note's own asset travels");
    for asset_move in &moves {
        for path in [&asset_move.source, &asset_move.destination] {
            assert!(
                !path
                    .components()
                    .any(|component| component == std::path::Component::ParentDir),
                "a planned path must be free of '..': {}",
                path.display()
            );
        }
        // Planning creates no folders; the caller does once the plan stands.
        fs::create_dir_all(asset_move.destination.parent().expect("parent"))
            .expect("destination folder");
        super::fs_ops::move_file_no_follow(&asset_move.source, &asset_move.destination)
            .expect("the move primitive must accept every path the planner produced");
    }
}

#[test]
fn rename_note_leaves_a_bare_title_backlink_bare() {
    // #235: a vault written in Obsidian's shortest-path style must come back
    // from a rename in that same style. The link's target is retargeted, its
    // form is not.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("homelab/decisions")).expect("mkdir");
    fs::write(root.join("homelab/decisions/Wayfinder Efforts.md"), "body").expect("target");
    fs::write(root.join("Operating Rules.md"), "See [[Wayfinder Efforts]]").expect("backlink");
    let index = build(root);
    let entry = index
        .find_by_slug("wayfinder-efforts")
        .expect("wayfinder efforts");

    move_or_rename_note(
        root,
        &index,
        entry,
        "homelab/decisions/ADR Wayfinder Efforts.md",
        &content_hash("body"),
    )
    .expect("rename");

    assert_eq!(
        fs::read_to_string(root.join("Operating Rules.md")).expect("backlink"),
        "See [[ADR Wayfinder Efforts]]"
    );
}

#[test]
fn move_note_leaves_a_bare_title_backlink_untouched_when_the_title_does_not_change() {
    // The sharper half of #235: nothing about the note's name changes, so a
    // bare-title link has nothing to be rewritten to.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("Idea.md"), "body").expect("target");
    fs::write(root.join("Backlink.md"), "See [[Idea]]").expect("backlink");
    let index = build(root);
    let entry = index.find_by_slug("idea").expect("idea");

    move_or_rename_note(root, &index, entry, "Inbox/Idea.md", &content_hash("body")).expect("move");

    assert!(root.join("Inbox/Idea.md").exists());
    assert_eq!(
        fs::read_to_string(root.join("Backlink.md")).expect("backlink"),
        "See [[Idea]]"
    );
}

#[test]
fn move_note_rewrites_a_path_qualified_backlink_to_the_new_full_path() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes")).expect("mkdir");
    fs::write(root.join("Notes/Target.md"), "body").expect("target");
    fs::write(
        root.join("Backlink.md"),
        "See [[Notes/Target]], [[Notes/Target|Alias]], [[Notes/Target#Heading]] and ![[Notes/Target^block-id]]",
    )
    .expect("backlink");
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");

    move_or_rename_note(
        root,
        &index,
        entry,
        "Archive/Renamed.md",
        &content_hash("body"),
    )
    .expect("move");

    assert_eq!(
        fs::read_to_string(root.join("Backlink.md")).expect("backlink"),
        "See [[Archive/Renamed]], [[Archive/Renamed|Alias]], [[Archive/Renamed#Heading]] and ![[Archive/Renamed^block-id]]"
    );
}

#[test]
fn move_note_falls_back_to_the_full_path_when_the_new_title_collides() {
    // Two notes would carry the title "Renamed" after the move, so a bare
    // title could reach either. The full path is the only form that still
    // names the moved note.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes")).expect("notes");
    fs::create_dir_all(root.join("Other")).expect("other");
    fs::write(root.join("Notes/Target.md"), "body").expect("target");
    fs::write(root.join("Other/Renamed.md"), "unrelated").expect("collider");
    fs::write(
        root.join("Backlink.md"),
        "See [[Target]], [[Target|Alias]], [[Target#Heading]] and ![[Target^block-id]]",
    )
    .expect("backlink");
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");

    let outcome = move_or_rename_note(
        root,
        &index,
        entry,
        "Archive/Renamed.md",
        &content_hash("body"),
    )
    .expect("move");

    assert_eq!(
        fs::read_to_string(root.join("Backlink.md")).expect("backlink"),
        "See [[Archive/Renamed]], [[Archive/Renamed|Alias]], [[Archive/Renamed#Heading]] and ![[Archive/Renamed^block-id]]"
    );
    let moved_slug = outcome.slug.expect("moved slug");
    let after = build(root);
    assert_eq!(
        after
            .resolve_wikilink("Archive/Renamed")
            .expect("the rewritten link must still resolve")
            .slug,
        moved_slug,
        "the fallback form must resolve to the moved note, not its same-titled neighbour"
    );
}

#[test]
fn a_preserved_bare_title_backlink_keeps_its_alias_anchor_and_embed_form() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes")).expect("notes");
    fs::write(root.join("Notes/Target.md"), "body").expect("target");
    fs::write(
        root.join("Backlink.md"),
        "[[Target|Alias]] [[Target#Heading]] [[Target^block-id]] ![[Target]] `[[Target]]`",
    )
    .expect("backlink");
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");

    move_or_rename_note(
        root,
        &index,
        entry,
        "Archive/Renamed.md",
        &content_hash("body"),
    )
    .expect("move");

    assert_eq!(
        fs::read_to_string(root.join("Backlink.md")).expect("backlink"),
        "[[Renamed|Alias]] [[Renamed#Heading]] [[Renamed^block-id]] ![[Renamed]] `[[Target]]`"
    );
}

#[test]
fn move_note_keeps_a_slug_form_backlink_bare() {
    // #256 reverses the slug half of #235: a target with no folder path keeps
    // its bare form whichever lookup pass resolved it, so a slug-form link
    // picks up the moved note's new title rather than its full path.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes")).expect("notes");
    fs::write(root.join("Notes/Some Note.md"), "body").expect("target");
    fs::write(
        root.join("Backlink.md"),
        "See [[some-note]], [[some-note|Alias]], [[some-note#Heading]] and ![[some-note^block-id]]",
    )
    .expect("backlink");
    let index = build(root);
    let entry = index.find_by_slug("some-note").expect("some note");

    move_or_rename_note(
        root,
        &index,
        entry,
        "Archive/Some Note.md",
        &content_hash("body"),
    )
    .expect("move");

    assert_eq!(
        fs::read_to_string(root.join("Backlink.md")).expect("backlink"),
        "See [[Some Note]], [[Some Note|Alias]], [[Some Note#Heading]] and ![[Some Note^block-id]]"
    );
}

#[test]
fn move_note_keeps_a_backlink_bare_when_its_punctuation_differs_from_the_filename() {
    // The case #256 reported: the link was written with an em dash, the file
    // with a hyphen. The title lookup misses and the slug lookup finds it, and
    // the author still wrote a bare title, so it stays one.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let title = "11 - Used self-charging hybrid market and running costs";
    fs::create_dir_all(root.join("wayfinder/family-car")).expect("folder");
    fs::write(
        root.join(format!("wayfinder/family-car/{title}.md")),
        "body",
    )
    .expect("target");
    fs::write(
        root.join("Brief.md"),
        "after [[11 \u{2014} Used self-charging hybrid market and running costs|ticket 11]]",
    )
    .expect("backlink");
    let index = build(root);
    let entry = index
        .resolve_wikilink(&format!("wayfinder/family-car/{title}"))
        .expect("ticket");

    let outcome = move_or_rename_note(
        root,
        &index,
        entry,
        &format!("wayfinder/family-car/issues/{title}.md"),
        &content_hash("body"),
    )
    .expect("move");

    assert_eq!(
        fs::read_to_string(root.join("Brief.md")).expect("backlink"),
        format!("after [[{title}|ticket 11]]")
    );
    let after = build(root);
    assert_eq!(
        after
            .resolve_wikilink(title)
            .expect("the rewritten link must still resolve")
            .slug,
        outcome.slug.expect("moved slug"),
    );
}

#[test]
fn move_note_falls_back_to_the_full_path_for_a_slug_form_backlink_when_the_new_title_collides() {
    // Widening the bare branch leaves the safety condition alone: a new title
    // another note already carries sends every slash-free target to the full
    // path, slug-form and punctuation near-misses included.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes")).expect("notes");
    fs::create_dir_all(root.join("Other")).expect("other");
    fs::write(root.join("Notes/Some Note.md"), "body").expect("target");
    fs::write(root.join("Other/Renamed Note.md"), "unrelated").expect("collider");
    fs::write(
        root.join("Backlink.md"),
        "See [[some-note]] and [[Some \u{2014} Note|alias]]",
    )
    .expect("backlink");
    let index = build(root);
    let entry = index.find_by_slug("some-note").expect("some note");

    let outcome = move_or_rename_note(
        root,
        &index,
        entry,
        "Archive/Renamed Note.md",
        &content_hash("body"),
    )
    .expect("move");

    assert_eq!(
        fs::read_to_string(root.join("Backlink.md")).expect("backlink"),
        "See [[Archive/Renamed Note]] and [[Archive/Renamed Note|alias]]"
    );
    let after = build(root);
    assert_eq!(
        after
            .resolve_wikilink("Archive/Renamed Note")
            .expect("the rewritten link must still resolve")
            .slug,
        outcome.slug.expect("moved slug"),
        "the fallback form must resolve to the moved note, not its same-titled neighbour"
    );
}

#[test]
fn renaming_a_note_keeps_an_asset_that_is_already_in_place() {
    // #238: a rename used to be refused by the note's own asset, which the
    // planner found "already at" the destination it had just computed for it.
    // This layer sees one entry point - `rename_note` and `move_rename_note`
    // both reach it as a target path (`vault_mutation.rs`) - so what the two
    // targets vary is the shape of that path: a bare new name, and one whose
    // spaces and length make it a different string in the same folder.
    for target in ["folder-x/C.md", "folder-x/Renamed B.md"] {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path();
        let body = vault_with_an_asset_beside_its_note(root);
        let index = build(root);
        let entry = index.find_by_slug("b").expect("b");

        let outcome = move_or_rename_note(root, &index, entry, target, &content_hash(&body))
            .unwrap_or_else(|error| panic!("rename to '{target}' must succeed: {error:?}"));

        assert_eq!(
            outcome.moved_assets, 0,
            "an asset already at its destination has not moved"
        );
        assert_eq!(
            fs::read(root.join("folder-x/media/own.png")).expect("asset stays put"),
            BINARY_ASSET
        );
        assert_eq!(
            fs::read_to_string(root.join(target)).expect("renamed note"),
            body,
            "the note's reference to an asset that did not move is unchanged"
        );
        embedded_asset_resolves_to(root, target, "folder-x/media/own.png");
    }
}

#[test]
fn renaming_a_note_in_the_vault_root_keeps_the_assets_it_references() {
    // The whole Vault is a root note's own folder, so every asset it
    // references is planned for a move and a rename used to fail on the first
    // one. Nothing about which assets travel changes here (#225); they simply
    // travel nowhere.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = "# B\n![](_system/image.png)\n";
    fs::create_dir_all(root.join("_system")).expect("system dir");
    fs::write(root.join("_system/image.png"), BINARY_ASSET).expect("asset");
    fs::write(root.join("B.md"), body).expect("note");
    let index = build(root);
    let entry = index.find_by_slug("b").expect("b");

    let outcome =
        move_or_rename_note(root, &index, entry, "C.md", &content_hash(body)).expect("rename");

    assert_eq!(outcome.moved_assets, 0);
    assert_eq!(
        fs::read(root.join("_system/image.png")).expect("asset stays put"),
        BINARY_ASSET
    );
    embedded_asset_resolves_to(root, "C.md", "_system/image.png");
}

#[test]
fn moving_a_note_still_refuses_a_different_file_at_an_asset_destination() {
    // The other half of #238: recognising a no-op move must not soften the
    // guard for a genuine collision, where a *different* file already occupies
    // the travelling asset's destination.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = vault_with_an_asset_beside_its_note(root);
    fs::create_dir_all(root.join("folder-y/media")).expect("destination media dir");
    fs::write(root.join("folder-y/media/own.png"), b"a different file").expect("occupant");
    let index = build(root);
    let entry = index.find_by_slug("b").expect("b");

    let error = move_or_rename_note(root, &index, entry, "folder-y/B.md", &content_hash(&body))
        .expect_err("a different file at the destination must still refuse the move");

    assert!(
        matches!(&error, WriteError::Conflict(message) if message.contains("Destination asset already exists")),
        "expected a conflict refusal, got {error:?}"
    );
    assert!(
        root.join("folder-x/B.md").exists(),
        "the note must not move"
    );
    assert_eq!(
        fs::read(root.join("folder-x/media/own.png")).expect("own asset untouched"),
        BINARY_ASSET
    );
    assert_eq!(
        fs::read(root.join("folder-y/media/own.png")).expect("occupant untouched"),
        b"a different file"
    );
}

// ---------------------------------------------------------------------------
// #873: the plan listed travelling files by how each reference is written, so
// one file under two spellings got two moves to one destination, and the
// write was refused every time.
// ---------------------------------------------------------------------------

/// Every `![](target)` of the note, as the file it reaches from there.
fn files_shown_by(root: &Path, note_relative_path: &str) -> Vec<Vec<u8>> {
    let note = root.join(note_relative_path);
    let content = fs::read_to_string(&note).expect("read note");
    let folder = note.parent().expect("note folder");
    content
        .split("![](")
        .skip(1)
        .map(|rest| rest.split_once(')').expect("closed embed").0)
        .map(|target| {
            fs::read(folder.join(target))
                .unwrap_or_else(|error| panic!("'{target}' in '{note_relative_path}': {error}"))
        })
        .collect()
}

#[test]
fn a_note_showing_one_file_under_three_spellings_moves_archives_and_deletes() {
    type Write = fn(&Path, &VaultIndex, &crate::vault::types::NoteEntry, &str) -> WriteOutcome;
    let writes: [(&str, Write); 3] = [
        ("other/deep/Note.md", |root, index, entry, hash| {
            move_or_rename_note(root, index, entry, "other/deep/Note.md", hash).expect("move")
        }),
        ("90-archive/Note.md", |root, index, entry, hash| {
            archive_note(root, index, entry, "90-archive/", hash).expect("archive")
        }),
        (
            ".hatchdoor-trash/folder/Note.md",
            |root, index, entry, hash| delete_note(root, index, entry, hash).expect("delete"),
        ),
    ];
    for (landed, write) in writes {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path();
        let body = "![](a.png) ![](./a.png) ![](../folder/a.png)\n";
        fs::create_dir_all(root.join("folder")).expect("folder");
        fs::write(root.join("folder/a.png"), BINARY_ASSET).expect("asset");
        fs::write(root.join("folder/Note.md"), body).expect("note");
        let index = build(root);
        let entry = index.find_by_slug("note").expect("note");

        let outcome = write(root, &index, entry, &content_hash(body));

        assert_eq!(outcome.moved_assets, 1, "{landed}");
        assert!(!root.join("folder/a.png").exists(), "{landed}");
        assert_eq!(
            files_shown_by(root, landed),
            vec![BINARY_ASSET.to_vec(); 3],
            "{landed}"
        );
    }
}

/// A link the first move wrote encoded is read back by the next one, for a file
/// that stays and for one that travels.
#[test]
fn a_link_written_encoded_is_still_followed_on_the_next_move() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = "![](../shared[1]/50%.png) ![](my%20pic.png)\n";
    for folder in ["shared[1]", "folder"] {
        fs::create_dir_all(root.join(folder)).expect("folder");
    }
    fs::write(root.join("shared[1]/50%.png"), "stays").expect("shared asset");
    fs::write(root.join("folder/my pic.png"), "travels").expect("own asset");
    fs::write(root.join("folder/Note.md"), body).expect("note");

    for (target, expected) in [
        (
            "a/b/Note.md",
            "![](../../shared%5B1%5D/50%25.png) ![](my%20pic.png)\n",
        ),
        (
            "c/Note.md",
            "![](../shared%5B1%5D/50%25.png) ![](my%20pic.png)\n",
        ),
    ] {
        let index = build(root);
        let entry = index.find_by_slug("note").expect("note");
        let hash = content_hash(&fs::read_to_string(&entry.path).expect("read note"));
        move_or_rename_note(root, &index, entry, target, &hash).expect("move");

        let moved = root.join(target);
        assert_eq!(fs::read_to_string(&moved).expect("moved note"), expected);
        assert_eq!(
            fs::read(moved.with_file_name("my pic.png")).expect("own asset beside it"),
            b"travels"
        );
    }
}

/// A file one reference takes along is followed by the note's others, from the
/// note's folder or from the Vault root, percent-encoded or not.
#[test]
fn a_travelling_file_is_followed_by_note_and_vault_paths_encoded_or_not() {
    let vault = || {
        let tmp = TempDir::new().expect("tempdir");
        let folder = tmp.path().join("folder");
        fs::create_dir_all(&folder).expect("folder");
        fs::write(folder.join("my pic.png"), BINARY_ASSET).expect("asset");
        fs::write(folder.join("Note.md"), SPELLINGS).expect("note");
        tmp
    };
    const SPELLINGS: &str = "![[my pic.png]] ![](my%20pic.png) \
                             ![[folder/my pic.png|9]] ![](/folder/my%20pic.png)\n";
    let hash = content_hash(SPELLINGS);

    let tmp = vault();
    let index = build(tmp.path());
    let entry = index.find_by_slug("note").expect("note");
    let moved = move_or_rename_note(tmp.path(), &index, entry, "other/Note.md", &hash);
    assert_eq!(moved.expect("move").moved_assets, 1);
    assert_eq!(
        fs::read_to_string(tmp.path().join("other/Note.md")).expect("moved note"),
        "![[my pic.png]] ![](my%20pic.png) \
         ![[other/my pic.png|9]] ![](/other/my%20pic.png)\n"
    );

    let tmp = vault();
    let trash = tmp.path().join(".hatchdoor-trash/folder");
    fs::create_dir_all(&trash).expect("trash");
    fs::write(trash.join("my pic.png"), "from an earlier delete").expect("trashed asset");
    let index = build(tmp.path());
    let entry = index.find_by_slug("note").expect("note");
    let deleted = delete_note(tmp.path(), &index, entry, &hash).expect("delete");
    assert_eq!(deleted.moved_assets, 1);
    assert_eq!(
        fs::read_to_string(trash.join("Note.md")).expect("trashed note"),
        "![[my pic-2.png]] ![](my%20pic-2.png) ![[my pic-2.png|9]] ![](my%20pic-2.png)\n"
    );
}

/// A refusal reaches the web app and an agent word for word, so it names the
/// path inside the Vault and never the server's own folder (#873).
#[cfg(unix)]
#[test]
fn a_refused_move_archive_or_delete_names_no_folder_of_the_server() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let taken = "![](a.png)\n";
    let unsafe_source = "![](a.png) ![](link.png)\n";
    for folder in ["folder", "other", "90-archive"] {
        fs::create_dir_all(root.join(folder)).expect("folder");
    }
    fs::write(root.join("folder/a.png"), "mine").expect("asset");
    fs::write(root.join("other/a.png"), "someone else's").expect("occupant");
    // A link that leads nowhere is not seen until the move meets it.
    symlink(root.join("gone.png"), root.join("90-archive/a.png")).expect("occupying link");
    symlink(root.join("folder/a.png"), root.join("folder/link.png")).expect("linked asset");
    fs::write(root.join("folder/Taken.md"), taken).expect("note");
    fs::write(root.join("folder/Linked.md"), unsafe_source).expect("note");
    let index = build(root);
    let taken_note = index.find_by_slug("taken").expect("taken");
    let linked_note = index.find_by_slug("linked").expect("linked");
    let taken_hash = content_hash(taken);
    let linked_hash = content_hash(unsafe_source);

    let refusals = [
        (
            move_or_rename_note(root, &index, taken_note, "other/Taken.md", &taken_hash),
            "other/a.png",
        ),
        (
            archive_note(root, &index, taken_note, "90-archive/", &taken_hash),
            "90-archive/a.png",
        ),
        (
            move_or_rename_note(root, &index, linked_note, "new/Linked.md", &linked_hash),
            "folder/link.png",
        ),
        (
            delete_note(root, &index, linked_note, &linked_hash),
            "folder/link.png",
        ),
    ];

    let server_folder = root.to_string_lossy().into_owned();
    for (refusal, named) in refusals {
        let Err(WriteError::Conflict(message)) = refusal else {
            panic!("expected a conflict about '{named}', got {refusal:?}");
        };
        assert!(message.contains(named), "{message}");
        assert!(!message.contains(&server_folder), "{message}");
    }

    // The note's folder was swapped for a link since the index was built, which
    // the check before the first step meets.
    fs::rename(root.join("folder"), root.join("elsewhere")).expect("move folder away");
    symlink(root.join("elsewhere"), root.join("folder")).expect("linked folder");
    for refusal in [
        move_or_rename_note(root, &index, taken_note, "new/Taken.md", &taken_hash),
        delete_note(root, &index, taken_note, &taken_hash),
    ] {
        let Err(WriteError::Io(message)) = refusal else {
            panic!("expected an I/O failure, got {refusal:?}");
        };
        assert!(message.contains("'folder/Taken'"), "{message}");
        assert!(!message.contains(&server_folder), "{message}");
    }
}

// ---------------------------------------------------------------------------
// #247: the upload allowlist is ingest policy, not a rule about files the
// Vault already stores. Before this, every extension outside the eight
// uploadable ones was permanently immovable, and the note-move planner did not
// see such a file at all, so a video was left behind with a dead reference and
// no error.
// ---------------------------------------------------------------------------

/// A note in `Media/` embedding a video that sits beside it.
fn vault_with_a_video_beside_its_note(root: &Path) -> String {
    let body = "# Clip\n![](demo.mp4)\n";
    fs::create_dir_all(root.join("Media")).expect("media dir");
    fs::write(root.join("Media/demo.mp4"), BINARY_ASSET).expect("video");
    fs::write(root.join("Media/Clip.md"), body).expect("note");
    body.to_string()
}

#[test]
fn move_attachment_relocates_a_file_the_upload_allowlist_would_refuse() {
    for name in ["demo.mp4", "rows.csv", "bundle.zip"] {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path();
        fs::create_dir_all(root.join("Media")).expect("media");
        fs::write(root.join(format!("Media/{name}")), BINARY_ASSET).expect("asset");
        fs::write(root.join("Note.md"), format!("![](Media/{name})")).expect("note");
        let index = build(root);

        move_attachment(
            root,
            &index,
            &format!("Media/{name}"),
            &format!("Archive/{name}"),
        )
        .unwrap_or_else(|error| panic!("'{name}' must be movable: {error:?}"));

        assert!(!root.join(format!("Media/{name}")).exists());
        assert_eq!(
            fs::read(root.join(format!("Archive/{name}"))).expect("moved asset"),
            BINARY_ASSET
        );
        assert_eq!(
            fs::read_to_string(root.join("Note.md")).expect("note"),
            format!("![](Archive/{name})"),
            "every reference to '{name}' must be repointed"
        );
    }
}

#[test]
fn rename_and_delete_accept_a_file_the_upload_allowlist_would_refuse() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Media")).expect("media");
    fs::write(root.join("Media/demo.mp4"), BINARY_ASSET).expect("asset");
    fs::write(root.join("Note.md"), "![](Media/demo.mp4)").expect("note");
    let index = build(root);

    rename_attachment(root, &index, "Media/demo.mp4", "clip.mp4").expect("rename the video");
    assert_eq!(
        fs::read_to_string(root.join("Note.md")).expect("note"),
        "![](Media/clip.mp4)"
    );

    let index = build(root);
    let outcome = delete_attachment(root, &index, "Media/clip.mp4").expect("delete the video");

    let trashed = outcome.trashed_path.expect("trash path");
    assert!(!root.join("Media/clip.mp4").exists());
    assert_eq!(
        fs::read(root.join(&trashed)).expect("trashed asset"),
        BINARY_ASSET,
        "delete must stay recoverable trash"
    );
}

#[test]
fn a_file_with_no_extension_at_all_can_be_moved_renamed_and_deleted() {
    // The organising half works on any file the Vault holds. Reference
    // rewriting does not follow: a target with no extension is a wikilink to a
    // note far more often than it is a file, so the reference parser keeps
    // requiring one and a link to `notes` is left exactly as its author wrote
    // it.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Media")).expect("media");
    fs::write(root.join("Media/notes"), BINARY_ASSET).expect("asset");
    fs::write(root.join("Note.md"), "![](Media/notes)").expect("note");
    let index = build(root);

    move_attachment(root, &index, "Media/notes", "Archive/notes").expect("move");
    assert_eq!(
        fs::read(root.join("Archive/notes")).expect("moved asset"),
        BINARY_ASSET
    );
    assert_eq!(
        fs::read_to_string(root.join("Note.md")).expect("note"),
        "![](Media/notes)",
        "an extensionless target is not recognised as a reference and stays as written"
    );

    let index = build(root);
    rename_attachment(root, &index, "Archive/notes", "reading").expect("rename");
    assert_eq!(
        fs::read(root.join("Archive/reading")).expect("renamed asset"),
        BINARY_ASSET
    );

    let index = build(root);
    let outcome = delete_attachment(root, &index, "Archive/reading").expect("delete");
    let trashed = outcome.trashed_path.expect("trash path");
    assert!(!root.join("Archive/reading").exists());
    assert_eq!(
        fs::read(root.join(&trashed)).expect("trashed asset"),
        BINARY_ASSET
    );
}

#[test]
fn attachment_operations_refuse_a_markdown_target() {
    // Dropping the extension allowlist removes the refusal that incidentally
    // kept notes off this path. Moving a note here would skip backlink
    // rewriting, slug handling and the content-hash check, so the refusal is
    // restored explicitly - and case-insensitively, since a case-folding
    // filesystem would otherwise smuggle `.MD` through.
    let expect_note_tools = |error: WriteError, what: &str| match error {
        WriteError::InvalidInput(message) => assert!(
            message.contains("note tools"),
            "{what} must point the caller at the note tools, got: {message}"
        ),
        other => panic!("{what} must be an invalid-input refusal, got {other:?}"),
    };

    for extension in ["md", "MD"] {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path();
        fs::create_dir_all(root.join("Media")).expect("media");
        fs::write(root.join("Media/demo.mp4"), BINARY_ASSET).expect("video");
        fs::write(root.join(format!("Note.{extension}")), "body").expect("note");
        let index = build(root);

        expect_note_tools(
            move_attachment(root, &index, &format!("Note.{extension}"), "Media/Moved.md")
                .expect_err("a note is not an attachment"),
            &format!("moving '.{extension}'"),
        );
        expect_note_tools(
            move_attachment(
                root,
                &index,
                "Media/demo.mp4",
                &format!("Media/demo.{extension}"),
            )
            .expect_err("an attachment must not become a note"),
            &format!("moving to '.{extension}'"),
        );
        expect_note_tools(
            rename_attachment(root, &index, &format!("Note.{extension}"), "Renamed.md")
                .expect_err("a note is not an attachment"),
            &format!("renaming '.{extension}'"),
        );
        expect_note_tools(
            rename_attachment(root, &index, "Media/demo.mp4", &format!("demo.{extension}"))
                .expect_err("an attachment must not become a note"),
            &format!("renaming to '.{extension}'"),
        );
        expect_note_tools(
            delete_attachment(root, &index, &format!("Note.{extension}"))
                .expect_err("a note is not an attachment"),
            &format!("deleting '.{extension}'"),
        );

        assert!(
            root.join(format!("Note.{extension}")).exists(),
            "a refused operation must leave the note where it was"
        );
    }
}

#[test]
fn attachment_operations_refuse_a_file_inside_the_git_directory() {
    // The allowlist was also the only thing keeping these operations out of a
    // Vault's own repository: `.git/config` and friends carry no extension, or
    // one like `.sample`, and moving one out breaks a managed-Git Vault.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join(".git/hooks")).expect("git dir");
    fs::write(root.join(".git/config"), "[core]\n").expect("git config");
    fs::write(root.join(".git/hooks/pre-commit.sample"), "#!/bin/sh\n").expect("git hook");
    fs::write(root.join("Note.md"), "body").expect("note");
    let index = build(root);

    for path in [".git/config", ".git/hooks/pre-commit.sample"] {
        for error in [
            move_attachment(root, &index, path, "Media/stolen").expect_err("move must refuse"),
            rename_attachment(root, &index, path, "stolen").expect_err("rename must refuse"),
            delete_attachment(root, &index, path).expect_err("delete must refuse"),
        ] {
            assert!(
                matches!(&error, WriteError::InvalidInput(message) if message.contains("repository")),
                "'{path}' must be refused as repository internals, got {error:?}"
            );
        }
    }

    assert_eq!(
        fs::read_to_string(root.join(".git/config")).expect("git config"),
        "[core]\n",
        "the repository must be untouched"
    );
}

#[test]
fn import_still_refuses_an_extension_outside_the_upload_allowlist() {
    // The ingest policy is unchanged: what may *enter* a Vault is still the
    // eight uploadable extensions, whatever the Vault will now manage once a
    // file is present.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();

    let error = import_attachment_bytes(root, "Media/demo.mp4", BINARY_ASSET, 1024, false)
        .expect_err("upload must still refuse a video");

    assert!(
        matches!(&error, WriteError::InvalidInput(message) if message.contains("unsupported attachment extension: mp4")),
        "expected the existing upload refusal, got {error:?}"
    );
    assert!(!root.join("Media/demo.mp4").exists());
}

#[test]
fn move_note_carries_a_video_from_its_own_folder_and_rewrites_the_reference() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = vault_with_a_video_beside_its_note(root);
    let index = build(root);
    let entry = index.find_by_slug("clip").expect("clip");

    let outcome = move_or_rename_note(root, &index, entry, "Archive/Clip.md", &content_hash(&body))
        .expect("move the note");

    assert_eq!(
        outcome.moved_assets, 1,
        "the video travels with the note it sits beside"
    );
    assert!(!root.join("Media/demo.mp4").exists());
    assert_eq!(
        fs::read(root.join("Archive/demo.mp4")).expect("moved video"),
        BINARY_ASSET
    );
    embedded_asset_resolves_to(root, "Archive/Clip.md", "Archive/demo.mp4");
}

#[test]
fn move_note_leaves_a_video_outside_its_folder_in_place_and_repoints_it() {
    // #225 is unchanged for the newly recognised types: a shared media folder
    // must not be scattered across the Vault by an ordinary note move.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = "# B\n![](../_system/demo.mp4)\n";
    fs::create_dir_all(root.join("_system")).expect("system dir");
    fs::write(root.join("_system/demo.mp4"), BINARY_ASSET).expect("video");
    fs::create_dir_all(root.join("folder-x")).expect("folder-x");
    fs::write(root.join("folder-x/B.md"), body).expect("note");
    let index = build(root);
    let entry = index.find_by_slug("b").expect("b");

    let outcome = move_or_rename_note(root, &index, entry, "folder-z/B.md", &content_hash(body))
        .expect("move the note");

    assert_eq!(outcome.moved_assets, 0, "a shared video stays put");
    assert_eq!(
        fs::read(root.join("_system/demo.mp4")).expect("video stays put"),
        BINARY_ASSET
    );
    embedded_asset_resolves_to(root, "folder-z/B.md", "_system/demo.mp4");
}

#[test]
fn archive_and_delete_carry_a_video_the_way_they_carry_an_image() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = vault_with_a_video_beside_its_note(root);
    let index = build(root);
    let entry = index.find_by_slug("clip").expect("clip");

    archive_note(root, &index, entry, "90-archive/", &content_hash(&body)).expect("archive");
    assert!(!root.join("Media/demo.mp4").exists());
    assert_eq!(
        fs::read(root.join("90-archive/demo.mp4")).expect("archived video"),
        BINARY_ASSET
    );

    let index = build(root);
    let entry = index.find_by_slug("clip").expect("clip");
    let outcome = delete_note(root, &index, entry, &content_hash(&body)).expect("delete");

    assert_eq!(outcome.moved_assets, 1);
    assert_eq!(
        fs::read(root.join(".hatchdoor-trash/90-archive/demo.mp4")).expect("trashed video"),
        BINARY_ASSET
    );
}

#[test]
fn list_note_attachments_reports_every_non_markdown_reference() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(
        root.join("Analysis.md"),
        "![](demo.mp4)\n![](still.webp)\n[rows](rows.csv)\n![[voice.m4a]]\n[[Other Note]]\n[Plain](OtherNote)\n[Suffixed](OtherNote.md)\n",
    )
    .expect("note");
    fs::write(root.join("demo.mp4"), BINARY_ASSET).expect("video");
    fs::write(root.join("still.webp"), BINARY_ASSET).expect("image");
    fs::write(root.join("rows.csv"), "a,b\n").expect("data");
    fs::write(root.join("voice.m4a"), BINARY_ASSET).expect("audio");
    // Spaceless on purpose: the Markdown extractor splits a target on
    // whitespace, so `Other Note.md` would reduce to `Other` and never reach
    // the rule this asserts.
    fs::write(root.join("OtherNote.md"), "other").expect("other note");
    let index = build(root);
    let entry = index.find_by_slug("analysis").expect("analysis");

    let listed =
        list_note_attachments(root, &index, entry, &note_text(entry)).expect("list attachments");

    let mut paths: Vec<&str> = listed
        .iter()
        .map(|attachment| attachment.relative_path.as_str())
        .collect();
    paths.sort_unstable();
    assert_eq!(
        paths,
        ["demo.mp4", "rows.csv", "still.webp", "voice.m4a"],
        "a link to another note is never an attachment, with or without the .md suffix"
    );
}

#[test]
fn list_note_attachments_finds_a_file_as_the_app_does_and_lists_it_once() {
    // #908: a name alone and a path from the Vault root were both missed.
    let tmp = TempDir::new().expect("tempdir");
    let root = &tmp.path().join("vault");
    fs::create_dir_all(root.join("enc/sub")).expect("folders");
    fs::write(root.join("enc/my pic.png"), BINARY_ASSET).expect("image");
    fs::write(root.join("enc/sub/rows.csv"), "a,b\n").expect("data");
    fs::write(root.join("enc/plan.pdf"), "pdf").expect("pdf");
    fs::write(root.join("enc/other.png"), BINARY_ASSET).expect("image elsewhere");
    let outside = root.parent().expect("parent").join("hatchdoor-908-out.png");
    fs::write(&outside, BINARY_ASSET).expect("image outside the Vault");
    fs::write(
        root.join("enc/sub/Bare only.md"),
        "![[my pic.png]]\n\n![[enc/my pic.png]]\n\n![](/enc/my%20pic.png)\n\n\
         [[rows.csv]] [[plan.pdf#page=3]]\n\n\
         [elsewhere](other.png) ![out](../../../hatchdoor-908-out.png) `![[plan.pdf]]`\n",
    )
    .expect("note");
    let index = build(root);
    let entry = index.find_by_slug("bare-only").expect("bare only");

    let listed =
        list_note_attachments(root, &index, entry, &note_text(entry)).expect("list attachments");

    let paths: Vec<&str> = listed
        .iter()
        .map(|attachment| attachment.relative_path.as_str())
        .collect();
    assert_eq!(
        paths,
        ["enc/my pic.png", "enc/sub/rows.csv", "enc/plan.pdf"]
    );
}

#[test]
fn listing_passes_over_a_reference_to_a_symbolic_link() {
    // The attachment report opens only a regular file (#736), so a link in
    // the note's references is skipped rather than failing the whole listing.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("real.png"), BINARY_ASSET).expect("image");
    std::os::unix::fs::symlink("real.png", root.join("link.png")).expect("link");
    fs::write(root.join("Note.md"), "![](link.png) ![](real.png)").expect("note");
    let index = build(root);
    let entry = index.find_by_slug("note").expect("note");

    let listed =
        list_note_attachments(root, &index, entry, &note_text(entry)).expect("list attachments");

    let paths: Vec<&str> = listed
        .iter()
        .map(|attachment| attachment.relative_path.as_str())
        .collect();
    assert_eq!(paths, ["real.png"]);
}

#[test]
fn an_attachment_larger_than_one_read_chunk_reports_its_whole_size_and_hash() {
    // The description reads the file in fixed-size chunks, so the value has to
    // be proved against the whole-buffer hash over a file that spans several.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let bytes: Vec<u8> = (0..200_000u32).map(|index| (index % 251) as u8).collect();
    fs::write(root.join("big.bin"), &bytes).expect("asset");
    fs::write(root.join("Note.md"), "![](big.bin)").expect("note");
    let index = build(root);
    let entry = index.find_by_slug("note").expect("note");

    let listed =
        list_note_attachments(root, &index, entry, &note_text(entry)).expect("list attachments");

    let mut expected = 0xcbf29ce484222325u64;
    for byte in &bytes {
        expected ^= u64::from(*byte);
        expected = expected.wrapping_mul(0x100000001b3);
    }
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].size_bytes, bytes.len() as u64);
    assert_eq!(listed[0].content_hash, format!("fnv1a64:{expected:016x}"));
}

#[test]
fn a_wikilink_to_a_note_whose_title_contains_a_dot_is_not_an_asset() {
    // The realistic false positive of the broader rule: `Q3 2026 v1.2` reads as
    // the extension `2`. Nothing of that name exists on disk, and the existence
    // check is what keeps the note out of the asset plan.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("folder-x")).expect("folder-x");
    let body = "# B\nSee [[Q3 2026 v1.2]]\n";
    fs::write(root.join("folder-x/B.md"), body).expect("note");
    fs::write(root.join("folder-x/Q3 2026 v1.2.md"), "plan").expect("linked note");
    let index = build(root);

    let entry = index.find_by_slug("b").expect("b");
    assert!(
        list_note_attachments(root, &index, entry, &note_text(entry))
            .expect("list attachments")
            .is_empty(),
        "a dotted note title is not an attachment"
    );

    let entry = index.find_by_slug("b").expect("b");
    let outcome = move_or_rename_note(root, &index, entry, "folder-z/B.md", &content_hash(body))
        .expect("move the note");

    assert_eq!(outcome.moved_assets, 0);
    assert!(
        root.join("folder-x/Q3 2026 v1.2.md").exists(),
        "the linked note must not be dragged along as an asset"
    );
}

#[test]
fn an_asset_reference_inside_code_is_not_collected_or_rewritten_by_a_move() {
    // Pins this rewriter to the shared Markdown code-region scanner
    // (`cache::parse::for_non_code_line`, consolidated in #248). An embed
    // written inside a fenced block or an inline code span is documentation of
    // syntax, not a live reference: it must not drag a file along on a move,
    // and its text must survive the rewrite untouched.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("folder-x/media")).expect("media dir");
    fs::write(root.join("folder-x/media/live.png"), BINARY_ASSET).expect("live asset");
    fs::write(root.join("folder-x/media/fenced.png"), BINARY_ASSET).expect("fenced asset");
    fs::write(root.join("folder-x/media/inline.png"), BINARY_ASSET).expect("inline asset");
    let body = concat!(
        "# B\n",
        "![](./media/live.png)\n",
        "\n",
        "```markdown\n",
        "![](./media/fenced.png)\n",
        "```\n",
        "\n",
        "Write it as `![](./media/inline.png)` in your note.\n",
    );
    fs::write(root.join("folder-x/B.md"), body).expect("note");
    let index = build(root);

    let entry = index.find_by_slug("b").expect("b");
    let outcome = move_or_rename_note(root, &index, entry, "folder-z/B.md", &content_hash(body))
        .expect("move the note");

    assert_eq!(outcome.moved_assets, 1, "only the live embed travels");
    assert!(
        root.join("folder-z/media/live.png").exists(),
        "the live embed's file moved with the note"
    );
    assert!(
        root.join("folder-x/media/fenced.png").exists(),
        "an embed inside a fenced block is not a reference"
    );
    assert!(
        root.join("folder-x/media/inline.png").exists(),
        "an embed inside an inline code span is not a reference"
    );

    let moved = fs::read_to_string(root.join("folder-z/B.md")).expect("read moved note");
    assert!(
        moved.contains("![](./media/fenced.png)"),
        "the fenced embed's text is left exactly as written: {moved}"
    );
    assert!(
        moved.contains("`![](./media/inline.png)`"),
        "the inline-code embed's text is left exactly as written: {moved}"
    );
}

#[test]
fn attachment_operations_refuse_a_symlink_that_leads_into_the_git_directory() {
    // Reading the path as written is not enough: a link named anything at all
    // can lead into `.git`, and only the filesystem's own view sees through it.
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join(".git")).expect("git dir");
    fs::write(root.join(".git/config"), "[core]\n").expect("git config");
    symlink(root.join(".git"), root.join("gitlink")).expect("directory link");
    symlink(root.join(".git/config"), root.join("gitcfg")).expect("file link");
    fs::write(root.join("Note.md"), "body").expect("note");
    let index = build(root);

    for source in ["gitlink/config", "gitcfg"] {
        let error = move_attachment(root, &index, source, "Media/stolen")
            .expect_err("a link into the repository must be refused");
        assert!(
            matches!(&error, WriteError::InvalidInput(message) if message.contains("repository")),
            "'{source}' must be refused as repository internals, got {error:?}"
        );
        let error = delete_attachment(root, &index, source)
            .expect_err("a link into the repository must be refused");
        assert!(
            matches!(&error, WriteError::InvalidInput(message) if message.contains("repository")),
            "deleting '{source}' must be refused, got {error:?}"
        );
    }

    // The same link as a move *destination*, where nothing exists yet and only
    // the nearest existing ancestor can be resolved.
    fs::write(root.join("photo.png"), BINARY_ASSET).expect("asset");
    let error = move_attachment(root, &index, "photo.png", "gitlink/photo.png")
        .expect_err("a destination inside the repository must be refused");
    assert!(
        matches!(&error, WriteError::InvalidInput(message) if message.contains("repository")),
        "expected a repository refusal, got {error:?}"
    );

    assert_eq!(
        fs::read_to_string(root.join(".git/config")).expect("git config"),
        "[core]\n",
        "the repository must be untouched"
    );
}

// #252: inside a markdown table a bare `|` closes the cell, so Obsidian's
// alias pipe has to be written `\\|`. Every reader cut the target at the
// first `|` without checking what preceded it, so the target came out as
// `Target\\`, normalized into `Target/`, and matched no note. A link to a
// note that does not exist is the one case a rewrite correctly leaves
// alone, which is why 384 renames broke eight links and reported nothing.
#[test]
fn rename_rewrites_a_backlink_whose_alias_pipe_is_escaped() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("Target.md"), "body").expect("target");
    fs::write(
        root.join("Backlink.md"),
        "| port | host |\n| --- | --- |\n| 80 | [[Target\\|alias]] |\n",
    )
    .expect("backlink");
    let index = build(root);

    assert_eq!(index.outgoing_by_slug["backlink"], vec!["target"]);

    let entry = index.find_by_slug("target").expect("target").clone();
    let outcome = move_or_rename_note(root, &index, &entry, "Renamed.md", &content_hash("body"))
        .expect("rename");

    assert_eq!(outcome.rewritten_notes, 1);
    assert!(
        fs::read_to_string(root.join("Backlink.md"))
            .expect("read")
            .contains("[[Renamed\\|alias]]")
    );
}

#[test]
fn moving_a_note_rewrites_escaped_backlinks_by_path_and_by_anchor() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes")).expect("mkdir");
    fs::write(root.join("Notes/Target.md"), "body").expect("target");
    fs::write(
        root.join("Backlink.md"),
        "| a | [[Notes/Target\\|by path]] |\n| b | [[Target#Heading\\|by anchor]] |\n",
    )
    .expect("backlink");
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target").clone();

    let outcome = move_or_rename_note(
        root,
        &index,
        &entry,
        "Archive/Renamed.md",
        &content_hash("body"),
    )
    .expect("move");

    assert_eq!(outcome.rewritten_notes, 1);
    let backlink = fs::read_to_string(root.join("Backlink.md")).expect("read");
    // #235 unchanged: a path-qualified target keeps the full new path, and a
    // bare title that names exactly one note stays bare.
    assert!(
        backlink.contains("[[Archive/Renamed\\|by path]]"),
        "path-qualified escaped link not rewritten: {backlink}"
    );
    assert!(
        backlink.contains("[[Renamed#Heading\\|by anchor]]"),
        "anchored escaped link not rewritten: {backlink}"
    );
}

#[test]
fn archiving_a_note_rewrites_an_escaped_path_qualified_backlink() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("40-reference")).expect("mkdir");
    fs::write(root.join("40-reference/Idea.md"), "body").expect("target");
    fs::write(
        root.join("Backlink.md"),
        "| x | [[40-reference/Idea\\|the idea]] |",
    )
    .expect("backlink");
    let index = build(root);
    let entry = index.find_by_slug("idea").expect("idea");

    let outcome =
        archive_note(root, &index, entry, "90-archive/", &content_hash("body")).expect("archive");

    assert_eq!(outcome.rewritten_notes, 1);
    assert_eq!(
        fs::read_to_string(root.join("Backlink.md")).expect("backlink"),
        "| x | [[90-archive/Idea\\|the idea]] |"
    );
}

#[test]
fn a_rename_leaves_an_escaped_link_inside_code_byte_for_byte_unchanged() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("Target.md"), "body").expect("target");
    let original =
        "live [[Target\\|alias]]\ninline `[[Target\\|alias]]`\n```\n[[Target\\|alias]]\n```\n";
    fs::write(root.join("Backlink.md"), original).expect("backlink");
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target").clone();

    move_or_rename_note(root, &index, &entry, "Renamed.md", &content_hash("body")).expect("rename");

    let backlink = fs::read_to_string(root.join("Backlink.md")).expect("read");
    assert_eq!(
        backlink,
        "live [[Renamed\\|alias]]\ninline `[[Target\\|alias]]`\n```\n[[Target\\|alias]]\n```\n"
    );
}

#[test]
fn an_escaped_embed_with_a_size_suffix_travels_with_its_note() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes")).expect("mkdir");
    let body = "| pic |\n| --- |\n| ![[image.png\\|200]] |\n";
    fs::write(root.join("Notes/Target.md"), body).expect("target");
    fs::write(root.join("Notes/image.png"), "png").expect("asset");
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target").clone();

    let outcome = move_or_rename_note(
        root,
        &index,
        &entry,
        "Archive/Renamed.md",
        &content_hash(body),
    )
    .expect("move");

    // #225: the asset sits inside the note's own folder, so it travels.
    assert_eq!(outcome.moved_assets, 1);
    assert!(root.join("Archive/image.png").exists());
    assert!(!root.join("Notes/image.png").exists());
    assert_eq!(
        fs::read_to_string(root.join("Archive/Renamed.md")).expect("read"),
        "| pic |\n| --- |\n| ![[image.png\\|200]] |\n",
        "the embed keeps its escape and its size suffix"
    );
}

#[test]
fn rename_rewrites_the_notes_link_to_itself() {
    // #254: the planner used to skip the note being moved, on the assumption
    // that a note has nothing to say about its own name. A self-link is the
    // case that assumption misses.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = "See [[Power returns]] and [[Other]].\n";
    fs::write(root.join("Power returns.md"), body).expect("target");
    fs::write(root.join("Other.md"), "Link [[Power returns]]\n").expect("other");
    let index = build(root);
    let entry = index.find_by_slug("power-returns").expect("entry");

    let outcome = move_or_rename_note(
        root,
        &index,
        entry,
        "Power restored.md",
        &content_hash(body),
    )
    .expect("rename");

    assert_eq!(
        fs::read_to_string(root.join("Power restored.md")).expect("moved"),
        "See [[Power restored]] and [[Other]].\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("Other.md")).expect("other"),
        "Link [[Power restored]]\n"
    );
    assert_eq!(
        outcome.rewritten_notes, 1,
        "the moved note is not one of the backlinks the operation reports"
    );
}

#[test]
fn a_rename_whose_only_stale_link_is_the_notes_own_reports_no_rewritten_notes() {
    // `rewritten_notes` means "other notes rewritten". A caller comparing it
    // against its own list of expected backlinks must not see the moved note
    // counted twice: once as the operation's subject, once as a backlink.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = "Only [[Solo]].\n";
    fs::write(root.join("Solo.md"), body).expect("target");
    let index = build(root);
    let entry = index.find_by_slug("solo").expect("entry");

    let outcome =
        move_or_rename_note(root, &index, entry, "Duet.md", &content_hash(body)).expect("rename");

    assert_eq!(
        fs::read_to_string(root.join("Duet.md")).expect("moved"),
        "Only [[Duet]].\n"
    );
    assert_eq!(outcome.rewritten_notes, 0);
    assert_eq!(
        outcome.content_hash.as_deref(),
        Some(content_hash("Only [[Duet]].\n").as_str()),
        "the reported hash must be of the content the caller will read back"
    );
}

#[test]
fn a_self_link_falls_back_to_the_full_path_when_the_new_title_collides() {
    // #235's fallback applies to the note's own body exactly as it does to
    // everyone else's: the bare form is only safe while the new title names
    // one note.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes")).expect("notes");
    fs::create_dir_all(root.join("Other")).expect("other");
    let body = "See [[Target]].\n";
    fs::write(root.join("Notes/Target.md"), body).expect("target");
    fs::write(root.join("Other/Renamed.md"), "unrelated").expect("collider");
    let index = build(root);
    let entry = index.find_by_slug("target").expect("entry");

    move_or_rename_note(
        root,
        &index,
        entry,
        "Archive/Renamed.md",
        &content_hash(body),
    )
    .expect("move");

    assert_eq!(
        fs::read_to_string(root.join("Archive/Renamed.md")).expect("moved"),
        "See [[Archive/Renamed]].\n"
    );
}

#[test]
fn move_rewrites_a_path_qualified_link_to_itself_and_leaves_the_bare_one() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes")).expect("mkdir");
    let body = "Path self [[Notes/Idea]] and bare self [[Idea]].\n";
    fs::write(root.join("Notes/Idea.md"), body).expect("target");
    let index = build(root);
    let entry = index.find_by_slug("idea").expect("entry");

    move_or_rename_note(root, &index, entry, "Archive/Idea.md", &content_hash(body)).expect("move");

    assert_eq!(
        fs::read_to_string(root.join("Archive/Idea.md")).expect("moved"),
        "Path self [[Archive/Idea]] and bare self [[Idea]].\n",
        "the title did not change, so only the path-qualified form is stale"
    );
}

#[test]
fn archive_rewrites_a_path_qualified_link_to_itself_and_leaves_the_bare_one() {
    // Archive is a move (ADR-11) through the same entry point, so it carries
    // the same rule.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes")).expect("mkdir");
    let body = "Path self [[Notes/Idea]] and bare self [[Idea]].\n";
    fs::write(root.join("Notes/Idea.md"), body).expect("target");
    let index = build(root);
    let entry = index.find_by_slug("idea").expect("entry");

    archive_note(root, &index, entry, "90-archive/", &content_hash(body)).expect("archive");

    assert_eq!(
        fs::read_to_string(root.join("90-archive/Idea.md")).expect("archived"),
        "Path self [[90-archive/Idea]] and bare self [[Idea]].\n"
    );
}

#[test]
fn a_renamed_notes_self_link_keeps_its_anchor_and_its_alias() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = "[[Target#Heading]], [[Target|Alias]] and ![[Target^block-id]]\n";
    fs::write(root.join("Target.md"), body).expect("target");
    let index = build(root);
    let entry = index.find_by_slug("target").expect("entry");

    move_or_rename_note(root, &index, entry, "Renamed.md", &content_hash(body)).expect("rename");

    assert_eq!(
        fs::read_to_string(root.join("Renamed.md")).expect("moved"),
        "[[Renamed#Heading]], [[Renamed|Alias]] and ![[Renamed^block-id]]\n"
    );
}

#[test]
fn a_rename_leaves_a_self_link_inside_code_untouched() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = "live [[Target]]\ninline `[[Target]]`\n```\n[[Target]]\n```\n";
    fs::write(root.join("Target.md"), body).expect("target");
    let index = build(root);
    let entry = index.find_by_slug("target").expect("entry");

    move_or_rename_note(root, &index, entry, "Renamed.md", &content_hash(body)).expect("rename");

    assert_eq!(
        fs::read_to_string(root.join("Renamed.md")).expect("moved"),
        "live [[Renamed]]\ninline `[[Target]]`\n```\n[[Target]]\n```\n"
    );
}

#[test]
fn a_move_repoints_both_a_self_link_and_a_stationary_asset_reference() {
    // Both rewrites target the moved note's destination path, and the merge is
    // last-wins per path, so the two have to compose rather than race.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = "# B\n![](../_system/image.png)\nSee [[folder-x/B]].\n";
    fs::create_dir_all(root.join("_system")).expect("system dir");
    fs::write(root.join("_system/image.png"), BINARY_ASSET).expect("asset");
    fs::create_dir_all(root.join("folder-x")).expect("folder-x");
    fs::write(root.join("folder-x/B.md"), body).expect("note");
    let index = build(root);
    let entry = index.find_by_slug("b").expect("entry");

    let outcome =
        move_or_rename_note(root, &index, entry, "B.md", &content_hash(body)).expect("move");

    assert_eq!(outcome.moved_assets, 0, "#225: the asset stays where it is");
    assert_eq!(
        fs::read_to_string(root.join("B.md")).expect("moved"),
        "# B\n![](_system/image.png)\nSee [[B]].\n"
    );
    embedded_asset_resolves_to(root, "B.md", "_system/image.png");
}

#[test]
fn a_failed_move_restores_the_self_link_the_rewrite_had_changed() {
    use super::types::MutationPhase;

    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes")).expect("notes");
    let body = "See [[Target]].\n";
    fs::write(root.join("Notes/Target.md"), body).expect("target");
    let index = build(root);
    let entry = index.find_by_slug("target").expect("entry");

    let error = super::notes::move_or_rename_note_with_failure(
        root,
        &index,
        entry,
        "Archive/Renamed.md",
        &content_hash(body),
        |completed| {
            if completed == MutationPhase::Rewrite {
                Err(WriteError::Io("injected failure".to_string()))
            } else {
                Ok(())
            }
        },
    )
    .expect_err("the injected failure must surface");
    assert!(matches!(error, WriteError::Io(_)), "got {error:?}");

    assert_eq!(
        fs::read_to_string(root.join("Notes/Target.md")).expect("restored"),
        body,
        "the rolled-back note keeps its original self-link"
    );
    assert!(!root.join("Archive/Renamed.md").exists());
}

#[test]
fn delete_leaves_the_trashed_bodys_link_to_itself_as_written() {
    // #254 stops at the Vault's edge: the note is gone, so the link its
    // trashed copy holds to itself has nothing left to point at either way.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = "See [[Target]] and [[Other]].\n";
    fs::write(root.join("Target.md"), body).expect("target");
    fs::write(root.join("Other.md"), "Link [[Target]]\n").expect("other");
    let index = build(root);
    let entry = index.find_by_slug("target").expect("entry");

    let outcome = delete_note(root, &index, entry, &content_hash(body)).expect("delete");

    let trashed = format!("{}.md", outcome.trashed_path.expect("trash path"));
    assert_eq!(
        fs::read_to_string(root.join(trashed)).expect("trashed"),
        body,
        "the trashed body is kept byte for byte, self-link included"
    );
    assert_eq!(
        fs::read_to_string(root.join("Other.md")).expect("other"),
        "Link [[Target]]\n",
        "every other note keeps its link too (ADR-11)"
    );
    assert_eq!(outcome.rewritten_notes, 0);
}

// ---------------------------------------------------------------------------
// rename_tag (#242)
// ---------------------------------------------------------------------------

fn tag_vault(notes: &[(&str, &str)]) -> TempDir {
    let dir = TempDir::new().expect("temp dir");
    for (path, content) in notes {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().expect("parent")).expect("folders");
        fs::write(path, content).expect("note");
    }
    dir
}

fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).expect("read note")
}

fn plan_tag(root: &Path, old: &str, new: &str) -> Result<TagRename, TagRenameError> {
    rename_tag(root, &build_catalog(root), old, new, None)
}

fn apply_tag(root: &Path, old: &str, new: &str) -> TagRename {
    let plan = plan_tag(root, old, new).expect("plan");
    let hash = plan
        .plan_hash
        .expect("a plan with changes has a fingerprint");
    rename_tag(root, &build_catalog(root), old, new, Some(&hash)).expect("apply")
}

#[test]
fn rename_tag_plans_without_writing_and_applies_only_its_own_fingerprint() {
    let dir = tag_vault(&[("A.md", "---\ntags: [domain/homelab, other]\n---\nBody\n")]);
    let root = dir.path();
    let before = read(root, "A.md");

    let plan = plan_tag(root, "domain/homelab", "topic/homelab").expect("plan");
    assert!(!plan.applied);
    assert_eq!(plan.notes.len(), 1);
    assert_eq!(plan.notes[0].relative_path, "A");
    assert!(plan.plan_hash.is_some());
    assert!(plan.affected_paths.is_empty());
    assert_eq!(read(root, "A.md"), before, "a plan writes nothing");

    let stale = rename_tag(
        root,
        &build_catalog(root),
        "domain/homelab",
        "topic/homelab",
        Some("fnv1a64:0000000000000000"),
    );
    assert_eq!(stale, Err(TagRenameError::StalePlan));
    assert_eq!(read(root, "A.md"), before, "a stale plan writes nothing");

    let applied = rename_tag(
        root,
        &build_catalog(root),
        "domain/homelab",
        "topic/homelab",
        plan.plan_hash.as_deref(),
    )
    .expect("apply");
    assert!(applied.applied);
    assert_eq!(applied.affected_paths, vec![root.join("A.md")]);
    assert_eq!(
        read(root, "A.md"),
        "---\ntags: [topic/homelab, other]\n---\nBody\n"
    );
    assert_eq!(
        applied.notes[0].content_hash,
        content_hash(&read(root, "A.md")),
        "the reported hash is spendable on the next write"
    );
}

#[test]
fn rename_tag_refuses_a_fingerprint_the_vault_has_moved_past() {
    let dir = tag_vault(&[("A.md", "---\ntags: [domain/x]\n---\n")]);
    let root = dir.path();
    let plan = plan_tag(root, "domain", "topic").expect("plan");
    fs::write(root.join("B.md"), "---\ntags: [domain/y]\n---\n").expect("new note");

    let result = rename_tag(
        root,
        &build_catalog(root),
        "domain",
        "topic",
        plan.plan_hash.as_deref(),
    );
    assert_eq!(result, Err(TagRenameError::StalePlan));
    assert_eq!(read(root, "A.md"), "---\ntags: [domain/x]\n---\n");
    assert_eq!(read(root, "B.md"), "---\ntags: [domain/y]\n---\n");
}

#[test]
fn renaming_a_namespace_nobody_carries_renames_everything_beneath_it() {
    let dir = tag_vault(&[
        (
            "A.md",
            "---\ntags: [domain/homelab, domain/plans/q3]\n---\n",
        ),
        ("B.md", "Body with #domain/homelab and #Domain/Plans.\n"),
        ("C.md", "---\ntags: [domainish/x]\n---\n#domainish/y\n"),
    ]);
    let root = dir.path();
    let applied = apply_tag(root, "#domain", "topic");
    assert_eq!(applied.notes.len(), 2);
    assert_eq!(
        read(root, "A.md"),
        "---\ntags: [topic/homelab, topic/plans/q3]\n---\n"
    );
    assert_eq!(
        read(root, "B.md"),
        "Body with #topic/homelab and #topic/Plans.\n",
        "the renamed part is written as asked; what sits beneath it keeps its spelling"
    );
    assert_eq!(
        read(root, "C.md"),
        "---\ntags: [domainish/x]\n---\n#domainish/y\n"
    );
}

#[test]
fn rename_tag_reports_frontmatter_and_body_changes_separately() {
    let dir = tag_vault(&[
        ("Both.md", "---\ntags: [a/b]\n---\nSee #a/b here.\n"),
        ("Front.md", "---\ntags: [a/b]\n---\nNothing inline.\n"),
        ("Body.md", "Only #a/b inline.\n"),
    ]);
    let root = dir.path();
    let plan = plan_tag(root, "a/b", "c/d").expect("plan");
    assert_eq!(plan.notes.len(), 3);
    assert_eq!(plan.frontmatter_notes, 2);
    assert_eq!(plan.body_notes, 2);
    let both = plan
        .notes
        .iter()
        .find(|note| note.relative_path == "Both")
        .expect("both");
    assert!(both.frontmatter && both.body);

    apply_tag(root, "a/b", "c/d");
    assert_eq!(
        read(root, "Both.md"),
        "---\ntags: [c/d]\n---\nSee #c/d here.\n"
    );
    assert_eq!(read(root, "Body.md"), "Only #c/d inline.\n");
}

#[test]
fn rename_tag_leaves_hashtags_in_code_alone() {
    let content = concat!(
        "Prose #a/b.\n",
        "```\n",
        "#a/b in a fence\n",
        "```\n",
        "~~~\n",
        "#a/b in a tilde fence\n",
        "~~~\n",
        "Inline `#a/b` code and #a/b again.\n",
    );
    let dir = tag_vault(&[("A.md", content)]);
    let root = dir.path();
    apply_tag(root, "a/b", "x/y");
    assert_eq!(
        read(root, "A.md"),
        content
            .replace("Prose #a/b.", "Prose #x/y.")
            .replace("code and #a/b again", "code and #x/y again")
    );
}

#[test]
fn rename_tag_leaves_hashtags_in_a_block_of_code_inside_another_alone() {
    let content = concat!(
        "> Prose #a/b.\r\n",
        "> ```\r\n",
        "> #a/b\r\n",
        "> ```\r\n",
        "\r\n",
        "- #a/b\r\n",
        "\r\n",
        "      #a/b\r\n",
    );
    let dir = tag_vault(&[("A.md", content), ("Code.md", "> ```\n> #a/b\n> ```\n")]);
    let root = dir.path();
    apply_tag(root, "a/b", "x/y");
    assert_eq!(
        read(root, "A.md"),
        content
            .replace("Prose #a/b", "Prose #x/y")
            .replace("- #a/b", "- #x/y")
    );
    assert_eq!(read(root, "Code.md"), "> ```\n> #a/b\n> ```\n");
}

#[test]
fn a_hashtag_in_quoted_code_does_not_block_a_tag_delete() {
    let dir = tag_vault(&[(
        "A.md",
        "---\ntags: [a/b, keep]\n---\n\n> ```\n> #a/b\n> ```\n",
    )]);
    let root = dir.path();
    let plan = delete_tag(root, &build(root), "a/b", None).expect("plan");
    delete_tag(root, &build(root), "a/b", plan.plan_hash.as_deref()).expect("delete");
    assert_eq!(
        read(root, "A.md"),
        "---\ntags: [keep]\n---\n\n> ```\n> #a/b\n> ```\n"
    );
}

#[test]
fn renaming_into_a_tag_the_note_already_carries_leaves_it_once() {
    let dir = tag_vault(&[
        ("A.md", "---\ntags: [topic/x, domain/x, keep]\n---\n"),
        ("B.md", "---\ntags:\n  - domain/x\n  - topic/x\n---\n"),
        ("C.md", "---\ntags: [dup, dup, domain/x]\n---\n"),
        ("D.md", "---\ntags: [topic/unrelated]\n---\n"),
    ]);
    let root = dir.path();
    let plan = plan_tag(root, "domain", "topic").expect("plan");
    assert_eq!(
        plan.already_tagged_notes, 3,
        "A, B and D already carry topic/*"
    );
    let applied = apply_tag(root, "domain", "topic");
    assert_eq!(applied.already_tagged_notes, 3);
    assert_eq!(read(root, "A.md"), "---\ntags: [topic/x, keep]\n---\n");
    assert_eq!(read(root, "B.md"), "---\ntags:\n  - topic/x\n---\n");
    assert_eq!(
        read(root, "C.md"),
        "---\ntags: [dup, dup, topic/x]\n---\n",
        "duplicates the rename did not make are not its business"
    );
}

#[test]
fn rename_tag_changes_only_the_renamed_characters_of_either_list_form() {
    let one_line = "---\ntitle: \"Quoted: title\"\ntags: [alpha, domain/homelab, beta]\n# a comment\nstatus: draft\n---\n\n# Heading\nbody text\n";
    let block = "---\nstatus: draft\ntags:\n    - alpha\n    - domain/homelab\ncreated: 2026-01-01\n---\nbody\n";
    let dir = tag_vault(&[("One.md", one_line), ("Block.md", block)]);
    let root = dir.path();
    apply_tag(root, "domain/homelab", "topic/homelab");
    assert_eq!(
        read(root, "One.md"),
        one_line.replace("domain/homelab", "topic/homelab")
    );
    assert_eq!(
        read(root, "Block.md"),
        block.replace("domain/homelab", "topic/homelab")
    );
}

#[test]
fn a_crlf_note_keeps_its_line_endings() {
    let content = "---\r\ntags: [a/b]\r\n---\r\nSee #a/b\r\n";
    let dir = tag_vault(&[("A.md", content)]);
    let root = dir.path();
    apply_tag(root, "a/b", "c/d");
    assert_eq!(read(root, "A.md"), content.replace("a/b", "c/d"));
}

#[test]
fn a_tag_list_the_editor_would_restyle_refuses_the_whole_rename() {
    let dir = tag_vault(&[
        ("Fine.md", "---\ntags: [domain/x]\n---\n"),
        ("Quoted.md", "---\ntags: [\"domain/y\", other]\n---\n"),
        ("Spaced.md", "---\ntags: [ domain/z ]\n---\n"),
    ]);
    let root = dir.path();
    let error = plan_tag(root, "domain", "topic").expect_err("refused");
    let TagRenameError::UnsupportedShape(notes) = error else {
        panic!("expected an unsupported-shape refusal, got {error:?}");
    };
    let paths: Vec<&str> = notes
        .iter()
        .map(|note| note.relative_path.as_str())
        .collect();
    assert_eq!(paths, vec!["Quoted", "Spaced"]);
    assert_eq!(
        read(root, "Fine.md"),
        "---\ntags: [domain/x]\n---\n",
        "nothing written"
    );
}

#[test]
fn a_tag_the_rename_cannot_reach_refuses_rather_than_half_renaming() {
    // Invalid YAML: the index still reads the tag through its fallback, but no
    // editor can rewrite a block that does not parse.
    let broken = "---\ntags: [domain/x\nbad: : :\n---\n";
    // A code span inside an inline tag: indexed as `domain/y`, spelled by no
    // single run of text.
    let split = "See #domain/`x`y here.\n";
    // An inline tag renamed into a name with no namespace stops being a tag.
    let flat = "See #domain/z here.\n";
    for (content, new) in [(broken, "topic"), (split, "topic"), (flat, "z")] {
        let dir = tag_vault(&[("A.md", content)]);
        let root = dir.path();
        let old = if new == "z" { "domain/z" } else { "domain" };
        let error = plan_tag(root, old, new).expect_err("refused");
        assert!(
            matches!(&error, TagRenameError::UnsupportedShape(notes) if notes[0].relative_path == "A"),
            "{content:?}: {error:?}"
        );
        assert_eq!(read(root, "A.md"), content);
    }
}

#[test]
fn rename_tag_matches_any_case_and_writes_lowercase() {
    let dir = tag_vault(&[(
        "A.md",
        "---\ntags: [Domain/HomeLab]\n---\n#DOMAIN/HomeLab\n",
    )]);
    let root = dir.path();
    apply_tag(root, "domain", "topic");
    assert_eq!(
        read(root, "A.md"),
        "---\ntags: [topic/HomeLab]\n---\n#topic/HomeLab\n"
    );
}

#[test]
fn rename_tag_refuses_a_new_name_the_vault_could_not_hold() {
    let dir = tag_vault(&[("A.md", "---\ntags: [a/b]\n---\n")]);
    let root = dir.path();
    for bad in [
        "Topic",
        "has space",
        "dot.ted",
        "a//b",
        "/lead",
        "trail/",
        "",
        "#",
        "a/b/c",
    ] {
        let old = if bad == "a/b/c" { "a/b" } else { "a" };
        let result = plan_tag(root, old, bad);
        assert!(
            matches!(result, Err(TagRenameError::InvalidTagName(_))),
            "{bad:?}: {result:?}"
        );
    }
    assert!(plan_tag(root, "a", "#topic-1_x/sub").is_ok());
    assert!(matches!(
        plan_tag(root, "a", " c/d "),
        Err(TagRenameError::InvalidTagName(_))
    ));
    assert!(
        matches!(
            plan_tag(root, "a", "\u{01C5}x"),
            Err(TagRenameError::InvalidTagName(_))
        ),
        "a titlecase letter lowercases to something else, so it is not lowercase"
    );
    assert!(matches!(
        plan_tag(root, "bad name", "topic"),
        Err(TagRenameError::InvalidTagName(_))
    ));
}

#[test]
fn a_tag_nobody_carries_plans_zero_and_is_not_an_error() {
    let dir = tag_vault(&[("A.md", "---\ntags: [a/b]\n---\n")]);
    let plan = plan_tag(dir.path(), "nothing/here", "x").expect("zero plan");
    assert!(plan.notes.is_empty());
    assert_eq!(plan.plan_hash, None);
}

#[test]
fn a_failed_write_partway_restores_every_note_already_written() {
    let dir = tag_vault(&[
        ("A.md", "---\ntags: [a/b]\n---\n"),
        ("B.md", "#a/b\n"),
        ("C.md", "---\ntags: [a/b]\n---\n"),
    ]);
    let root = dir.path();
    let before: Vec<String> = ["A.md", "B.md", "C.md"]
        .iter()
        .map(|p| read(root, p))
        .collect();
    let plan = plan_tag(root, "a/b", "c/d").expect("plan");
    let result = super::tags::rename_tag_with_failure(
        root,
        &build_catalog(root),
        "a/b",
        "c/d",
        plan.plan_hash.as_deref(),
        |position| {
            if position == 1 {
                Err(WriteError::Io("injected failure".to_string()))
            } else {
                Ok(())
            }
        },
    );
    assert!(
        matches!(result, Err(TagRenameError::Write(WriteError::Io(_)))),
        "{result:?}"
    );
    let after: Vec<String> = ["A.md", "B.md", "C.md"]
        .iter()
        .map(|p| read(root, p))
        .collect();
    assert_eq!(after, before);
}

/// Issue #321, acceptance 3: `rename_tag` reads every matching note under the
/// Vault's mutation lock, but a person editing the Vault in Obsidian is not
/// bound by it. A save that lands after the front-loaded staleness pass, while
/// earlier notes in the same apply loop are being written, must be refused at
/// the note it hit rather than replaced by text built from the copy the plan
/// read.
#[test]
fn a_manual_save_partway_through_a_tag_rename_is_refused_not_overwritten() {
    let dir = tag_vault(&[
        ("A.md", "---\ntags: [a/b]\n---\n"),
        ("B.md", "---\ntags: [a/b]\n---\n"),
        ("C.md", "---\ntags: [a/b]\n---\n"),
    ]);
    let root = dir.path();
    let manual = "---\ntags: [a/b]\n---\n\nSaved in Obsidian while the rename ran.\n";
    let plan = plan_tag(root, "a/b", "c/d").expect("plan");

    let result = super::tags::rename_tag_with_failure(
        root,
        &build_catalog(root),
        "a/b",
        "c/d",
        plan.plan_hash.as_deref(),
        |position| {
            // A concurrent save to a note this rename has not reached yet,
            // landing after the plan read it and after the pre-check passed.
            if position == 0 {
                fs::write(root.join("C.md"), manual).expect("manual save");
            }
            Ok(())
        },
    );

    assert!(
        matches!(result, Err(TagRenameError::Write(WriteError::Conflict(_)))),
        "{result:?}"
    );
    assert_eq!(
        read(root, "C.md"),
        manual,
        "the concurrent save must survive untouched"
    );
    assert_eq!(
        read(root, "A.md"),
        "---\ntags: [a/b]\n---\n",
        "the notes already written must be rolled back"
    );
    assert_eq!(read(root, "B.md"), "---\ntags: [a/b]\n---\n");
}

#[test]
fn running_the_same_rename_twice_changes_nothing_the_second_time() {
    let dir = tag_vault(&[
        ("A.md", "---\ntags: [domain/x, topic/x]\n---\n#domain/y\n"),
        ("B.md", "---\ntags:\n  - Domain\n---\n"),
    ]);
    let root = dir.path();
    apply_tag(root, "domain", "topic");
    let again = plan_tag(root, "domain", "topic").expect("second plan");
    assert!(again.notes.is_empty(), "{again:?}");
    assert_eq!(again.plan_hash, None);
}

#[test]
fn a_rename_into_an_ancestor_that_would_not_settle_is_refused() {
    // `domain/x/x` would become `domain/x`, still under `domain/x`.
    let dir = tag_vault(&[("A.md", "---\ntags: [domain/x/x]\n---\n")]);
    let root = dir.path();
    assert!(matches!(
        plan_tag(root, "domain/x", "domain"),
        Err(TagRenameError::InvalidTagName(_))
    ));
    assert_eq!(read(root, "A.md"), "---\ntags: [domain/x/x]\n---\n");

    // Without such a tag the same rename flattens and then settles.
    let dir = tag_vault(&[("B.md", "---\ntags: [domain/x/y]\n---\n")]);
    let root = dir.path();
    apply_tag(root, "domain/x", "domain");
    assert_eq!(read(root, "B.md"), "---\ntags: [domain/y]\n---\n");
    assert!(
        plan_tag(root, "domain/x", "domain")
            .expect("second")
            .notes
            .is_empty()
    );
}

// ---------------------------------------------------------------------------
// delete_tag (#258)
// ---------------------------------------------------------------------------

fn plan_delete(root: &Path, tag: &str) -> Result<TagDelete, TagDeleteError> {
    delete_tag(root, &build_catalog(root), tag, None)
}

fn apply_delete(root: &Path, tag: &str) -> TagDelete {
    let plan = plan_delete(root, tag).expect("plan");
    let hash = plan
        .plan_hash
        .expect("a plan with changes has a fingerprint");
    delete_tag(root, &build_catalog(root), tag, Some(&hash)).expect("apply")
}

#[test]
fn delete_tag_plans_without_writing_and_applies_only_its_own_fingerprint() {
    let dir = tag_vault(&[
        ("A.md", "---\ntags: [a, draft, b]\n---\nBody\n"),
        ("B.md", "---\ntags: [other]\n---\n"),
    ]);
    let root = dir.path();
    let before = read(root, "A.md");

    let plan = plan_delete(root, "draft").expect("plan");
    assert!(!plan.applied);
    assert_eq!(plan.tag, "draft");
    assert_eq!(plan.notes.len(), 1);
    assert_eq!(plan.notes[0].relative_path, "A");
    assert!(plan.plan_hash.is_some());
    assert!(plan.affected_paths.is_empty());
    assert_eq!(read(root, "A.md"), before, "a plan writes nothing");

    let stale = delete_tag(
        root,
        &build_catalog(root),
        "draft",
        Some("fnv1a64:0000000000000000"),
    );
    assert_eq!(stale, Err(TagDeleteError::StalePlan));
    assert_eq!(read(root, "A.md"), before, "a stale plan writes nothing");

    let applied = delete_tag(
        root,
        &build_catalog(root),
        "draft",
        plan.plan_hash.as_deref(),
    )
    .expect("apply");
    assert!(applied.applied);
    assert_eq!(applied.affected_paths, vec![root.join("A.md")]);
    assert_eq!(
        read(root, "A.md"),
        "---\ntags: [a, b]\n---\nBody\n",
        "only the deleted item goes; the list keeps its one-line form"
    );
    assert_eq!(
        applied.notes[0].content_hash,
        content_hash(&read(root, "A.md")),
        "the reported hash is spendable on the next write"
    );
    assert!(
        !extract_tags(&read(root, "A.md")).contains("draft"),
        "the index no longer reads the tag"
    );
}

#[test]
fn delete_tag_refuses_a_fingerprint_the_vault_has_moved_past() {
    let dir = tag_vault(&[("A.md", "---\ntags: [draft]\n---\n")]);
    let root = dir.path();
    let plan = plan_delete(root, "draft").expect("plan");
    fs::write(root.join("B.md"), "---\ntags: [draft]\n---\n").expect("new note");

    let result = delete_tag(
        root,
        &build_catalog(root),
        "draft",
        plan.plan_hash.as_deref(),
    );
    assert_eq!(result, Err(TagDeleteError::StalePlan));
    assert_eq!(read(root, "A.md"), "---\ntags: [draft]\n---\n");
    assert_eq!(read(root, "B.md"), "---\ntags: [draft]\n---\n");
}

#[test]
fn a_note_losing_its_last_tag_keeps_an_empty_list_and_every_other_byte() {
    let dir = tag_vault(&[
        (
            "Flow.md",
            "---\ntitle: Flow\ntags: [draft]\n# a comment\nstatus: open\n---\nBody #x/y stays.\n",
        ),
        (
            "Block.md",
            "---\ntags:\n  - draft\naliases: [b]\n---\nBody\n",
        ),
        ("Scalar.md", "---\ntags: draft\ntitle: S\n---\n"),
        ("Hashed.md", "---\ntags: [\"#Draft\", keep]\n---\n"),
    ]);
    let root = dir.path();
    let applied = apply_delete(root, "draft");
    assert_eq!(applied.notes.len(), 4);
    assert_eq!(
        read(root, "Flow.md"),
        "---\ntitle: Flow\ntags: []\n# a comment\nstatus: open\n---\nBody #x/y stays.\n"
    );
    assert_eq!(
        read(root, "Block.md"),
        "---\ntags: []\naliases: [b]\n---\nBody\n",
        "an emptied block list has no block form, so it becomes one line"
    );
    assert_eq!(read(root, "Scalar.md"), "---\ntags: []\ntitle: S\n---\n");
    assert_eq!(read(root, "Hashed.md"), "---\ntags: [keep]\n---\n");
}

#[test]
fn a_block_list_keeps_its_shape_when_other_tags_remain() {
    let dir = tag_vault(&[("A.md", "---\ntags:\n  - a\n  - draft\n  - b\n---\n")]);
    let root = dir.path();
    apply_delete(root, "draft");
    assert_eq!(read(root, "A.md"), "---\ntags:\n  - a\n  - b\n---\n");
}

#[test]
fn delete_tag_matches_any_case_and_accepts_a_leading_hash() {
    let dir = tag_vault(&[
        ("A.md", "---\ntags: [Draft]\n---\n"),
        ("B.md", "---\ntags: [draft]\n---\n"),
    ]);
    let root = dir.path();
    let plan = plan_delete(root, "#Draft").expect("plan");
    assert_eq!(plan.tag, "draft");
    assert_eq!(plan.notes.len(), 2);
    assert_eq!(
        plan.plan_hash,
        plan_delete(root, "draft").expect("plan").plan_hash,
        "#Draft and draft are the same delete"
    );
    apply_delete(root, "#DRAFT");
    assert_eq!(read(root, "A.md"), "---\ntags: []\n---\n");
    assert_eq!(read(root, "B.md"), "---\ntags: []\n---\n");
}

#[test]
fn deleting_a_tag_no_note_carries_plans_nothing() {
    let dir = tag_vault(&[("A.md", "---\ntags: [drafts, draftish/x]\n---\n")]);
    let root = dir.path();
    let plan = plan_delete(root, "draft").expect("plan");
    assert!(plan.notes.is_empty());
    assert_eq!(plan.plan_hash, None);
}

#[test]
fn delete_tag_refuses_while_any_note_uses_the_tag_inline() {
    let dir = tag_vault(&[
        ("Front.md", "---\ntags: [area/work]\n---\n"),
        ("Both.md", "---\ntags: [area/work]\n---\nSee #area/work.\n"),
        ("Body.md", "Only #Area/Work inline.\n"),
        (
            "Code.md",
            "---\ntags: [area/work]\n---\n`#area/work` is code.\n",
        ),
    ]);
    let root = dir.path();
    let before: Vec<String> = ["Front.md", "Both.md", "Body.md", "Code.md"]
        .iter()
        .map(|path| read(root, path))
        .collect();

    let Err(TagDeleteError::InlineUse(notes)) = plan_delete(root, "area/work") else {
        panic!("an inline use refuses the whole delete");
    };
    assert_eq!(notes, vec!["Body".to_string(), "Both".to_string()]);

    let refused = delete_tag(
        root,
        &build_catalog(root),
        "area/work",
        Some("fnv1a64:0000000000000000"),
    );
    assert!(matches!(refused, Err(TagDeleteError::InlineUse(_))));
    let after: Vec<String> = ["Front.md", "Both.md", "Body.md", "Code.md"]
        .iter()
        .map(|path| read(root, path))
        .collect();
    assert_eq!(after, before, "a refused delete writes nothing");
}

#[test]
fn delete_tag_refuses_while_any_tag_is_nested_under_it() {
    let dir = tag_vault(&[
        ("A.md", "---\ntags: [domain, domain/work]\n---\n"),
        (
            "B.md",
            "---\ntags: [domain/work/x]\n---\n#domain/work here\n",
        ),
        ("C.md", "---\ntags: [domainish/x, domain]\n---\n"),
    ]);
    let root = dir.path();
    let Err(TagDeleteError::NestedTags(nested)) = plan_delete(root, "domain") else {
        panic!("a nested tag refuses the whole delete");
    };
    assert_eq!(
        nested,
        vec![
            NestedTag {
                tag: "domain/work".to_string(),
                notes: 2
            },
            NestedTag {
                tag: "domain/work/x".to_string(),
                notes: 1
            },
        ]
    );
    assert_eq!(
        read(root, "A.md"),
        "---\ntags: [domain, domain/work]\n---\n"
    );
    assert_eq!(
        read(root, "C.md"),
        "---\ntags: [domainish/x, domain]\n---\n"
    );

    // Cleared bottom-up, the same delete goes through.
    apply_delete(root, "domain/work/x");
    fs::write(root.join("B.md"), "---\ntags: []\n---\nnothing inline\n").expect("edit");
    apply_delete(root, "domain/work");
    apply_delete(root, "domain");
    assert_eq!(read(root, "A.md"), "---\ntags: []\n---\n");
    assert_eq!(read(root, "C.md"), "---\ntags: [domainish/x]\n---\n");
}

#[test]
fn delete_tag_refuses_a_name_the_vault_could_not_hold() {
    let dir = tag_vault(&[("A.md", "---\ntags: [draft]\n---\n")]);
    let root = dir.path();
    for bad in ["", "#", "a b", "a//b", "/a"] {
        assert!(
            matches!(
                plan_delete(root, bad),
                Err(TagDeleteError::InvalidTagName(_))
            ),
            "{bad:?}"
        );
    }
}

#[test]
fn delete_tag_refuses_a_note_it_cannot_edit_in_place() {
    let dir = tag_vault(&[
        ("Quoted.md", "---\ntags: [ 'draft' ,  x ]\n---\n"),
        ("Fine.md", "---\ntags: [draft]\n---\n"),
    ]);
    let root = dir.path();
    fs::write(root.join("Bytes.md"), b"---\ntags: [draft]\n---\n\xff\n").expect("bytes");
    let Err(TagDeleteError::UnsupportedShape(notes)) = plan_delete(root, "draft") else {
        panic!("a note that cannot be edited in place refuses the whole delete");
    };
    let paths: Vec<&str> = notes
        .iter()
        .map(|note| note.relative_path.as_str())
        .collect();
    assert_eq!(paths, vec!["Bytes", "Quoted"]);
    assert_eq!(read(root, "Fine.md"), "---\ntags: [draft]\n---\n");

    // A note that is not text and does not carry the tag is no obstacle.
    fs::remove_file(root.join("Quoted.md")).expect("remove");
    fs::write(root.join("Bytes.md"), b"---\ntags: [x]\n---\n\xff\n").expect("bytes");
    apply_delete(root, "draft");
    assert_eq!(read(root, "Fine.md"), "---\ntags: []\n---\n");
}

#[test]
fn deleting_a_tag_removes_every_spelling_and_leaves_nothing_for_a_second_run() {
    let dir = tag_vault(&[("A.md", "---\ntags: [draft, keep, Draft]\n---\n")]);
    let root = dir.path();
    apply_delete(root, "draft");
    assert_eq!(read(root, "A.md"), "---\ntags: [keep]\n---\n");
    let again = plan_delete(root, "draft").expect("second plan");
    assert!(again.notes.is_empty(), "{again:?}");
    assert_eq!(again.plan_hash, None);
}

// ---------------------------------------------------------------------------
// Writes on a filesystem that cannot exchange two names (#345).
//
// OpenZFS before 2.2.0, and every FUSE filesystem, reject `renameat2`'s flags
// with `EINVAL`. Hatchdoor 2.5.0 made the exchange its commit point with no
// way back, so a Vault on such a host could create notes and nothing else.
// CI cannot mount one of those filesystems, so these tests make the write
// layer's directory answer as one instead, through the same errno the kernel
// would return.
// ---------------------------------------------------------------------------

/// A Vault root whose filesystem refuses `renameat2`'s flags.
fn without_exchange() -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    crate::rename_flags::force_unsupported_for_tests(tmp.path());
    tmp
}

#[test]
fn every_conditional_note_write_commits_without_an_exchange() {
    let tmp = without_exchange();
    let root = tmp.path();
    fs::write(root.join("Note.md"), "# Note\n\n## Log\nold\n").expect("note");

    let index = build(root);
    let entry = index.find_by_slug("note").expect("note").clone();
    let hash = content_hash("# Note\n\n## Log\nold\n");
    append_note(&entry, "appended\n", &hash).expect("append must work without an exchange");

    let index = build(root);
    let entry = index.find_by_slug("note").expect("note").clone();
    let content = fs::read_to_string(root.join("Note.md")).expect("read");
    edit_note(&entry, "old", "edited", &content_hash(&content), false)
        .expect("edit must work without an exchange");

    let index = build(root);
    let entry = index.find_by_slug("note").expect("note").clone();
    let content = fs::read_to_string(root.join("Note.md")).expect("read");
    replace_section(
        &entry,
        "## Log",
        SectionMode::Replace,
        "replaced\n",
        &content_hash(&content),
    )
    .expect("replace_section must work without an exchange");

    let index = build(root);
    let entry = index.find_by_slug("note").expect("note").clone();
    let content = fs::read_to_string(root.join("Note.md")).expect("read");
    let mut updates = serde_json::Map::new();
    updates.insert("status".to_string(), serde_json::json!("done"));
    update_note_frontmatter(&entry, updates, &content_hash(&content))
        .expect("update_frontmatter must work without an exchange");

    let index = build(root);
    let entry = index.find_by_slug("note").expect("note").clone();
    let content = fs::read_to_string(root.join("Note.md")).expect("read");
    update_note(&entry, "# Note\n\nwhole\n", &content_hash(&content))
        .expect("update_note must work without an exchange");

    assert_eq!(
        fs::read_to_string(root.join("Note.md")).expect("read"),
        "# Note\n\nwhole\n"
    );
    assert!(
        leftover_sidecars(root).is_empty(),
        "no temporary sidecar may survive a committed write"
    );
}

#[test]
fn a_stale_expected_hash_is_still_refused_without_an_exchange() {
    let tmp = without_exchange();
    let root = tmp.path();
    fs::write(root.join("Note.md"), "# Note\nbody\n").expect("note");
    let index = build(root);
    let entry = index.find_by_slug("note").expect("note").clone();

    let error = append_note(&entry, "more\n", &content_hash("# Note\nsomething else\n"))
        .expect_err("a stale hash must still be refused");

    match error {
        WriteError::Conflict(message) => assert!(
            message.starts_with("note changed since it was read: expected "),
            "the conflict must keep its wording, got: {message}"
        ),
        other => panic!("expected a conflict, got {other:?}"),
    }
    assert_eq!(
        fs::read_to_string(root.join("Note.md")).expect("read"),
        "# Note\nbody\n",
        "a refused write must leave the note alone"
    );
    assert!(
        leftover_sidecars(root).is_empty(),
        "a refused write must not leave its prepared bytes behind"
    );
}

#[test]
fn move_rename_archive_and_delete_all_work_without_an_exchange() {
    let tmp = without_exchange();
    let root = tmp.path();
    fs::create_dir_all(root.join("inbox")).expect("mkdir");
    fs::write(root.join("inbox/Idea.md"), "body\n").expect("note");
    fs::write(root.join("Keep.md"), "kept\n").expect("second note");

    let index = build(root);
    let entry = index.find_by_slug("idea").expect("idea");
    let outcome = move_or_rename_note(
        root,
        &index,
        entry,
        "projects/Idea.md",
        &content_hash("body\n"),
    )
    .expect("move must work without an exchange");
    assert_eq!(outcome.relative_path, Some("projects/Idea".to_string()));
    assert!(root.join("projects/Idea.md").exists());
    assert!(!root.join("inbox/Idea.md").exists());

    let index = build(root);
    let entry = index.find_by_slug("idea").expect("idea");
    archive_note(root, &index, entry, "90-archive/", &content_hash("body\n"))
        .expect("archive must work without an exchange");
    assert!(root.join("90-archive/Idea.md").exists());

    let index = build(root);
    let entry = index.find_by_slug("keep").expect("keep");
    let outcome = delete_note(root, &index, entry, &content_hash("kept\n"))
        .expect("delete must work without an exchange");
    assert!(
        outcome.trashed_path.is_some(),
        "delete is a move into the trash and must still report where"
    );
    assert!(!root.join("Keep.md").exists());
}

#[test]
fn a_move_onto_an_existing_destination_is_still_refused_without_an_exchange() {
    let tmp = without_exchange();
    let root = tmp.path();
    fs::write(root.join("Source.md"), "source\n").expect("source");
    fs::write(root.join("Taken.md"), "occupied\n").expect("destination");
    let index = build(root);
    let entry = index.find_by_slug("source").expect("source");

    let error = move_or_rename_note(root, &index, entry, "Taken.md", &content_hash("source\n"))
        .expect_err("an occupied destination must still refuse the move");

    assert!(
        matches!(error, WriteError::Conflict(_)),
        "expected a conflict, got {error:?}"
    );
    assert_eq!(
        fs::read_to_string(root.join("Taken.md")).expect("read"),
        "occupied\n",
        "the occupant must be untouched"
    );
    assert_eq!(
        fs::read_to_string(root.join("Source.md")).expect("read"),
        "source\n",
        "the source must stay where it was"
    );
}

#[test]
fn attachment_move_and_rename_work_without_an_exchange() {
    let tmp = without_exchange();
    let root = tmp.path();
    fs::create_dir_all(root.join("Media")).expect("mkdir");
    fs::write(root.join("Media/diagram.png"), BINARY_ASSET).expect("asset");
    fs::write(root.join("Note.md"), "# Note\n![](Media/diagram.png)\n").expect("note");

    let index = build(root);
    rename_attachment(root, &index, "Media/diagram.png", "chart.png")
        .expect("rename must work without an exchange");
    assert!(root.join("Media/chart.png").exists());

    let index = build(root);
    move_attachment(root, &index, "Media/chart.png", "chart.png")
        .expect("move must work without an exchange");
    assert!(root.join("chart.png").exists());
    assert!(!root.join("Media/chart.png").exists());
    assert_eq!(
        fs::read(root.join("chart.png")).expect("read"),
        BINARY_ASSET,
        "the moved bytes must be the same bytes"
    );
}

/// Every in-flight write parks its bytes at a dot-prefixed sidecar beside the
/// destination. A finished or refused write must leave none of them.
fn leftover_sidecars(root: &Path) -> Vec<String> {
    fs::read_dir(root)
        .expect("read vault root")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".hatchdoor-tmp-"))
        .collect()
}

// Issue #299: a note rewritten only because a name it carries changed
// elsewhere is bookkeeping, not authorship, so it keeps the modification time
// it had.

/// 1 February 2026, with a nanosecond part a whole-second copy would lose.
fn february_first() -> std::time::SystemTime {
    std::time::UNIX_EPOCH + std::time::Duration::new(1_769_904_000, 123_456_789)
}

fn stamp_modified(path: &Path, modified: std::time::SystemTime) {
    fs::File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.set_times(fs::FileTimes::new().set_modified(modified)))
        .expect("stamp modification time");
}

fn modified_time(path: &Path) -> std::time::SystemTime {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .expect("modification time")
}

fn february_first_ns() -> i64 {
    let since_epoch = february_first()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after epoch");
    i64::try_from(since_epoch.as_nanos()).expect("fits")
}

#[test]
fn renaming_a_note_leaves_its_referrers_modification_time_alone() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("Target.md"), "body").expect("target");
    fs::write(root.join("Backlink.md"), "See [[Target]]").expect("backlink");
    stamp_modified(&root.join("Backlink.md"), february_first());
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");

    let outcome = move_or_rename_note(root, &index, entry, "Renamed.md", &content_hash("body"))
        .expect("rename");

    assert_eq!(outcome.rewritten_notes, 1);
    assert_eq!(
        fs::read_to_string(root.join("Backlink.md")).expect("backlink"),
        "See [[Renamed]]"
    );
    assert_eq!(modified_time(&root.join("Backlink.md")), february_first());
    assert_eq!(
        crate::cache::parse::file_snapshot(&root.join("Backlink.md"))
            .expect("snapshot")
            .mtime_ns,
        february_first_ns(),
        "the index must read the preserved time, not the rename"
    );
}

#[test]
fn a_renamed_or_moved_note_keeps_its_own_modification_time() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("Target.md"), "body").expect("target");
    stamp_modified(&root.join("Target.md"), february_first());
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");
    move_or_rename_note(root, &index, entry, "Renamed.md", &content_hash("body")).expect("rename");
    assert_eq!(modified_time(&root.join("Renamed.md")), february_first());

    let index = build(root);
    let entry = index.find_by_slug("renamed").expect("renamed");
    move_or_rename_note(root, &index, entry, "Deep/Moved.md", &content_hash("body")).expect("move");
    assert_eq!(modified_time(&root.join("Deep/Moved.md")), february_first());
}

#[test]
fn moving_and_archiving_a_note_leave_referrers_modification_times_alone() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes")).expect("notes");
    fs::write(root.join("Notes/Target.md"), "body").expect("target");
    fs::write(
        root.join("Backlink.md"),
        "See [[Notes/Target]] and [[Target]]",
    )
    .expect("backlink");
    let backlink = root.join("Backlink.md");

    stamp_modified(&backlink, february_first());
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");
    let moved = move_or_rename_note(
        root,
        &index,
        entry,
        "Moved/Target.md",
        &content_hash("body"),
    )
    .expect("move");
    assert_eq!(moved.rewritten_notes, 1);
    assert_eq!(modified_time(&backlink), february_first(), "after move");

    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");
    let archived =
        archive_note(root, &index, entry, "90-archive/", &content_hash("body")).expect("archive");
    assert_eq!(archived.rewritten_notes, 1);
    assert_eq!(modified_time(&backlink), february_first(), "after archive");
}

/// A delete rewrites a note only for the file that went to the trash (ADR-11).
#[test]
fn deleting_a_note_leaves_the_modification_time_of_a_note_showing_its_picture_alone() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = "![](image.png)";
    fs::create_dir_all(root.join("Notes")).expect("notes");
    fs::write(root.join("Notes/Target.md"), body).expect("target");
    fs::write(root.join("Notes/image.png"), "png").expect("asset");
    let other = root.join("Other.md");
    fs::write(&other, "[[Target]] ![](Notes/image.png)").expect("other");
    stamp_modified(&other, february_first());
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");

    let deleted = delete_note(root, &index, entry, &content_hash(body)).expect("delete");

    assert_eq!(deleted.rewritten_notes, 1);
    assert_eq!(
        fs::read_to_string(&other).expect("other"),
        "[[Target]] ![](.hatchdoor-trash/Notes/image.png)"
    );
    assert_eq!(modified_time(&other), february_first());
}

#[test]
fn moving_an_attachment_leaves_the_referring_notes_modification_time_alone() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Media")).expect("media");
    fs::write(root.join("Media/image.png"), "png").expect("asset");
    fs::write(root.join("Note.md"), "![](Media/image.png)").expect("note");
    stamp_modified(&root.join("Note.md"), february_first());
    let index = build(root);

    let outcome =
        move_attachment(root, &index, "Media/image.png", "Archive/image.png").expect("move");

    assert_eq!(outcome.rewritten_notes, 1);
    assert_eq!(
        fs::read_to_string(root.join("Note.md")).expect("note"),
        "![](Archive/image.png)"
    );
    assert_eq!(modified_time(&root.join("Note.md")), february_first());
}

#[test]
fn a_rolled_back_rewrite_restores_the_referrers_modification_time() {
    use super::types::MutationPhase;

    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("Target.md"), "body").expect("target");
    fs::write(root.join("Backlink.md"), "before [[Target]] after").expect("backlink");
    stamp_modified(&root.join("Backlink.md"), february_first());
    let index = build(root);
    let entry = index.find_by_slug("target").expect("target");

    super::notes::move_or_rename_note_with_failure(
        root,
        &index,
        entry,
        "Renamed.md",
        &content_hash("body"),
        |phase| {
            if phase == MutationPhase::Rewrite {
                Err(WriteError::Io(
                    "injected failure after rewrites".to_string(),
                ))
            } else {
                Ok(())
            }
        },
    )
    .expect_err("the injected failure must abort the rename");

    assert_eq!(
        fs::read_to_string(root.join("Backlink.md")).expect("restored"),
        "before [[Target]] after"
    );
    assert_eq!(modified_time(&root.join("Backlink.md")), february_first());
}

#[test]
fn a_note_the_author_edits_still_takes_a_fresh_modification_time() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("Home.md"), "old").expect("home");
    stamp_modified(&root.join("Home.md"), february_first());
    let index = build(root);
    let entry = index.find_by_slug("home").expect("home");

    update_note(entry, "new", &content_hash("old")).expect("update");
    assert!(modified_time(&root.join("Home.md")) > february_first());

    stamp_modified(&root.join("Home.md"), february_first());
    let index = build(root);
    let entry = index.find_by_slug("home").expect("home");
    edit_note(entry, "new", "newer", &content_hash("new\n"), false).expect("edit");
    assert!(modified_time(&root.join("Home.md")) > february_first());
}

#[test]
fn renaming_a_tag_leaves_the_retagged_notes_modification_time_alone() {
    let dir = tag_vault(&[("Note.md", "---\ntags: [project]\n---\nBody\n")]);
    let root = dir.path();
    stamp_modified(&root.join("Note.md"), february_first());

    apply_tag(root, "project", "projects");

    assert_eq!(read(root, "Note.md"), "---\ntags: [projects]\n---\nBody\n");
    assert_eq!(modified_time(&root.join("Note.md")), february_first());
}

/// The #293 layout: a note in `00-inbox` linking to `20-projects/Beacon
/// Launch.md` in Markdown form.
fn markdown_link_vault(inbox: &str) -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("00-inbox")).expect("inbox");
    fs::create_dir_all(root.join("20-projects")).expect("projects");
    fs::write(root.join("00-inbox/Home.md"), inbox).expect("home");
    fs::write(root.join("20-projects/Beacon Launch.md"), "# Beacon").expect("beacon");
    tmp
}

#[test]
fn renaming_a_note_retargets_markdown_links_and_keeps_their_text() {
    let tmp = markdown_link_vault(concat!(
        "[see the plan](../20-projects/Beacon%20Launch.md) and ",
        "[Beacon Launch](/20-projects/Beacon%20Launch.md#Goals \"t\")\n",
        "[angle](<../20-projects/Beacon Launch.md>) [bare](Beacon%20Launch.md)\n",
        "`[code](../20-projects/Beacon%20Launch.md)`\n",
    ));
    let root = tmp.path();
    let index = build(root);
    let entry = index.find_by_slug("beacon-launch").expect("beacon");

    move_or_rename_note(
        root,
        &index,
        entry,
        "20-projects/Beacon Kickoff (v2).md",
        &content_hash("# Beacon"),
    )
    .expect("rename");

    assert_eq!(
        read(root, "00-inbox/Home.md"),
        concat!(
            "[see the plan](../20-projects/Beacon%20Kickoff%20%28v2%29.md) and ",
            "[Beacon Launch](/20-projects/Beacon%20Kickoff%20%28v2%29.md#Goals \"t\")\n",
            "[angle](<../20-projects/Beacon Kickoff (v2).md>) [bare](Beacon%20Kickoff%20%28v2%29.md)\n",
            "`[code](../20-projects/Beacon%20Launch.md)`\n",
        ),
        "only paths change: text, anchor, title and code stay as written"
    );
}

/// A link written `.MD` is a note link (#675), so renaming its target
/// rewrites it like any other.
#[test]
fn renaming_a_note_retargets_a_link_written_upper_case_md() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("Upper.MD"), "# Upper").expect("upper");
    fs::write(
        root.join("Linker.md"),
        "[up](Upper.MD) and [ref][r]\n\n[r]: Upper.Md#Top\n",
    )
    .expect("linker");
    let index = build(root);
    let entry = index.find_by_slug("upper").expect("upper");

    move_or_rename_note(root, &index, entry, "Renamed.md", &content_hash("# Upper"))
        .expect("rename");

    assert_eq!(
        read(root, "Linker.md"),
        "[up](Renamed.md) and [ref][r]\n\n[r]: Renamed.md#Top\n"
    );
}

/// A rewritten link spells the extension as the target's file does (#740):
/// moving the linking note away from `Deep.MD` keeps `.MD`, so a tool that
/// matches file names exactly still finds it.
#[test]
fn moving_the_linking_note_keeps_an_upper_case_md_target_extension() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Sub")).expect("sub");
    fs::create_dir_all(root.join("A/B")).expect("a/b");
    fs::write(root.join("Sub/Deep.MD"), "# Deep").expect("deep");
    let body = "[deep](../../Sub/Deep.MD) [same](/Sub/Deep.MD)\n";
    fs::write(root.join("A/B/Rel.md"), body).expect("rel");
    let index = build(root);
    let entry = index.find_by_slug("rel").expect("rel");

    move_or_rename_note(root, &index, entry, "A/Rel.md", &content_hash(body)).expect("move");

    assert_eq!(
        read(root, "A/Rel.md"),
        "[deep](../Sub/Deep.MD) [same](/Sub/Deep.MD)\n",
        "the relative link is recomputed with `.MD`; the root one still resolves and stays"
    );
}

/// Moving the `.MD` note itself writes the extension its new file has: the
/// `.md` a plain destination gets, or the `.MD` one asks for (#740).
#[test]
fn moving_an_upper_case_md_note_writes_its_new_file_extension_into_links() {
    for (destination, expected) in [
        (
            "Other/Deep.md",
            "[d](../Other/Deep.md) [e](Other/Deep.md)\n",
        ),
        (
            "Other/Deep.MD",
            "[d](../Other/Deep.MD) [e](Other/Deep.MD)\n",
        ),
    ] {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path();
        fs::create_dir_all(root.join("Sub")).expect("sub");
        fs::create_dir_all(root.join("In")).expect("in");
        fs::write(root.join("Sub/Deep.MD"), "# Deep").expect("deep");
        fs::write(
            root.join("In/Linker.md"),
            "[d](../Sub/Deep.MD) [e](Sub/Deep.MD)\n",
        )
        .expect("linker");
        let index = build(root);
        let entry = index.find_by_slug("deep").expect("deep");

        move_or_rename_note(root, &index, entry, destination, &content_hash("# Deep"))
            .expect("move");

        assert_eq!(read(root, "In/Linker.md"), expected, "to {destination}");
    }
}

#[test]
fn moving_a_note_recomputes_relative_markdown_links_from_each_linking_note() {
    let tmp = markdown_link_vault("[x](../20-projects/Beacon%20Launch.md)\n");
    let root = tmp.path();
    fs::create_dir_all(root.join("30-areas/deep")).expect("deep");
    fs::write(
        root.join("30-areas/deep/Other.md"),
        "[y](../../20-projects/Beacon%20Launch.md) [z](20-projects/Beacon%20Launch.md)\n",
    )
    .expect("other");
    let index = build(root);
    let entry = index.find_by_slug("beacon-launch").expect("beacon");

    move_or_rename_note(
        root,
        &index,
        entry,
        "90-archive/Beacon Launch.md",
        &content_hash("# Beacon"),
    )
    .expect("move");

    assert_eq!(
        read(root, "00-inbox/Home.md"),
        "[x](../90-archive/Beacon%20Launch.md)\n"
    );
    assert_eq!(
        read(root, "30-areas/deep/Other.md"),
        "[y](../../90-archive/Beacon%20Launch.md) [z](90-archive/Beacon%20Launch.md)\n",
        "a path written from the Vault root stays written from the Vault root"
    );
}

#[test]
fn moving_the_linking_note_repoints_its_own_markdown_links() {
    let tmp = markdown_link_vault("[x](../20-projects/Beacon%20Launch.md) [[Beacon Launch]]\n");
    let root = tmp.path();
    let index = build(root);
    let home = index.find_by_slug("home").expect("home");
    let body = read(root, "00-inbox/Home.md");

    move_or_rename_note(
        root,
        &index,
        home,
        "10-daily/2026/Home.md",
        &content_hash(&body),
    )
    .expect("move");

    assert_eq!(
        read(root, "10-daily/2026/Home.md"),
        "[x](../../20-projects/Beacon%20Launch.md) [[Beacon Launch]]\n"
    );
}

#[test]
fn a_rename_touching_both_link_forms_in_one_file_writes_once() {
    let tmp = markdown_link_vault(
        "[[20-projects/Beacon Launch]] and [x](../20-projects/Beacon%20Launch.md)\n",
    );
    let root = tmp.path();
    let index = build(root);
    let entry = index.find_by_slug("beacon-launch").expect("beacon");

    let outcome = move_or_rename_note(
        root,
        &index,
        entry,
        "20-projects/Kickoff.md",
        &content_hash("# Beacon"),
    )
    .expect("rename");

    assert_eq!(outcome.rewritten_notes, 1);
    assert_eq!(
        read(root, "00-inbox/Home.md"),
        "[[20-projects/Kickoff]] and [x](../20-projects/Kickoff.md)\n"
    );
}

#[test]
fn a_rename_touching_a_reference_link_changes_only_the_definition() {
    let body =
        "Read [the plan][bl] and [bl].\n\n[bl]: ../20-projects/Beacon%20Launch.md \"Plan\"\n";
    let tmp = markdown_link_vault(body);
    let root = tmp.path();
    let index = build(root);
    let entry = index.find_by_slug("beacon-launch").expect("beacon");

    move_or_rename_note(
        root,
        &index,
        entry,
        "20-projects/Kickoff.md",
        &content_hash("# Beacon"),
    )
    .expect("rename");

    assert_eq!(
        read(root, "00-inbox/Home.md"),
        "Read [the plan][bl] and [bl].\n\n[bl]: ../20-projects/Kickoff.md \"Plan\"\n"
    );
}

#[test]
fn a_bare_markdown_link_stays_bare_only_while_its_name_is_unique() {
    let tmp = markdown_link_vault("[x](Beacon%20Launch.md)\n");
    let root = tmp.path();
    // A namesake beside the linking note, which a bare `Kickoff.md` would reach
    // first.
    fs::write(root.join("00-inbox/Kickoff.md"), "another kickoff").expect("namesake");
    let index = build(root);
    let entry = index.find_by_slug("beacon-launch").expect("beacon");

    move_or_rename_note(
        root,
        &index,
        entry,
        "20-projects/Kickoff.md",
        &content_hash("# Beacon"),
    )
    .expect("rename");

    // `Kickoff.md` alone would now land on the inbox namesake, so the path is
    // written instead.
    assert_eq!(
        read(root, "00-inbox/Home.md"),
        "[x](../20-projects/Kickoff.md)\n"
    );
}

#[test]
fn deleting_a_note_leaves_markdown_links_as_written() {
    let body = concat!(
        "see [the plan](../20-projects/Beacon%20Launch.md) today\n",
        "and [again][bl]\n",
        "[bl]: ../20-projects/Beacon%20Launch.md\n",
    );
    let tmp = markdown_link_vault(body);
    let root = tmp.path();
    let index = build(root);
    let entry = index.find_by_slug("beacon-launch").expect("beacon");

    delete_note(root, &index, entry, &content_hash("# Beacon")).expect("delete");

    assert_eq!(read(root, "00-inbox/Home.md"), body);
}

#[test]
fn a_markdown_link_to_a_different_note_survives_a_rename_byte_for_byte() {
    let body = "[a](../20-projects/Other%20Note.md) [b](Nope.md) [c](x.pdf)\n";
    let tmp = markdown_link_vault(body);
    let root = tmp.path();
    fs::write(root.join("20-projects/Other Note.md"), "other").expect("other");
    let index = build(root);
    let entry = index.find_by_slug("beacon-launch").expect("beacon");

    let outcome = move_or_rename_note(
        root,
        &index,
        entry,
        "20-projects/Kickoff.md",
        &content_hash("# Beacon"),
    )
    .expect("rename");

    assert_eq!(outcome.rewritten_notes, 0);
    assert_eq!(read(root, "00-inbox/Home.md"), body);
}

#[test]
fn renaming_a_note_in_place_leaves_its_own_links_to_other_notes_as_written() {
    let tmp = markdown_link_vault("");
    let root = tmp.path();
    let body = "[a](./Other.md) [b](other.md) [c](x/../Other.md) [d](../00-inbox/Home.md)\n";
    fs::write(root.join("20-projects/Other.md"), "other").expect("other");
    fs::write(root.join("20-projects/Beacon Launch.md"), body).expect("beacon");
    let index = build(root);
    let entry = index.find_by_slug("beacon-launch").expect("beacon");

    move_or_rename_note(
        root,
        &index,
        entry,
        "20-projects/Kickoff.md",
        &content_hash(body),
    )
    .expect("rename");

    assert_eq!(read(root, "20-projects/Kickoff.md"), body);
}

// #360: one note the link planners cannot read as text must not stop every
// rename, move and delete in its Vault.

/// Bytes that are not valid UTF-8 inside an otherwise ordinary note, the
/// shape a Latin-1 export from an older tool leaves behind.
const LATIN1_NOTE: &[u8] = b"# Caf\xe9\nNo links here.\n";

/// Every path under `root` with its bytes, or its link target for a symlink,
/// so a refused operation can be shown to have written nothing at all, not
/// even an empty folder.
fn vault_snapshot(root: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in fs::read_dir(dir).expect("read dir") {
            let path = entry.expect("dir entry").path();
            let relative = path
                .strip_prefix(root)
                .expect("inside root")
                .to_string_lossy()
                .into_owned();
            let metadata = fs::symlink_metadata(&path).expect("metadata");
            if metadata.file_type().is_symlink() {
                let target = fs::read_link(&path).expect("link target");
                out.push((relative, target.to_string_lossy().into_owned().into_bytes()));
            } else if metadata.is_dir() {
                out.push((format!("{relative}/"), Vec::new()));
                walk(root, &path, out);
            } else {
                out.push((relative, fs::read(&path).expect("file bytes")));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

fn unrewritable_paths(error: WriteError) -> Vec<String> {
    match error {
        WriteError::LinkRewriteUnsupported(notes) => {
            for note in &notes {
                assert!(
                    note.reason.contains("UTF-8"),
                    "the reason names the problem: {note:?}"
                );
            }
            notes.into_iter().map(|note| note.relative_path).collect()
        }
        other => panic!("expected a link rewrite refusal, got {other:?}"),
    }
}

/// What one note-moving operation did to a fresh Vault: the Vault itself,
/// how it looked before the call, and the call's result.
struct NoteOperationRun {
    operation: &'static str,
    vault: TempDir,
    before: Vec<(String, Vec<u8>)>,
    result: Result<WriteOutcome, WriteError>,
}

/// A Vault holding `Notes/Target.md`, a note that links to it, and `extra`
/// laid down by the caller, run through each note-moving operation in turn on
/// a fresh copy. The links are path-qualified, so every operation but the
/// delete, which leaves links as written (ADR-11), has to rewrite them, a
/// move that keeps the title included.
fn each_note_operation(extra: impl Fn(&Path)) -> Vec<NoteOperationRun> {
    let operations: [&'static str; 5] = ["rename", "move", "move-rename", "archive", "delete"];
    operations
        .into_iter()
        .map(|operation| {
            let tmp = TempDir::new().expect("tempdir");
            let root = tmp.path();
            fs::create_dir_all(root.join("Notes")).expect("notes");
            fs::write(root.join("Notes/Target.md"), "target").expect("target");
            fs::write(root.join("Linker.md"), "See [[Notes/Target]]").expect("linker");
            extra(root);
            let before = vault_snapshot(root);
            let index = build(root);
            let entry = index.find_by_slug("target").expect("target entry").clone();
            let hash = content_hash("target");
            let result = match operation {
                "rename" => move_or_rename_note(root, &index, &entry, "Notes/Renamed.md", &hash),
                "move" => move_or_rename_note(root, &index, &entry, "Elsewhere/Target.md", &hash),
                "move-rename" => {
                    move_or_rename_note(root, &index, &entry, "Elsewhere/Renamed.md", &hash)
                }
                "archive" => archive_note(root, &index, &entry, "Archive", &hash),
                _ => delete_note(root, &index, &entry, &hash),
            };
            NoteOperationRun {
                operation,
                vault: tmp,
                before,
                result,
            }
        })
        .collect()
}

#[test]
fn note_operations_skip_a_non_utf8_note_that_does_not_link_to_the_moved_note() {
    for run in each_note_operation(|root| {
        fs::write(root.join("Latin1.md"), LATIN1_NOTE).expect("latin-1 note");
    }) {
        let operation = run.operation;
        run.result
            .unwrap_or_else(|error| panic!("{operation} failed: {error:?}"));
        assert_eq!(
            fs::read(run.vault.path().join("Latin1.md")).expect("latin-1 note"),
            LATIN1_NOTE,
            "{operation} must leave the unreadable note's bytes alone"
        );
        let linker = fs::read_to_string(run.vault.path().join("Linker.md")).expect("linker");
        assert_eq!(
            linker == "See [[Notes/Target]]",
            operation == "delete",
            "{operation} left the readable backlink as: {linker}"
        );
    }
}

#[cfg(unix)]
#[test]
fn note_operations_skip_a_dangling_markdown_symlink() {
    for run in each_note_operation(|root| {
        std::os::unix::fs::symlink(root.join("missing.md"), root.join("Dangling.md"))
            .expect("dangling link");
    }) {
        let operation = run.operation;
        run.result
            .unwrap_or_else(|error| panic!("{operation} failed: {error:?}"));
        let link = run.vault.path().join("Dangling.md");
        assert!(
            fs::symlink_metadata(&link).is_ok_and(|meta| meta.file_type().is_symlink()),
            "{operation} must leave the dangling symlink in place"
        );
        assert_eq!(
            fs::read_link(&link).expect("target"),
            run.vault.path().join("missing.md")
        );
    }
}

#[test]
fn note_operations_refuse_when_a_non_utf8_note_links_to_the_moved_note() {
    for run in each_note_operation(|root| {
        fs::write(root.join("Wiki.md"), b"[[Notes/Target]] caf\xe9").expect("wikilink note");
        fs::write(root.join("Markdown.md"), b"[t](Notes/Target.md) caf\xe9")
            .expect("markdown note");
    }) {
        let operation = run.operation;
        if operation == "delete" {
            // Nothing about a link has to change, so nothing blocks it.
            run.result
                .unwrap_or_else(|error| panic!("delete failed: {error:?}"));
            assert_eq!(
                fs::read(run.vault.path().join("Wiki.md")).expect("wikilink note"),
                b"[[Notes/Target]] caf\xe9"
            );
            continue;
        }
        let error = run.result.expect_err(operation);
        assert_eq!(
            unrewritable_paths(error),
            vec!["Markdown".to_string(), "Wiki".to_string()],
            "{operation} names every note it could not rewrite"
        );
        assert_eq!(
            vault_snapshot(run.vault.path()),
            run.before,
            "{operation} must write nothing"
        );
    }
}

#[test]
fn a_note_move_refuses_when_a_non_utf8_note_references_an_asset_travelling_with_it() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Notes")).expect("notes");
    fs::write(root.join("Notes/Trip.md"), "![](photo.png)").expect("note");
    fs::write(root.join("Notes/photo.png"), "png").expect("asset");
    fs::write(root.join("Album.md"), b"![](Notes/photo.png) caf\xe9").expect("album");
    let before = vault_snapshot(root);
    let index = build(root);
    let entry = index.find_by_slug("trip").expect("trip").clone();

    let error = move_or_rename_note(
        root,
        &index,
        &entry,
        "Travel/Trip.md",
        &content_hash("![](photo.png)"),
    )
    .expect_err("the album cannot be rewritten");

    assert_eq!(unrewritable_paths(error), vec!["Album".to_string()]);
    assert_eq!(
        vault_snapshot(root),
        before,
        "not even the Travel folder is created"
    );
}

#[test]
fn attachment_moves_refuse_when_a_non_utf8_note_references_the_attachment() {
    for operation in ["move", "rename", "delete"] {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path();
        fs::create_dir_all(root.join("Media")).expect("media");
        fs::write(root.join("Media/photo.jpg"), BINARY_ASSET).expect("asset");
        fs::write(root.join("Note.md"), "![](Media/photo.jpg)").expect("readable note");
        fs::write(root.join("Old.md"), b"![](Media/photo.jpg) caf\xe9").expect("old note");
        fs::write(root.join("Older.md"), b"![[Media/photo.jpg]] \xff").expect("older note");
        fs::write(root.join("Latin1.md"), LATIN1_NOTE).expect("unrelated note");
        let before = vault_snapshot(root);
        let index = build(root);

        let error = match operation {
            "move" => move_attachment(root, &index, "Media/photo.jpg", "Archive/photo.jpg"),
            "rename" => rename_attachment(root, &index, "Media/photo.jpg", "picture.jpg"),
            _ => delete_attachment(root, &index, "Media/photo.jpg"),
        }
        .expect_err(operation);

        assert_eq!(
            unrewritable_paths(error),
            vec!["Old".to_string(), "Older".to_string()],
            "{operation} names both notes and not the unrelated one"
        );
        assert_eq!(
            vault_snapshot(root),
            before,
            "{operation} must write nothing"
        );
    }
}

#[test]
fn attachment_moves_skip_a_non_utf8_note_that_does_not_reference_the_attachment() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("Media")).expect("media");
    fs::write(root.join("Media/photo.jpg"), BINARY_ASSET).expect("asset");
    fs::write(root.join("Note.md"), "![](Media/photo.jpg)").expect("note");
    fs::write(root.join("Latin1.md"), LATIN1_NOTE).expect("latin-1 note");
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("missing.md"), root.join("Dangling.md"))
        .expect("dangling link");
    let index = build(root);

    move_attachment(root, &index, "Media/photo.jpg", "Archive/photo.jpg").expect("move attachment");

    assert_eq!(read(root, "Note.md"), "![](Archive/photo.jpg)");
    assert_eq!(
        fs::read(root.join("Latin1.md")).expect("latin-1"),
        LATIN1_NOTE
    );
}

#[cfg(unix)]
#[test]
fn tag_rename_and_delete_skip_a_dangling_markdown_symlink() {
    let dir = tag_vault(&[("Tagged.md", "---\ntags: [draft]\n---\nbody\n")]);
    let root = dir.path();
    std::os::unix::fs::symlink(root.join("missing.md"), root.join("Dangling.md"))
        .expect("dangling link");

    let renamed = apply_tag(root, "draft", "review");
    assert_eq!(renamed.notes.len(), 1);
    assert_eq!(read(root, "Tagged.md"), "---\ntags: [review]\n---\nbody\n");

    let deleted = apply_delete(root, "review");
    assert_eq!(deleted.notes.len(), 1);
    assert_eq!(read(root, "Tagged.md"), "---\ntags: []\n---\nbody\n");
}

// #626: a rename or delete rewrites only the links that name the note, and
// copies every other link's bytes through.

fn duplicate_name_rewrite_vault() -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("links/a")).expect("a");
    fs::create_dir_all(root.join("links/b")).expect("b");
    fs::write(root.join("links/a/Duplicate Name.md"), "a").expect("a note");
    fs::write(root.join("links/b/Duplicate Name.md"), "b").expect("b note");
    fs::write(
        root.join("Linker.md"),
        "- [[b/Duplicate Name]]\n- [[a/Duplicate Name]]\n",
    )
    .expect("linker");
    tmp
}

#[test]
fn rename_leaves_a_link_qualified_for_a_namesake_byte_for_byte() {
    let tmp = duplicate_name_rewrite_vault();
    let root = tmp.path();
    let index = build(root);
    let entry = index
        .resolve_wikilink("a/Duplicate Name")
        .expect("a")
        .clone();
    assert_eq!(entry.relative_path, "links/a/Duplicate Name");

    move_or_rename_note(
        root,
        &index,
        &entry,
        "links/a/Renamed A.md",
        &content_hash("a"),
    )
    .expect("rename");

    assert_eq!(
        fs::read_to_string(root.join("Linker.md")).expect("linker"),
        "- [[b/Duplicate Name]]\n- [[links/a/Renamed A]]\n"
    );
}

#[test]
fn delete_leaves_a_link_qualified_for_a_namesake_intact() {
    let tmp = duplicate_name_rewrite_vault();
    let root = tmp.path();
    let index = build(root);
    let entry = index
        .resolve_wikilink("a/Duplicate Name")
        .expect("a")
        .clone();

    delete_note(root, &index, &entry, &content_hash("a")).expect("delete");

    assert_eq!(
        fs::read_to_string(root.join("Linker.md")).expect("linker"),
        "- [[b/Duplicate Name]]\n- [[a/Duplicate Name]]\n"
    );
}

#[test]
fn rename_of_a_note_without_backlinks_rewrites_nothing() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("README.md"), "readme").expect("readme");
    fs::write(root.join("Home networking.md"), "# Setup\n").expect("home");
    fs::write(root.join("Unrelated.md"), "alone").expect("unrelated");
    let bystander = "[[README | the readme]] and [[Home networking #Setup]] and [[README\\| cell]]";
    fs::write(root.join("Bystander.md"), bystander).expect("bystander");
    let index = build(root);
    let entry = index.find_by_slug("unrelated").expect("unrelated").clone();

    let outcome = move_or_rename_note(
        root,
        &index,
        &entry,
        "Renamed Unrelated.md",
        &content_hash("alone"),
    )
    .expect("rename");

    assert_eq!(outcome.rewritten_notes, 0);
    assert_eq!(
        fs::read_to_string(root.join("Bystander.md")).expect("bystander"),
        bystander
    );
}

#[test]
fn rename_keeps_the_spacing_around_a_retargeted_link_target() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("Plan.md"), "plan").expect("plan");
    fs::write(
        root.join("Linker.md"),
        "[[Plan | the plan]] and [[ Plan #Goals]]",
    )
    .expect("linker");
    let index = build(root);
    let entry = index.find_by_slug("plan").expect("plan").clone();

    move_or_rename_note(root, &index, &entry, "Roadmap.md", &content_hash("plan")).expect("rename");

    assert_eq!(
        fs::read_to_string(root.join("Linker.md")).expect("linker"),
        "[[Roadmap | the plan]] and [[ Roadmap #Goals]]"
    );
}

#[test]
fn a_non_utf8_note_with_an_unrelated_spaced_link_blocks_nothing() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("README.md"), "readme").expect("readme");
    fs::write(root.join("One.md"), "one").expect("one");
    fs::write(root.join("Two.md"), "two").expect("two");
    fs::write(root.join("Three.md"), "three").expect("three");
    fs::write(root.join("Legacy.md"), b"Caf\xe9 [[README | readme]]\n").expect("legacy");

    let index = build(root);
    let one = index.find_by_slug("one").expect("one").clone();
    move_or_rename_note(root, &index, &one, "One renamed.md", &content_hash("one"))
        .expect("rename is not blocked");

    let index = build(root);
    let two = index.find_by_slug("two").expect("two").clone();
    move_or_rename_note(root, &index, &two, "Moved/Two.md", &content_hash("two"))
        .expect("move is not blocked");

    let index = build(root);
    let three = index.find_by_slug("three").expect("three").clone();
    delete_note(root, &index, &three, &content_hash("three")).expect("delete is not blocked");

    assert_eq!(
        fs::read(root.join("Legacy.md")).expect("legacy"),
        b"Caf\xe9 [[README | readme]]\n"
    );
}

#[test]
fn rename_leaves_a_link_to_the_exact_case_namesake_alone() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("UPPER lower MiXeD.md"), "first").expect("first");
    fs::write(root.join("upper LOWER mixed.md"), "second").expect("second");
    fs::write(root.join("Linker.md"), "[[upper LOWER mixed]]").expect("linker");
    let index = build(root);
    let entry = index
        .resolve_wikilink("UPPER lower MiXeD")
        .expect("first")
        .clone();

    let outcome = move_or_rename_note(root, &index, &entry, "Shouting.md", &content_hash("first"))
        .expect("rename");

    assert_eq!(outcome.rewritten_notes, 0);
    assert_eq!(
        fs::read_to_string(root.join("Linker.md")).expect("linker"),
        "[[upper LOWER mixed]]"
    );
}

#[test]
fn rename_leaves_a_link_to_a_generated_slug_alone() {
    let tmp = duplicate_name_rewrite_vault();
    let root = tmp.path();
    fs::write(root.join("Future.md"), "[[Duplicate Name 2]]").expect("future");
    let index = build(root);
    let second = index
        .find_by_slug("duplicate-name-2")
        .expect("second")
        .clone();

    move_or_rename_note(
        root,
        &index,
        &second,
        "links/b/Renamed B.md",
        &content_hash("b"),
    )
    .expect("rename");

    assert_eq!(
        fs::read_to_string(root.join("Future.md")).expect("future"),
        "[[Duplicate Name 2]]"
    );
}

#[test]
fn rename_of_a_decomposed_filename_rewrites_a_composed_link() {
    use unicode_normalization::UnicodeNormalization;

    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let korean_nfd: String = "한국어".nfd().collect();
    fs::write(root.join(format!("{korean_nfd}.md")), "k").expect("korean");
    fs::write(root.join("Linker.md"), "[[한국어|Korean]]").expect("linker");
    let index = build(root);
    let entry = index.resolve_wikilink("한국어").expect("korean").clone();

    let outcome =
        move_or_rename_note(root, &index, &entry, "Korean.md", &content_hash("k")).expect("rename");

    assert_eq!(outcome.rewritten_notes, 1);
    assert_eq!(
        fs::read_to_string(root.join("Linker.md")).expect("linker"),
        "[[Korean|Korean]]"
    );
}

#[test]
fn move_pins_the_moved_notes_own_link_that_a_nearer_namesake_would_take() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("a")).expect("a");
    fs::create_dir_all(root.join("b")).expect("b");
    fs::write(root.join("a/Notes.md"), "a notes").expect("a notes");
    fs::write(root.join("b/Notes.md"), "b notes").expect("b notes");
    fs::write(root.join("a/Plan.md"), "See [[Notes]]").expect("plan");
    let index = build(root);
    let plan = index.find_by_slug("plan").expect("plan").clone();

    move_or_rename_note(
        root,
        &index,
        &plan,
        "b/Plan.md",
        &content_hash("See [[Notes]]"),
    )
    .expect("move");

    assert_eq!(
        fs::read_to_string(root.join("b/Plan.md")).expect("plan"),
        "See [[a/Notes]]"
    );
    let after = build(root);
    let moved = after.resolve_wikilink("b/Plan").expect("moved");
    let a_notes = after.resolve_wikilink("a/Notes").expect("a notes");
    assert_eq!(
        after.outgoing_by_slug[&moved.slug],
        vec![a_notes.slug.clone()]
    );
}

#[test]
fn rename_pins_another_notes_link_that_the_renamed_note_would_capture() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("a")).expect("a");
    fs::write(root.join("Roadmap.md"), "root roadmap").expect("roadmap");
    fs::write(root.join("a/Plan.md"), "plan").expect("plan");
    fs::write(root.join("a/L.md"), "[[Roadmap]] and [[Plan]]").expect("linker");
    let index = build(root);
    let plan = index.find_by_slug("plan").expect("plan").clone();

    move_or_rename_note(root, &index, &plan, "a/Roadmap.md", &content_hash("plan"))
        .expect("rename");

    assert_eq!(
        fs::read_to_string(root.join("a/L.md")).expect("linker"),
        "[[/Roadmap]] and [[a/Roadmap]]"
    );
}

#[test]
fn move_to_the_root_beside_a_nearer_namesake_anchors_the_backlink() {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("a")).expect("a");
    fs::create_dir_all(root.join("b")).expect("b");
    fs::write(root.join("a/Plan.md"), "a plan").expect("a plan");
    fs::write(root.join("b/Plan.md"), "b plan").expect("b plan");
    fs::write(root.join("b/L.md"), "[[a/Plan]]").expect("linker");
    let index = build(root);
    let a_plan = index.resolve_wikilink("a/Plan").expect("a plan").clone();

    move_or_rename_note(root, &index, &a_plan, "Plan.md", &content_hash("a plan")).expect("move");

    assert_eq!(
        fs::read_to_string(root.join("b/L.md")).expect("linker"),
        "[[/Plan]]"
    );
    let after = build(root);
    let linker = after.resolve_wikilink("b/L").expect("linker");
    let moved = after.resolve_wikilink("/Plan").expect("moved");
    assert_eq!(moved.relative_path, "Plan");
    assert_eq!(
        after.outgoing_by_slug[&linker.slug],
        vec![moved.slug.clone()]
    );
}

#[test]
fn relocated_breaks_ties_in_the_order_a_rebuild_does() {
    // `a/Plan` sorts before `a b/Plan` folder by folder, but after it as a
    // string. From the root both are one hop away, so claim order decides.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    fs::create_dir_all(root.join("a b")).expect("a b");
    fs::create_dir_all(root.join("x/y")).expect("x/y");
    fs::write(root.join("a b/Plan.md"), "r").expect("r");
    fs::write(root.join("x/y/Plan.md"), "m").expect("m");
    fs::write(root.join("Home.md"), "[[Plan]]").expect("home");
    let index = build(root);
    let moving = index.resolve_wikilink("x/y/Plan").expect("m").clone();

    move_or_rename_note(root, &index, &moving, "a/Plan.md", &content_hash("m")).expect("move");

    let home = fs::read_to_string(root.join("Home.md")).expect("home");
    let after = build(root);
    let reached = after
        .resolve_wikilink_from(home.trim_start_matches("[[").trim_end_matches("]]"), "")
        .expect("reached");
    assert_eq!(reached.relative_path, "a b/Plan", "home was {home:?}");
}

/// A note's text, as the read core hands it to `list_note_attachments`.
fn note_text(entry: &crate::vault::NoteEntry) -> String {
    fs::read_to_string(&entry.path).expect("read note")
}

#[test]
fn a_root_notes_picture_stays_for_every_way_a_markdown_link_spells_a_space() {
    // Obsidian writes `%20` itself when wikilinks are off, and CommonMark
    // allows `<...>` around a path with spaces (#701 review).
    for other_body in [
        "![](../_system/my%20image.png)\n",
        "![](<../_system/my image.png>)\n",
    ] {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path();
        let body = "# B\n![[_system/my image.png]]\n";
        fs::create_dir_all(root.join("_system")).expect("system dir");
        fs::create_dir_all(root.join("folder-x")).expect("folder-x");
        fs::write(root.join("_system/my image.png"), BINARY_ASSET).expect("asset");
        fs::write(root.join("B.md"), body).expect("note");
        fs::write(root.join("folder-x/Other.md"), other_body).expect("other note");
        let index = build(root);
        let entry = index.find_by_slug("b").expect("b");

        let outcome = delete_note(root, &index, entry, &content_hash(body)).expect("delete");

        assert_eq!(outcome.moved_assets, 0, "{other_body} uses the picture");
        assert!(root.join("_system/my image.png").exists());
        assert_eq!(
            fs::read_to_string(root.join("folder-x/Other.md")).expect("other note"),
            other_body
        );
    }
}

#[test]
fn a_bare_name_the_index_cannot_resolve_still_keeps_a_root_notes_file_in_place() {
    // A video is not in the index's name list, so only the name fallback
    // sees this embed, and the `#t=10` time stamp must not hide it.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = "# B\n![](_system/clip.mp4)\n";
    let other_body = "![[clip.mp4#t=10]]\n";
    fs::create_dir_all(root.join("_system")).expect("system dir");
    fs::create_dir_all(root.join("folder-x")).expect("folder-x");
    fs::write(root.join("_system/clip.mp4"), BINARY_ASSET).expect("asset");
    fs::write(root.join("B.md"), body).expect("note");
    fs::write(root.join("folder-x/Other.md"), other_body).expect("other note");
    let index = build(root);
    let entry = index.find_by_slug("b").expect("b");

    let outcome = move_or_rename_note(root, &index, entry, "folder-z/B.md", &content_hash(body))
        .expect("move");

    assert_eq!(outcome.moved_assets, 0);
    assert!(root.join("_system/clip.mp4").exists());
    assert_eq!(
        fs::read_to_string(root.join("folder-x/Other.md")).expect("other note"),
        other_body
    );
}

#[test]
fn a_note_too_large_to_read_keeps_a_root_notes_picture_in_place() {
    // What an unreadable note embeds is unknown, so it must not count as
    // using nothing: its link would break with nothing to repoint it.
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    let body = root_note_with_a_picture(root, None);
    let mut huge = "![](_system/image.png)\n".to_string();
    huge.push_str(&"x".repeat(crate::vault::MAX_NOTE_BYTES as usize));
    fs::write(root.join("Huge.md"), huge).expect("oversized note");
    let index = build(root);
    let entry = index.find_by_slug("b").expect("b");

    let outcome = delete_note(root, &index, entry, &content_hash(&body)).expect("delete");

    assert_eq!(outcome.moved_assets, 0);
    assert!(root.join("_system/image.png").exists());
}

/// A sync tool that swaps the moved attachment for a FIFO between the
/// rewrites and the attachment report must not hold the move, and the Vault's
/// mutation guard with it, until a writer appears (#736). The move is refused
/// and the note's reference rolled back.
#[test]
fn attachment_move_refuses_an_attachment_swapped_for_a_fifo_before_its_report() {
    use super::types::MutationPhase;
    use std::sync::mpsc;
    use std::time::Duration;

    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().to_path_buf();
    fs::create_dir_all(root.join("Media")).expect("media");
    fs::write(root.join("Media/image.png"), "original asset").expect("asset");
    fs::write(root.join("Note.md"), "![](Media/image.png)").expect("note");
    let index = build(&root);

    let (sender, receiver) = mpsc::channel();
    let thread_root = root.clone();
    std::thread::spawn(move || {
        let result = super::attachments::move_attachment_with_failure(
            &thread_root,
            &index,
            "Media/image.png",
            "Archive/image.png",
            |completed| {
                if completed == MutationPhase::Rewrite {
                    let moved = thread_root.join("Archive/image.png");
                    fs::remove_file(&moved).expect("remove the moved attachment");
                    crate::vault::make_fifo(&moved);
                }
                Ok(())
            },
        );
        let _ = sender.send(result);
    });

    let error = receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("the move must not block on the FIFO")
        .expect_err("an attachment that is no longer a regular file must refuse the move");

    // The swap destroyed the original bytes, so the rollback restores the
    // note's reference and says plainly that the attachment itself is gone,
    // rather than moving the FIFO back into its place.
    let WriteError::Io(message) = &error else {
        panic!("expected a recovery report, got {error:?}");
    };
    assert!(
        message.contains("recovery required") && message.contains("restore moved asset"),
        "unexpected error: {message}"
    );
    assert_eq!(
        fs::read_to_string(root.join("Note.md")).expect("restored reference"),
        "![](Media/image.png)"
    );
    assert!(!root.join("Media/image.png").exists());
}
