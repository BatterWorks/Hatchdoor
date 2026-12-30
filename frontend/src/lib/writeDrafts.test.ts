import { afterEach, describe, expect, it, vi } from "vitest";

import {
  forgetSignedInPerson,
  noteSignedInPerson,
  resetAppPerson,
  takeAppPerson,
} from "./appPerson";
import {
  claimDrafts,
  clearCreateDraft,
  clearNoteDraft,
  collectLegacyHeldDrafts,
  createDraftKey,
  discardHeldDraft,
  listHeldDrafts,
  dropMovedCopy,
  guardDraft,
  holdNoteDraft,
  loadCreateDraft,
  loadNoteDraft,
  newDraftWriter,
  noteDraftKey,
  onDraftHeld,
  pruneNoteDrafts,
  saveCreateDraft,
  saveNoteDraft,
  type DraftWriter,
} from "./writeDrafts";

afterEach(() => {
  window.localStorage.clear();
});

describe("writeDrafts", () => {
  it("persists and clears existing-note drafts by vault and path", () => {
    const key = noteDraftKey("vault-1", "Notes/Home");
    expect(key).toBe("hatchdoor:draft:note-path:vault-1:Notes/Home");

    saveNoteDraft("vault-1", "Notes/Home", {
      vaultId: "vault-1",
      relativePath: "Notes/Home",
      content: "# Home\nDraft",
      baseContentHash: "abc123",
      savedAt: 1781630000000,
    });

    expect(loadNoteDraft("vault-1", "Notes/Home")).toEqual({
      vaultId: "vault-1",
      relativePath: "Notes/Home",
      content: "# Home\nDraft",
      baseContentHash: "abc123",
      savedAt: 1781630000000,
    });

    clearNoteDraft("vault-1", "Notes/Home");
    expect(loadNoteDraft("vault-1", "Notes/Home")).toBeNull();
  });

  it("clears only the draft whose text was confirmed saved", () => {
    saveNoteDraft("vault-1", "Home.md", {
      vaultId: "vault-1",
      relativePath: "Home.md",
      content: "refused edit",
      baseContentHash: "old",
      savedAt: 1,
    });
    clearNoteDraft("vault-1", "Home.md", "another tab's text");
    expect(loadNoteDraft("vault-1", "Home.md")?.content).toBe("refused edit");
    clearNoteDraft("vault-1", "Home.md", "refused edit");
    expect(loadNoteDraft("vault-1", "Home.md")).toBeNull();
  });

  it("holds an older-base draft before replacing it with a new edit", () => {
    saveNoteDraft("vault-1", "Home.md", {
      vaultId: "vault-1",
      relativePath: "Home.md",
      content: "refused edit",
      baseContentHash: "old",
      savedAt: 1,
    });
    saveNoteDraft("vault-1", "Home.md", {
      vaultId: "vault-1",
      relativePath: "Home.md",
      content: "new edit",
      baseContentHash: "new",
      savedAt: 2,
    });
    clearNoteDraft("vault-1", "Home.md", "new edit");
    expect(listHeldDrafts().map((draft) => draft.content)).toEqual([
      "refused edit",
    ]);
  });

  // #627: two notes can share a name, and a slug moves between them. A draft
  // typed into one is never offered to the other.
  it("keeps drafts for two same-named notes apart", () => {
    saveNoteDraft("vault-1", "z/Plan", {
      vaultId: "vault-1",
      relativePath: "z/Plan",
      content: "typed in z",
      baseContentHash: "same",
      savedAt: 1,
    });

    expect(loadNoteDraft("vault-1", "a/Plan")).toBeNull();
    expect(loadNoteDraft("vault-1", "z/Plan")?.content).toBe("typed in z");
  });

  it("normalizes mismatched draft vault/path when saving and rejects mismatched payloads when loading", () => {
    const key = "hatchdoor:draft:note-path:vault-1:Home";
    saveNoteDraft("vault-1", "Home", {
      vaultId: "vault-2",
      relativePath: "Other",
      content: "# Home\nDraft",
      baseContentHash: "abc123",
      savedAt: 1781630000000,
    });

    expect(window.localStorage.getItem(key)).toContain('"vaultId":"vault-1"');
    expect(window.localStorage.getItem(key)).toContain('"relativePath":"Home"');
    expect(loadNoteDraft("vault-1", "Home")).toEqual({
      vaultId: "vault-1",
      relativePath: "Home",
      content: "# Home\nDraft",
      baseContentHash: "abc123",
      savedAt: 1781630000000,
    });

    window.localStorage.setItem(
      key,
      JSON.stringify({
        vaultId: "vault-1",
        relativePath: "Other",
        content: "# Home\nDraft",
        baseContentHash: "abc123",
        savedAt: 1781630000000,
      }),
    );
    expect(loadNoteDraft("vault-1", "Home")).toBeNull();

    window.localStorage.setItem(
      key,
      JSON.stringify({
        vaultId: "vault-2",
        relativePath: "Home",
        content: "# Home\nDraft",
        baseContentHash: "abc123",
        savedAt: 1781630000000,
      }),
    );
    expect(loadNoteDraft("vault-1", "Home")).toBeNull();
  });

  it("returns null for malformed draft JSON", () => {
    window.localStorage.setItem(
      "hatchdoor:draft:note-path:vault-1:broken",
      "{",
    );
    expect(loadNoteDraft("vault-1", "broken")).toBeNull();
  });

  it("prunes drafts older than the max age and malformed entries", () => {
    const now = 2_000_000_000_000;
    saveNoteDraft("vault-1", "fresh", {
      vaultId: "vault-1",
      relativePath: "fresh",
      content: "keep",
      baseContentHash: "h",
      savedAt: now - 1000,
    });
    saveNoteDraft("vault-1", "stale", {
      vaultId: "vault-1",
      relativePath: "stale",
      content: "drop",
      baseContentHash: "h",
      savedAt: now - 10 * 24 * 60 * 60 * 1000,
    });
    window.localStorage.setItem(
      "hatchdoor:draft:note-path:vault-1:broken",
      "{",
    );
    window.localStorage.setItem("hatchdoor:draft:note:vault-1:old", "{");
    window.localStorage.setItem("unrelated:key", "keep");

    const removed = pruneNoteDrafts(7 * 24 * 60 * 60 * 1000, now);

    expect(removed).toBe(3);
    expect(loadNoteDraft("vault-1", "fresh")).not.toBeNull();
    expect(loadNoteDraft("vault-1", "stale")).toBeNull();
    expect(
      window.localStorage.getItem("hatchdoor:draft:note-path:vault-1:broken"),
    ).toBeNull();
    expect(
      window.localStorage.getItem("hatchdoor:draft:note:vault-1:old"),
    ).toBeNull();
    expect(window.localStorage.getItem("unrelated:key")).toBe("keep");
  });

  it("collectLegacyHeldDrafts holds every slug-keyed note draft and leaves a path-keyed draft alone", () => {
    window.localStorage.setItem(
      "hatchdoor:draft:note:orphaned",
      JSON.stringify({
        slug: "orphaned",
        content: "# Orphaned\nDraft",
        baseContentHash: "abc123",
        savedAt: 1000,
      }),
    );
    // #627: a Vault-qualified slug draft cannot say which file it was typed
    // into either, so it is held rather than restored into the slug's holder.
    window.localStorage.setItem(
      "hatchdoor:draft:note:vault-1:plan",
      JSON.stringify({
        vaultId: "vault-1",
        slug: "plan",
        content: "typed somewhere",
        baseContentHash: "same",
        savedAt: 1500,
      }),
    );
    saveNoteDraft("vault-1", "current", {
      vaultId: "vault-1",
      relativePath: "current",
      content: "still active",
      baseContentHash: "def456",
      savedAt: 2000,
    });

    const held = collectLegacyHeldDrafts();

    expect(held).toEqual([
      {
        id: "note:vault-1:plan",
        kind: "note",
        slug: "plan",
        content: "typed somewhere",
        baseContentHash: "same",
        savedAt: 1500,
      },
      {
        id: "note:orphaned",
        kind: "note",
        slug: "orphaned",
        content: "# Orphaned\nDraft",
        baseContentHash: "abc123",
        savedAt: 1000,
      },
    ]);
    expect(
      window.localStorage.getItem("hatchdoor:draft:note:orphaned"),
    ).toBeNull();
    expect(
      window.localStorage.getItem("hatchdoor:draft:note:vault-1:plan"),
    ).toBeNull();
    // The path-keyed draft is untouched: still readable through the ordinary
    // per-note lookup, not swept into held drafts.
    expect(loadNoteDraft("vault-1", "current")).not.toBeNull();
    expect(listHeldDrafts()).toEqual(held);
  });

  it("collectLegacyHeldDrafts moves the standalone create draft and is idempotent", () => {
    window.localStorage.setItem(
      createDraftKey(),
      JSON.stringify({
        folder: "10-topics",
        name: "In Progress",
        content: "half-written",
        savedAt: 3000,
      }),
    );

    const held = collectLegacyHeldDrafts();
    expect(held).toEqual([
      {
        id: "create:3000",
        kind: "create",
        folder: "10-topics",
        name: "In Progress",
        content: "half-written",
        savedAt: 3000,
      },
    ]);
    expect(window.localStorage.getItem(createDraftKey())).toBeNull();

    // A second call finds nothing left to migrate.
    expect(collectLegacyHeldDrafts()).toEqual(held);
  });

  it("collectLegacyHeldDrafts drops a malformed legacy entry without holding it", () => {
    window.localStorage.setItem("hatchdoor:draft:note:broken", "{");
    expect(collectLegacyHeldDrafts()).toEqual([]);
    expect(
      window.localStorage.getItem("hatchdoor:draft:note:broken"),
    ).toBeNull();
  });

  it("listHeldDrafts sorts newest first and discardHeldDraft removes exactly one", () => {
    window.localStorage.setItem(
      "hatchdoor:heldDraft:note:a",
      JSON.stringify({
        id: "note:a",
        kind: "note",
        slug: "a",
        content: "a",
        baseContentHash: "h",
        savedAt: 1000,
      }),
    );
    window.localStorage.setItem(
      "hatchdoor:heldDraft:note:b",
      JSON.stringify({
        id: "note:b",
        kind: "note",
        slug: "b",
        content: "b",
        baseContentHash: "h",
        savedAt: 2000,
      }),
    );

    expect(listHeldDrafts().map((draft) => draft.id)).toEqual([
      "note:b",
      "note:a",
    ]);

    discardHeldDraft("note:b");
    expect(listHeldDrafts().map((draft) => draft.id)).toEqual(["note:a"]);
  });
});

