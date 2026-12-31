import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import {
  browsableVault,
  conflictVault,
  healthyVault,
  indexingVault,
  readOnlyVault,
  staleVault,
  syncFailedVault,
  syncStoppedVault,
  unavailableVault,
} from "../test/fixtures/vaults";
import type { VaultSummary } from "../types";
import { VaultAggregateSlot, VaultSlot } from "./vaultSlot";
import {
  deriveVaultAggregate,
  deriveVaultSlot,
  describeScopeSlot,
} from "./vaultSlotLogic";

afterEach(cleanup);

describe("deriveVaultSlot", () => {
  it("shows the note count for a healthy Vault", () => {
    expect(deriveVaultSlot(healthyVault("Alpha"), 126)).toEqual({
      kind: "count",
      count: 126,
    });
  });

  it("shows the note count for a read-only Vault — the slot carries conditions, never configuration", () => {
    expect(deriveVaultSlot(readOnlyVault("Alpha"), 12)).toEqual({
      kind: "count",
      count: 12,
    });
  });

  it("shows the note count, not a placeholder, for a browsable Vault still building search", () => {
    expect(deriveVaultSlot(browsableVault("Alpha"), 126)).toEqual({
      kind: "count-pending-search",
      count: 126,
      sentence: "Browsing is ready. Search for this Vault is still building.",
    });
  });

  it("reports an unknown count as unknown, never as 0 (#333)", () => {
    expect(deriveVaultSlot(healthyVault("Alpha"), undefined)).toEqual({
      kind: "count",
      count: null,
    });
    expect(deriveVaultSlot(browsableVault("Alpha"), undefined)).toMatchObject({
      kind: "count-pending-search",
      count: null,
    });
  });

  it("reports a failed embedding pass instead of claiming search is still building", () => {
    const vault = browsableVault("Alpha");
    expect(
      deriveVaultSlot(
        {
          ...vault,
          search_error: {
            code: "vault_index_failed",
            message: "Embedding ran out of memory.",
            retryable: true,
          },
        },
        126,
      ),
    ).toEqual({
      kind: "condition",
      word: "search failed",
      tier: "warn",
      sentence: "Embedding ran out of memory.",
    });
  });

  it("counts a browsable Vault as participating — it has published Notes to read", () => {
    const vault = browsableVault("Alpha");
    expect(deriveVaultAggregate([vault], { [vault.vault_id]: 126 })).toEqual({
      kind: "count",
      count: 1,
    });
  });

  it("announces a browsable Vault's count and its pending search", () => {
    const vault = browsableVault("Alpha");
    expect(
      describeScopeSlot(vault.vault_id, [vault], { [vault.vault_id]: 126 }),
    ).toBe("126 notes, search still building");
  });

  it("counts a waiting Vault as participating and announces it as waiting", () => {
    const vault: VaultSummary = {
      ...browsableVault("Alpha"),
      index_turn: "waiting",
    };
    expect(deriveVaultAggregate([vault], { [vault.vault_id]: 126 })).toEqual({
      kind: "count",
      count: 1,
    });
    expect(
      describeScopeSlot(vault.vault_id, [vault], { [vault.vault_id]: 126 }),
    ).toBe("waiting");
  });

  it("shows indexing for a Vault mid-index", () => {
    expect(deriveVaultSlot(indexingVault("Alpha"), 40)).toEqual({
      kind: "indexing",
    });
  });

  it("shows indexing, not unavailable, for a Vault that has never published a snapshot", () => {
    // activation stays "active" the moment a Vault's directory stats fine,
    // regardless of whether it has indexed yet — only a genuinely dead
    // runtime turns activation "unavailable" too (src/vault_runtime.rs's
    // activation_snapshot). This is the signal #116 says the client already
    // has to tell "first index" apart from "lost it".
    const neverIndexed: VaultSummary = {
      ...healthyVault("Alpha"),
      search: "unavailable",
    };
    expect(deriveVaultSlot(neverIndexed, undefined)).toEqual({
      kind: "indexing",
    });
  });

  it("shows waiting wherever it would show indexing while the Vault's turn is queued (ADR-35)", () => {
    const waiting = (vault: VaultSummary): VaultSummary => ({
      ...vault,
      index_turn: "waiting",
    });
    expect(deriveVaultSlot(waiting(indexingVault("Alpha")), 40)).toMatchObject({
      kind: "waiting",
    });
    expect(deriveVaultSlot(waiting(browsableVault("Alpha")), 40)).toMatchObject(
      {
        kind: "waiting",
        sentence:
          "Browsing is ready. Search for this Vault waits its turn to index behind another Vault.",
      },
    );
    // Stale only because a paused rebuild has not finished: no error rides
    // along, and search still answers from the previous index.
    expect(
      deriveVaultSlot(waiting(healthyVault("Alpha", { search: "stale" })), 40),
    ).toMatchObject({ kind: "waiting" });
  });

  it("keeps the count for a ready Vault and the condition for a failed one while their turn is queued", () => {
    expect(
      deriveVaultSlot({ ...healthyVault("Alpha"), index_turn: "waiting" }, 12),
    ).toEqual({ kind: "count", count: 12 });
    expect(
      deriveVaultSlot({ ...staleVault("Alpha"), index_turn: "waiting" }, 12),
    ).toMatchObject({ kind: "condition", word: "stale" });
  });

  it("shows indexing, not waiting, while the Vault's own turn runs", () => {
    expect(
      deriveVaultSlot({ ...indexingVault("Alpha"), index_turn: "running" }, 4),
    ).toEqual({ kind: "indexing" });
  });

  it("keeps the count while a searchable Vault's own reindex runs (#483)", () => {
    const reindexing = healthyVault("Alpha", {
      search: "stale",
      index_turn: "running",
    });
    expect(deriveVaultSlot(reindexing, 40)).toEqual({
      kind: "count",
      count: 40,
    });
    expect(
      deriveVaultAggregate([reindexing], { [reindexing.vault_id]: 40 }),
    ).toEqual({
      kind: "count",
      count: 1,
    });
  });

  it("keeps the stale condition for a failed build while its retry runs", () => {
    expect(
      deriveVaultSlot({ ...staleVault("Alpha"), index_turn: "running" }, 40),
    ).toMatchObject({ kind: "condition", word: "stale" });
  });

  it("shows stale in warn tier when indexing has failed", () => {
    const result = deriveVaultSlot(staleVault("Alpha"), 40);
    expect(result).toMatchObject({
      kind: "condition",
      word: "stale",
      tier: "warn",
    });
    if (result.kind === "condition") {
      expect(result.sentence).toBe(
        "The last index build for this Vault failed.",
      );
    }
  });

  it("shows sync failed in warn tier for a retryable Git failure", () => {
    const result = deriveVaultSlot(syncFailedVault("Alpha"), 40);
    expect(result).toMatchObject({
      kind: "condition",
      word: "sync failed",
      tier: "warn",
    });
  });

  it("shows sync stopped in error tier for managed_git_dirty_working_copy", () => {
    const result = deriveVaultSlot(syncStoppedVault("Alpha"), 40);
    expect(result).toMatchObject({
      kind: "condition",
      word: "sync stopped",
      tier: "error",
    });
  });

  it("shows conflict in error tier for managed_git_conflict", () => {
    const result = deriveVaultSlot(conflictVault("Alpha"), 40);
    expect(result).toMatchObject({
      kind: "condition",
      word: "conflict",
      tier: "error",
    });
  });

  it("shows sync failed in warn tier for a Git failure code it does not single out", () => {
    const vault: VaultSummary = healthyVault("Alpha", {
      git: "unavailable",
      git_error: {
        code: "managed_git_push_rejected",
        message: "managed checkout push was rejected by the remote: protected",
        retryable: false,
      },
    });
    expect(deriveVaultSlot(vault, 40)).toMatchObject({
      kind: "condition",
      word: "sync failed",
      tier: "warn",
    });
  });

  it("shows unavailable in error tier when the runtime is genuinely down", () => {
    const result = deriveVaultSlot(unavailableVault("Alpha"), undefined);
    expect(result).toMatchObject({
      kind: "condition",
      word: "unavailable",
      tier: "error",
    });
  });

  describe("a Vault whose folder is not there (#845)", () => {
    const missing = (overrides: Partial<VaultSummary>): VaultSummary => ({
      ...unavailableVault("Alpha"),
      activation_error: {
        code: "vault_path_unavailable",
        message:
          "Vault path '/srv/notes' is unavailable: No such file or directory (os error 2)",
        retryable: true,
      },
      ...overrides,
    });
    const gitSource = {
      branch: "main",
      mode: "two_way" as const,
      poll_interval_secs: 300,
    };

    it("names the folder and what to check", () => {
      const vault = missing({ source: { type: "local", path: "/srv/notes" } });
      expect(deriveVaultSlot(vault, undefined)).toMatchObject({
        word: "unavailable",
        sentence:
          "Hatchdoor can't find this Vault's folder: /srv/notes. Check that it still exists and that the server can reach it, then press Try again.",
      });
    });

    it("names the subfolder an existing Git checkout keeps its notes in", () => {
      const vault = missing({
        source: {
          ...gitSource,
          type: "existing_git",
          repository_path: "/srv/repo/",
          vault_subdirectory: "notes",
        },
      });
      expect(deriveVaultSlot(vault, undefined)).toMatchObject({
        sentence: expect.stringContaining(
          "can't find this Vault's folder: /srv/repo/notes. Check",
        ),
      });
    });

    it("sends an owner who is not told the folder to an admin (#1041)", () => {
      const vault = missing({ source: { type: "local" } });
      expect(deriveVaultSlot(vault, undefined)).toMatchObject({
        sentence:
          "Hatchdoor can't find this Vault's folder. Ask an admin to check that it still exists, then press Try again.",
      });
    });

    it("says a Vault on its way into a home folder is being downloaded (#1041)", () => {
      const vault = missing({
        source: {
          ...gitSource,
          type: "existing_git",
          repository_url: "https://git.example/notes.git",
        },
        downloaded: true,
        git: "pending",
      });
      expect(deriveVaultSlot(vault, undefined)).toMatchObject({
        sentence:
          "This Vault's notes are being downloaded from Git for the first time.",
      });
    });

    it("says a Git Vault that was never cloned is not downloaded yet", () => {
      const vault = missing({
        source: {
          ...gitSource,
          type: "managed_git",
          repository_url: "https://git.example/notes.git",
        },
        git: "unavailable",
        git_error: {
          code: "managed_git_remote_unreachable",
          message: "remote unreachable",
          retryable: true,
        },
      });
      expect(deriveVaultSlot(vault, undefined)).toMatchObject({
        word: "unavailable",
        sentence:
          "This Vault's notes haven't been downloaded from Git yet. Check its Git address and sign-in, then press Try again.",
      });
    });

    const managed = (
      overrides: Partial<VaultSummary>,
      subdirectory?: string,
    ): VaultSummary =>
      missing({
        source: {
          ...gitSource,
          type: "managed_git",
          repository_url: "https://git.example/notes.git",
          vault_subdirectory: subdirectory,
        },
        ...overrides,
      });
    const NOT_IN_REPOSITORY =
      "This Vault's folder is not in the downloaded Git repository. Check the subfolder in this Vault's settings.";

    it("says a Git Vault's first download is running, with nothing to check or press (#867)", () => {
      const vault = managed({ git: "pending" });
      expect(deriveVaultSlot(vault, undefined)).toMatchObject({
        sentence:
          "This Vault's notes are being downloaded from Git for the first time.",
      });
    });

    it("says the subfolder is not there when a pull removed it (#867)", () => {
      const vault = managed({ git: "ready" }, "notes");
      expect(deriveVaultSlot(vault, undefined)).toMatchObject({
        sentence: NOT_IN_REPOSITORY,
      });
    });

    it("says the same when the first download was refused for it (#867)", () => {
      const refused = {
        git: "unavailable" as const,
        git_error: {
          code: "managed_git_validation_failed",
          message: "managed checkout failed validation",
          retryable: false,
        },
      };
      expect(
        deriveVaultSlot(managed(refused, "notes"), undefined),
      ).toMatchObject({ sentence: NOT_IN_REPOSITORY });
      // Without a subfolder there is none to check.
      expect(deriveVaultSlot(managed(refused), undefined)).toMatchObject({
        sentence: expect.stringContaining("haven't been downloaded"),
      });
    });

    it("does not call a folder it cannot open never downloaded (#968)", () => {
      const message = "Vault directory is not readable: Permission denied";
      for (const git of ["pending", "unavailable"] as const) {
        const vault = {
          ...managed({ git }, "notes"),
          activation_error: {
            code: "vault_path_unreadable",
            message,
            retryable: true,
          },
        };
        expect(deriveVaultSlot(vault, undefined)).toMatchObject({
          sentence: message,
        });
      }
    });

    describe("with its repository downloaded and its subfolder gone (#968)", () => {
      const gone = (overrides: Partial<VaultSummary>) => {
        const vault = managed(overrides, "notes");
        return {
          ...vault,
          activation_error: {
            ...vault.activation_error!,
            detail: { kind: "not_in_checkout" as const },
          },
        };
      };

      it.each([
        "managed_git_remote_unreachable",
        "managed_git_authentication_failed",
        "managed_git_branch_not_found",
        "managed_git_checkout_busy",
        "managed_git_validation_failed",
      ])("says so whatever stopped the last sync: %s", (code) => {
        const git_error = { code, message: "sync failed", retryable: true };
        expect(
          deriveVaultSlot(gone({ git: "unavailable", git_error }), undefined),
        ).toMatchObject({ word: "unavailable", sentence: NOT_IN_REPOSITORY });
      });

      it("does not call the next sync a first download", () => {
        expect(
          deriveVaultSlot(gone({ git: "pending" }), undefined),
        ).toMatchObject({ sentence: NOT_IN_REPOSITORY });
      });

      it("still says a Vault with a subfolder was never downloaded when it was not", () => {
        for (const code of [
          "managed_git_remote_unreachable",
          "managed_git_authentication_failed",
        ]) {
          const git_error = { code, message: "sync failed", retryable: true };
          expect(
            deriveVaultSlot(
              managed({ git: "unavailable", git_error }, "notes"),
              undefined,
            ),
          ).toMatchObject({
            sentence: expect.stringContaining("haven't been downloaded"),
          });
        }
      });
    });

    it("keeps the server's message for a downloaded Git Vault with no subfolder", () => {
      const vault = managed({ git: "ready" });
      expect(deriveVaultSlot(vault, undefined)).toMatchObject({
        sentence: vault.activation_error?.message,
      });
    });

    it("keeps the server's message for a path holding a null byte", () => {
      const message = "Vault path '/srv/no\\0tes' contains a null byte";
      const vault = missing({
        source: { type: "local", path: "/srv/notes" },
        activation_error: {
          code: "vault_path_unavailable",
          message,
          retryable: false,
        },
      });
      expect(deriveVaultSlot(vault, undefined)).toMatchObject({
        sentence: message,
      });
    });

    it("keeps the server's message for a code with no wording here", () => {
      const message = "Vault path '/srv/notes' is not a directory";
      const vault = missing({
        source: { type: "local", path: "/srv/notes" },
        activation_error: {
          code: "vault_path_not_directory",
          message,
          retryable: false,
        },
      });
      expect(deriveVaultSlot(vault, undefined)).toMatchObject({
        sentence: message,
      });
    });

    it("names no folder to a demo's reader", () => {
      const vault = missing({ source: { type: "local", path: "/srv/notes" } });
      expect(deriveVaultSlot(vault, undefined, true)).toMatchObject({
        sentence: "This Vault should be answering and is not.",
      });
    });
  });

  it("ranks unavailable above every other condition", () => {
    const vault: VaultSummary = {
      ...conflictVault("Alpha"),
      activation: "unavailable",
    };
    expect(deriveVaultSlot(vault, undefined)).toMatchObject({
      word: "unavailable",
    });
  });

  it("ranks a Git condition above a stale search condition", () => {
    const vault: VaultSummary = {
      ...conflictVault("Alpha"),
      search: "stale",
    };
    expect(deriveVaultSlot(vault, undefined)).toMatchObject({
      word: "conflict",
    });
  });

  it("clamps every condition to the amber tier in demo mode (#152)", () => {
    for (const vault of [
      unavailableVault("Alpha"),
      conflictVault("Beta"),
      syncStoppedVault("Gamma"),
    ]) {
      expect(deriveVaultSlot(vault, undefined, true)).toMatchObject({
        tier: "warn",
      });
    }
    // Already amber outside demo mode — stays amber, unaffected.
    expect(deriveVaultSlot(staleVault("Delta"), undefined, true)).toMatchObject(
      { tier: "warn" },
    );
  });

  it("shows the instruction-free fallback sentence, not the Vault's own runtime message, in demo mode (#152)", () => {
    const vault: VaultSummary = {
      ...unavailableVault("Alpha"),
      activation_error: {
        code: "vault_unavailable",
        message: "Run `hatchdoor vault repair` on the operator console.",
        retryable: true,
      },
    };
    const result = deriveVaultSlot(vault, undefined, true);
    expect(result).toMatchObject({
      tier: "warn",
      sentence: "This Vault should be answering and is not.",
    });
  });
});

