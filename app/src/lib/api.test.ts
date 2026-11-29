import { describe, expect, it } from "vitest";
import { baseName } from "./api";

describe("baseName", () => {
  it("takes the file name from Windows and POSIX paths", () => {
    expect(baseName("C:\\Users\\x\\Downloads\\a b.zip")).toBe("a b.zip");
    expect(baseName("/home/x/a.zip")).toBe("a.zip");
    expect(baseName("plain.iso")).toBe("plain.iso");
  });
});
