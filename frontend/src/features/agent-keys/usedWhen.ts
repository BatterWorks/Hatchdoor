import { lastUsed } from "../signing-in";
import type { AgentKey } from "./agentKeys";

/** "used 2 hours ago", or that it never was. */
export const usedWhen = ({ last_used_at }: AgentKey) =>
  last_used_at ? `used ${lastUsed(last_used_at)}` : "not used yet";
