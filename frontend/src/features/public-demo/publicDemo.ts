// Whom visitors look around as while this server is a public demo, and what
// they would see (`GET` and `PUT /api/v1/security/demo`), for admins.

import { useEffect, useState } from "react";

import { apiFetch } from "../../api/api";
import type { VaultId } from "../../types";
import {
  loadOwnPage,
  send,
  type PublicTime,
  type Refusal,
} from "../signing-in";

type Listed = { vault_id: VaultId; name: string };

export type CountedVault = Listed & {
  enabled: boolean;
  /** `null` when its folder cannot be read now. */
  notes: number | null;
  /** Those of them in demoted folders. */
  demoted_notes: number | null;
};

/** Someone who can be picked, with what visitors would see of them. */
export type Candidate = {
  id: string;
  sign_in_name: string;
  admin: boolean;
  /** Whether they ever signed in. */
  joined: boolean;
  /** The Vaults they can read. */
  reads: VaultId[];
  agent_keys: number;
  /** The name of one of those. */
  an_agent_key: string | null;
  devices: number;
  /** One of those, such as "Firefox on Linux". */
  a_device: string | null;
};

export type DemoReport = {
  /** Whether this server is a demo now. */
  demo: boolean;
  agents_can_connect: boolean;
  /** The Vaults that sync both ways with Git. */
  two_way_vaults: Listed[];
  vaults: CountedVault[];
  person_id: string | null;
  /** The name in the environment, which wins over this page. */
  named_on_server: string | null;
  /** That name, or whoever was picked, is nobody here. */
  nobody_has_that_name: boolean;
  people: Candidate[];
  groups: string[];
  /** The name of the outside sign-in service. */
  service: string | null;
  /** The last time this server was a demo. */
  last_time?: PublicTime;
};

const PATH = "/api/v1/security/demo";

export async function loadDemo(): Promise<DemoReport | null> {
  try {
    const response = await apiFetch(PATH);
    return response.ok ? ((await response.json()) as DemoReport) : null;
  } catch {
    return null;
  }
}

/** The report, `null` when it could not be read and `undefined` until it is
 * known. */
export function usePublicDemo() {
  const [report, setReport] = useState<DemoReport | null>();
  const [reads, setReads] = useState(0);
  useEffect(() => {
    let gone = false;
    void loadDemo().then((answer) => {
      if (!gone) {
        setReport(answer);
      }
    });
    return () => {
      gone = true;
    };
  }, [reads]);
  return { report, readAgain: () => setReads((count) => count + 1) };
}

/** Pick somebody, or nobody with `null`. */
export async function pickDemoPerson(
  personId: string | null,
  proof?: string,
): Promise<Refusal | null> {
  const answer = await send(PATH, { person_id: personId, proof }, "PUT");
  // Refused or not, it can have taken the proof.
  await loadOwnPage();
  return answer instanceof Response ? null : answer;
}
