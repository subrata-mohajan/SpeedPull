// Mirrors speedpull-manager's serde types (camelCase).

export type StatusKind = "waiting" | "running" | "paused" | "done" | "failed";
export interface Item {
  id: number;
  url: string;
  path: string;
  size: number | null;
  status: { kind: StatusKind; message?: string };
  addedAt: number;
  finishedAt: number | null;
}
export interface NetInfo {
  id: string;
  conns: number;
  bps: number;
}
export type Doctor = "serverLimitsConnections" | "diskBound" | "lineFull" | "serverSpeedLimit" | "fullSpeed";
export interface ItemProgress {
  id: number;
  done: number;
  total: number | null;
  bps: number;
  conns: number;
  perNetwork: NetInfo[];
  doctor: Doctor;
  linePercent: number | null;
}
export interface Snapshot {
  items: ItemProgress[];
  totalBps: number;
}
export interface Settings {
  folder: string;
  maxConns: number;
  parallel: number;
  networksOff: string[];
  meteredOn: string[];
  language: "en" | "bn";
  autostart: boolean;
  closeToTray: boolean;
}
export interface Network {
  id: string;
  name: string;
  kind: "ethernet" | "wiFi" | "cellular" | "other";
  metered: boolean;
}

/** The download shown big: the pinned one while it runs, else the most recently started running one. */
export function heroId(items: Item[], pinned: number | null): number | null {
  const running = items.filter((i) => i.status.kind === "running");
  if (pinned !== null && running.some((i) => i.id === pinned)) return pinned;
  return running.length ? Math.max(...running.map((i) => i.id)) : null;
}
