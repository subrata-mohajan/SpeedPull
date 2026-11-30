const DEFAULTS = { enabled: true, minBytes: 5 * 1024 * 1024, exclude: [] };
const MB = 1024 * 1024;
const $ = (id) => document.getElementById(id);

async function load() {
  const s = { ...DEFAULTS, ...(await chrome.storage.local.get(DEFAULTS)) };
  $("enabled").checked = s.enabled;
  $("minMb").value = Math.round(s.minBytes / MB);
  $("exclude").value = s.exclude.join("\n");
}

function save() {
  chrome.storage.local.set({
    enabled: $("enabled").checked,
    minBytes: Math.max(0, Number($("minMb").value) || 0) * MB,
    exclude: $("exclude").value.split("\n").map((l) => l.trim()).filter(Boolean),
  });
}

async function checkApp() {
  const el = $("status");
  const r = await chrome.runtime.sendMessage({ type: "ping" }).catch((e) => ({ ok: false, error: String(e) }));
  el.classList.toggle("ok", Boolean(r?.ok));
  el.querySelector("span").textContent = r?.ok ? "app connected" : "app not running";
  el.title = r?.ok ? "" : r?.error || "";
}

for (const id of ["enabled", "minMb", "exclude"]) $(id).addEventListener("change", save);
load();
checkApp();
