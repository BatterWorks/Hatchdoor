import type { AccessPerson } from "../../types";
import { ListOf } from "../signing-in";
import type { Effect } from "./effects";

const Names = ({ people }: { people: AccessPerson[] }) => (
  <ListOf names={people.map((person) => person.sign_in_name)} />
);

/** "House papers: tomas and lotte lose it; wim drops to Read". */
export function EffectList({ effects }: { effects: Effect[] }) {
  return (
    <ul className="vault-access-effects">
      {effects.map(({ vault, moves: { lose, drop } }) => (
        <li key={vault.vault_id}>
          <b>{vault.name}</b>:{" "}
          {lose.length > 0 ? (
            <>
              <Names people={lose} /> {lose.length > 1 ? "lose" : "loses"} it
            </>
          ) : null}
          {lose.length > 0 && drop.length > 0 ? "; " : null}
          {drop.length > 0 ? (
            <>
              <Names people={drop} /> {drop.length > 1 ? "drop" : "drops"} to
              Read
            </>
          ) : null}
        </li>
      ))}
    </ul>
  );
}
