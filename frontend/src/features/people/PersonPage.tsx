import { useState, type ReactNode } from "react";
import { Link } from "react-router-dom";

import {
  isDemoRefusal,
  sayNothingChanges,
  sayRefusal,
} from "../../lib/nothingChanges";
import { KeysOf, Pill } from "../agent-keys";
import { SettingsLine, SettingsPart, type Back } from "../settings";
import {
  ListOf,
  ProvedDialog,
  say,
  tieName,
  useOwnPage,
  type Refusal,
} from "../signing-in";
import { SharedWith, useKnownVaults } from "../vault-access";
import { Chips } from "./Chips";
import { NameDialog } from "./NameDialog";
import {
  cancelResetLink,
  hasCode,
  hasPassword,
  inviteAgain,
  makeResetLink,
  removeCode,
  removePerson,
  removeTie,
  renamePerson,
  setAdmin,
  signOutPerson,
  type ListedGroup,
  type ListedPerson,
  type OneTimeLink,
} from "./people";
import { useMembership } from "./useMembership";
import { VaultsOfPerson } from "./VaultLines";
import { hasNoWayIn, shownName, timeLeft, waysIn } from "./words";

type Question =
  | "invite"
  | "rename"
  | "admin"
  | "reset"
  | "code"
  | "tie"
  | "signOut"
  | "remove";

