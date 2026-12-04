import type { Completion } from '@codemirror/autocomplete';

const JAVA_KEYWORDS = new Set((
  'abstract assert boolean break byte case catch char class const continue default do double else enum extends final finally float for goto if implements import instanceof int interface long native new package private protected public return short static strictfp super switch synchronized this throw throws transient try void volatile while var record true false null String Object'
).split(' '));

const IDENT = /[A-Za-z_$][\w$]*/g;
// `Tipo<...> nombre` seguido de ; = , ) o fin de línea: campos, variables locales y parámetros.
const DECL = /\b(?:[A-Z][\w$]*|int|long|double|float|boolean|char|byte|short|var)(?:<[^<>;(){}]*(?:<[^<>;(){}]*>[^<>;(){}]*)*>)?(?:\[\])*\s+([a-z_$][\w$]*)\s*(?=[;=,)]|$)/gm;

/**
 * Símbolos del propio archivo (campos, locales, parámetros y demás identificadores) para completar
 * cuando jdtls aún no está listo o no los devuelve. `skipFrom..skipTo` es la palabra que se está escribiendo.
 */
export function collectLocalSymbols(text: string, skipFrom: number, skipTo: number): Completion[] {
  const src = text.slice(0, skipFrom) + ' ' + text.slice(skipTo);
  const declared = new Set<string>();
  for (const m of src.matchAll(DECL)) if (!JAVA_KEYWORDS.has(m[1])) declared.add(m[1]);
  const out = new Map<string, Completion>();
  for (const name of declared) {
    out.set(name, { label: name, type: 'variable', detail: 'archivo actual', boost: 20 });
  }
  for (const m of src.matchAll(IDENT)) {
    const w = m[0];
    if (w.length < 3 || out.has(w) || JAVA_KEYWORDS.has(w)) continue;
    out.set(w, { label: w, type: 'text', boost: -20 });
  }
  return [...out.values()];
}
