// Pure rules for which browser downloads go to SpeedPull (no browser APIs here, so they are testable).

/** Host of a URL, lower-case; "" when it isn't a URL. */
function hostOf(url) {
  try {
    return new URL(url).hostname.toLowerCase();
  } catch {
    return "";
  }
}

/** An exclude entry may be typed as "example.com", "https://example.com/path", etc. */
function normalizeEntry(entry) {
  const e = String(entry).trim().toLowerCase();
  return hostOf(e.includes("://") ? e : `https://${e}`);
}

/** True when the URL's host is an excluded site or one of its subdomains. */
export function isExcluded(url, list) {
  const host = hostOf(url);
  if (!host) return false;
  return list.map(normalizeEntry).some((site) => site && (host === site || host.endsWith(`.${site}`)));
}

/**
 * Should this new browser download be handed to SpeedPull?
 * item: a downloads.DownloadItem; settings: { enabled, minBytes, exclude }.
 */
export function shouldCapture(item, settings, isPrivate, ownExtensionId) {
  if (!settings.enabled || isPrivate) return false;
  if (ownExtensionId && item.byExtensionId === ownExtensionId) return false; // our own fallback re-download
  const url = item.finalUrl || item.url || "";
  if (!/^https?:\/\//i.test(url)) return false; // blob:, data:, file:, ftp: stay in the browser
  if (isExcluded(url, settings.exclude) || (item.referrer && isExcluded(item.referrer, settings.exclude))) return false;
  const size = item.totalBytes > 0 ? item.totalBytes : item.fileSize > 0 ? item.fileSize : -1;
  if (size > 0) return size >= settings.minBytes;
  return !String(item.mime || "").toLowerCase().startsWith("text/html"); // unknown size: skip web pages
}

/** The "add" message for the native host. Cookies become one Cookie header value. */
export function buildAddMessage({ url, referrer, cookies, userAgent, filename }) {
  return {
    type: "add",
    url,
    referrer: referrer || "",
    cookies: (cookies || []).map((c) => `${c.name}=${c.value}`).join("; "),
    userAgent: userAgent || "",
    filename: String(filename || "").split(/[\\/]/).pop(),
  };
}
