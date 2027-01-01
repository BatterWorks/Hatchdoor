import { useState, type ReactNode } from "react";
import { Link } from "react-router-dom";

import { useIsMobile } from "../../hooks/useIsMobile";
import { useIsNarrow } from "../../hooks/useIsNarrow";
import { sayRefusal } from "../../lib/nothingChanges";
import { OpenLine, SettingsLine } from "../settings";
import { capital, lastUsed, onDay, say } from "../signing-in";
import {
  cancelKey,
  endsIn,
  isHeld,
  KEY_LEVELS,
  madeOn,
  tokenFrom2x,
  type AgentKey,
  type AgentSwitches,
  type KeyOwner,
} from "./agentKeys";
import { usedWhen } from "./usedWhen";
import { useNamesOf } from "./useKeyVaults";

const AGENT_ACCESS = "/settings?page=agents";

export const Pill = ({ children }: { children: ReactNode }) => (
  <span className="vault-slot-condition vault-tier-warn">{children}</span>
);

const Held = () => <Pill>only reads for now</Pill>;

/** Take a key that has ended off the list. */
export function Clear({
  agentKey,
  you,
  className = "settings-mini",
  onDone,
}: {
  agentKey: AgentKey;
  you: boolean;
  className?: string;
  onDone?: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const clear = async () => {
    say(null);
    setBusy(true);
    const refusal = await cancelKey(agentKey, you);
    setBusy(false);
    if (refusal) {
      sayRefusal(refusal, say);
    } else {
      onDone?.();
    }
  };
  return (
    <button
      type="button"
      className={className}
      aria-label={`Clear ${agentKey.name}`}
      disabled={busy}
      onClick={() => void clear()}
    >
      Clear
    </button>
  );
}

/** Why a reader's keys can do less than they gave them, or nothing at all. */
export function KeyNotice({
  keys,
  switches,
  isAdmin,
}: {
  keys: AgentKey[];
  switches: AgentSwitches;
  isAdmin: boolean;
}) {
  if (!switches.connect) {
    return (
      <div className="settings-notice settings-notice-warn">
        Agents can't connect to this server right now, so none of these keys
        works.{" "}
        {isAdmin ? (
          <>
            You can switch it back on under{" "}
            <Link className="settings-link" to={AGENT_ACCESS}>
              Agent access
            </Link>
            .
          </>
        ) : (
          "An admin switched it off. The keys work again once it is back on."
        )}
      </div>
    );
  }
  return keys.some((key) => isHeld(key, switches)) ? (
    <div className="settings-notice settings-notice-warn">
      Agents may only read on this server right now. The keys marked below can
      do less than you gave them.{" "}
      {isAdmin ? (
        <>
          You can change that under{" "}
          <Link className="settings-link" to={AGENT_ACCESS}>
            Agent access
          </Link>
          .
        </>
      ) : (
        "An admin decides this."
      )}
    </div>
  ) : null;
}

/** That the agents of 2.x all need a key of their own by some day. */
export function SharedTokenNotice({
  keys,
  isAdmin,
}: {
  keys: AgentKey[];
  isAdmin: boolean;
}) {
  const token = tokenFrom2x(keys);
  return token ? (
    <div className="settings-notice settings-notice-warn">
      Every agent you used with 2.x still shares one token. It stops on{" "}
      <b>{onDay(token.ends_at ?? "")}</b> and can't be extended. Make a key for
      each agent before then.
      {isAdmin
        ? " The token lines in the server's settings file can go."
        : null}
    </div>
  ) : null;
}

const From2x = () => <span className="settings-tag">from 2.x</span>;

/** What the table needs at most, in rem, once its marks wrap: a key that is held
 * and ends soon, beside one last used in September (#1095). */
const TABLE_WIDTH = 31;

/** The reader's own keys: a table, and on a phone or in a narrow column a line
 * for each. */
export function OwnKeys({
  keys,
  switches,
  onOpen,
}: {
  keys: AgentKey[];
  switches: AgentSwitches;
  /** To its own page. */
  onOpen: (key: AgentKey) => void;
}) {
  const onPhone = useIsMobile(640);
  const [column, isNarrow] = useIsNarrow(TABLE_WIDTH);
  const namesOf = useNamesOf();
  if (keys.length === 0) {
    return (
      <p className="settings-line-empty">
        No keys yet. A key lets one agent, such as Claude Code, work in your
        Vaults as you. Make one for each agent, so you can stop one without
        touching the others.
      </p>
    );
  }
  if (onPhone || isNarrow) {
    return (
      <div ref={column}>
        {keys.map((key) => {
          const soon = endsIn(key);
          return (
            <OpenLine
              key={key.id}
              title={key.name}
              summary={
                key.ended
                  ? `Ended on ${onDay(key.ends_at ?? "")}`
                  : `${KEY_LEVELS[key.level]} · ${usedWhen(key)}`
              }
              mark={
                soon ? (
                  <Pill>ends in {soon}</Pill>
                ) : isHeld(key, switches) ? (
                  <Held />
                ) : null
              }
              onOpen={() => onOpen(key)}
            />
          );
        })}
      </div>
    );
  }
  return (
    <div ref={column}>
      <table className="key-table">
        <thead>
          <tr>
            <th scope="col">Key</th>
            <th scope="col">What it may do</th>
            <th scope="col">Vaults</th>
            <th scope="col">Last used</th>
            <th scope="col">Until</th>
          </tr>
        </thead>
        <tbody>
          {keys.map((key) => {
            const soon = endsIn(key);
            return (
              <tr key={key.id} data-ended={key.ended}>
                <th scope="row">
                  {key.ended ? (
                    key.name
                  ) : (
                    <button
                      type="button"
                      className="settings-link"
                      onClick={() => onOpen(key)}
                    >
                      {key.name}
                    </button>
                  )}
                  {key.from_2x ? (
                    <>
                      {" "}
                      <From2x />
                    </>
                  ) : null}
                  <small>{madeOn(key)}</small>
                </th>
                <td>
                  {KEY_LEVELS[key.level]}
                  {isHeld(key, switches) ? (
                    <>
                      <br />
                      <Held />
                    </>
                  ) : null}
                </td>
                <td>
                  {key.vaults === "every"
                    ? "All you can reach"
                    : (namesOf(key.vaults) ?? "None you can reach now")}
                </td>
                <td>
                  {key.last_used_at
                    ? capital(lastUsed(key.last_used_at))
                    : "Not yet"}
                </td>
                <td>
                  {key.ended ? (
                    <>
                      Ended {onDay(key.ends_at ?? "")}{" "}
                      <Clear agentKey={key} you />
                    </>
                  ) : soon ? (
                    <Pill>ends in {soon}</Pill>
                  ) : key.ends_at ? (
                    onDay(key.ends_at)
                  ) : (
                    "No end date"
                  )}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

/** One key in an admin's lists. */
export function KeyLine({
  agentKey: key,
  owner,
  switches,
  onChange,
  onCancel,
}: {
  agentKey: AgentKey;
  owner: KeyOwner;
  switches: AgentSwitches | undefined;
  /** For the reader's own: only its person changes a key. */
  onChange?: () => void;
  onCancel: () => void;
}) {
  const namesOf = useNamesOf();
  const who = owner.you ? "you" : owner.name;
  const names = namesOf(key.vaults);
  if (key.ended) {
    return (
      <SettingsLine
        title={<span className="key-ended">{key.name}</span>}
        control={<Clear agentKey={key} you={owner.you} />}
      >
        Ended on {onDay(key.ends_at ?? "")}. The agent that used it no longer
        gets in.
      </SettingsLine>
    );
  }
  const soon = endsIn(key);
  return (
    <SettingsLine
      title={
        key.level === "admin" ? (
          <>
            {key.name} <span className="settings-tag">admin key</span>
          </>
        ) : key.from_2x ? (
          <>
            {key.name} <From2x />
          </>
        ) : (
          key.name
        )
      }
      control={
        <span className="key-actions">
          {onChange ? (
            <button
              type="button"
              className="settings-mini"
              aria-label={`Change ${key.name}`}
              onClick={onChange}
            >
              Change
            </button>
          ) : null}
          <button
            type="button"
            className="settings-mini"
            aria-label={`Cancel ${key.name}`}
            onClick={onCancel}
          >
            Cancel
          </button>
        </span>
      }
    >
      {switches && isHeld(key, switches) ? (
        <>
          <Held />{" "}
        </>
      ) : null}
      {KEY_LEVELS[key.level]} ·{" "}
      {key.vaults === "every"
        ? `Every Vault ${who} can reach`
        : names
          ? `Only ${names}`
          : `No Vault ${who} can reach now`}
      <br />
      {capital(usedWhen(key))} · {madeOn(key)} ·{" "}
      {soon ? (
        <Pill>ends in {soon}</Pill>
      ) : key.ends_at ? (
        `ends on ${onDay(key.ends_at)}`
      ) : (
        "no end date"
      )}
    </SettingsLine>
  );
}
