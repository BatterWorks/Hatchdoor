import { useEffect, useState } from "react";
import { useNavigate, useSearchParams } from "react-router-dom";

import { MakeKey } from "../agent-keys";
import { PlainHttpNote } from "../security";
import { KeptNotice, SettingsLine, SettingsPart } from "../settings";
import {
  joinNames,
  ListOf,
  say,
  takeBack,
  tieName,
  useOwnPage,
  useStillHere,
} from "../signing-in";
import { grantOf, useKnownVaults } from "../vault-access";
import { Chips } from "./Chips";
import { GroupPage } from "./GroupPage";
import { NameDialog } from "./NameDialog";
import { OneTimeLinkDialog } from "./OneTimeLinkDialog";
import {
  addGroup,
  addPerson,
  loadPeople,
  membersOf,
  usePeople,
  type ListedGroup,
  type ListedPerson,
  type OneTimeLink,
} from "./people";
import { PersonPage, PersonSeen } from "./PersonPage";
import { shownName, timeLeft, waysIn } from "./words";

/** "People and groups" in Settings: who is on this server and in which groups,
 * with a page per person at `?page=people&person=<id>` and one per group at
 * `&group=<id>`. `&open=new-key` makes an agent key for that person. With `&from=access` that page was opened from the table of
 * who can open what, and leads back there. */
export function PeopleAndGroups() {
  const { people, groups, answered } = usePeople();
  // A change here can ask for a proof, which the own page keeps.
  const { page, said, undo } = useOwnPage();
  const navigate = useNavigate();
  const [searchParams, setSearchParams] = useSearchParams();
  const [isAdding, setIsAdding] = useState<"person" | "group" | null>(null);
  const [link, setLink] = useState<OneTimeLink | null>(null);
  // What the last change did stays until it is closed or the reader goes on.
  useEffect(() => () => say(null), []);

  // Someone or something that is gone has no page.
  const person = people?.find(({ id }) => id === searchParams.get("person"));
  const group = groups.find(({ id }) => id === searchParams.get("group"));
  const isMakingKey = searchParams.get("open") === "new-key";
  // The list itself was not opened from the table, also when it shows in place
  // of a page that is gone.
  const isFromTable =
    searchParams.get("from") === "access" && Boolean(person ?? group);
  const goTo = (page: Record<string, string>) => {
    say(null);
    setSearchParams(isFromTable ? { ...page, from: "access" } : page);
  };
  const goToList = () => {
    say(null);
    setSearchParams({ page: "people" });
  };
  const goToPerson = (id: string) => goTo({ page: "people", person: id });
  const goToGroup = (id: string) => goTo({ page: "people", group: id });
  const goToVault = (id: string) => goTo({ vault: id });
  const goToTable = () => {
    say(null);
    setSearchParams({ page: "access" });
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
  const notice = said ? (
    <KeptNotice
      said={said}
      onUndo={undo ? takeBack : undefined}
      onClose={() => say(null)}
    />
  ) : null;
  const back = isFromTable
    ? { label: "Who can open what", onClick: goToTable }
    : { label: "People and groups", onClick: goToList };
  const add = (what: "person" | "group") => {
    say(null);
    setIsAdding(what);
  };
  return (
    <>
      {person && isAdmin && !person.you && !person.invite && isMakingKey ? (
        page ? (
          <MakeKey
            key={person.id}
            page={page}
            owner={{ id: person.id, name: person.sign_in_name, you: false }}
            back={{
              label: "Back",
              onClick: () => goToPerson(person.id),
            }}
          />
        ) : null
      ) : person && isAdmin ? (
        <PersonPage
          // One component per person, so no question carries over.
          key={person.id}
          person={person}
          people={people}
          groups={groups}
          notice={notice}
          back={back}
          onOpenVault={goToVault}
          onMakeKey={() => {
            if (person.you) {
              void navigate("/settings?page=you&open=new-key");
            } else {
              goTo({ page: "people", person: person.id, open: "new-key" });
            }
          }}
          onRemoved={goToList}
          onLink={setLink}
        />
      ) : person ? (
        <PersonSeen
          key={person.id}
          person={person}
          groups={groups}
          notice={notice}
          back={back}
          onOpenVault={goToVault}
        />
      ) : group ? (
        <GroupPage
          key={group.id}
          group={group}
          people={people}
          isAdmin={isAdmin}
          notice={notice}
          back={back}
          onOpenVault={goToVault}
          onRemoved={goToList}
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
            <>
              {people.length > 1 || groups.length > 0 ? (
                <button
                  type="button"
                  className="settings-btn"
                  onClick={goToTable}
                >
                  Who can open what
                </button>
              ) : null}
              {isAdmin ? (
                <button
                  type="button"
                  className="settings-btn settings-btn-hot"
                  onClick={() => add("person")}
                >
                  Add a person
                </button>
              ) : null}
            </>
          }
        >
          {isAdmin && people.length > 1 ? <PlainHttpNote /> : null}
          {people.map((each) => (
            <PersonLine
              key={each.id}
              person={each}
              groups={groups}
              onOpen={() => goToPerson(each.id)}
            />
          ))}
          <Groups
            groups={groups}
            people={people}
            onOpen={goToGroup}
            onAdd={isAdmin ? () => add("group") : undefined}
          />
        </SettingsPart>
      )}
      {isAdding === "person" && isAdmin ? (
        <AddPerson
          groups={groups}
          onCancel={() => setIsAdding(null)}
          onAdded={(made) => {
            setIsAdding(null);
            setLink(made);
            goToPerson(made.id);
          }}
        />
      ) : null}
      {isAdding === "group" && isAdmin ? (
        <AddGroup
          people={people}
          onCancel={() => setIsAdding(null)}
          onAdded={(id, name) => {
            setIsAdding(null);
            goToGroup(id);
            say(
              `${name} was added. Share a Vault with it to give everyone in it access.`,
            );
          }}
        />
      ) : null}
      {link ? (
        <OneTimeLinkDialog link={link} onClose={() => setLink(null)} />
      ) : null}
    </>
  );
}

