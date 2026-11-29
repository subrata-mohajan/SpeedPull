import { baseName } from "../lib/api";
import { size } from "../lib/format";
import { num, type Strings } from "../lib/i18n";
import type { Item } from "../lib/state";

interface Props {
  items: Item[];
  hero: number | null;
  t: Strings;
  lang: "en" | "bn";
  onPick: (id: number) => void;
  act: (what: "pause" | "resume" | "cancel" | "openFile" | "openFolder" | "remove", id: number) => void;
}

export function Queue({ items, hero, t, lang, onPick, act }: Props) {
  const rest = items.filter((i) => i.id !== hero).slice().reverse();
  if (!rest.length) return null;
  return (
    <section className="queue" aria-label={t.queue}>
      <h2 className="mono faint">— {t.queue.toUpperCase()}</h2>
      {rest.map((i) => {
        const k = i.status.kind;
        const running = k === "running";
        return (
          <div key={i.id} className={`q-item${running ? " pick" : ""}`} onClick={() => running && onPick(i.id)}>
            <span className="q-name">{baseName(i.path)}</span>
            <span className={`mono ${k === "failed" ? "failed" : "faint"}`}>
              {i.size ? num(lang, size(i.size)) + " · " : ""}
              {k === "failed" && i.status.message ? `${t.status.failed}: ${i.status.message}` : t.status[k]}
            </span>
            <span className="q-actions" onClick={(e) => e.stopPropagation()}>
              {running && <button className="row-btn mono" onClick={() => act("pause", i.id)}>{t.pause}</button>}
              {(k === "paused" || k === "failed") && <button className="row-btn mono" onClick={() => act("resume", i.id)}>{t.resume}</button>}
              {(k === "waiting" || k === "paused" || running) && <button className="row-btn mono" onClick={() => act("cancel", i.id)}>{t.cancel}</button>}
              {k === "done" && <button className="row-btn mono" onClick={() => act("openFile", i.id)}>{t.open}</button>}
              {k === "done" && <button className="row-btn mono" onClick={() => act("openFolder", i.id)}>{t.folder}</button>}
              {!running && <button className="row-btn mono" onClick={() => act("remove", i.id)}>{t.remove}</button>}
            </span>
          </div>
        );
      })}
    </section>
  );
}
