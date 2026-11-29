/** Glyph-light progress: dots light up left to right. */
export function DotStrip({ fraction }: { fraction: number }) {
  const pct = Math.max(0, Math.min(1, fraction)) * 100;
  return (
    <div className="dots" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(pct)}>
      <i className="todo" />
      <i className="done" style={{ clipPath: `inset(0 ${100 - pct}% 0 0)` }} />
    </div>
  );
}
