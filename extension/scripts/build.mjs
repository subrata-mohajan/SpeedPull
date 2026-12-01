// Builds dist/chromium and dist/firefox from src/. Run: pnpm build
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

export const FIREFOX_ID = "speedpull@subratamohajan.github.io";

/** Browser-specific manifest from the shared base. */
export function makeManifest(base, target, publicKey) {
  const m = structuredClone(base);
  if (target === "chromium") {
    m.background = { service_worker: "background.js", type: "module" };
    m.key = publicKey; // fixes the extension id, so the native host can allow it
  } else {
    m.background = { scripts: ["background.js"], type: "module" };
    m.browser_specific_settings = { gecko: { id: FIREFOX_ID, strict_min_version: "128.0" } };
  }
  return m;
}

function build() {
  const root = join(dirname(fileURLToPath(import.meta.url)), "..");
  const base = JSON.parse(readFileSync(join(root, "src", "manifest.base.json"), "utf8"));
  const key = readFileSync(join(root, "keys", "public-key.txt"), "utf8").trim();
  for (const target of ["chromium", "firefox"]) {
    const out = join(root, "dist", target);
    rmSync(out, { recursive: true, force: true });
    mkdirSync(out, { recursive: true });
    cpSync(join(root, "src"), out, { recursive: true, filter: (p) => !p.endsWith("manifest.base.json") });
    writeFileSync(join(out, "manifest.json"), JSON.stringify(makeManifest(base, target, key), null, 2));
    console.log(`built ${out}`);
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) build();
