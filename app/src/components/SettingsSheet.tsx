import { useState } from "react";
import type { Strings } from "../lib/i18n";
import type { Network, Settings } from "../lib/state";

interface Props {
  t: Strings;
  value: Settings;
  nets: Network[];
  onSave: (s: Settings) => Promise<void>;
  onClose: () => void;
}

export function SettingsSheet({ t, value, nets, onSave, onClose }: Props) {
  const [s, setS] = useState(value);
  const set = <K extends keyof Settings>(k: K, v: Settings[K]) => setS({ ...s, [k]: v });
  const netOn = (n: Network) => !s.networksOff.includes(n.id) && (!n.metered || s.meteredOn.includes(n.id));
  const toggleNet = (n: Network, on: boolean) => {
    const off = s.networksOff.filter((x) => x !== n.id).concat(on ? [] : [n.id]);
    const metered = s.meteredOn.filter((x) => x !== n.id).concat(on && n.metered ? [n.id] : []);
    setS({ ...s, networksOff: off, meteredOn: metered });
  };
  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    await onSave(s);
    onClose();
  };
  return (
    <div className="overlay" onClick={onClose}>
      <form className="sheet" onClick={(e) => e.stopPropagation()} onSubmit={submit}>
        <h2>{t.settings}</h2>
        <label className="field">
          <span className="mono faint">{t.saveTo}</span>
          <input value={s.folder} onChange={(e) => set("folder", e.target.value)} spellCheck={false} />
        </label>
        <label className="field">
          <span className="mono faint">{t.maxConns}</span>
          <input type="number" min={1} max={64} value={s.maxConns} onChange={(e) => set("maxConns", Number(e.target.value) || 1)} />
        </label>
        <label className="field">
          <span className="mono faint">{t.parallel}</span>
          <input type="number" min={1} max={10} value={s.parallel} onChange={(e) => set("parallel", Number(e.target.value) || 1)} />
        </label>
        <div className="field">
          <span className="mono faint">{t.networks}</span>
          {nets.map((n) => (
            <label className="check" key={n.id}>
              <input type="checkbox" checked={netOn(n)} onChange={(e) => toggleNet(n, e.target.checked)} />
              <span>
                {n.name}
                {n.metered ? ` · ${t.metered}` : ""}
              </span>
            </label>
          ))}
        </div>
        <label className="field">
          <span className="mono faint">{t.language}</span>
          <select value={s.language} onChange={(e) => set("language", e.target.value as Settings["language"])}>
            <option value="en">English</option>
            <option value="bn">বাংলা</option>
          </select>
        </label>
        <label className="check">
          <input type="checkbox" checked={s.autostart} onChange={(e) => set("autostart", e.target.checked)} />
          {t.autostart}
        </label>
        <label className="check">
          <input type="checkbox" checked={s.closeToTray} onChange={(e) => set("closeToTray", e.target.checked)} />
          {t.closeToTray}
        </label>
        <div className="sheet-actions">
          <button type="button" className="pill" onClick={onClose}>{t.close}</button>
          <button type="submit" className="pill primary">{t.save}</button>
        </div>
      </form>
    </div>
  );
}
