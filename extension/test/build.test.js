import { describe, expect, it } from "vitest";
import { makeManifest } from "../scripts/build.mjs";

const base = { manifest_version: 3, name: "SpeedPull", version: "0.1.0", permissions: ["downloads"] };

describe("makeManifest", () => {
  it("chromium_manifest_has_service_worker_and_key", () => {
    const m = makeManifest(base, "chromium", "PUBKEY");
    expect(m.background).toEqual({ service_worker: "background.js", type: "module" });
    expect(m.key).toBe("PUBKEY");
    expect(m.browser_specific_settings).toBeUndefined();
  });
  it("firefox_manifest_has_gecko_id_and_scripts", () => {
    const m = makeManifest(base, "firefox", "PUBKEY");
    expect(m.background).toEqual({ scripts: ["background.js"], type: "module" });
    expect(m.browser_specific_settings.gecko.id).toBe("speedpull@subratamohajan.github.io");
    expect(m.key).toBeUndefined();
  });
});
