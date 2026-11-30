import { describe, expect, it } from "vitest";
import { charDiff } from "./diff";

const render = (s: { ch: string; type: string }[]) =>
  s.map((c) => (c.type === "match" ? c.ch : `[${c.type === "del" ? "-" : "+"}${c.ch}]`)).join("");

describe("charDiff", () => {
  it("marks a transposition as delete + insert around the common subsequence", () => {
    const { left, right } = charDiff("teh", "the");
    expect(left.map((c) => c.ch).join("")).toBe("teh");
    expect(right.map((c) => c.ch).join("")).toBe("the");
    expect(left.filter((c) => c.type === "match").length).toBe(2);
  });

  it("identical words are all matches", () => {
    const { left, right } = charDiff("word", "word");
    expect(render(left)).toBe("word");
    expect(render(right)).toBe("word");
  });

  it("handles insertions, deletions and empty sides", () => {
    expect(render(charDiff("recieve", "receive").right)).toContain("[+");
    expect(render(charDiff("", "ab").right)).toBe("[+a][+b]");
    expect(render(charDiff("ab", "").left)).toBe("[-a][-b]");
  });

  it("works on code points, not UTF-16 units", () => {
    const { left } = charDiff("a😀b", "ab");
    expect(left.map((c) => c.ch)).toEqual(["a", "😀", "b"]);
  });
});
