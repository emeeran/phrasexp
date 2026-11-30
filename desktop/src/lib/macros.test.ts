import { describe, expect, it } from "vitest";
import { defaultsFor, fieldsOf } from "./macros";
import type { Phrase } from "./types";

const phrase = (body: unknown[]): Phrase => ({ body } as unknown as Phrase);

describe("fieldsOf / defaultsFor", () => {
  it("collects inputform fields in body order, plus one prompt for a blank {cite}", () => {
    const p = phrase([
      { type: "text", text: "Hi " },
      { type: "macro", macro: { type: "inputform", field: "name" } },
      { type: "macro", macro: { type: "inputform", field: "tone", kind: "select", options: ["warm", "dry"] } },
      { type: "macro", macro: { type: "inputform", field: "cc", kind: "checkbox" } },
      { type: "macro", macro: { type: "cite", source: "  " } },
      { type: "macro", macro: { type: "cite", source: "10.1/x" } },
    ]);
    const fields = fieldsOf(p);
    expect(fields.map((f) => f.field)).toEqual(["name", "tone", "cc", "cite"]);
    expect(defaultsFor(fields)).toEqual({ name: "", tone: "warm", cc: "false", cite: "" });
  });

  it("a select with no options defaults to empty", () => {
    expect(defaultsFor([{ field: "x", kind: "select", options: [] }])).toEqual({ x: "" });
  });
});