/** One person, with everything an admin does to them. */
export function PersonPage({
  person,
  people,
  groups,
  notice,
  back,
  onOpenVault,
  onMakeKey,
  onRemoved,
  onLink,
}: {
  person: ListedPerson;
  people: ListedPerson[];
  groups: ListedGroup[];
  notice: ReactNode;
  back: Back;
  onOpenVault: (vaultId: string) => void;
  /** To the page that makes a key for their agent. */
  onMakeKey: () => void;
  onRemoved: () => void;
  /** A new link was made, to show once. */
  onLink: (link: OneTimeLink) => void;
}) {
  const [asking, setAsking] = useState<Question | null>(null);
  const { sign_in_name: name, invite, reset_link: reset } = person;
  const allOtherAdmins = people.filter(
    (other) => other.admin && other.id !== person.id,
  );
  // One who can't sign in is no help.
  const otherAdmins = allOtherAdmins.filter((other) => !hasNoWayIn(other));
  const move = useMembership();
  const isLastAdmin =
    person.admin &&
    otherAdmins.length === 0 &&
    (allOtherAdmins.length === 0 || !hasNoWayIn(person));
  const ask = (question: Question) => {
    say(null);
    setAsking(question);
  };
  const close = () => setAsking(null);
  return (
    <SettingsPart
      title={shownName(person)}
      blurb={[person.admin ? "Admin" : null, waysIn(person)]
        .filter(Boolean)
        .join(" · ")}
      notice={notice}
      back={back}
    >
      {invite ? (
        <div
          className={`settings-notice person-waiting${
            invite.ran_out ? " settings-notice-warn" : ""
          }`}
        >
          <span>
            {invite.ran_out
              ? `The invite link ran out before ${name} used it.`
              : `${name} has not used the invite link yet. It runs out in ${timeLeft(invite.ends_at)}.`}
          </span>
          <button
            type="button"
            className="settings-mini"
            onClick={() => ask("invite")}
          >
            Make a new link
          </button>
        </div>
      ) : null}
      {reset ? <ResetWaiting person={person} endsAt={reset.ends_at} /> : null}
      <SettingsLine
        title="Sign-in name"
        control={
          <button
            type="button"
            className="settings-mini"
            onClick={() => ask("rename")}
          >
            Rename
          </button>
        }
      >
        What they type to sign in, and the name on their changes.
      </SettingsLine>
      {invite ? null : (
        <SettingsLine
          title="Admin"
          control={
            <button
              type="button"
              className="settings-toggle"
              aria-label="Admin"
              aria-pressed={person.admin}
              disabled={isLastAdmin}
              onClick={() => ask("admin")}
            >
              <span className="settings-toggle-track">
                <span className="settings-toggle-knob" />
              </span>
              <span>{person.admin ? "On" : "Off"}</span>
            </button>
          }
        >
          {isLastAdmin
            ? `${person.you ? "You are" : `${name} is`} the only admin${allOtherAdmins.length > 0 ? " who can sign in" : ""}, and a server always needs one. Make someone else an admin first.`
            : "Can open every Vault, manage people and change this server's settings."}
        </SettingsLine>
      )}
      {person.you ? (
        <SettingsLine title="Your sign-in and agent keys" control={null}>
          You change your own password, code, devices and keys on your own page.
        </SettingsLine>
      ) : null}
      {person.you || invite ? null : (
        <>
          <p className="settings-group-label">Ways in</p>
          <SettingsLine
            title="Password"
            control={
              <button
                type="button"
                className="settings-mini"
                onClick={() => ask("reset")}
              >
                {reset ? "Make a new link" : "Make a reset link"}
              </button>
            }
          >
            {hasPassword(person)
              ? "If they forgot it, a reset link lets them choose a new one."
              : hasNoWayIn(person)
                ? "None, and nothing else lets them in. A reset link gives them one."
                : `None. A reset link gives them one, for when they can't sign in at ${person.tie?.service ?? "the sign-in service"}.`}
          </SettingsLine>
          <SettingsLine
            title="Authenticator code"
            control={
              hasCode(person) ? (
                <button
                  type="button"
                  className="settings-mini"
                  aria-label={`Remove ${name}'s authenticator code`}
                  onClick={() => ask("code")}
                >
                  Remove
                </button>
              ) : null
            }
          >
            {hasCode(person)
              ? hasPassword(person)
                ? "If they lost their phone, remove it and they set up a new one."
                : "If they lost their phone, remove it."
              : !hasPassword(person) && !hasNoWayIn(person)
                ? person.code_optional
                  ? "None, and they may do without one."
                  : `None. They are asked to set one up when ${person.tie?.service ?? "the sign-in service"} doesn't say that they used a passkey, or a password and a code.`
                : person.code_optional
                  ? "None. A password of at least 15 characters does for them, and they can set one up on their own page."
                  : `None. They set one up the next time they sign in${person.tie && !person.tie.waiting ? " with their password" : ""}.`}
          </SettingsLine>
          {person.tie ? (
            <SettingsLine
              title={tieName(person.tie)}
              control={
                <button
                  type="button"
                  className="settings-mini"
                  aria-label={`Remove ${person.tie.service} from ${name}`}
                  onClick={() => ask("tie")}
                >
                  Remove
                </button>
              }
            >
              {person.tie.waiting ? (
                <>
                  <Pill>waiting</Pill> {person.tie.service} is no longer
                  connected to this server, so this opens nothing for now.
                </>
              ) : (
                "Their account at the outside sign-in service."
              )}
            </SettingsLine>
          ) : null}
          <p className="settings-group-label">Where they are signed in</p>
          <SettingsLine
            title="Sign them out everywhere"
            control={
              <button
                type="button"
                className="settings-mini"
                onClick={() => ask("signOut")}
              >
                Sign out everywhere
              </button>
            }
          >
            For a lost phone or laptop. Only {name} sees the list of their
            devices.
          </SettingsLine>
        </>
      )}
      <p className="settings-group-label">Groups</p>
      {groups.length > 0 ? (
        <Chips
          label="Groups"
          options={groups}
          picked={groups
            .filter((group) => group.people.includes(person.id))
            .map(({ id }) => id)}
          onToggle={(id) => {
            const group = groups.find((each) => each.id === id);
            if (group) {
              void move(group, person);
            }
          }}
        />
      ) : (
        <p className="settings-muted settings-line-empty">No groups yet.</p>
      )}
      <VaultsOfPerson
        person={person}
        title={person.you ? "Vaults you reach" : "Vaults they reach"}
        onOpen={onOpenVault}
      />
      <div className="settings-label-row">
        <p className="settings-group-label">Agent keys</p>
        {invite ? null : (
          <button type="button" className="settings-mini" onClick={onMakeKey}>
            {person.you ? "Make a key" : `Make a key for ${name}`}
          </button>
        )}
      </div>
      {person.agent_keys?.length ? (
        <KeysOf person={person} />
      ) : (
        <p className="settings-muted settings-line-empty">
          {person.you ? "You have" : `${name} has`} no agent keys.
        </p>
      )}
      {isLastAdmin ? null : (
        <div className="settings-vault-actions person-actions">
          <button
            type="button"
            className="settings-btn settings-btn-danger"
            onClick={() => ask("remove")}
          >
            Remove {person.you ? "yourself" : name}
          </button>
        </div>
      )}
      {asking === "invite" ? (
        <InviteAgain person={person} onCancel={close} onLink={onLink} />
      ) : asking === "rename" ? (
        <Rename person={person} onClose={close} />
      ) : asking === "admin" ? (
        <ChangeAdmin
          person={person}
          otherAdmins={otherAdmins.map((other) => other.sign_in_name)}
          onClose={close}
        />
      ) : asking === "reset" ? (
        <MakeResetLink person={person} onCancel={close} onLink={onLink} />
      ) : asking === "code" ? (
        <RemoveCode person={person} onClose={close} />
      ) : asking === "tie" ? (
        <RemoveTie
          person={person}
          // Somebody who has no way in now gets one right after.
          onDone={(wasOnlyWayIn) => setAsking(wasOnlyWayIn ? "reset" : null)}
          onCancel={close}
        />
      ) : asking === "signOut" ? (
        <SignOut person={person} onClose={close} />
      ) : asking === "remove" ? (
        <Remove
          person={person}
          isInAGroup={groups.some((group) => group.people.includes(person.id))}
          onCancel={close}
          onRemoved={onRemoved}
        />
      ) : null}
    </SettingsPart>
  );
}

