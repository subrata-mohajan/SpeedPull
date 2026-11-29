import { useState } from "react";
import type { Strings } from "../lib/i18n";

export function AddUrl({ t, onAdd, onClose }: { t: Strings; onAdd: (url: string) => Promise<void>; onClose: () => void }) {
  const [url, setUrl] = useState("");
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setErr(null);
    try {
      await onAdd(url);
      onClose();
    } catch (x) {
      setErr(String(x));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="overlay" onClick={onClose}>
      <form className="sheet" onClick={(e) => e.stopPropagation()} onSubmit={submit} aria-label={t.addUrl}>
        <h2>{t.paste}</h2>
        <div className="field">
          <input autoFocus value={url} onChange={(e) => setUrl(e.target.value)} placeholder="https://" spellCheck={false} />
        </div>
        {err && <p className="error mono">{err}</p>}
        <div className="sheet-actions">
          <button type="button" className="pill" onClick={onClose}>{t.close}</button>
          <button type="submit" className="pill primary" disabled={busy || !url.trim()}>{t.start}</button>
        </div>
      </form>
    </div>
  );
}
