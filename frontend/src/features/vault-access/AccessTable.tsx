import { useEffect, useLayoutEffect, useRef, useState } from "react";

import type { SetWriteNotice } from "../../hooks/useWriteMode";
import type { GrantLevel, VaultSummary } from "../../types";
import { createQueue } from "../../lib/inTurn";
import { sayRefusal } from "../../lib/nothingChanges";
import {
  getVaultCollectionSnapshot,
  refreshVaultCollection,
  useVaultCollection,
} from "../../vaults";
import {
  loadPeople,
  membersOf,
  shownName,
  usePeople,
  type ListedGroup,
  type ListedPerson,
} from "../people";
import { BackLink } from "../settings";
import { useStillHere } from "../signing-in";
import { ownLevel, whatItDid } from "./pressed";
import {
  groupBehind,
  keyOf,
  levelOf,
  throughGroup,
  type Grantee,
} from "./reach";
import { ShareVault } from "./ShareVault";
import { SquareMenu } from "./SquareMenu";
import { knownVaultsNow, useKnownVaults } from "./useKnownVaults";
import {
  canRead,
  isOwn,
  LEVEL_WORDS,
  manages,
  share,
  stopSharing,
} from "./vaultAccess";

/** Every press in the table and every Undo, one after the other. */
const inTurn = createQueue();

/** The corner card of the app. */
export type Card = { show: SetWriteNotice; close: () => void };

type Opens = "person" | "group" | "vault";

/** A group or a person, down the side. */
type Row = {
  id: string;
  kind: "person" | "group";
  name: string;
  small: string | null;
  holder: Grantee;
};

/** Some Vaults that stand together, across the top. */
type Band = { title: string; vaults: VaultSummary[]; isDim?: boolean };

const personRow = (person: ListedPerson): Row => ({
  id: person.id,
  kind: "person",
  name: shownName(person),
  small: person.reset_link
    ? "reset link waiting"
    : person.admin
      ? "admin"
      : person.invite
        ? person.invite.ran_out
          ? "invite ran out"
          : "invited"
        : null,
  holder: withAccess(person),
});

const withAccess = (person: ListedPerson) => ({
  person_id: person.id,
  sign_in_name: person.sign_in_name,
  you: person.you,
  joined: !person.invite,
});

const groupRow = (group: ListedGroup, people: ListedPerson[]): Row => {
  const members = membersOf(group, people);
  return {
    id: group.id,
    kind: "group",
    name: group.name,
    small:
      members.length === 0
        ? "empty"
        : `${members.length} ${members.length === 1 ? "person" : "people"}`,
    holder: {
      group_id: group.id,
      name: group.name,
      people: members.map(withAccess),
    },
  };
};

/** "Who can open what": groups and people down the side, Vaults across the
 * top, and a square to press for each. At `?page=access`, without the list of
 * Settings beside it. */
export function AccessTable({
  card,
  onBack,
  onOpen,
}: {
  card: Card;
  onBack: () => void;
  /** To the page of a person, a group or a Vault. */
  onOpen: (what: Opens, id: string) => void;
}) {
  const { people, groups, answered } = usePeople();
  const { allVaults, unreadableVaults } = useVaultCollection();
  const { isListRead } = useKnownVaults();
  const isAdmin = people?.some((person) => person.you && person.admin) ?? false;
  const heading = useRef<HTMLHeadingElement>(null);
  const page = useRef<HTMLDivElement>(null);
  const isShown = people !== null && isListRead;
  // It opens at its top, wherever the page before was scrolled, and leaves the
  // next one at its top too.
  useLayoutEffect(() => {
    const pane = page.current?.closest(".note-pane");
    const toTop = () => {
      if (pane) {
        pane.scrollTop = 0;
      }
    };
    toTop();
    return toTop;
  }, []);
  // What was pressed to get here went with the page it stood on.
  useEffect(() => {
    if (isShown && document.activeElement === document.body) {
      heading.current?.focus({ preventScroll: true });
    }
  }, [isShown]);

  const readable = allVaults.filter(canRead);
  const bands: Band[] = (
    isAdmin
      ? [
          { title: "Vaults you can read", vaults: readable },
          {
            title: "Vaults you can't read",
            vaults: unreadableVaults,
            isDim: true,
          },
        ]
      : [
          { title: "Your Vaults", vaults: readable.filter(isOwn) },
          {
            title: "Shared with you",
            vaults: readable.filter((vault) => !isOwn(vault)),
          },
        ]
  ).filter(({ vaults }) => vaults.length > 0);
  return (
    <div className="access-table-page" ref={page}>
      <BackLink label="People and groups" onClick={onBack} />
      <div className="settings-sec-head">
        <div>
          <h2 className="settings-sec-title" ref={heading} tabIndex={-1}>
            Who can open what
          </h2>
          <p className="settings-sec-blurb">
            {isAdmin
              ? "Press a square to change it. Press a Vault to share it, or a name to see more."
              : "You can change the squares of your own Vaults. Press a name to see more."}
          </p>
        </div>
      </div>
      {!people ? (
        answered ? (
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
        ) : null
      ) : !isListRead ? (
        <div className="settings-notice settings-notice-err" role="alert">
          Could not read the list of Vaults.{" "}
          <button
            type="button"
            className="settings-link"
            onClick={() => void refreshVaultCollection()}
          >
            Try again
          </button>
        </div>
      ) : bands.length === 0 ? (
        <p className="settings-line-empty">
          {isAdmin
            ? "There is no Vault on this server yet."
            : "No Vault is shared with you yet."}
        </p>
      ) : (
        <Squares
          bands={bands}
          groups={groups.map((group) => groupRow(group, people))}
          people={people.map(personRow)}
          card={card}
          onOpen={onOpen}
        />
      )}
    </div>
  );
}