describe("VaultSlot", () => {
  it("renders the count as plain, muted mono text", () => {
    render(<VaultSlot vault={healthyVault("Alpha")} noteCount={126} />);

    const count = screen.getByText("126");
    expect(count).toHaveClass("side-count");
  });

  it("renders an unknown count as a labelled dash, never 0 (#333)", () => {
    render(<VaultSlot vault={healthyVault("Alpha")} noteCount={undefined} />);

    const slot = screen.getByLabelText("Note count not known");
    expect(slot).toHaveTextContent("–");
    expect(slot).toHaveClass("side-count");
    expect(screen.queryByText("0")).not.toBeInTheDocument();
  });

  it("renders a browsable Vault's unknown count as a dash, not 0 (#333)", () => {
    render(<VaultSlot vault={browsableVault("Alpha")} noteCount={undefined} />);

    expect(
      screen.getByRole("status", { name: /^Note count not known\./ }),
    ).toHaveTextContent("–");
    expect(screen.queryByText("0")).not.toBeInTheDocument();
  });

  it("renders a shimmering placeholder while indexing, with no word", () => {
    render(<VaultSlot vault={indexingVault("Alpha")} noteCount={undefined} />);

    expect(
      screen.getByRole("status", { name: "Indexing" }),
    ).toBeInTheDocument();
  });

  it("renders waiting as a still word with no tier and no sweep, its sentence in the accessible name", () => {
    render(
      <VaultSlot
        vault={{ ...browsableVault("Alpha"), index_turn: "waiting" }}
        noteCount={12}
      />,
    );

    const slot = screen.getByRole("status", {
      name: "Browsing is ready. Search for this Vault waits its turn to index behind another Vault.",
    });
    expect(slot).toHaveTextContent("waiting");
    expect(slot).toHaveClass("vault-slot-waiting");
    expect(slot).not.toHaveClass("vault-tier-warn");
    expect(slot.querySelector(".slot-shimmer-reading")).toBeNull();
  });

  it("distinguishes the red tier by form (a class), not colour alone", () => {
    render(<VaultSlot vault={conflictVault("Alpha")} noteCount={undefined} />);

    const slot = screen.getByText("conflict");
    expect(slot).toHaveClass("vault-slot-condition");
    expect(slot).toHaveClass("vault-tier-error");
  });

  it("keeps the amber tier plain, without the red tier's form class", () => {
    render(<VaultSlot vault={staleVault("Alpha")} noteCount={undefined} />);

    const slot = screen.getByText("stale");
    expect(slot).toHaveClass("vault-tier-warn");
    expect(slot).not.toHaveClass("vault-tier-error");
  });

  it("carries the plain-language sentence in hover text and accessible name, while the word on screen stays terse", () => {
    render(
      <VaultSlot vault={syncStoppedVault("Alpha")} noteCount={undefined} />,
    );

    const slot = screen.getByText("sync stopped");
    expect(slot).toHaveAttribute(
      "title",
      "managed checkout has unsupported local work: scripts/build.sh",
    );
    expect(slot).toHaveAttribute(
      "aria-label",
      "managed checkout has unsupported local work: scripts/build.sh",
    );
  });

  it("renders a red-tier condition in the amber tier in demo mode, never bordered-ground red (#152)", () => {
    render(
      <VaultSlot
        vault={conflictVault("Alpha")}
        noteCount={undefined}
        demoMode
      />,
    );

    const slot = screen.getByText("conflict");
    expect(slot).toHaveClass("vault-tier-warn");
    expect(slot).not.toHaveClass("vault-tier-error");
  });
});

