//! What the "Public demo" page says (ADR-63): whom visitors look around as,
//! what they would see, and what keeps this instance from starting as a demo.

use super::*;
use crate::people::{Actor, DemoChoices};

#[derive(Debug, Serialize)]
pub struct DemoReport {
    /// Whether this instance is a demo now.
    pub demo: bool,
    /// Agent access is on, which keeps a demo with nobody picked from starting.
    pub agents_can_connect: bool,
    /// The Vaults that sync both ways with Git, which keep any demo from
    /// starting.
    pub two_way_vaults: Vec<ListedVault>,
    /// Every Vault, in the order of the list.
    pub vaults: Vec<CountedVault>,
    #[serde(flatten)]
    pub choices: DemoChoices,
}

#[derive(Debug, Serialize)]
pub struct ListedVault {
    pub vault_id: VaultId,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct CountedVault {
    #[serde(flatten)]
    pub vault: ListedVault,
    pub enabled: bool,
    /// `None` when its folder cannot be read now.
    pub notes: Option<usize>,
    /// Those of them on a demoted layer.
    pub demoted_notes: Option<usize>,
}

/// Counts the notes of every Vault on the disk, so it blocks.
pub fn demo_report(state: &AppState, actor: &Actor) -> Result<DemoReport, Refused> {
    let agents_can_connect =
        AppState::runtime_mcp_config(&state.runtime_snapshot()).is_ok_and(|agents| agents.enabled);
    let registry = match state.vault_registry.load() {
        Ok(VaultRegistryState::Ready(registry)) => Some(registry),
        // The Vault list says so itself.
        Ok(VaultRegistryState::Recovery(_)) => None,
        Err(error) => return Err(Refused::Failed(error.to_string())),
    };
    let definitions: Vec<VaultDefinition> = registry
        .map(|registry| registry.definitions().collect())
        .unwrap_or_default();
    let ids: Vec<VaultId> = definitions.iter().map(|each| each.vault_id()).collect();
    // Whoever is no admin is refused before anything is counted.
    let choices = state.people.demo_choices(actor, &ids)?;
    let listed = |definition: &VaultDefinition| ListedVault {
        vault_id: definition.vault_id(),
        name: definition.name().to_string(),
    };
    Ok(DemoReport {
        demo: state.demo_mode,
        agents_can_connect,
        two_way_vaults: definitions
            .iter()
            .filter(|each| each.writes_to_git_server())
            .map(listed)
            .collect(),
        vaults: definitions
            .iter()
            .map(|definition| {
                let counted = notes_in(state, definition.vault_id());
                CountedVault {
                    vault: listed(definition),
                    enabled: definition.enabled(),
                    notes: counted.map(|(notes, _)| notes),
                    demoted_notes: counted.map(|(_, demoted)| demoted),
                }
            })
            .collect(),
        choices,
    })
}

fn notes_in(state: &AppState, vault_id: VaultId) -> Option<(usize, usize)> {
    let catalog = (state.vaults.runtime(vault_id)?)
        .authoritative_catalog()
        .ok()?;
    let demoted = catalog.by_slug.values().filter(|note| note.layer.is_some());
    Some((catalog.by_slug.len(), demoted.count()))
}
