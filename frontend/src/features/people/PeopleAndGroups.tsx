import { useEffect, useState } from "react";
import { useSearchParams } from "react-router-dom";

import { KeptNotice, SettingsLine, SettingsPart } from "../settings";
import { say, useOwnPage, useStillHere } from "../signing-in";
import { NameDialog } from "./NameDialog";
import { OneTimeLinkDialog } from "./OneTimeLinkDialog";
import {
  addPerson,
  loadPeople,
  usePeople,
  type ListedPerson,
  type OneTimeLink,
} from "./people";
import { PersonPage } from "./PersonPage";
import { timeLeft, waysIn } from "./words";

/** "People and groups" in Settings: who is on this server and, for an admin, a
 * page per person at `?page=people&person=<id>`. */
export function PeopleAndGroups() {
  const { people, answered } = usePeople();
  // A change here can ask for a proof, which the own page keeps.
  const { said } = useOwnPage();
  const [searchParams, setSearchParams] = useSearchParams();
  const [isAdding, setIsAdding] = useState(false);
  const [link, setLink] = useState<OneTimeLink | null>(null);
  const stillHere = useStillHere();
  const opened = searchParams.get("person");
  // What the last change did stays until it is closed or the reader goes on.
  useEffect(() => () => say(null), []);

  const goTo = (id: string | null) => {
    say(null);
    setSearchParams(id ? { page: "people", person: id } : { page: "people" });
  };

  if (!people) {
    return (
      <SettingsPart title="People and groups">
        {answered ? (
          <div className="settings-notice settings-notice-err" role="alert">
            Could not read who is on this server.{" "}
            <button
              type="button"
              className="settings-link"
              onClick={() => void loadPeople()}
            >
              Try again
            </button>
          </div>
        ) : null}
      </SettingsPart>
    );
  }
  const isAdmin = people.some((person) => person.you && person.admin);
  // Someone who is gone, or not theirs to manage, has no page.
  const person = isAdmin ? people.find(({ id }) => id === opened) : undefined;
  const notice = said ? (
    <KeptNotice said={said} onClose={() => say(null)} />
  ) : null;
  return (
    <>
      {person ? (
        <PersonPage
          // One component per person, so no question carries over.
          key={person.id}
          person={person}
          people={people}
          notice={notice}
          onBack={() => goTo(null)}
          onLink={setLink}
        />
      ) : (
        <SettingsPart
          key="everyone"
          title="People and groups"
          blurb={
            isAdmin
              ? "Who can sign in to this server."
              : "Who is on this server. Admins add and remove people."
          }
          notice={notice}
          actions={
            isAdmin ? (
              <button
                type="button"
                className="settings-btn settings-btn-hot"
                onClick={() => {
                  say(null);
                  setIsAdding(true);
                }}
              >
                Add a person
              </button>
            ) : null
          }
        >
          {people.map((listed) => (
            <PersonLine
              key={listed.id}
              person={listed}
              onOpen={isAdmin ? () => goTo(listed.id) : undefined}
            />
          ))}
        </SettingsPart>
      )}
      {isAdding && isAdmin ? (
        <NameDialog
          title="Add a person"
          label="Sign-in name"
          help="Short and in small letters. They type it to sign in, and it shows on their changes."
          action="Add and make a link"
          onCancel={() => setIsAdding(false)}
          run={async (name) => {
            const made = await addPerson(name);
            if (!("url" in made)) {
              return made;
            }
            if (!stillHere.current) {
              return null;
            }
            setIsAdding(false);
            setLink(made);
            goTo(made.id);
            return null;
          }}
        >
          {/* Until Vaults are shared person by person (#1039). */}
          <p>
            In this version everyone you add can open every Vault and change
            every setting.
          </p>
        </NameDialog>
      ) : null}
      {link ? (
        <OneTimeLinkDialog link={link} onClose={() => setLink(null)} />
      ) : null}
    </>
  );
}

function PersonLine({
  person,
  onOpen,
}: {
  person: ListedPerson;
  /** To their page, for an admin. */
  onOpen?: () => void;
}) {
  const { sign_in_name: name, invite, reset_link: reset } = person;
  const shown = person.you ? `${name} (you)` : name;
  return (
    <SettingsLine
      title={
        onOpen ? (
          <button type="button" className="settings-link" onClick={onOpen}>
            {shown}
          </button>
        ) : (
          shown
        )
      }
      control={
        reset ? (
          <span className="settings-tag">reset link waiting</span>
        ) : person.admin ? (
          <span className="settings-tag">admin</span>
        ) : invite?.ran_out ? (
          <span className="vault-slot-condition vault-tier-warn">ran out</span>
        ) : invite ? (
          <span className="settings-tag">invited</span>
        ) : null
      }
    >
      {invite?.ran_out
        ? "The invite link ran out before it was used"
        : invite
          ? `Has not used the invite link yet. It runs out in ${timeLeft(invite.ends_at)}`
          : waysIn(person)}
      {reset
        ? ` · A reset link is waiting. It runs out in ${timeLeft(reset.ends_at)}`
        : null}
    </SettingsLine>
  );
}
