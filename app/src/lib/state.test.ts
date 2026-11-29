import { describe, expect, it } from "vitest";
import { heroId, type Item } from "./state";

const item = (id: number, kind: Item["status"]["kind"]): Item => ({
  id, url: `https://x/${id}`, path: `C:/d/${id}.bin`, size: null, status: { kind }, addedAt: id, finishedAt: null,
});

describe("heroId", () => {
  const items = [item(1, "running"), item(2, "running"), item(3, "done")];
  it("is the most recently started running download", () => {
    expect(heroId(items, null)).toBe(2);
  });
  it("is the pinned one while it runs", () => {
    expect(heroId(items, 1)).toBe(1);
  });
  it("ignores a pin on something not running", () => {
    expect(heroId(items, 3)).toBe(2);
  });
  it("is null when nothing runs", () => {
    expect(heroId([item(3, "done")], null)).toBeNull();
  });
});
