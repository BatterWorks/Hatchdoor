import { ProvedDialog } from "../signing-in";
import { cancelKey, type AgentKey, type KeyOwner } from "./agentKeys";

export function CancelKey({
  agentKey,
  owner,
  onDone,
  onClose,
}: {
  agentKey: AgentKey;
  owner: KeyOwner;
  onDone: () => void;
  onClose: () => void;
}) {
  return (
    <ProvedDialog
      className="own-dialog"
      title={`Cancel ${agentKey.name}?`}
      action="Cancel the key"
      leave="Keep it"
      page={null}
      isProofAsked={false}
      run={() => cancelKey(agentKey, owner.you)}
      done={`${agentKey.name} is cancelled.`}
      onDone={onDone}
      onCancel={onClose}
    >
      <p>
        {agentKey.from_2x
          ? "Every agent you used with 2.x stops at once."
          : "The agent that uses it stops at once."}{" "}
        A cancelled key can't come back, but {owner.you ? "you" : owner.name}{" "}
        can make a new one.
      </p>
    </ProvedDialog>
  );
}
