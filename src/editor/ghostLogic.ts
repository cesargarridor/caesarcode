// Lógica pura del autocompletado fantasma (sin CodeMirror ni IPC): contexto FIM y trozos de aceptación.
import type { AiProvider, AiStatus } from '../lib/types';
import { extOf } from '../lib/paths';

export const PREFIX_LINES = 100;
export const SUFFIX_LINES = 30;
export const DEBOUNCE_MS = 280;

export const PROVIDER_LABEL: Record<AiProvider, string> = {
  off: 'Desactivado',
  copilot: 'GitHub Copilot',
  gemini: 'Google Gemini',
  ollama: 'Ollama',
  openai: 'OpenAI',
  claude: 'Claude',
};
/** Nombre corto para la pill del editor y la barra de estado. */
export const PROVIDER_SHORT: Record<AiProvider, string> = {
  off: 'Off', copilot: 'Copilot', gemini: 'Gemini', ollama: 'Ollama', openai: 'OpenAI', claude: 'Claude',
};

const LANG: Record<string, string> = {
  ts: 'typescript', tsx: 'typescriptreact', js: 'javascript', jsx: 'javascriptreact', mjs: 'javascript', cjs: 'javascript',
  py: 'python', rs: 'rust', java: 'java', kt: 'kotlin', go: 'go', json: 'json', yml: 'yaml', yaml: 'yaml',
  md: 'markdown', html: 'html', css: 'css', scss: 'scss', xml: 'xml', sql: 'sql', sh: 'shellscript', toml: 'toml',
  c: 'c', h: 'c', cpp: 'cpp', cs: 'csharp', rb: 'ruby', php: 'php', swift: 'swift', vue: 'vue',
};
export function languageName(path: string): string {
  const e = extOf(path);
  return (e && LANG[e]) || e || 'plaintext';
}

/** Mínimo de lo que necesitamos del documento (lo cumple el `Text` de CodeMirror). */
export interface DocLike {
  lines: number;
  line(n: number): { from: number; to: number; number: number };
  sliceString(from: number, to?: number): string;
}

/** ~100 líneas de prefijo hasta el cursor y ~30 de sufijo desde el cursor. */
export function buildContext(doc: DocLike, pos: number): { prefix: string; suffix: string; line: number; character: number } {
  const cur = doc.line(findLine(doc, pos));
  const first = doc.line(Math.max(1, cur.number - PREFIX_LINES));
  const last = doc.line(Math.min(doc.lines, cur.number + SUFFIX_LINES));
  return {
    prefix: doc.sliceString(first.from, pos),
    suffix: doc.sliceString(pos, last.to),
    line: cur.number - 1,
    character: pos - cur.from,
  };
}

function findLine(doc: DocLike, pos: number): number {
  let lo = 1, hi = doc.lines;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (doc.line(mid).from <= pos) lo = mid; else hi = mid - 1;
  }
  return lo;
}

/** Primera línea del fantasma (con su salto de línea inicial si el texto empieza por uno) y el resto. */
export function splitFirstLine(text: string): { chunk: string; rest: string } {
  const from = text.startsWith('\n') ? 1 : 0;
  const i = text.indexOf('\n', from);
  return i < 0 ? { chunk: text, rest: '' } : { chunk: text.slice(0, i), rest: text.slice(i) };
}

/** Normaliza lo que llega de Rust: sin texto vacío ni solo espacios. */
export function usableSuggestion(text: string | null | undefined): string | null {
  return text && text.trim().length > 0 ? text.replace(/\r\n/g, '\n') : null;
}

/** Texto humano de un estado de proveedor (ajustes y barra de estado). */
export function describeStatus(s: AiStatus | null): string {
  if (!s) return '';
  switch (s.state) {
    case 'ready': return 'Conexión correcta.';
    case 'notSignedIn': return 'Falta iniciar sesión o la clave no es válida.';
    case 'noCopilotAccess': return 'Esta cuenta de GitHub no tiene acceso a Copilot.';
    case 'quotaExceeded': return 'Se agotó la cuota del proveedor.';
    case 'error': return s.message;
  }
}