/** Every group with who is in it and, as far as the reader may know, what it
 * opens. */
function Groups({
  groups,
  people,
  onOpen,
  onAdd,
}: {
  groups: ListedGroup[];
  people: ListedPerson[];
  onOpen: (id: string) => void;
  /** For an admin. */
  onAdd?: () => void;
}) {
  const { vaults } = useKnownVaults();
  const add = (className: string) =>
    onAdd ? (
      <button type="button" className={className} onClick={onAdd}>
        Add a group
      </button>
    ) : null;
  return (
    <>
      <div className="settings-label-row">
        <p className="settings-group-label">Groups</p>
        {groups.length > 0 ? add("settings-mini") : null}
      </div>
      {groups.length === 0 ? (
        <>
          <p className="settings-line-empty">
            No groups yet. With a group called Family, for instance, one share
            lets everyone in it open a Vault, and someone you add later gets it
            too.
          </p>
          {add("settings-btn")}
        </>
      ) : null}
      {groups.map((group) => {
        const members = membersOf(group, people);
        const opens = vaults.filter(
          ({ access }) => access && grantOf(access, { group_id: group.id }),
        );
        return (
          <SettingsLine
            key={group.id}
            title={
              <button
                type="button"
                className="settings-link"
                onClick={() => onOpen(group.id)}
              >
                {group.name}
              </button>
            }
            control={null}
          >
            {members.length > 0 ? (
              <ListOf names={members.map(shownName)} />
            ) : (
              "Nobody yet"
            )}
            {opens.length > 0 ? (
              <>
                {" "}
                · Opens <ListOf names={opens.map((vault) => vault.name)} />
              </>
            ) : null}
          </SettingsLine>
        );
      })}
    </>
  );
}

