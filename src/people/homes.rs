//! Whose home folder is whose (ADR-60). A person keeps the one named after the
//! sign-in name they were added under, and nobody else gets it: that name is
//! never given out again while anything on file explains it.

use super::vault_access::VaultAccess;
use super::*;
use crate::home_folders::HomeFolderError;

impl PeopleAccess {
    /// The home folders of this instance. `None` where nobody is ever added.
    pub fn home_folders(&self) -> Option<&HomeFolders> {
        self.inner.homes.as_ref()
    }

    /// Now, as the files of the state folder write it.
    pub fn written_now(&self) -> String {
        written_time(self.inner.clock.now())
    }

    /// Where a Vault goes that this caller adds: their home folder, and for an
    /// agent its person's, who owns what it adds. The token of 2.x has nobody
    /// before the setup.
    pub(crate) fn home_of(&self, access: &VaultAccess) -> Result<PathBuf, HomeFolderError> {
        let name = {
            let on_file = self.on_file();
            let records = on_file.records.as_ref();
            records.and_then(|records| {
                let id = access.adds_for(records)?;
                records.person(&id)?.home_folder.clone()
            })
        };
        let name = name.ok_or(HomeFolderError::NobodyHere)?;
        let homes = self.inner.homes.as_ref();
        homes.ok_or(HomeFolderError::NobodyHere)?.home(&name)
    }

    /// Give everyone who is here a home folder, now that the instance starts:
    /// the people folder can be there for the first time. One that cannot be
    /// made is no reason to stop a start; adding a Vault asks for it again.
    pub(super) fn make_missing_homes(&self) {
        let before = self.on_file().records.clone();
        let Some(mut after) = before.clone() else {
            return;
        };
        for person in after.people.iter_mut().filter(|person| person.is_here()) {
            self.make_home_of(person);
        }
        let Some(state_dir) = &self.inner.state_dir else {
            return;
        };
        if before.as_ref() == Some(&after) {
            return;
        }
        match files::write_people(state_dir, &after) {
            Ok(()) => self.on_file().records = Some(after),
            Err(error) => tracing::warn!("Could not save whose home folder is whose: {error}"),
        }
    }

    /// The same for whoever a change adds.
    pub(super) fn make_homes_of_the_new(&self, before: &Records, after: &mut Records) {
        for person in &mut after.people {
            if before.people.iter().all(|known| known.id != person.id) {
                self.make_home_of(person);
            }
        }
    }

    fn make_home_of(&self, person: &mut Person) {
        // Added before home folders were on file: the oldest name they had is
        // the one they were added under.
        let first_name = person.earlier_names.first();
        let name = person
            .home_folder
            .get_or_insert_with(|| first_name.unwrap_or(&person.sign_in_name).clone());
        let Some(homes) = &self.inner.homes else {
            return;
        };
        match homes.make_home(name) {
            Ok(Some(on_disk)) => *name = on_disk,
            Ok(None) => {}
            Err(error) => tracing::warn!("Could not make the home folder '{name}': {error}"),
        }
    }
}
