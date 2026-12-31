import { usePeople } from "../people";
import { ProvedDialog, useOwnPage, type Refusal } from "../signing-in";

/** The question before one of the server's two switches over every key turns
 * `on` or off. */
export function AgentSwitch({
  which,
  on,
  run,
  onClose,
}: {
  which: "connect" | "change_notes";
  on: boolean;
  run: (proof?: string) => Promise<Refusal | null>;
  onClose: () => void;
}) {
  const { page } = useOwnPage();
  const { people } = usePeople();
  const keys = (people ?? [])
    .flatMap((person) => person.agent_keys ?? [])
    .filter((key) => !key.ended);
  const words = wordsFor(which, on, {
    all: keys.length,
    aboveRead: keys.filter((key) => key.level !== "read").length,
  });
  return (
    <ProvedDialog
      className="own-dialog"
      title={words.title}
      action={words.action}
      isDanger={!on}
      page={page}
      run={run}
      done={words.done}
      onDone={onClose}
      onCancel={onClose}
    >
      <p>{words.what}</p>
    </ProvedDialog>
  );
}

function wordsFor(
  which: "connect" | "change_notes",
  on: boolean,
  keys: { all: number; aboveRead: number },
) {
  if (which === "change_notes") {
    return on
      ? {
          title: "Let agents change notes again?",
          action: "Let them",
          what: "Each key gets back the level its person gave it.",
          done: "Agents can change notes again, each as far as its key allows.",
        }
      : {
          title: "Stop agents changing notes?",
          action: "Let them only read",
          what: `Every key on this server only reads from now on, whatever its own level says, admin keys too. ${
            keys.aboveRead === 0
              ? ""
              : keys.aboveRead === 1
                ? "1 key can do more today. "
                : `${keys.aboveRead} keys can do more today. `
          }Turning this on again gives them back what they had.`,
          done: "Agents can only read now.",
        };
  }
  if (!on) {
    return {
      title: "Stop all agents connecting?",
      action: "Stop them",
      what: "No agent key works until you turn this on again. No key is deleted.",
      done: "No agent can connect now.",
    };
  }
  // A new server starts with this off, and then there is no "again".
  return keys.all === 0
    ? {
        title: "Let agents connect?",
        action: "Let them",
        what: "An agent then gets in with a key. Everyone makes keys for their own agents, under Your sign-in and agent keys.",
        done: "Agents can connect now, each with a key.",
      }
    : {
        title: "Let agents connect again?",
        action: "Let them",
        what: "Every key that hasn't ended works again at once.",
        done: "Agents can connect again.",
      };
}
