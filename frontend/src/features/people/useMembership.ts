import { createQueue } from "../../lib/inTurn";
import { sayRefusal } from "../../lib/nothingChanges";
import { joinNames, say, useStillHere } from "../signing-in";
import { effectsOf, knownVaultsNow, withoutMember } from "../vault-access";
import {
  isInNow,
  putInGroup,
  takeOutOfGroup,
  type ListedGroup,
  type ListedPerson,
} from "./people";
import { shownName } from "./words";

/** Every change to who is in a group and every Undo, one after the other. */
const inTurn = createQueue();

/** Put somebody in a group, or take them out. It counts at once, and the page
 * says what it did, with a way back. */
export function useMembership() {
  const stillHere = useStillHere();

  /** What to say of somebody who is taken out, as the Vaults stand now. */
  const wordsForOut = (group: ListedGroup, person: ListedPerson) => {
    const { vaults, isListRead } = knownVaultsNow();
    const isOut = `${shownName(person)} is out of ${group.name}`;
    if (!isListRead) {
      return `${isOut}. The list of Vaults could not be read, so this can't say which ones they lose.`;
    }
    const effects = effectsOf(vaults, (access) =>
      withoutMember(access, group.id, person.id),
    );
    const vaultsWhere = (part: "lose" | "drop") =>
      joinNames(
        effects
          .filter(({ moves }) => moves[part].length > 0)
          .map(({ vault }) => vault.name),
      );
    const lost = vaultsWhere("lose");
    const lowered = vaultsWhere("drop");
    return `${isOut}${lost ? ` and can no longer open ${lost}` : ""}.${
      lowered ? ` ${person.sign_in_name} can only read ${lowered} now.` : ""
    }`;
  };

  return (group: ListedGroup, person: ListedPerson) => {
    // What the reader saw when they pressed.
    const isIn = group.people.includes(person.id);
    // Here and not in its turn, or it would wipe what the one before it says.
    say(null);
    return inTurn(async () => {
      if (isInNow(group, person) === !isIn) {
        // Pressed twice, or done by somebody else.
        return;
      }
      const words = isIn
        ? wordsForOut(group, person)
        : `${shownName(person)} is in ${group.name} now.`;
      const refusal = await (isIn ? takeOutOfGroup : putInGroup)(group, person);
      if (!stillHere.current) {
        // The notice of another page. The lists there show how it is.
        return;
      }
      if (refusal) {
        sayRefusal(refusal, say);
        return;
      }
      say(words, () =>
        inTurn(() => (isIn ? putInGroup : takeOutOfGroup)(group, person)),
      );
    });
  };
}
