import { Pause, X } from "lucide-react";
import { baseName } from "../lib/api";
import { eta, size, speed } from "../lib/format";
import { num, type Strings } from "../lib/i18n";
import type { Item, ItemProgress } from "../lib/state";
import { DotNumber } from "./DotNumber";
import { DotStrip } from "./DotStrip";

interface Props {
  item: Item | null;
  p: ItemProgress | null;
  todayBytes: number;
  isEmpty: boolean;
  t: Strings;
  lang: "en" | "bn";
  onPause: (id: number) => void;
  onCancel: (id: number) => void;
}

/** The one liquid glass panel: the active download, or today's total when idle. */
export function Hero({ item, p, todayBytes, isEmpty, t, lang, onPause, onCancel }: Props) {
  if (!item) {
    return (
      <section className="hero glass" aria-label={t.today}>
        <div className="hero-name">
          <span className="mono dim">{t.today}</span>
        </div>
        <DotNumber className="speed" text={size(todayBytes).split(" ")[0]} />
        <div className="meta mono dim"><span>{size(todayBytes).split(" ")[1]}</span><span>{isEmpty ? t.empty : ""}</span></div>
      </section>
    );
  }
  const total = p?.total ?? item.size ?? 0;
  const done = p?.done ?? 0;
  const bps = p?.bps ?? 0;
  const left = bps > 0 && total > 0 ? (total - done) / bps : Infinity;
  const pct = total > 0 ? Math.floor((done / total) * 100) : 0;
  return (
    <section className="hero glass" aria-label={baseName(item.path)}>
      <div className="hero-name">
        <span className="mono dim">{baseName(item.path).toUpperCase()}{total ? ` · ${size(total)}` : ""}</span>
        <span className="actions">
          <button className="pill glass icon-btn" aria-label={t.pause} title={t.pause} onClick={() => onPause(item.id)}><Pause size={16} /></button>
          <button className="pill glass icon-btn" aria-label={t.cancel} title={t.cancel} onClick={() => onCancel(item.id)}><X size={16} /></button>
        </span>
      </div>
      <DotNumber className="speed" text={speed(bps)} />
      <div className="meta mono dim">
        <span>MB/S · {num(lang, String(pct))}% · {num(lang, eta(left))} {t.left}</span>
        <span>{num(lang, String(p?.conns ?? 0))} {t.conn}</span>
      </div>
      <DotStrip fraction={total > 0 ? done / total : 0} />
    </section>
  );
}
