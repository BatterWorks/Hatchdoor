import { useCallback, useEffect, useRef, useState } from "react";

import {
  getWriteCapabilities,
  isDemoReadOnlyError,
  isVaultNotFoundError,
} from "../api/writeApi";
import { appPersonKnown } from "../lib/appPerson";
import { safeGetItem, safeSetItem } from "../lib/storage";
import type { VaultId } from "../types";

function swapWarningKey(vaultId: VaultId): string {
  return `hatchdoor_atomic_swap_warning_dismissed:${vaultId}`;
}

/**
 * Write-capability state for one Vault: whether the server accepts writes,
 * any posture warnings to surface, and the transient notice shown after a
 * write. Note-action handlers and NotePage also drive the transient notice.
 * `vaultId` is the note currently open where one is, else the primary Vault
 * (`resolvePrimaryVaultId`) — settings-page
 * visibility no longer comes from here (`write-capabilities` dropped
 * `settings_enabled` in #101); the shell derives it from Vault discovery's
 * `demo_mode` instead.
 *
 * Write mode is re-derived, not read once per Vault (#339). A backend that
 * restarts into demo mode is noticed by the collection (its revision stream
 * reconnects and discovery answers `demo_mode: true`), so:
 *
 * - `demoMode` true resolves `writeEnabled` to `false` in the same render,
 *   without waiting on a request: a demo instance never exposes a write
 *   affordance.
 * - `revision` (the collection revision) re-asks `write-capabilities` on every
 *   change, so a posture change the collection announces reaches every open
 *   tab without a reload.
 * - `recheck` re-asks on demand; the shell calls it when a write comes back
 *   `demo_read_only`, the one answer that proves the posture moved under it.
 *
 * On a demo instance the request itself also fails closed: the server wraps
 * `GET .../write-capabilities` in the same `demo_guard` every mutation route
 * carries, so it 403s with `demo_read_only`. A first read for a Vault fails
 * closed on any error. A re-read that fails for any other reason (a dropped
 * connection mid-edit) keeps the answer already held rather than tearing an
 * open editor down over a transient fault; a refusal still switches it off,
 * and so does a Vault that is gone or no longer shared with the reader.
 */
/** Said once per Vault that takes no writes; the note's "Read-only" badge
 * keeps saying it after the notice is closed. */
export const READ_ONLY_VAULT_MESSAGE =
  "This Vault is read-only here. You can read and search its notes, but not change them.";

/** One thing the reader can do about a notice, on a button inside it. */
export type WriteNoticeAction = { label: string; run: () => Promise<void> };

export type WriteNoticeState = { message: string; action?: WriteNoticeAction };

/** Show a notice. `null` is a write with nothing to report: it clears an
 * older report, and leaves a notice that still offers an action (#848). */
export type SetWriteNotice = (
  message: string | null,
  action?: WriteNoticeAction,
) => void;

const isWriteEnded = (error: unknown) =>
  isDemoReadOnlyError(error) || isVaultNotFoundError(error);