describe("saveNoteDraft reports storage failures (#330)", () => {
  it("returns true when the draft lands and false when the store refuses it", () => {
    expect(
      saveNoteDraft("vault-1", "home", {
        vaultId: "vault-1",
        relativePath: "home",
        content: "kept",
        baseContentHash: "abc",
        savedAt: 1,
      }),
    ).toBe(true);

    const setItem = vi
      .spyOn(Storage.prototype, "setItem")
      .mockImplementation(() => {
        throw new DOMException("quota exceeded", "QuotaExceededError");
      });
    try {
      expect(
        saveNoteDraft("vault-1", "home", {
          vaultId: "vault-1",
          relativePath: "home",
          content: "lost",
          baseContentHash: "abc",
          savedAt: 2,
        }),
      ).toBe(false);
    } finally {
      setItem.mockRestore();
    }
  });
});

describe("collectLegacyHeldDrafts migrates completely (#330)", () => {
  function seedLegacy(slug: string, savedAt: number): void {
    window.localStorage.setItem(
      `hatchdoor:draft:note:${slug}`,
      JSON.stringify({
        slug,
        content: `draft for ${slug}`,
        baseContentHash: `hash-${slug}`,
        savedAt,
      }),
    );
  }

  // The regression: the migration used to call `saveHeldDraft` from inside the
  // `key(i)` loop, inserting a key into the very storage area it was
  // enumerating. A storage area is a hash map with an implementation-defined
  // `key(i)` order, so a write mid-enumeration can shift entries behind the
  // cursor and legacy drafts go unseen — and unseen means not deleted either,
  // so `listHeldDrafts()` under-reports on the one run that mattered. jsdom's
  // Storage is insertion-ordered and will not reproduce that reordering, so
  // the guarantee is asserted directly: nothing is written until the last key
  // has been read.
  it("does not write to localStorage while enumerating it", () => {
    seedLegacy("alpha", 1000);
    seedLegacy("beta", 2000);
    seedLegacy("gamma", 3000);

    const events: string[] = [];
    const originalKey = Storage.prototype.key;
    const originalSetItem = Storage.prototype.setItem;
    const key = vi.spyOn(Storage.prototype, "key").mockImplementation(function (
      this: Storage,
      index: number,
    ) {
      events.push("key");
      return originalKey.call(this, index);
    });
    const setItem = vi
      .spyOn(Storage.prototype, "setItem")
      .mockImplementation(function (
        this: Storage,
        name: string,
        value: string,
      ) {
        events.push("setItem");
        originalSetItem.call(this, name, value);
      });

    try {
      collectLegacyHeldDrafts();
    } finally {
      key.mockRestore();
      setItem.mockRestore();
    }

    // Every key of the three seeded drafts is read before the first write. The
    // unfixed version wrote after reading exactly one.
    const readsBeforeFirstWrite = events
      .slice(0, events.indexOf("setItem"))
      .filter((event) => event === "key").length;
    expect(events).toContain("setItem");
    expect(readsBeforeFirstWrite).toBeGreaterThanOrEqual(3);
  });

  it("holds every legacy draft regardless of how many there are", () => {
    seedLegacy("alpha", 1000);
    seedLegacy("beta", 2000);
    seedLegacy("gamma", 3000);

    const held = collectLegacyHeldDrafts();

    expect(held.map((draft) => draft.id).sort()).toEqual([
      "note:alpha",
      "note:beta",
      "note:gamma",
    ]);
    for (const slug of ["alpha", "beta", "gamma"]) {
      expect(
        window.localStorage.getItem(`hatchdoor:draft:note:${slug}`),
      ).toBeNull();
    }
  });
});

