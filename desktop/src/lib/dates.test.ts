import { describe, expect, it } from "vitest";
import { fmtDateTime } from "./dates";

describe("fmtDateTime", () => {
  it("formats as dd-mm-yyyy hh:mm in local time", () => {
    const d = new Date(2026, 0, 5, 9, 7); // local 05-01-2026 09:07
    expect(fmtDateTime(d.toISOString())).toBe("05-01-2026 09:07");
  });

  it("accepts both stamp styles the backend has written", () => {
    expect(fmtDateTime("2026-03-04T10:20:30.123456Z")).toMatch(/^\d{2}-\d{2}-2026 \d{2}:\d{2}$/);
    expect(fmtDateTime("2026-03-04T10:20:30+00:00")).toMatch(/^\d{2}-\d{2}-2026 \d{2}:\d{2}$/);
  });

  it("returns empty for missing and the raw string for garbage", () => {
    expect(fmtDateTime(null)).toBe("");
    expect(fmtDateTime(undefined)).toBe("");
    expect(fmtDateTime("not a date")).toBe("not a date");
  });
});
