import { describe, expect, it } from "vitest";
import { bnDigits, eta, size, speed } from "./format";

describe("format", () => {
  it("speed in decimal MB/s with one decimal", () => {
    expect(speed(61_400_000)).toBe("61.4");
    expect(speed(0)).toBe("0.0");
  });
  it("eta as mm:ss, h:mm:ss past an hour, dash when unknown", () => {
    expect(eta(72)).toBe("01:12");
    expect(eta(3725)).toBe("1:02:05");
    expect(eta(Infinity)).toBe("--:--");
  });
  it("sizes in decimal units", () => {
    expect(size(5_800_000_000)).toBe("5.80 GB");
    expect(size(38_300_000)).toBe("38.3 MB");
  });
  it("Bangla digits", () => {
    expect(bnDigits("61.4")).toBe("৬১.৪");
  });
});