const squareOf = (row: Row, vault: VaultSummary) =>
  `${keyOf(row.holder)} ${vault.vault_id}`;

function Squares({
  bands,
  groups,
  people,
  card,
  onOpen,
}: {
  bands: Band[];
  groups: Row[];
  people: Row[];
  card: Card;
  onOpen: (what: Opens, id: string) => void;
}) {
  const [pressed, setPressed] = useState<{
    key: string;
    square: HTMLElement;
  } | null>(null);
  const [sharing, setSharing] = useState<string | null>(null);
  const stillHere = useStillHere();
  const wrap = useRef<HTMLDivElement>(null);

  const columns = bands.flatMap(({ vaults, isDim = false }) =>
    vaults.map((vault) => ({ vault, isDim })),
  );
  // The card is about this table, and goes with it.
  const isCardUp = useRef(false);
  const cards = useRef(0);
  const closeCard = useRef(card.close);
  useEffect(() => {
    closeCard.current = card.close;
  });
  const putAway = () => {
    if (isCardUp.current && stillHere.current) {
      isCardUp.current = false;
      closeCard.current();
    }
  };
  useEffect(
    () => () => {
      if (isCardUp.current) {
        closeCard.current();
      }
    },
    [],
  );
  const say: SetWriteNotice = (message, action) => {
    isCardUp.current = true;
    cards.current += 1;
    card.show(message, action);
  };

  // A line beside the names, while squares can go under them.
  useLayoutEffect(() => {
    const measure = () => {
      const box = wrap.current;
      box?.classList.toggle("is-wide", box.scrollWidth > box.clientWidth + 1);
    };
    measure();
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  });

  const set = (
    vault: VaultSummary,
    holder: Grantee,
    level: GrantLevel | null,
  ) =>
    level
      ? share(vault.vault_id, holder, level)
      : stopSharing(vault.vault_id, holder);

  /** Who can open it now, or nothing when that can't be told. After a read
   * that failed, the table can show what is no longer so. */
  const accessNow = async ({ vault_id: id }: VaultSummary) => {
    if (getVaultCollectionSnapshot().error !== null) {
      await refreshVaultCollection();
    }
    return getVaultCollectionSnapshot().error === null
      ? knownVaultsNow().vaults.find((vault) => vault.vault_id === id)?.access
      : undefined;
  };
  const notRead = ({ name }: VaultSummary) =>
    `Could not read who can open ${name} now, so nothing was changed. Try again in a moment.`;

  /** Take a press back, unless somebody chose something else since. */
  const undoing = (
    vault: VaultSummary,
    holder: Grantee,
    { was, level }: { was: GrantLevel | null; level: GrantLevel | null },
  ) => {
    const undo = () => {
      // The card it was pressed on. A press before it can still bring one.
      const ofThis = cards.current;
      return inTurn(async () => {
        const now = await accessNow(vault);
        if (!now) {
          say(
            notRead(vault),
            stillHere.current ? { label: "Undo", run: undo } : undefined,
          );
          return;
        }
        // Taken back by somebody already is what was asked for.
        if (![level, was].includes(ownLevel(now, holder))) {
          say(
            `This was changed again since, so nothing was undone. The table shows who can open ${vault.name} now.`,
          );
          return;
        }
        const refused = await set(vault, holder, was);
        if (refused) {
          sayRefusal(refused, (message) =>
            say(
              message,
              stillHere.current ? { label: "Undo", run: undo } : undefined,
            ),
          );
        } else if (cards.current === ofThis) {
          putAway();
        }
      });
    };
    return undo;
  };

  const pick = (
    vault: VaultSummary,
    { holder }: Row,
    level: GrantLevel | null,
  ) =>
    inTurn(async () => {
      // As it is once the presses before this one are done.
      const access = await accessNow(vault);
      if (!access) {
        say(notRead(vault));
        return;
      }
      const was = ownLevel(access, holder);
      if (level === was) {
        return;
      }
      const refusal = await set(vault, holder, level);
      if (refusal) {
        sayRefusal(refusal, say);
      } else if (stillHere.current) {
        say(whatItDid({ vaultName: vault.name, access, holder, level }), {
          label: "Undo",
          run: undoing(vault, holder, { was, level }),
        });
      }
    });

  const shared = columns.find(({ vault }) => vault.vault_id === sharing)?.vault;
  const square = (row: Row, vault: VaultSummary) => {
    const { access } = vault;
    if (!access) {
      return null;
    }
    const key = squareOf(row, vault);
    const personId = row.kind === "person" ? row.id : null;
    const own = ownLevel(access, row.holder);
    const group = personId ? throughGroup(access, personId) : undefined;
    const level = personId ? levelOf(access, personId) : own;
    const isOwner = level === "owner";
    const via =
      personId && !isOwner ? groupBehind(access, personId) : undefined;
    const words = (
      <>
        {level ? LEVEL_WORDS[level] : "·"}
        {via ? <small>via {via.name}</small> : null}
      </>
    );
    const said = `${row.name}, ${vault.name}: ${
      level ? LEVEL_WORDS[level].toLowerCase() : "no access"
    }${via ? `, through ${via.name}` : ""}`;
    const look = {
      className: "access-square",
      "data-level": level ?? "none",
      "data-via": Boolean(via),
    };
    if (isOwner || !manages(vault)) {
      return (
        <span {...look}>
          <span aria-hidden="true">{words}</span>
          <span className="visually-hidden">{said}</span>
        </span>
      );
    }
    const isOpen = pressed?.key === key;
    return (
      <>
        <button
          type="button"
          {...look}
          aria-haspopup="menu"
          aria-expanded={isOpen}
          aria-label={said}
          onClick={({ currentTarget }) =>
            setPressed(isOpen ? null : { key, square: currentTarget })
          }
        >
          {words}
        </button>
        {isOpen ? (
          <SquareMenu
            square={pressed.square}
            who={row.name}
            vaultName={vault.name}
            level={own}
            group={group}
            onPick={(picked) => {
              setPressed(null);
              pressed.square.focus();
              void pick(vault, row, picked);
            }}
            onClose={(toSquare) => {
              setPressed(null);
              if (toSquare) {
                pressed.square.focus();
              }
            }}
          />
        ) : null}
      </>
    );
  };
  const part = (title: string, rows: Row[]) =>
    rows.length === 0 ? null : (
      <tbody>
        <tr className="access-band">
          <th colSpan={columns.length + 1} scope="rowgroup">
            <span>{title}</span>
          </th>
        </tr>
        {rows.map((row) => (
          <tr key={keyOf(row.holder)}>
            <th scope="row">
              <button
                type="button"
                className="settings-link"
                onClick={() => onOpen(row.kind, row.id)}
              >
                {row.name}
              </button>
              {row.small ? <small>{row.small}</small> : null}
            </th>
            {columns.map(({ vault, isDim }) => (
              <td key={vault.vault_id} className={isDim ? "is-dim" : undefined}>
                {square(row, vault)}
              </td>
            ))}
          </tr>
        ))}
      </tbody>
    );
  return (
    <>
      <div className="access-table-wrap" ref={wrap}>
        <table className="access-table" aria-label="Who can open what">
          <thead>
            {bands.length > 1 ? (
              <tr className="access-over">
                <td />
                {bands.map(({ title, vaults, isDim }) => (
                  <th
                    key={title}
                    colSpan={vaults.length}
                    scope="colgroup"
                    className={isDim ? "is-dim" : undefined}
                  >
                    <span>{title}</span>
                  </th>
                ))}
              </tr>
            ) : null}
            <tr>
              <td />
              {columns.map(({ vault, isDim }) => (
                <th
                  key={vault.vault_id}
                  scope="col"
                  className={isDim ? "is-dim" : undefined}
                >
                  <button
                    type="button"
                    className="settings-link"
                    onClick={() => {
                      if (manages(vault)) {
                        putAway();
                        setSharing(vault.vault_id);
                      } else {
                        onOpen("vault", vault.vault_id);
                      }
                    }}
                  >
                    {vault.name}
                  </button>
                </th>
              ))}
            </tr>
          </thead>
          {part("Groups", groups)}
          {part("People", people)}
        </table>
      </div>
      {shared?.access ? (
        <ShareVault
          vault={shared}
          access={shared.access}
          onClose={() => setSharing(null)}
        />
      ) : null}
    </>
  );
}