/** The IDs of `ids` that are still on the list. */
const stillListed = (ids: string[], list: { id: string }[]) =>
  ids.filter((id) => list.some((each) => each.id === id));

/** `ids` with `id` in or out, whichever it was not. */
const toggled = (ids: string[], id: string) =>
  ids.includes(id) ? ids.filter((each) => each !== id) : [...ids, id];

function AddPerson({
  groups,
  onCancel,
  onAdded,
}: {
  groups: ListedGroup[];
  onCancel: () => void;
  onAdded: (made: OneTimeLink) => void;
}) {
  const [picked, setPicked] = useState<string[]>([]);
  const stillHere = useStillHere();
  return (
    <NameDialog
      title="Add a person"
      label="Sign-in name"
      help="Short and in small letters. They type it to sign in, and it shows on their changes."
      action="Add and make a link"
      onCancel={onCancel}
      run={async (name) => {
        const made = await addPerson(name, stillListed(picked, groups));
        if (!("url" in made)) {
          return made;
        }
        if (stillHere.current) {
          onAdded(made);
        }
        return null;
      }}
    >
      {groups.length > 0 ? (
        <div className="settings-field">
          <span className="settings-row-label">Groups</span>
          <span className="settings-row-help">
            They get every Vault these groups open.
          </span>
          <Chips
            label="Groups"
            options={groups}
            picked={picked}
            onToggle={(id) => setPicked((ids) => toggled(ids, id))}
          />
        </div>
      ) : null}
    </NameDialog>
  );
}

function AddGroup({
  people,
  onCancel,
  onAdded,
}: {
  people: ListedPerson[];
  onCancel: () => void;
  onAdded: (id: string, name: string) => void;
}) {
  const [picked, setPicked] = useState<string[]>([]);
  const stillHere = useStillHere();
  return (
    <NameDialog
      kind="group"
      title="Add a group"
      label="Name"
      action="Add group"
      onCancel={onCancel}
      run={async (name) => {
        const added = await addGroup(name, stillListed(picked, people));
        if (!("id" in added)) {
          return added;
        }
        if (stillHere.current) {
          onAdded(added.id, name);
        }
        return null;
      }}
    >
      <div className="settings-field">
        <span className="settings-row-label">People in it</span>
        <Chips
          label="People in it"
          options={people.map((person) => ({
            id: person.id,
            name: shownName(person),
          }))}
          picked={picked}
          onToggle={(id) => setPicked((ids) => toggled(ids, id))}
        />
      </div>
      <p className="settings-row-help">
        You can leave it empty and add people later.
      </p>
    </NameDialog>
  );
}

function PersonLine({
  person,
  groups,
  onOpen,
}: {
  person: ListedPerson;
  groups: ListedGroup[];
  /** To their page. */
  onOpen: () => void;
}) {
  const { invite, reset_link: reset } = person;
  const isIn = groups
    .filter((group) => group.people.includes(person.id))
    .map((group) => group.name);
  const keys = person.agent_keys?.length ?? 0;
  return (
    <SettingsLine
      title={
        <button type="button" className="settings-link" onClick={onOpen}>
          {shownName(person)}
        </button>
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
      {[
        invite?.ran_out
          ? "The invite link ran out before it was used"
          : invite
            ? `Has not used the invite link yet. It runs out in ${timeLeft(invite.ends_at)}`
            : waysIn(person),
        reset &&
          `A reset link is waiting. It runs out in ${timeLeft(reset.ends_at)}`,
        person.tie?.waiting &&
          `${tieName(person.tie)}, waiting: that service is no longer connected`,
        isIn.length > 0 && `In ${joinNames(isIn)}`,
        keys > 0 && `${keys} agent key${keys === 1 ? "" : "s"}`,
      ]
        .filter(Boolean)
        .join(" · ")}
    </SettingsLine>
  );
}
