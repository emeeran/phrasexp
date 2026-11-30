// @vitest-environment jsdom
// Regression guard for the 1.10 folder-move bug from the UI side: changing the folder
// in the editor must put the new folder_id in the update payload.
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import type { Folder, Phrase } from "$lib/types";

const updatePhrase = vi.fn(async (_id: string, payload: Record<string, unknown>) => ({
  ...phrase,
  ...payload,
}));
vi.mock("$lib/invoke", () => ({
  api: new Proxy(
    { updatePhrase },
    { get: (t, k) => (k in t ? t[k as keyof typeof t] : vi.fn(async () => [])) },
  ),
  errMsg: (e: unknown) => String(e),
}));

const { default: PhraseEditor } = await import("./PhraseEditor.svelte");

const folders: Folder[] = [
  { id: "f1", name: "Inbox", created_at: "", enabled: true } as Folder,
  { id: "f2", name: "Work", created_at: "", enabled: true } as Folder,
];
const phrase = {
  id: "p1",
  folder_id: "f1",
  name: "Sig",
  abbreviation: ";sig",
  content_type: "plain",
  body: [{ type: "text", text: "Best regards" }],
  triggers: [{ type: "autotext", abbreviation: ";sig" }],
  sensitive: false,
  app_scope: null,
  case_mode: "adapt",
  tags: [],
  created_at: "",
  updated_at: "",
  deleted_at: null,
  expanded_count: 0,
  last_used_at: null,
} as unknown as Phrase;

describe("PhraseEditor", () => {
  afterEach(() => cleanup());
  it("sends the newly chosen folder when saving an edit", async () => {
    const onsaved = vi.fn();
    render(PhraseEditor, { phrase, folderId: "f1", folders, phrases: [], onsaved, oncancel: vi.fn() });
    const select = document.getElementById("pe-folder") as HTMLSelectElement;
    expect(select.value).toBe("f1");
    await fireEvent.change(select, { target: { value: "f2" } });
    await fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await vi.waitFor(() => expect(updatePhrase).toHaveBeenCalled());
    expect(updatePhrase.mock.calls[0][0]).toBe("p1");
    expect(updatePhrase.mock.calls[0][1].folder_id).toBe("f2");
    await vi.waitFor(() => expect(onsaved).toHaveBeenCalled());
  });
});