describe("deriveVaultAggregate", () => {
  const alpha = healthyVault("Alpha");
  const beta = healthyVault("Beta");
  const gamma = healthyVault("Gamma");

  it("is the plain Vault count when every Vault is healthy", () => {
    expect(deriveVaultAggregate([alpha, beta, gamma], {})).toEqual({
      kind: "count",
      count: 3,
    });
  });

  it("still counts an indexing Vault as participating — moving is not stuck", () => {
    const indexing = indexingVault("Beta");
    expect(deriveVaultAggregate([alpha, indexing, gamma], {})).toEqual({
      kind: "count",
      count: 3,
    });
  });

  it("shows the shortfall in warn tier when only amber conditions are present", () => {
    const stale = staleVault("Beta");
    expect(deriveVaultAggregate([alpha, stale, gamma], {})).toEqual({
      kind: "shortfall",
      participating: 2,
      total: 3,
      tier: "warn",
    });
  });

  it("shows the shortfall in error tier when any red condition is present, even alongside amber", () => {
    const stale = staleVault("Beta");
    const unavailable = unavailableVault("Gamma");
    expect(deriveVaultAggregate([alpha, stale, unavailable], {})).toEqual({
      kind: "shortfall",
      participating: 1,
      total: 3,
      tier: "error",
    });
  });

  it("never reports the error tier in demo mode, even with an unavailable Vault present (#152)", () => {
    const unavailable = unavailableVault("Gamma");
    expect(deriveVaultAggregate([alpha, unavailable], {}, true)).toEqual({
      kind: "shortfall",
      participating: 1,
      total: 2,
      tier: "warn",
    });
  });
});