export function useWriteMode(
  vaultId: VaultId | undefined,
  {
    demoMode = false,
    revision = null,
  }: { demoMode?: boolean; revision?: number | null } = {},
) {
  const [serverWriteEnabled, setServerWriteEnabled] = useState(false);
  const [warnings, setWarnings] = useState<{
    vaultId: VaultId;
    messages: string[];
    swapShown: boolean;
  } | null>(null);
  const dismissedSwaps = useRef(new Set<VaultId>());
  // A Vault that takes no writes explains itself in its warnings, and every
  // re-read brought a dismissed explanation back, on each note opened (#844).
  // Once dismissed it stays away for that Vault until the page is reloaded:
  // the note's Read-only badge keeps the fact in view. A warning on a Vault
  // that does take writes is a risk, not a state, and keeps coming back as
  // before.
  const dismissedMessages = useRef(new Set<string>());
  const [answeredFor, setAnsweredFor] = useState<VaultId | undefined>();
  const [writeNotice, setNotice] = useState<WriteNoticeState | null>(null);
  const [recheckId, setRecheckId] = useState(0);
  // The Vault the held answer belongs to: a read for a different Vault is a
  // first read and fails closed, a read for the same one is a re-read.
  const answeredVaultRef = useRef<VaultId | undefined>(undefined);

  const recheck = useCallback(() => setRecheckId((id) => id + 1), []);
  const setWriteNotice = useCallback<SetWriteNotice>((message, action) => {
    setNotice((current) => {
      if (message !== null) {
        return { message, action };
      }
      return current?.action ? current : null;
    });
  }, []);
  const dismissWriteNotice = useCallback(() => setNotice(null), []);

  useEffect(() => {
    if (!vaultId || demoMode) {
      answeredVaultRef.current = undefined;
      setServerWriteEnabled(false);
      setWarnings(null);
      return;
    }

    let cancelled = false;
    const rereading = answeredVaultRef.current === vaultId;

    void (async () => {
      try {
        // Nothing is typed before the page knows whose text it is (#1062).
        await appPersonKnown();
        if (cancelled) {
          return;
        }
        const capabilities = await getWriteCapabilities(vaultId);
        if (!cancelled) {
          answeredVaultRef.current = vaultId;
          setServerWriteEnabled(Boolean(capabilities.enabled));
          setAnsweredFor(vaultId);
          // A Vault that takes no writes: the server's sentences for it
          // ("Vault path is not writable; browser write features are
          // disabled.", "...do not allow mutation.") name the mechanism, not
          // what the reader can do. One plain sentence stands in for them
          // (#844).
          const served = Array.isArray(capabilities.warnings)
            ? capabilities.warnings
            : [];
          const messages = (
            capabilities.enabled || served.length === 0
              ? served
              : [READ_ONLY_VAULT_MESSAGE]
          ).map((message) =>
            !capabilities.enabled &&
            dismissedMessages.current.has(`${vaultId}\n${message}`)
              ? null
              : message,
          );
          const swapIndex = capabilities.atomic_swap_warning_index;
          const hasSwapWarning =
            capabilities.atomic_compare_and_swap === false &&
            typeof swapIndex === "number" &&
            Number.isInteger(swapIndex) &&
            swapIndex >= 0 &&
            swapIndex < messages.length;
          const dismissed =
            dismissedSwaps.current.has(vaultId) ||
            safeGetItem(swapWarningKey(vaultId)) === "1";
          setWarnings({
            vaultId,
            messages: (hasSwapWarning && dismissed
              ? messages.filter((_, index) => index !== swapIndex)
              : messages
            ).filter((message): message is string => message !== null),
            swapShown: hasSwapWarning && !dismissed,
          });
        }
      } catch (error) {
        if (cancelled || (rereading && !isWriteEnded(error))) {
          return;
        }
        answeredVaultRef.current = undefined;
        setAnsweredFor(undefined);
        setServerWriteEnabled(false);
        setWarnings(null);
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [vaultId, demoMode, revision, recheckId]);

  const visibleWarnings = warnings?.vaultId === vaultId ? warnings : null;

  function dismissWarnings() {
    if (visibleWarnings?.swapShown) {
      dismissedSwaps.current.add(visibleWarnings.vaultId);
      safeSetItem(swapWarningKey(visibleWarnings.vaultId), "1");
    }
    if (visibleWarnings && !serverWriteEnabled) {
      for (const message of visibleWarnings.messages) {
        dismissedMessages.current.add(`${visibleWarnings.vaultId}\n${message}`);
      }
    }
    setWarnings(null);
  }

  return {
    writeEnabled: serverWriteEnabled && !demoMode,
    /** The server has answered for this Vault and refused writing: a
     * standing fact, where `writeEnabled` is also false while the answer is
     * still on its way. */
    writeRefused:
      !demoMode &&
      vaultId !== undefined &&
      answeredFor === vaultId &&
      !serverWriteEnabled,
    writeWarnings: visibleWarnings?.messages ?? [],
    dismissWarnings,
    writeNotice,
    setWriteNotice,
    dismissWriteNotice,
    recheck,
  };
}
