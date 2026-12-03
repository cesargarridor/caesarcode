import type { FileDiff } from './types';

/** Parche válido para `git apply --recount` con UN hunk de `diff` (cabecera + hunk). */
export function hunkPatch(diff: FileDiff, index: number): string {
  const h = diff.hunks[index];
  if (!h) return '';
  let p = diff.header.endsWith('\n') || diff.header === '' ? diff.header : diff.header + '\n';
  p += h.header + '\n';
  for (const l of h.lines) {
    p += l.kind === '\\' ? '\\ ' : l.kind;
    p += l.text + '\n';
  }
  return p;
}

/** Cuenta líneas añadidas/eliminadas de un diff. */
export function diffStats(diff: FileDiff): { additions: number; deletions: number } {
  let additions = 0;
  let deletions = 0;
  for (const h of diff.hunks) {
    for (const l of h.lines) {
      if (l.kind === '+') additions++;
      else if (l.kind === '-') deletions++;
    }
  }
  return { additions, deletions };
}

/**
 * Parche con solo las líneas `fromLine..toLine` (índices dentro de `diff.hunks[hunk].lines`, ambos incluidos)
 * de un hunk, para `git apply --recount`.
 * - `reverse = false` (stage): las `+` no elegidas se omiten y las `-` no elegidas pasan a contexto.
 * - `reverse = true` (unstage/discard, se aplica con -R): las `-` no elegidas se omiten y las `+` no elegidas pasan a contexto.
 * Devuelve `''` si la selección no contiene ningún cambio.
 */
export function linesPatch(diff: FileDiff, hunk: number, fromLine: number, toLine: number, reverse = false): string {
  const h = diff.hunks[hunk];
  if (!h) return '';
  const lo = Math.min(fromLine, toLine);
  const hi = Math.max(fromLine, toLine);
  const out: string[] = [];
  let oldN = 0;
  let newN = 0;
  let changes = 0;
  let lastKept = true;
  h.lines.forEach((l, i) => {
    if (l.kind === '\\') {
      if (lastKept && out.length) out.push('\\ ' + l.text);
      return;
    }
    const selected = i >= lo && i <= hi;
    let kind: ' ' | '+' | '-' | null = l.kind;
    if (l.kind === '+' && !selected) kind = reverse ? ' ' : null;
    else if (l.kind === '-' && !selected) kind = reverse ? null : ' ';
    lastKept = kind !== null;
    if (kind === null) return;
    if (kind !== ' ') changes++;
    if (kind !== '+') oldN++;
    if (kind !== '-') newN++;
    out.push(kind + l.text);
  });
  if (changes === 0) return '';
  const ctx = h.header.replace(/^@@[^@]*@@/, '').trimEnd();
  const head = `@@ -${h.oldStart},${oldN} +${h.newStart},${newN} @@${ctx}`;
  const header = diff.header.endsWith('\n') || diff.header === '' ? diff.header : diff.header + '\n';
  return header + head + '\n' + out.join('\n') + '\n';
}
