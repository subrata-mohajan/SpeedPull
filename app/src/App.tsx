import { listen } from "@tauri-apps/api/event";
import { Settings as Gear } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { AddUrl } from "./components/AddUrl";
import { Hero } from "./components/Hero";
import { NetworkRows } from "./components/NetworkRows";
import { Queue } from "./components/Queue";
import { SettingsSheet } from "./components/SettingsSheet";
import { api } from "./lib/api";
import { speed } from "./lib/format";
import { strings } from "./lib/i18n";
import { heroId, type Item, type Network, type Settings, type Snapshot } from "./lib/state";

type Action = "pause" | "resume" | "cancel" | "openFile" | "openFolder" | "remove";
const startOfToday = () => new Date(new Date().toDateString()).getTime() / 1000;

export default function App() {
  const [items, setItems] = useState<Item[]>([]);
  const [snap, setSnap] = useState<Snapshot>({ items: [], totalBps: 0 });
  const [settings, setSettings] = useState<Settings | null>(null);
  const [nets, setNets] = useState<Network[]>([]);
  const [pinned, setPinned] = useState<number | null>(null);
  const [sheet, setSheet] = useState<"add" | "settings" | null>(null);

  const refresh = useCallback(() => {
    api.list().then(setItems);
  }, []);

  useEffect(() => {
    refresh();
    api.getSettings().then(setSettings);
    api.networks().then(setNets);
    // The backend pushes one snapshot per second; the list is refreshed with it (no polling timer).
    const off = listen<Snapshot>("progress", (e) => {
      setSnap(e.payload);
      refresh();
    });
    return () => {
      off.then((f) => f());
    };
  }, [refresh]);

  const lang = settings?.language ?? "en";
  const t = strings[lang];
  useEffect(() => {
    document.documentElement.lang = lang;
    document.title = snap.totalBps > 0 ? `SpeedPull — ${speed(snap.totalBps)} MB/s` : "SpeedPull";
  }, [lang, snap.totalBps]);

  const hero = heroId(items, pinned);
  const heroItem = items.find((i) => i.id === hero) ?? null;
  const heroP = snap.items.find((p) => p.id === hero) ?? null;
  const today = startOfToday();
  const todayBytes = items
    .filter((i) => i.status.kind === "done" && (i.finishedAt ?? 0) >= today)
    .reduce((a, i) => a + (i.size ?? 0), 0);

  const act = async (what: Action, id: number) => {
    await api[what](id);
    refresh();
  };

  return (
    <div className={`stage${heroItem ? "" : " idle"}`}>
      <div className="light" aria-hidden />
      <main className="app">
        <header className="top">
          <span className="brand dot">SPEEDPULL</span>
          <span className="actions">
            <button className="pill glass mono" onClick={() => setSheet("add")}>{t.addUrl}</button>
            <button className="pill glass icon-btn" aria-label={t.settings} title={t.settings} onClick={() => setSheet("settings")}>
              <Gear size={16} />
            </button>
          </span>
        </header>
        <Hero
          item={heroItem}
          p={heroP}
          todayBytes={todayBytes}
          isEmpty={items.length === 0}
          t={t}
          lang={lang}
          onPause={(id) => act("pause", id)}
          onCancel={(id) => act("cancel", id)}
        />
        {heroP && <NetworkRows p={heroP} nets={nets} t={t} lang={lang} />}
        <Queue items={items} hero={hero} t={t} lang={lang} onPick={setPinned} act={act} />
      </main>
      {sheet === "add" && (
        <AddUrl
          t={t}
          onAdd={async (u) => {
            await api.add(u);
            refresh();
          }}
          onClose={() => setSheet(null)}
        />
      )}
      {sheet === "settings" && settings && (
        <SettingsSheet
          t={t}
          value={settings}
          nets={nets}
          onClose={() => setSheet(null)}
          onSave={async (s) => {
            await api.setSettings(s);
            setSettings(s);
          }}
        />
      )}
    </div>
  );
}
