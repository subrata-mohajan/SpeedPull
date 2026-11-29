import { speed } from "../lib/format";
import { DotNumber } from "./DotNumber";
import { num, type Strings } from "../lib/i18n";
import type { ItemProgress, Network } from "../lib/state";

const label = (id: string, nets: Network[], t: Strings) => {
  const n = nets.find((x) => x.id === id);
  if (!n) return t.network;
  return { ethernet: "ETHERNET", wiFi: "WI-FI", cellular: "PHONE", other: n.name.toUpperCase() }[n.kind];
};

/** Borderless rows: one per network, then the Doctor line. */
export function NetworkRows({ p, nets, t, lang }: { p: ItemProgress; nets: Network[]; t: Strings; lang: "en" | "bn" }) {
  const doc = p.doctor === "lineFull" ? t.doc.lineFull(p.linePercent ?? 0) : t.doc[p.doctor];
  return (
    <div className="rows">
      {p.perNetwork.map((n) => (
        <div className="row" key={n.id}>
          <span className="mono faint">{label(n.id, nets, t)}</span>
          <span className="mono faint">{num(lang, String(n.conns).padStart(2, "0"))}</span>
          <DotNumber className="num" text={speed(n.bps)} />
        </div>
      ))}
      <div className="row">
        <span className="mono faint">{t.doctor}</span>
        <span className="mono doc">● {doc}</span>
      </div>
    </div>
  );
}
