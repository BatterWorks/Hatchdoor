mod agent_keys;
mod api;
mod assets;
mod demo_analytics;
pub mod diagnostics;
mod docs;
mod downloads;
mod folders;
mod groups;
mod link_preview;
mod own_page;
pub(crate) mod people;
mod people_page;
mod removed_vaults;
mod security;
mod settings;
mod sign_in_service;
pub(crate) mod spa;
mod transfer;
pub(crate) mod vault_collection_reads;
pub(crate) mod vault_content;
mod vault_write;
pub(crate) mod vaults;
mod whats_new;

pub use agent_keys::{
    cancel_key_handler, cancel_own_key_handler, change_own_key_handler, make_key_handler,
    make_own_key_handler,
};
pub use api::health_handler;
pub use demo_analytics::demo_analytics_handler;
pub use docs::docs_router;
pub use folders::{create_folder_handler, list_folders_handler};
pub use groups::{
    add_group_handler, put_in_group_handler, remove_group_handler, rename_group_handler,
    take_out_of_group_handler,
};
pub use own_page::{
    add_password_handler, change_password_handler, end_other_sign_ins_handler, end_sign_in_handler,
    give_up_code_handler, offer_authenticator_handler, own_page_handler, prove_handler,
    remove_password_handler, replace_authenticator_handler, settle_notices_handler,
};
pub use people::{
    BODY_LIMIT as PEOPLE_BODY_LIMIT, check_setup_handler, finish_setup_handler, old_token_handler,
    session_handler, sign_in_handler, sign_out_handler,
};
pub use people_page::{
    add_person_handler, cancel_reset_link_handler, check_invite_handler, check_reset_handler,
    finish_reset_handler, invite_again_handler, join_handler, list_people_handler,
    make_reset_link_handler, prove_for_reset_handler, remove_authenticator_handler,
    remove_person_handler, rename_person_handler, set_admin_handler, sign_out_person_handler,
    untie_person_handler,
};
// No asset re-export: the contained-resource seam the MCP `get_attachment`
// tool used to consume from here moved to the read core in #188, so no MCP
// tool imports this module and `assets` is once again private to the HTTP
// adapter.
pub use removed_vaults::{
    bring_vault_back_handler, delete_vault_files_handler, forget_removed_vault_handler,
    give_vault_handler, removed_vaults_handler,
};
pub use security::{
    pick_demo_person_handler, public_demo_handler, saw_public_demo_handler, saw_security_handler,
    security_handler, security_news_handler, sign_everyone_out_handler,
};
pub use settings::{get_settings_handler, patch_settings_handler};
pub use sign_in_service::{
    CALLBACK_PATH, SIGNED_OUT_PATH, change_service_handler, code_after_service_handler,
    connect_service_handler, disconnect_service_handler, go_straight_handler,
    leave_to_join_handler, leave_to_prove_handler, leave_to_set_up_handler,
    leave_to_sign_in_handler, leave_to_tie_handler, return_handler, signed_out_handler,
    untie_handler,
};
#[cfg(test)]
pub(crate) use spa::serve_test_index;
pub use spa::{spa_index_handler, spa_not_found_handler, spa_note_handler};
pub use transfer::{download_transfer_handler, upload_transfer_handler};
pub use vault_collection_reads::{
    vault_scope_graph_handler, vault_scope_recent_handler, vault_scope_search_handler,
    vault_scope_stats_handler, vault_scope_tree_handler,
};
pub use vault_content::{
    vault_scoped_asset_handler, vault_scoped_note_download_handler, vault_scoped_note_handler,
    vault_scoped_note_links_handler, vault_scoped_note_saved_queries_handler,
    vault_scoped_resolve_batch_handler, vault_scoped_resolve_handler,
    vault_scoped_stats_detail_handler,
};
pub use vault_write::{
    vault_scoped_archive_note_handler, vault_scoped_create_note_handler,
    vault_scoped_delete_note_handler, vault_scoped_move_note_handler,
    vault_scoped_move_rename_note_handler, vault_scoped_rename_note_handler,
    vault_scoped_undo_delete_handler, vault_scoped_update_note_handler,
    vault_scoped_upload_attachment_handler, vault_scoped_write_capabilities_handler,
};
pub(crate) use vaults::demo_read_only_response;
pub use vaults::{
    create_vault_handler, disable_vault_handler, disconnect_vault_handler, edit_vault_handler,
    enable_vault_handler, list_vaults_handler, publish_recovery_branch_handler,
    refresh_vault_handler, retry_vault_handler, share_vault_handler,
    share_vault_with_group_handler, stop_sharing_vault_handler,
    stop_sharing_vault_with_group_handler, sync_vault_handler, vault_collection_events_handler,
};
pub use whats_new::{PAGE as WHATS_NEW_PAGE, whats_new_handler};
