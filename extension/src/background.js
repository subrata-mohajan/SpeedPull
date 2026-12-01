// Hands browser downloads to the SpeedPull app through the native messaging host.
// The browser's own download is only removed after SpeedPull answers "ok" (it reached the file).
import { buildAddMessage, shouldCapture } from "./capture.js";

const HOST = "io.github.subratamohajan.speedpull";
const DEFAULTS = { enabled: true, minBytes: 5 * 1024 * 1024, exclude: [] };
const REPLY_TIMEOUT_MS = 30000; // longer than the host's own 25 s limit, so we never resume a download the app took
const IS_FIREFOX = typeof browser !== "undefined";

async function getSettings() {
  return { ...DEFAULTS, ...(await chrome.storage.local.get(DEFAULTS)) };
}

function send(msg) {
  const timeout = new Promise((_, reject) => setTimeout(() => reject(new Error("SpeedPull did not answer")), REPLY_TIMEOUT_MS));
  return Promise.race([chrome.runtime.sendNativeMessage(HOST, msg), timeout]);
}

function setBadge(text, title) {
  chrome.action.setBadgeText({ text });
  chrome.action.setBadgeBackgroundColor({ color: "#d71921" });
  chrome.action.setTitle({ title: title ? `SpeedPull — ${title}` : "SpeedPull" });
}

/** Cookies for `url` from the right store (private window, Firefox container); Firefox also partitioned ones. */
async function cookiesFor(url, storeId) {
  const query = { url };
  if (storeId) query.storeId = storeId;
  if (IS_FIREFOX) query.partitionKey = {};
  try {
    return await chrome.cookies.getAll(query);
  } catch {
    return [];
  }
}

async function storeForTab(tab) {
  if (!tab) return undefined;
  if (tab.cookieStoreId) return tab.cookieStoreId; // Firefox
  const stores = await chrome.cookies.getAllCookieStores();
  return stores.find((s) => s.tabIds.includes(tab.id))?.id;
}

/** Sends a link to SpeedPull; true when SpeedPull took it. */
async function handOff({ url, referrer, storeId, filename }) {
  const cookies = await cookiesFor(url, storeId);
  const msg = buildAddMessage({ url, referrer, cookies, userAgent: navigator.userAgent, filename });
  try {
    const reply = await send(msg);
    if (reply && reply.ok) {
      setBadge("");
      return true;
    }
    setBadge("!", reply?.error || "SpeedPull refused the link");
  } catch (e) {
    setBadge("!", String(e?.message || e));
  }
  return false;
}

chrome.downloads.onCreated.addListener(async (item) => {
  const settings = await getSettings();
  if (!shouldCapture(item, settings, Boolean(item.incognito), chrome.runtime.id)) return;
  try {
    await chrome.downloads.pause(item.id);
  } catch {
    return; // already finished or failed: leave it alone
  }
  const url = item.finalUrl || item.url;
  // Chrome often picks the file name after onCreated: read it again now that the item is paused.
  const now = (await chrome.downloads.search({ id: item.id }).catch(() => []))[0];
  const filename = now?.filename || item.filename;
  const taken = await handOff({ url, referrer: item.referrer, storeId: item.cookieStoreId, filename });
  if (taken) {
    await chrome.downloads.cancel(item.id).catch(() => {});
    await chrome.downloads.erase({ id: item.id }).catch(() => {});
  } else {
    await chrome.downloads.resume(item.id).catch(() => {}); // nothing is lost: the browser carries on
  }
});

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.create({ id: "speedpull", title: "Download with SpeedPull", contexts: ["link", "image", "video", "audio"] });
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  const url = info.linkUrl || info.srcUrl;
  if (!url || !/^https?:\/\//i.test(url)) return;
  if (tab?.incognito) {
    setBadge("!", "private windows are not sent to SpeedPull"); // their cookies and links stay in the browser
    return;
  }
  const taken = await handOff({ url, referrer: info.pageUrl, storeId: await storeForTab(tab) });
  if (!taken) chrome.downloads.download({ url }); // started by us, so the capture rule skips it
});

// The popup asks whether the app is reachable (ping never starts the app).
chrome.runtime.onMessage.addListener((msg, _sender, reply) => {
  if (msg?.type !== "ping") return false;
  send({ type: "ping" })
    .then((r) => reply({ ok: Boolean(r?.ok), error: r?.error }))
    .catch((e) => reply({ ok: false, error: String(e?.message || e) }));
  return true;
});