describe("describeScopeSlot", () => {
  const alpha = healthyVault("Alpha");
  const beta = healthyVault("Beta");

  it("names the plain Vault count at all scope", () => {
    expect(describeScopeSlot("all", [alpha, beta], {})).toBe("2 Vaults");
  });

  it("uses the singular for exactly one Vault", () => {
    expect(describeScopeSlot("all", [alpha], {})).toBe("1 Vault");
  });

  it("names the shortfall in the slot's own words at all scope", () => {
    const unavailable = unavailableVault("Beta");
    expect(describeScopeSlot("all", [alpha, unavailable], {})).toBe(
      "1 of 2 answering",
    );
  });

  it("names a healthy Vault's note count when narrowed", () => {
    expect(
      describeScopeSlot(alpha.vault_id, [alpha, beta], {
        [alpha.vault_id]: 42,
      }),
    ).toBe("42 notes");
  });

  it("uses the singular for exactly one note", () => {
    expect(
      describeScopeSlot(alpha.vault_id, [alpha], { [alpha.vault_id]: 1 }),
    ).toBe("1 note");
  });

  it("names a condition word when narrowed to a Vault in trouble", () => {
    const stale = staleVault("Alpha");
    expect(describeScopeSlot(stale.vault_id, [stale], {})).toBe("stale");
  });

  it("announces nothing, not 0 notes, while the narrowed Vault's count is unknown (#333)", () => {
    expect(describeScopeSlot(alpha.vault_id, [alpha], {})).toBeNull();
  });

  it("is unknown while the narrowed Vault is still indexing", () => {
    const indexing = indexingVault("Alpha");
    expect(describeScopeSlot(indexing.vault_id, [indexing], {})).toBeNull();
  });
});

