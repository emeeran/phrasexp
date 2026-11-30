// @vitest-environment jsdom
// Esc paths (2.17): leaving the AI action list must hand the user's clipboard back
// (ai_dismiss_selection); Esc in search mode just hides.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render } from "@testing-library/svelte";

// jsdom has no ResizeObserver (the popup auto-sizes its window with one).
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;
Element.prototype.scrollIntoView ??= () => {};
// Nor the Web Animations API (Svelte transitions).
Element.prototype.animate ??= function () {
  const a = { finished: Promise.resolve(), cancel() {}, onfinish: null as null | (() => void) };
  queueMicrotask(() => a.onfinish?.());
  return a as unknown as Animation;
};

const handlers: Record<string, (e: { payload: unknown }) => void> = {};
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, cb: (e: { payload: unknown }) => void) => {
    handlers[name] = cb;
    return () => {};
  }),
}));
const hide = vi.fn(async () => {});
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    hide,
    onFocusChanged: vi.fn(async () => () => {}),
    setSize: vi.fn(async () => {}),
    isVisible: vi.fn(async () => true),
  }),
  LogicalSize: class {},
}));
const api = {
  listPhrases: vi.fn(async () => []),
  listAiActions: vi.fn(async () => [{ id: "a1", name: "Fix grammar", prompt_template: "{text}" }]),
  aiDismissSelection: vi.fn(async () => {}),
  releaseKeyboard: vi.fn(async () => {}),
  focusPopup: vi.fn(async () => {}),
};
vi.mock("$lib/invoke", () => ({
  api: new Proxy(api, {
    get: (t, k) => (k in t ? t[k as keyof typeof t] : vi.fn(async () => undefined)),
  }),
  errMsg: (e: unknown) => String(e),
}));

const { default: Popup } = await import("./Popup.svelte");

const settle = () => new Promise((r) => setTimeout(r, 0));

describe("Popup Esc", () => {
  beforeEach(() => vi.clearAllMocks());
  afterEach(() => cleanup());

  it("in the AI action list: dismisses the selection (restores clipboard) and hides", async () => {
    render(Popup);
    await vi.waitFor(() => expect(handlers["ai-selection"]).toBeDefined());
    handlers["ai-selection"]({ payload: "selected text" });
    await vi.waitFor(() => expect(api.listAiActions).toHaveBeenCalled());
    await settle();
    await fireEvent.keyDown(window, { key: "Escape" });
    expect(api.aiDismissSelection).toHaveBeenCalledTimes(1);
    expect(hide).toHaveBeenCalled();
  });

  it("in search mode: hides without touching the AI slot", async () => {
    render(Popup);
    await settle();
    await fireEvent.keyDown(window, { key: "Escape" });
    expect(api.aiDismissSelection).not.toHaveBeenCalled();
    expect(hide).toHaveBeenCalled();
  });
});
