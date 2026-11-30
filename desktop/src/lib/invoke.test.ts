import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn(async () => null);
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...a: unknown[]) => invoke(...(a as [])) }));

const { api, errMsg } = await import("./invoke");

describe("api wrappers", () => {
  beforeEach(() => invoke.mockClear());

  it("updatePhrase sends the payload untouched (folder moves ride in folder_id)", async () => {
    await api.updatePhrase("p1", { folder_id: "f2", name: "n" } as never);
    expect(invoke).toHaveBeenCalledWith("update_phrase", {
      phraseId: "p1",
      payload: { folder_id: "f2", name: "n" },
    });
  });

  it("new commands map to their Rust names", async () => {
    await api.aiDismissSelection();
    await api.cryptoResetKey(true);
    await api.diagnostics();
    expect(invoke.mock.calls.map((c) => (c as unknown[])[0])).toEqual([
      "ai_dismiss_selection",
      "crypto_reset_key",
      "diagnostics",
    ]);
    expect((invoke.mock.calls[1] as unknown[])[1]).toEqual({ confirm: true });
  });
});

describe("errMsg", () => {
  it("reads ApiError-shaped objects, Errors and plain values", () => {
    expect(errMsg({ code: "x", message: "boom" })).toBe("boom");
    expect(errMsg(new Error("bad"))).toBe("bad");
    expect(errMsg("plain")).toBe("plain");
  });
});
