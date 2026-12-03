// Lógica pura del depurador (sin React ni IPC): testeable con vitest.
import type { DapVariable, RunKind, ServiceKind } from './types';

export interface InlineValue { line: number; text: string }

const IDENT = /[A-Za-z_$][\w$]*/g;
const MAX_VALUE = 40;

/** Quita comentarios `//` `#` y el contenido de los strings para no pintar valores sobre texto. */
function codeOnly(line: string): string {
  let out = '';
  let quote: string | null = null;
  for (let i = 0; i < line.length; i++) {
    const c = line[i];
    if (quote) {
      if (c === '\\') i++;
      else if (c === quote) quote = null;
      continue;
    }
    if (c === '"' || c === "'" || c === '`') {
      quote = c;
      continue;
    }
    if (c === '#' || (c === '/' && line[i + 1] === '/')) break;
    out += c;
  }
  return out;
}

function shortValue(v: string): string {
  const one = v.replace(/\s+/g, ' ').trim();
  return one.length > MAX_VALUE ? `${one.slice(0, MAX_VALUE - 1)}…` : one;
}

/**
 * Valores en línea (como IntelliJ): para cada línea ya ejecutada de la función actual (hasta `current`),
 * `x = 5, name = "ana"` al final de la línea. `lines` es el documento (índice 0 = línea 1).
 */
export function computeInline(lines: string[], vars: DapVariable[], current: number, window = 40): InlineValue[] {
  const byName = new Map<string, string>();
  for (const v of vars) {
    if (v.name.startsWith('__') || v.name.startsWith('(') || v.name === 'this' || v.name === 'self') continue;
    if (/^<(function|module|class|built-in)/i.test(v.value) || /^(function|class)\b/.test(v.value)) continue;
    byName.set(v.name, v.value);
  }
  if (byName.size === 0) return [];
  const out: InlineValue[] = [];
  const first = Math.max(1, current - window);
  for (let n = first; n <= Math.min(current, lines.length); n++) {
    const seen = new Set<string>();
    const parts: string[] = [];
    for (const m of codeOnly(lines[n - 1]).matchAll(IDENT)) {
      const name = m[0];
      // `obj.campo` no es la variable `campo`.
      const before = m.index! > 0 ? lines[n - 1][m.index! - 1] : '';
      if (before === '.' || seen.has(name) || !byName.has(name)) continue;
      seen.add(name);
      parts.push(`${name} = ${shortValue(byName.get(name)!)}`);
    }
    if (parts.length) out.push({ line: n, text: parts.join(', ') });
  }
  return out;
}

/** Id del adaptador que corresponde a un tipo de configuración de Run. */
export function adapterForRunKind(kind: RunKind | ServiceKind | string): 'python' | 'node' | 'java' | null {
  switch (kind) {
    case 'python':
      return 'python';
    case 'node':
      return 'node';
    case 'springBoot':
    case 'maven':
    case 'gradle':
    case 'java':
      return 'java';
    default:
      return null;
  }
}

/** Adaptador para depurar un archivo suelto (Current File) según su extensión. */
export function adapterForFile(path: string): 'python' | 'node' | 'java' | null {
  const m = /\.([A-Za-z0-9]+)$/.exec(path);
  switch (m?.[1].toLowerCase()) {
    case 'py':
      return 'python';
    case 'js':
    case 'mjs':
    case 'cjs':
    case 'ts':
    case 'mts':
    case 'cts':
      return 'node';
    case 'java':
      return 'java';
    default:
      return null;
  }
}

/** Texto de la condición de un breakpoint para mostrar en listas/tooltips. */
export function describeBreakpoint(b: { condition?: string | null; hitCondition?: string | null; logMessage?: string | null }): string {
  const parts: string[] = [];
  if (b.logMessage) parts.push(`Log: ${b.logMessage}`);
  if (b.condition) parts.push(`Condición: ${b.condition}`);
  if (b.hitCondition) parts.push(`Hit count: ${b.hitCondition}`);
  return parts.join(' · ');
}

/** Resume el motivo de la parada para la cabecera del panel. */
export function stopReasonText(reason: string, description?: string | null, text?: string | null): string {
  if (description) return text ? `${description}: ${text}` : description;
  switch (reason) {
    case 'breakpoint':
      return 'Detenido en un punto de ruptura';
    case 'step':
      return 'Paso completado';
    case 'pause':
      return 'En pausa';
    case 'exception':
      return text ? `Excepción: ${text}` : 'Excepción';
    case 'entry':
      return 'Entrada del programa';
    default:
      return reason;
  }
}
