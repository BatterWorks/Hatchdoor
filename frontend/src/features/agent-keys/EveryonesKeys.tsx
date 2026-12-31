import { useEffect, useState } from "react";
import { Link, useNavigate } from "react-router-dom";

import { shownName, usePeople, type ListedPerson } from "../people";
import { say, useOwnPage } from "../signing-in";
import type { AgentKey } from "./agentKeys";
import { CancelKey } from "./CancelKey";
import { KeyLine } from "./KeyLines";

const ownerOf = ({ id, sign_in_name: name, you }: ListedPerson) => ({
  id,
  name,
  you,
});

/** The keys of one person, as an admin sees and cancels them. */
export function KeysOf({ person }: { person: ListedPerson }) {
  const { page } = useOwnPage();
  const navigate = useNavigate();
  const [cancelling, setCancelling] = useState<AgentKey | null>(null);
  const owner = ownerOf(person);
  return (
    <>
      {person.agent_keys?.map((key) => (
        <KeyLine
          key={key.id}
          agentKey={key}
          owner={owner}
          switches={page?.agents}
          onChange={
            person.you
              ? () => void navigate(`/settings?page=you&open=key&key=${key.id}`)
              : undefined
          }
          onCancel={() => {
            say(null);
            setCancelling(key);
          }}
        />
      ))}
      {cancelling ? (
        <CancelKey
          agentKey={cancelling}
          owner={owner}
          onDone={() => setCancelling(null)}
          onClose={() => setCancelling(null)}
        />
      ) : null}
    </>
  );
}

/** Every key on this server, under the page of the two switches. */
export function EveryonesKeys() {
  const { people } = usePeople();
  // What the last change did stays until it is closed or the reader goes on.
  useEffect(() => () => say(null), []);
  const holders =
    people?.filter((person) => (person.agent_keys?.length ?? 0) > 0) ?? [];
  return (
    <section>
      <p className="settings-group-label">Everyone's keys</p>
      <p className="settings-line-empty settings-muted">
        You can cancel any key. You never see a key that someone else made.
      </p>
      {people && holders.length === 0 ? (
        <p className="settings-line-empty">Nobody has an agent key yet.</p>
      ) : null}
      {holders.map((person) => (
        <div key={person.id}>
          <p className="key-holder">
            <Link
              className="settings-link"
              to={`/settings?page=people&person=${encodeURIComponent(person.id)}`}
            >
              {shownName(person)}
            </Link>
          </p>
          <KeysOf person={person} />
        </div>
      ))}
    </section>
  );
}