describe("two tabs with a draft of the same note (#1006)", () => {
  const here = newDraftWriter();
  const there: DraftWriter = { tab: "another tab", visit: 1 };
  let clock = 0;
  const draft = (content: string, writer?: DraftWriter, base = "h0") => ({
    vaultId: "v",
    relativePath: "Plan",
    content,
    baseContentHash: base,
    savedAt: (clock += 1),
    writer,
  });
  const held = () => listHeldDrafts().map((entry) => entry.content);
  const kept = () => loadNoteDraft("v", "Plan")?.content;

  it("moves another tab's draft to Settings before taking its place", () => {
    const onHeld = vi.fn();
    saveNoteDraft("v", "Plan", draft("Theirs.", there));
    saveNoteDraft("v", "Plan", draft("Mine.", here), { onHeld });
    expect(kept()).toBe("Mine.");
    expect(held()).toEqual(["Theirs."]);
    expect(onHeld).toHaveBeenCalledTimes(1);
  });

  it.each(["h0", "h1"])(
    "keeps one copy of each while both type, theirs based on %s",
    (theirBase) => {
      for (const n of [1, 2, 3]) {
        saveNoteDraft("v", "Plan", draft(`Theirs ${n}.`, there, theirBase));
        saveNoteDraft("v", "Plan", draft(`Mine ${n}.`, here));
      }
      expect(kept()).toBe("Mine 3.");
      expect(held()).toEqual(["Theirs 3."]);
      saveNoteDraft("v", "Plan", draft("Theirs 4.", there, theirBase));
      expect(kept()).toBe("Theirs 4.");
      expect(held()).toEqual(["Mine 3."]);
    },
  );

  it("moves nothing for a tab that types alone, over several visits", () => {
    saveNoteDraft("v", "Plan", draft("One.", here));
    saveNoteDraft("v", "Plan", draft("Two.", here));
    saveNoteDraft("v", "Plan", draft("Three.", newDraftWriter()));
    expect(held()).toEqual([]);
  });

  it("moves nothing when typing on in a draft it brought back", () => {
    const left = draft("Left by a closed tab.", there);
    saveNoteDraft("v", "Plan", left);
    saveNoteDraft("v", "Plan", draft("Typed on.", here), { own: left });
    expect(kept()).toBe("Typed on.");
    expect(held()).toEqual([]);
  });

  it("keeps theirs in place when the browser stores no second copy", () => {
    saveNoteDraft("v", "Plan", draft("Theirs.", there));
    const setItem = Storage.prototype.setItem;
    const full = vi
      .spyOn(Storage.prototype, "setItem")
      .mockImplementation(function (this: Storage, key, value) {
        if (key.startsWith("hatchdoor:heldDraft:")) throw new Error("full");
        setItem.call(this, key, value);
      });
    expect(saveNoteDraft("v", "Plan", draft("Mine.", here))).toBe(false);
    full.mockRestore();
    expect(kept()).toBe("Theirs.");
  });

  it("drops a moved copy once its text is saved, and no other", () => {
    saveNoteDraft("v", "Plan", draft("Mine.", here));
    saveNoteDraft("v", "Plan", draft("Theirs.", there));
    dropMovedCopy("v", "Plan", here, "Other text.");
    dropMovedCopy("v", "Plan", there);
    expect(held()).toEqual(["Mine."]);
    dropMovedCopy("v", "Plan", here, "Mine.");
    expect(held()).toEqual([]);
  });

  it("says whether a draft it removes was saved", () => {
    const told: unknown[] = [];
    const setItem = Storage.prototype.setItem;
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(function (
      this: Storage,
      key,
      value,
    ) {
      if (value.includes('"saved":')) told.push(JSON.parse(value));
      setItem.call(this, key, value);
    });
    try {
      saveNoteDraft("v", "Plan", draft("Mine.", here));
      clearNoteDraft("v", "Plan", "Mine.", here);
      saveNoteDraft("v", "Plan", draft("Mine.", here));
      saveNoteDraft("v", "Plan", draft("Theirs.", there));
      dropMovedCopy("v", "Plan", here, "Mine.", false);
      clearNoteDraft("v", "Plan");
    } finally {
      vi.restoreAllMocks();
    }
    expect(told).toEqual([
      { content: "Mine.", saved: true },
      { content: "Mine.", saved: false },
      { content: "Theirs.", saved: false },
    ]);
    expect(kept()).toBeUndefined();
    expect(held()).toEqual([]);
  });

  it("puts back an emptied note's draft beside other empty ones", () => {
    window.localStorage.setItem(
      "hatchdoor:heldDraft:create",
      JSON.stringify({
        id: "create",
        kind: "create",
        folder: "",
        name: "New",
        content: "",
        savedAt: 1,
      }),
    );
    const mine = draft("", here);
    const stop = guardDraft(
      here,
      () => mine,
      () => {},
    );
    window.dispatchEvent(
      new StorageEvent("storage", {
        key: noteDraftKey("v", "Plan"),
        oldValue: JSON.stringify(mine),
        newValue: null,
      }),
    );
    stop();
    expect(loadNoteDraft("v", "Plan")).toEqual(mine);
  });

  it("gives a newer moved copy an id of its own", () => {
    saveNoteDraft("v", "Plan", draft("Theirs.", there));
    saveNoteDraft("v", "Plan", draft("Mine.", here));
    const [shown] = listHeldDrafts();
    saveNoteDraft("v", "Plan", draft("Theirs, and on.", there));
    saveNoteDraft("v", "Plan", draft("Mine, and on.", here));
    // Settings discards the row it still shows.
    discardHeldDraft(shown.id);
    expect(held()).toEqual(["Theirs, and on."]);
  });

  it("hears of a copy another tab moved or took back", () => {
    const heard = vi.fn();
    const stop = onDraftHeld(heard);
    const fire = (key: string | null) =>
      window.dispatchEvent(new StorageEvent("storage", { key }));
    fire("hatchdoor:heldDraft:x");
    fire("something else");
    expect(heard).toHaveBeenCalledTimes(1);
    stop();
    fire("hatchdoor:heldDraft:x");
    expect(heard).toHaveBeenCalledTimes(1);
  });
});

