import { describe, expect, it } from "vitest";
import { buildAddMessage, isExcluded, shouldCapture } from "../src/capture.js";

const MB = 1024 * 1024;
const on = { enabled: true, minBytes: 5 * MB, exclude: [] };
const item = (o = {}) => ({ url: "https://cdn.example.com/a.iso", finalUrl: "https://cdn.example.com/a.iso", totalBytes: 50 * MB, mime: "application/octet-stream", referrer: "https://example.com/page", ...o });

describe("shouldCapture", () => {
  it("captures_big_http_download", () => expect(shouldCapture(item(), on, false)).toBe(true));
  it("skips_small", () => expect(shouldCapture(item({ totalBytes: 1 * MB }), on, false)).toBe(false));
  it("unknown_size_non_html_captured", () => expect(shouldCapture(item({ totalBytes: -1 }), on, false)).toBe(true));
  it("unknown_size_html_skipped", () => expect(shouldCapture(item({ totalBytes: 0, mime: "text/html" }), on, false)).toBe(false));
  it("skips_private", () => expect(shouldCapture(item(), on, true)).toBe(false));
  it("skips_when_switched_off", () => expect(shouldCapture(item(), { ...on, enabled: false }, false)).toBe(false));
  it("skips_blob_and_data", () => {
    expect(shouldCapture(item({ url: "blob:https://x/1", finalUrl: "blob:https://x/1" }), on, false)).toBe(false);
    expect(shouldCapture(item({ url: "data:text/plain,hi", finalUrl: "data:text/plain,hi" }), on, false)).toBe(false);
  });
  it("skips_excluded_site_and_subdomain", () => {
    expect(shouldCapture(item(), { ...on, exclude: ["example.com"] }, false)).toBe(false);
    expect(shouldCapture(item({ referrer: "" }), { ...on, exclude: ["cdn.example.com"] }, false)).toBe(false);
  });
  it("skips_downloads_started_by_itself", () => {
    expect(shouldCapture(item({ byExtensionId: "me" }), on, false, "me")).toBe(false);
  });
});

describe("isExcluded", () => {
  it("matches host, subdomains, and ignores scheme/path in the list", () => {
    expect(isExcluded("https://a.drive.google.com/x", ["drive.google.com"])).toBe(true);
    expect(isExcluded("https://notgoogle.com/x", ["google.com"])).toBe(false);
    expect(isExcluded("https://EXAMPLE.org/x", ["https://example.org/path"])).toBe(true);
    expect(isExcluded("not a url", ["x.com"])).toBe(false);
  });
});

describe("buildAddMessage", () => {
  it("builds_add_message_with_cookie_header", () => {
    const m = buildAddMessage({
      url: "https://x/a.zip",
      referrer: "https://x/page",
      cookies: [{ name: "a", value: "1" }, { name: "b", value: "2" }],
      userAgent: "Mozilla/5.0 X",
      filename: "C:\\Users\\me\\Downloads\\a.zip",
    });
    expect(m).toEqual({ type: "add", url: "https://x/a.zip", referrer: "https://x/page", cookies: "a=1; b=2", userAgent: "Mozilla/5.0 X", filename: "a.zip" });
  });
});
