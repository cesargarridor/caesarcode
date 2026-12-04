import type { ReactNode } from 'react';

/** Negritas **así** y `código` en línea; sin dependencias de markdown. */
function inline(text: string): ReactNode[] {
  return text.split(/(\*\*[^*]+\*\*|`[^`]+`)/g).map((part, i) => {
    if (part.startsWith('**') && part.endsWith('**') && part.length > 4) return <strong key={i} className="text-fg-strong">{part.slice(2, -2)}</strong>;
    if (part.startsWith('`') && part.endsWith('`') && part.length > 2) return <code key={i} className="rounded bg-hover px-1 font-mono text-[12px]">{part.slice(1, -1)}</code>;
    return part;
  });
}

/** Notas de la versión (markdown mínimo: títulos, viñetas y párrafos). */
export function ReleaseNotes({ body }: { body?: string | null }) {
  const lines = (body ?? '').replace(/\r/g, '').split('\n');
  if (!lines.some((l) => l.trim())) return <p className="text-muted">Esta versión no incluye notas.</p>;
  return (
    <div className="flex flex-col gap-1.5">
      {lines.map((raw, i) => {
        const l = raw.trimEnd();
        if (!l.trim()) return null;
        const h = /^#{1,4}\s+(.*)$/.exec(l);
        if (h) return <h4 key={i} className="mt-1 font-semibold text-fg-strong">{inline(h[1])}</h4>;
        const b = /^\s*[-*]\s+(.*)$/.exec(l);
        if (b) return (
          <div key={i} className="flex gap-2">
            <span className="mt-[7px] h-1 w-1 shrink-0 rounded-full bg-accent" />
            <span>{inline(b[1])}</span>
          </div>
        );
        return <p key={i}>{inline(l)}</p>;
      })}
    </div>
  );
}
