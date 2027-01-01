//! When this instance was a public demo, and telling its admins of it (ADR-63
//! decision 13).
//!
//! The switch can go on by mistake, and nothing on screen says so while it is.
//! A demo writes no people file, so what it notes of itself is a section of the
//! instance state file. The next ordinary start ends that time and puts it on
//! the record of every admin: a notice, and what the line on top of Security is
//! about. Where nobody has set the instance up yet, the setup does that.

use serde::{Deserialize, Serialize};

use super::*;

const SECTION: &str = "was_public";

/// How many times wait to be told at once, here and on an admin's record. The
/// oldest go first.
pub(super) const TIMES_KEPT: usize = 5;

/// A time this instance was a demo.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicTime {
    pub from: String,
    pub to: String,
    #[serde(flatten)]
    pub shown: Shown,
}

/// What visitors could look at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shown {
    /// Whom they looked around as, by the name of then.
    pub person: Option<String>,
    /// With nobody picked: how many Vaults they could read, which is all that
    /// were on.
    pub vaults: Option<usize>,
}

/// What the section holds.
#[derive(Default, Serialize, Deserialize)]
struct Kept {
    /// The demo that runs, or that ran with no ordinary start since.
    demo: Option<Running>,
    /// What no admin has been told yet, oldest first.
    #[serde(default)]
    untold: Vec<PublicTime>,
    /// For the "Public demo" page, which goes on saying it.
    last: Option<PublicTime>,
}

#[derive(Serialize, Deserialize)]
struct Running {
    from: String,
    /// `None` while it runs, and after one that was cut off.
    stopped_at: Option<String>,
    #[serde(flatten)]
    shown: Shown,
}

impl Kept {
    fn read(store: &InstanceStateStore) -> Self {
        store.section(SECTION).unwrap_or_default()
    }

    fn write(&self, store: &InstanceStateStore) {
        if let Err(error) = store.write_section(SECTION, self) {
            tracing::warn!("Could not keep when this instance was a public demo: {error}");
        }
    }

    /// End the demo that ran. One that was cut off left no word of when, so it
    /// counts as public until `now`.
    fn end(&mut self, now: SystemTime) {
        let Some(demo) = self.demo.take() else {
            return;
        };
        let to = demo.stopped_at.unwrap_or_else(|| written_time(now));
        let time = PublicTime {
            // The clock can have been set back meanwhile.
            to: to.max(demo.from.clone()),
            from: demo.from,
            shown: demo.shown,
        };
        self.last = Some(time.clone());
        self.untold.push(time);
        keep_newest(&mut self.untold, TIMES_KEPT);
    }
}

impl PeopleAccess {
    /// This demo answers from now on, with this many Vaults turned on. One
    /// after another as the same person is one time, the pause between them
    /// included.
    pub fn note_demo_began(&self, store: &InstanceStateStore, vaults: usize) {
        let now = self.inner.clock.now();
        let person = self.demo_person().map(|person| person.sign_in_name);
        let mut kept = Kept::read(store);
        match &mut kept.demo {
            Some(demo) if demo.shown.person == person => {
                demo.stopped_at = None;
                demo.shown.vaults = demo.shown.vaults.map(|before| before.max(vaults));
            }
            _ => {
                kept.end(now);
                kept.demo = Some(Running {
                    from: written_time(now),
                    stopped_at: None,
                    shown: Shown {
                        vaults: person.is_none().then_some(vaults),
                        person,
                    },
                });
            }
        }
        kept.write(store);
    }

    /// This demo answers nobody any more.
    pub fn note_demo_stopped(&self, store: &InstanceStateStore) {
        let mut kept = Kept::read(store);
        if let Some(demo) = &mut kept.demo {
            demo.stopped_at = Some(written_time(self.inner.clock.now()));
            kept.write(store);
        }
    }

    /// At an ordinary start: end the time of the demo before it, and tell the
    /// admins. With nobody set up, or people files that cannot be read, it
    /// waits for a setup or a later start.
    pub fn tell_admins_it_was_public(&self) {
        let Some(store) = &self.inner.instance_state else {
            return;
        };
        let now = self.inner.clock.now();
        let mut kept = Kept::read(store);
        if kept.demo.is_some() {
            kept.end(now);
            kept.write(store);
        }
        if kept.untold.is_empty() || self.standing() != Standing::SetUp {
            return;
        }
        let told = self.change(Unsaved::Undone, |records| {
            records.tell_admins_it_was_public(&kept.untold, now)?;
            // Nobody did anything to anybody's access.
            Ok(Vec::new())
        });
        match told {
            Ok(()) => self.told_it_was_public(),
            Err(refused) => tracing::warn!(
                "Could not tell the admins that this instance was a public demo: {refused:?}"
            ),
        }
    }

    /// What the first admin still has to be told.
    pub(super) fn untold_public_times(&self) -> Vec<PublicTime> {
        let store = self.inner.instance_state.as_ref();
        store.map_or_else(Vec::new, |store| Kept::read(store).untold)
    }

    /// The admins have it on file. Cut between the two writes, the next start
    /// finds it there.
    pub(super) fn told_it_was_public(&self) {
        let Some(store) = &self.inner.instance_state else {
            return;
        };
        let mut kept = Kept::read(store);
        if !kept.untold.is_empty() {
            kept.untold.clear();
            kept.write(store);
        }
    }

    /// The last time this instance was a demo. `None` on a demo.
    pub(super) fn last_public_time(&self) -> Option<PublicTime> {
        Kept::read(self.inner.instance_state.as_ref()?).last
    }

    /// This admin opened "Public demo", so the line on top of Security goes.
    pub async fn looked_at_public_demo(&self, actor: &Actor) -> Result<(), Refused> {
        let actor = actor.clone();
        self.off_the_async_threads(move |people| {
            let now = people.inner.clock.now();
            {
                let on_file = people.on_file();
                let records = on_file.records.as_ref().ok_or(Refused::Damaged)?;
                records.admin_behind(&(&actor).into(), now)?;
                // Nothing to write for most visits.
                if records
                    .person_behind(&actor, now)?
                    .demo_to_look_at
                    .is_none()
                {
                    return Ok(());
                }
            }
            people.change(Unsaved::Undone, |records| {
                records.admin_behind(&(&actor).into(), now)?;
                let id = &actor.person().id;
                let reader = records.person_mut(id).ok_or(Refused::SignInEnded)?;
                reader.demo_to_look_at = None;
                Ok(Vec::new())
            })
        })
        .await?
    }
}

impl Records {
    /// Put these times on the record of every admin, once each.
    pub(super) fn tell_admins_it_was_public(
        &mut self,
        times: &[PublicTime],
        now: SystemTime,
    ) -> Result<(), Refused> {
        let admins = self.people.iter_mut();
        for person in admins.filter(|person| person.is_here() && person.admin) {
            for time in times {
                let mut told = person.notices.iter().map(|notice| &notice.public_demo);
                if told.any(|told| told.as_ref().is_some_and(|told| told.from == time.from)) {
                    continue;
                }
                // On no device, so every one of theirs shows it.
                person.tell(NoticeOf::PublicDemo, None, "", &CameFrom::default(), now)?;
                if let Some(notice) = person.notices.last_mut() {
                    notice.public_demo = Some(time.clone());
                }
                person.demo_to_look_at = Some(time.clone());
            }
        }
        Ok(())
    }
}
