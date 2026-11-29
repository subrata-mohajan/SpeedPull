/** Doto number whose "." is drawn as one square dot-matrix pixel (Doto's own "." reads like a "+"). */
export function DotNumber({ text, className }: { text: string; className: string }) {
  const [int, frac] = text.split(".");
  return (
    <span className={`${className} dot`} aria-label={text}>
      {int}
      {frac !== undefined && <span className="pt" aria-hidden />}
      {frac}
    </span>
  );
}