/** One person, as somebody who is not an admin sees them. */
export function PersonSeen({
  person,
  groups,
  notice,
  back,
  onOpenVault,
}: {
  person: ListedPerson;
  groups: ListedGroup[];
  notice: ReactNode;
  back: Back;
  onOpenVault: (vaultId: string) => void;
}) {
  const { you } = person;
  const isIn = groups.filter((group) => group.people.includes(person.id));
  return (
    <SettingsPart
      title={shownName(person)}
      blurb={person.admin ? "Admin" : null}
      notice={notice}
      back={back}
    >
      <SettingsLine title="Groups" control={null}>
        {isIn.length > 0 ? (
          <ListOf names={isIn.map((group) => group.name)} />
        ) : (
          "In no group."
        )}
      </SettingsLine>
      <VaultsOfPerson
        person={person}
        title={you ? "Vaults you reach" : "Vaults you both reach"}
        onOpen={onOpenVault}
      />
    </SettingsPart>
  );
}

/** Says that a reset link waits, with the way to take it back. */
function ResetWaiting({
  person,
  endsAt,
}: {
  person: ListedPerson;
  endsAt: string;
}) {
  const [busy, setBusy] = useState(false);
  const cancel = async () => {
    say(null);
    setBusy(true);
    const refusal = await cancelResetLink(person);
    setBusy(false);
    if (refusal) {
      sayRefusal(refusal, say);
      return;
    }
    say(`The reset link for ${person.sign_in_name} no longer works.`);
  };
  return (
    <div className="settings-notice person-waiting">
      <span>
        A reset link is waiting to be used. It runs out in {timeLeft(endsAt)}.
      </span>
      <button
        type="button"
        className="settings-mini"
        onClick={() => void cancel()}
        disabled={busy}
      >
        Cancel the link
      </button>
    </div>
  );
}

function MakeResetLink({
  person: personNow,
  onCancel,
  onLink,
}: {
  person: ListedPerson;
  onCancel: () => void;
  onLink: (link: OneTimeLink) => void;
}) {
  const { page } = useOwnPage();
  // As they were when the question came up: the link waits once it is made.
  const [person] = useState(personNow);
  const { sign_in_name: name, reset_link: reset } = person;
  return (
    <ProvedDialog
      className="person-dialog"
      title={`Make a reset link for ${name}?`}
      action="Make the link"
      isDanger={false}
      page={page}
      run={async (proof) => {
        const made = await makeResetLink(personNow, proof);
        if ("url" in made) {
          onLink(made);
          return null;
        }
        return made;
      }}
      done={null}
      onDone={onCancel}
      onCancel={onCancel}
    >
      <p>
        {hasPassword(person)
          ? "For a forgotten password."
          : hasNoWayIn(person)
            ? "The link gives them a password to sign in with."
            : "For someone who can't get in with their account at the sign-in service. The link gives them a password, and that account stays connected."}{" "}
        {hasCode(person)
          ? "The link asks for their authenticator code before they choose a new one. If they lost their phone too, also remove the code."
          : "They have no authenticator code, so whoever opens the link gets in. Send it only to them."}
      </p>
      {reset ? <p>The link that is waiting now stops working.</p> : null}
    </ProvedDialog>
  );
}

