// Utilidades puras del visor de logs: stacktraces Java/Kotlin, líneas JSON y «puerto en uso».

export interface StackFrame {
  /** Clase completa del frame (puede incluir `$Inner`). */
  className: string;
  /** `Bar.java`. */
  file: string;
  line: number;
  /** Sufijo de ruta a buscar: `com/foo/Bar.java`. */
  pathSuffix: string;
  /** Rango (índices en el texto) de `(Bar.java:12)`, para pintarlo como enlace. */
  start: number;
  end: number;
}

const STACK_RE = /^\s*at\s+([\w$.]+)\.[\w$<>]+\(([\w$]+\.(?:java|kt)):(\d+)\)/;

export function parseStackFrame(text: string): StackFrame | null {
  const m = STACK_RE.exec(text);
  if (!m) return null;
  const className = m[1];
  const file = m[2];
  const dot = className.lastIndexOf('.');
  const pkg = dot >= 0 ? className.slice(0, dot).replace(/\./g, '/') : '';
  const linkText = `(${file}:${m[3]})`;
  const end = m[0].length;
  return {
    className,
    file,
    line: Number(m[3]),
    pathSuffix: pkg ? `${pkg}/${file}` : file,
    start: end - linkText.length,
    end,
  };
}

/** Elige la ruta que termina en `pathSuffix` (separadores / o \). */
export function pickBySuffix(paths: readonly string[], pathSuffix: string): string | null {
  const suf = '/' + pathSuffix.replace(/[\\]/g, '/');
  for (const p of paths) {
    const n = '/' + p.replace(/[\\]/g, '/');
    if (n.endsWith(suf)) return p;
  }
  return null;
}

const MAX_JSON = 64 * 1024;

/** Si la línea es un objeto/array JSON válido (≤ 64 KB) devuelve su versión indentada. */
export function parseJsonLine(text: string): string | null {
  const t = text.trim();
  if (t.length < 2 || t.length > MAX_JSON) return null;
  const c = t[0];
  if (c !== '{' && c !== '[') return null;
  try {
    const v: unknown = JSON.parse(t);
    if (v === null || typeof v !== 'object') return null;
    return JSON.stringify(v, null, 2);
  } catch {
    return null;
  }
}

const PORT_RES = [/Port (\d+) was already in use/i, /Address already in use.*?:(\d+)/i, /EADDRINUSE.*?:(\d+)/];

/** Puerto de un error «puerto en uso» o `null`. */
export function detectPortInUse(text: string): number | null {
  for (const re of PORT_RES) {
    const m = re.exec(text);
    if (m) {
      const p = Number(m[1]);
      if (p > 0 && p < 65536) return p;
    }
  }
  return null;
}