describe("whose a draft is (#1062)", () => {
  /** A page that loads with `id` signed in, or with nobody known. */
  const openAs = (id: string | null) => {
    if (id === null) forgetSignedInPerson();
    else noteSignedInPerson(id);
    resetAppPerson();
  };
  afterEach(() => openAs(null));

  let clock = 0;
  const type = (content: string, base = "h0") => {
    const draft = {
      vaultId: "v",
      relativePath: "Plan",
      content,
      baseContentHash: base,
      savedAt: (clock += 1),
      writer: newDraftWriter(),
    };
    expect(saveNoteDraft("v", "Plan", draft)).toBe(true);
    return draft;
  };
  const kept = () => loadNoteDraft("v", "Plan");
  const held = () => listHeldDrafts().map((entry) => entry.content);
  const newNote = (name: string) => ({
    vaultId: "v",
    folder: "Trips",
    name,
    savedAt: 1,
  });

  it("gives a note's draft to its writer only, whatever others type", () => {
    openAs("lotte");
    const lottes = type("Lotte's.");

    openAs("bram");
    expect(kept()).toBeNull();
    type("Bram's.", "h1");
    type("Bram's, and on.", "h2");
    clearNoteDraft("v", "Plan");
    expect(kept()).toBeNull();
    // Bram's own, displaced by a newer base.
    expect(held()).toEqual(["Bram's."]);

    openAs("lotte");
    expect(kept()).toEqual(lottes);
    expect(held()).toEqual([]);
  });

  it("gives a half-filled new note to its writer only", () => {
    openAs("lotte");
    saveCreateDraft(newNote("Lisbon"));

    openAs("bram");
    collectLegacyHeldDrafts();
    expect(loadCreateDraft()).toBeNull();
    saveCreateDraft(newNote("Oslo"));
    clearCreateDraft();

    openAs("lotte");
    collectLegacyHeldDrafts();
    expect(loadCreateDraft()).toEqual(newNote("Lisbon"));
    expect(listHeldDrafts()).toEqual([]);
  });

  it("lists a held draft to its writer only, who alone can discard it", () => {
    openAs("lotte");
    type("Lotte's.");
    expect(holdNoteDraft("v", "Plan")).toBe(true);
    const [lottes] = listHeldDrafts();

    openAs("bram");
    expect(listHeldDrafts()).toEqual([]);
    discardHeldDraft(lottes.id);

    openAs("lotte");
    expect(listHeldDrafts()).toEqual([lottes]);
    discardHeldDraft(lottes.id);
    expect(listHeldDrafts()).toEqual([]);
  });

  it("gives drafts that name nobody to the first person known", () => {
    openAs(null);
    type("From before.");
    saveCreateDraft(newNote("Lisbon"));
    window.localStorage.setItem(
      "hatchdoor:heldDraft:note:old",
      JSON.stringify({
        id: "note:old",
        kind: "note",
        slug: "old",
        content: "Held before.",
        baseContentHash: "h",
        savedAt: 1,
      }),
    );
    const heard = vi.fn();
    const stop = onDraftHeld(heard);
    claimDrafts();
    expect(kept()?.content).toBe("From before.");

    noteSignedInPerson("lotte");
    takeAppPerson();
    claimDrafts();
    stop();
    expect(heard).toHaveBeenCalled();
    expect(kept()?.content).toBe("From before.");
    expect(loadCreateDraft()?.name).toBe("Lisbon");
    expect(held()).toEqual(["Held before."]);

    openAs("bram");
    claimDrafts();
    expect(kept()).toBeNull();
    expect(loadCreateDraft()).toBeNull();
    expect(held()).toEqual([]);
  });

  it("keeps both when a draft that names nobody meets one of theirs", () => {
    const meet = (first: () => void, second: () => void) => {
      window.localStorage.clear();
      first();
      second();
      openAs("lotte");
      const heard = vi.fn();
      const stop = onDraftHeld(heard);
      claimDrafts();
      stop();
      expect(heard).toHaveBeenCalled();
      return [kept()?.content, ...held()];
    };
    const lottes = () => (openAs("lotte"), type("Lotte's."));
    const nobodys = () => (openAs(null), type("From before.", "h1"));
    // The one typed last stays with the note.
    expect(meet(lottes, nobodys)).toEqual(["From before.", "Lotte's."]);
    expect(meet(nobodys, lottes)).toEqual(["Lotte's.", "From before."]);
  });

  it("loses neither when there is hardly any room left", () => {
    for (let room = 0; room <= 400; room += 10) {
      window.localStorage.clear();
      openAs("lotte");
      type("Lotte's.");
      openAs(null);
      type("From before.", "h1");
      noteSignedInPerson("lotte");
      takeAppPerson();
      const size = () =>
        Object.entries({ ...window.localStorage }).reduce(
          (sum, [key, value]) => sum + key.length + value.length,
          0,
        );
      const most = size() + room;
      const setItem = Storage.prototype.setItem;
      const full = vi
        .spyOn(Storage.prototype, "setItem")
        .mockImplementation(function (this: Storage, key, value) {
          const before = this.getItem(key);
          setItem.call(this, key, value);
          if (size() > most) {
            if (before === null) this.removeItem(key);
            else setItem.call(this, key, before);
            throw new DOMException("full", "QuotaExceededError");
          }
        });
      claimDrafts();
      full.mockRestore();
      const all = Object.values({ ...window.localStorage }).join();
      expect(all, `${room} free`).toContain("Lotte's.");
      expect(all, `${room} free`).toContain("From before.");
    }
  });

  it("leaves an old draft where it is when there is no room to move it", () => {
    openAs("lotte");
    const old = {
      "hatchdoor:draft:note:v:plan": JSON.stringify({
        vaultId: "v",
        slug: "plan",
        content: "Old text.",
        baseContentHash: "h",
        savedAt: 1,
      }),
      "hatchdoor:draft:create": JSON.stringify(newNote("Lisbon")),
    };
    Object.entries(old).forEach(([key, value]) =>
      window.localStorage.setItem(key, value),
    );
    const setItem = Storage.prototype.setItem;
    const full = vi
      .spyOn(Storage.prototype, "setItem")
      .mockImplementation(function (this: Storage, key, value) {
        if (key.includes("heldDraft")) {
          throw new DOMException("full", "QuotaExceededError");
        }
        setItem.call(this, key, value);
      });
    collectLegacyHeldDrafts();
    full.mockRestore();
    expect({ ...window.localStorage }).toMatchObject(old);
    expect(collectLegacyHeldDrafts()).toHaveLength(2);
  });

  it("loses no draft it has no room to claim", () => {
    openAs(null);
    type("From before.");
    noteSignedInPerson("lotte");
    takeAppPerson();
    const setItem = Storage.prototype.setItem;
    const full = vi
      .spyOn(Storage.prototype, "setItem")
      .mockImplementation(function (this: Storage, key, value) {
        if (key.startsWith("hatchdoor:person:")) {
          throw new DOMException("full", "QuotaExceededError");
        }
        setItem.call(this, key, value);
      });
    claimDrafts();
    full.mockRestore();
    expect(kept()).toBeNull();
    claimDrafts();
    expect(kept()?.content).toBe("From before.");
  });

  it("drops everybody's old drafts, and nobody's recent ones", () => {
    openAs("lotte");
    type("Lotte's.");
    openAs("bram");
    type("Bram's.");
    openAs(null);
    type("Nobody's.");
    expect(pruneNoteDrafts(1000, clock + 500)).toBe(0);
    expect(pruneNoteDrafts(1000, clock + 5000)).toBe(3);
    openAs("lotte");
    expect(kept()).toBeNull();
  });

  it("hears of its own held drafts, not of somebody else's", () => {
    openAs("lotte");
    type("Lotte's.");
    holdNoteDraft("v", "Plan");
    const lottesKey = Object.keys(window.localStorage).find((key) =>
      key.includes("heldDraft"),
    )!;
    const heard = vi.fn();
    const fire = () =>
      window.dispatchEvent(new StorageEvent("storage", { key: lottesKey }));
    let stop = onDraftHeld(heard);
    fire();
    expect(heard).toHaveBeenCalledTimes(1);
    stop();
    openAs("bram");
    stop = onDraftHeld(heard);
    fire();
    stop();
    expect(heard).toHaveBeenCalledTimes(1);
  });
});