function RemoveCode({
  person,
  onClose,
}: {
  person: ListedPerson;
  onClose: () => void;
}) {
  const { page } = useOwnPage();
  const { sign_in_name: name, code_optional: optional } = person;
  return (
    <ProvedDialog
      className="person-dialog"
      title={`Remove ${name}'s authenticator code?`}
      action="Remove the code"
      page={page}
      run={(proof) => removeCode(person, proof)}
      done={
        optional || !hasPassword(person)
          ? `${name} is signed out everywhere and has no code any more.`
          : `${name} is signed out everywhere and sets up a new code at the next sign-in.`
      }
      onDone={onClose}
      onCancel={onClose}
    >
      <p>
        For a lost phone. They are signed out everywhere now
        {hasNoWayIn(person)
          ? ". They have no way in now, so they also need a reset link before they can sign in again."
          : !hasPassword(person)
            ? `. They get back in at ${person.tie?.service ?? "the sign-in service"}, and set up a new code only when it doesn't say that they used a passkey, or a password and a code.`
            : optional
              ? ". On this server they may do without a code, with a password of at least 15 characters. With a shorter one they set up a new code the next time they sign in."
              : ", and set up a new code the next time they sign in."}
      </p>
      {hasPassword(person) ? (
        <p>
          {optional
            ? "From then on their password alone lets someone in."
            : "Until then their password alone lets someone in. Do this when they are ready to sign in."}
        </p>
      ) : null}
    </ProvedDialog>
  );
}

function RemoveTie({
  person: personNow,
  onDone,
  onCancel,
}: {
  person: ListedPerson;
  onDone: (wasOnlyWayIn: boolean) => void;
  onCancel: () => void;
}) {
  const { page } = useOwnPage();
  // As they were when the question came up: the account is gone from the list
  // before the question closes.
  const [person] = useState(personNow);
  const { sign_in_name: name, tie } = person;
  const service = tie?.service ?? "the sign-in service";
  const waiting = tie?.waiting ?? false;
  const isOnlyWayIn = !hasPassword(person) && !waiting;
  return (
    <ProvedDialog
      className="person-dialog"
      title={`Remove ${service} from ${name}?`}
      action="Remove it"
      page={page}
      run={(proof) => removeTie(personNow, proof)}
      done={isOnlyWayIn ? `${name} has no way in now.` : "Removed."}
      onDone={() => onDone(isOnlyWayIn)}
      onCancel={onCancel}
    >
      {isOnlyWayIn ? (
        <p className="settings-notice settings-notice-warn">
          This is the only way {name} can sign in. Make them a reset link right
          after, so they can choose a password.
        </p>
      ) : null}
      <p>
        {waiting
          ? `${service} is not connected any more, so ${name} can't sign in with it today either. A browser that is still signed in from before is signed out now. If it comes back, ${name} has to connect it again.`
          : `${name} can no longer sign in with ${service}, and the browsers where they did are signed out now.`}
      </p>
    </ProvedDialog>
  );
}

function SignOut({
  person,
  onClose,
}: {
  person: ListedPerson;
  onClose: () => void;
}) {
  const { page } = useOwnPage();
  const { sign_in_name: name } = person;
  return (
    <ProvedDialog
      className="person-dialog"
      title={`Sign ${name} out everywhere?`}
      action={`Sign ${name} out`}
      page={page}
      run={(proof) => signOutPerson(person, proof)}
      done={`${name} is signed out everywhere.`}
      onDone={onClose}
      onCancel={onClose}
    >
      <p>
        {name} has to sign in again on every device. Their agent keys keep
        working: cancel those one by one if you need to.
      </p>
    </ProvedDialog>
  );
}

