/** Decimal megabytes per second, one decimal ("61.4"). Unit is shown separately. */
export function speed(bps: number): string {
  return (bps / 1e6).toFixed(1);
}

const pad = (n: number) => String(n).padStart(2, "0");

/** Time left: "01:12", "1:02:05" past an hour, "--:--" when unknown. */
export function eta(secs: number): string {
  if (!Number.isFinite(secs) || secs < 0) return "--:--";
  const s = Math.round(secs);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = s % 60;
  return h > 0 ? `${h}:${pad(m)}:${pad(r)}` : `${pad(m)}:${pad(r)}`;
}

/** Decimal units, like ISPs and speed tests: "5.80 GB", "38.3 MB". */
export function size(bytes: number): string {
  return bytes >= 1e9 ? `${(bytes / 1e9).toFixed(2)} GB` : `${(bytes / 1e6).toFixed(1)} MB`;
}

const BN = "০১২৩৪৫৬৭৮৯";
/** Western digits to Bangla digits; everything else unchanged. */
export function bnDigits(s: string): string {
  return s.replace(/[0-9]/g, (d) => BN[Number(d)]);
}