describe("VaultAggregateSlot", () => {
  it("renders the plain count when nothing is wrong", () => {
    render(
      <VaultAggregateSlot
        vaults={[healthyVault("Alpha"), healthyVault("Beta")]}
        counts={{}}
      />,
    );

    expect(screen.getByText("2")).toHaveClass("side-count");
  });

  it("renders the shortfall reading with the tier's form class", () => {
    render(
      <VaultAggregateSlot
        vaults={[healthyVault("Alpha"), unavailableVault("Beta")]}
        counts={{}}
      />,
    );

    const shortfall = document.querySelector(".vault-slot-shortfall")!;
    expect(shortfall).toHaveTextContent("1 of 2 answering");
    expect(shortfall).toHaveClass("vault-slot-shortfall");
    expect(shortfall).toHaveClass("vault-tier-error");
  });

  it("clamps the shortfall reading to amber in demo mode (#152)", () => {
    render(
      <VaultAggregateSlot
        vaults={[healthyVault("Alpha"), unavailableVault("Beta")]}
        counts={{}}
        demoMode
      />,
    );

    const shortfall = document.querySelector(".vault-slot-shortfall")!;
    expect(shortfall).toHaveTextContent("1 of 2 answering");
    expect(shortfall).toHaveClass("vault-tier-warn");
    expect(shortfall).not.toHaveClass("vault-tier-error");
  });
});