function InviteAgain({
  person,
  onCancel,
  onLink,
}: {
  person: ListedPerson;
  onCancel: () => void;
  onLink: (link: OneTimeLink) => void;
}) {
  const { page } = useOwnPage();
  const { sign_in_name: name, invite } = person;
  const make = async (): Promise<Refusal | null> => {
    const made = await inviteAgain(person);
    if ("url" in made) {
      onLink(made);
      return null;
    }
    if (isDemoRefusal(made)) {
      // A question with nothing filled in has nothing to keep.
      sayNothingChanges();
      return null;
    }
    return made;
  };
  return (
    <ProvedDialog
      className="person-dialog"
      title={`Make a new link for ${name}?`}
      action="Make a new link"
      isDanger={false}
      page={page}
      isProofAsked={false}
      run={make}
      done={null}
      onDone={onCancel}
      onCancel={onCancel}
    >
      <p>
        {invite?.ran_out
          ? "It works once, for 7 days."
          : `The link you made for ${name} before stops working. The new one works once, for 7 days.`}
      </p>
    </ProvedDialog>
  );
}

function Rename({
  person,
  onClose,
}: {
  person: ListedPerson;
  onClose: () => void;
}) {
  // As it was when the question came up: it is another one once it is done.
  const [{ sign_in_name: name, you, invite }] = useState(person);
  return (
    <NameDialog
      title={`Rename ${name}`}
      label="New sign-in name"
      initial={name}
      action="Rename"
      onCancel={onClose}
      run={async (wanted) => {
        const refusal = await renamePerson(person, wanted);
        if (!refusal) {
          onClose();
          say(wanted === name ? null : `${name} is now called ${wanted}.`);
        }
        return refusal;
      }}
    >
      <p>
        {invite?.ran_out
          ? "They have not signed in yet, and their invite link ran out. Make a new one for them after this."
          : invite
            ? "They have not signed in yet. The invite link they have keeps working."
            : `${you ? "You" : "They"} sign in with the new name from now on. Older changes keep the name ${name}, and nobody else can ever get it.`}
      </p>
    </NameDialog>
  );
}

function ChangeAdmin({
  person,
  otherAdmins: othersNow,
  onClose,
}: {
  person: ListedPerson;
  otherAdmins: string[];
  onClose: () => void;
}) {
  const { page } = useOwnPage();
  // As it was when the question came up.
  const [{ admin, sign_in_name: name, you, agent_keys: keys }] =
    useState(person);
  const adminKeys = (keys ?? [])
    .filter((key) => key.level === "admin" && !key.ended)
    .map((key) => key.name);
  const [otherAdmins] = useState(othersNow);
  const [hasNoCode] = useState(!hasCode(person));
  const [service] = useState(
    person.tie && !person.tie.waiting ? person.tie.service : null,
  );
  const words = !admin
    ? {
        title: `Make ${name} an admin?`,
        action: "Make admin",
        done: `${name} is an admin now.`,
        what: `${name} will be able to open every Vault, add and remove people, and change every setting of this server. An admin can also take the role away from you.${
          hasNoCode
            ? service
              ? ` An admin needs more than a password. ${name} has no code from their phone here, so they are signed out wherever they came in without a passkey or a code at ${service}.`
              : ` An admin needs a code from their phone, and ${name} has none. They are signed out, and set one up when they sign in again.`
            : ""
        }`,
      }
    : you
      ? {
          title: "Stop being an admin?",
          action: "Stop being an admin",
          done: "You are no longer an admin.",
          what: "You keep your own Vaults and everything shared with you. You no longer see this server's settings or the Vaults of others.",
        }
      : {
          title: `Take the admin role from ${name}?`,
          action: "Take the role away",
          done: `${name} is no longer an admin.`,
          what: `${name} keeps their own Vaults and everything shared with them. They no longer see this server's settings.`,
        };
  return (
    <ProvedDialog
      className="person-dialog"
      title={words.title}
      action={words.action}
      isDanger={false}
      page={page}
      run={(proof) => setAdmin(person, !admin, proof)}
      done={words.done}
      onDone={onClose}
      onCancel={onClose}
    >
      <p>{words.what}</p>
      {admin && adminKeys.length > 0 ? (
        <p>
          {you ? "Your" : "Their"}{" "}
          {adminKeys.length === 1 ? "admin key" : "admin keys"}{" "}
          <ListOf names={adminKeys} />{" "}
          {adminKeys.length === 1 ? "stops" : "stop"} at once. Other agent keys
          keep working.
        </p>
      ) : null}
      {admin && you ? (
        <p>
          Only <ListOf names={otherAdmins} last="or" /> can make you an admin
          again.
        </p>
      ) : null}
    </ProvedDialog>
  );
}

