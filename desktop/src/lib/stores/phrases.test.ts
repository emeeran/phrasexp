import { beforeEach, describe, expect, it, vi } from "vitest";

const api = {
  listPhrases: vi.fn(async () => [{ id: "p1", name: "A" }]),
  updatePhrase: vi.fn(async () => ({ id: "p1", name: "A" })),
};
const toast = vi.fn();
vi.mock("$lib/invoke", () => ({ api, errMsg: (e: unknown) => String(e) }));
vi.mock("./toast.svelte", () => ({ toast }));
vi.mock("./folders.svelte", () => ({ foldersStore: { load: vi.fn() } }));

const { phrasesStore } = await import("./phrases.svelte");

describe("phrasesStore", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("load lists the selected folder without sending the search query", async () => {
    phrasesStore.selectedFolderId = "f1";
    phrasesStore.query = "typed text";
    await phrasesStore.load();
    expect(api.listPhrases).toHaveBeenCalledWith("f1", undefined, false, phrasesStore.sort);
    expect(phrasesStore.items).toHaveLength(1);
    expect(phrasesStore.loading).toBe(false);
  });

  it("update refreshes the list and toasts; a failure toasts the error and returns null", async () => {
    expect(await phrasesStore.update("p1", {} as never)).toEqual({ id: "p1", name: "A" });
    expect(api.listPhrases).toHaveBeenCalled();
    expect(toast).toHaveBeenLastCalledWith(expect.stringContaining("saved"), "ok");

    api.updatePhrase.mockRejectedValueOnce("phrase is encrypted and the key is unavailable");
    expect(await phrasesStore.update("p1", {} as never)).toBeNull();
    expect(toast).toHaveBeenLastCalledWith(expect.stringContaining("encrypted"), "err");
  });
});