function Remove({
  person,
  isInAGroup,
  onCancel,
  onRemoved,
}: {
  person: ListedPerson;
  isInAGroup: boolean;
  onCancel: () => void;
  onRemoved: () => void;
}) {
  const { page } = useOwnPage();
  const { sign_in_name: name, you, invite, admin } = person;
  const { vaults, isListRead } = useKnownVaults();
  const owned = vaults.filter(
    (vault) => vault.access?.owner?.person_id === person.id,
  );
  // A paused Vault is in no demo.
  const open = vaults.filter((vault) => vault.enabled).length;
  // As it was when the question came up.
  const [pickedAt] = useState(person.demo_person);
  const publicDemo = (words: string) => (
    <Link className="settings-link" to="/settings?page=security&open=demo">
      {words}
    </Link>
  );
  return (
    <ProvedDialog
      className="person-dialog"
      title={you ? "Remove yourself?" : `Remove ${name}?`}
      action={you ? "Remove yourself" : `Remove ${name}`}
      page={page}
      isProofAsked={admin}
      run={async (proof) => {
        const refusal = await removePerson(person, proof);
        // Gone meanwhile, which is what was asked for.
        return refusal?.code === "person_not_found" ? null : refusal;
      }}
      done={
        <>
          {name} was removed. No note was deleted.
          {pickedAt === "here" ? (
            <> Nobody is picked for a {publicDemo("public demo")} any more.</>
          ) : null}
        </>
      }
      onDone={onRemoved}
      onCancel={onCancel}
    >
      <p>
        {invite
          ? "They have not signed in yet. Their invite link stops working."
          : you
            ? `You are signed out everywhere, here too${isInAGroup ? ", and leave every group" : ""}. Your agent keys stop at once.`
            : `They are signed out everywhere${isInAGroup ? " and leave every group" : ""}. Their agent keys stop at once.`}{" "}
        No note is deleted.
      </p>
      {isListRead ? null : (
        <p>
          Could not read the list of Vaults, so this can't say which ones lose
          their owner.
        </p>
      )}
      {owned.length > 0 ? (
        <>
          <p>
            {owned.length === 1
              ? "This Vault loses its owner, and the admins look after it from then on:"
              : "These Vaults lose their owner, and the admins look after them from then on:"}
          </p>
          <ul className="person-vaults">
            {owned.map((vault) => (
              <li key={vault.vault_id}>
                <b>{vault.name}</b>:{" "}
                <SharedWith
                  grants={vault.access?.shared_with ?? []}
                  midSentence
                />
              </li>
            ))}
          </ul>
        </>
      ) : null}
      {invite ? null : (
        <p>The name {name} can't be given to anyone else later.</p>
      )}
      {pickedAt === "on_server" ? (
        <div className="settings-notice settings-notice-warn">
          The server's setup file says that visitors to a public demo look
          around as {name}. Without {name} this server would not start as a
          demo, until that line is changed.
        </div>
      ) : pickedAt === "here" ? (
        <div className="settings-notice settings-notice-warn">
          On a public demo, visitors look around as {name}. Without {name} they
          get the notes of{" "}
          {!isListRead || open === 0
            ? "every Vault"
            : open === 1
              ? "the one Vault here"
              : `all ${open} Vaults`}
          , until you pick someone else under {publicDemo("Public demo")}.
        </div>
      ) : null}
    </ProvedDialog>
  );
}
