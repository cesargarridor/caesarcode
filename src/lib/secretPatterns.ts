import type { SecretRange } from './secretRanges';

/** Secretos reconocibles por su forma, en cualquier tipo de archivo (claves de AWS, tokens, claves privadas). */
const PATTERNS: RegExp[] = [
  /\b(?:AKIA|ASIA|AGPA|AIDA|AROA|AIPA|ANPA|ANVA)[0-9A-Z]{16}\b/g,
  /aws_?secret_?access_?key["']?\s*[=:]\s*["']?([A-Za-z0-9/+=]{40})/gi,
  /aws_?session_?token["']?\s*[=:]\s*["']?([A-Za-z0-9/+=]{100,})/gi,
  /\bgh[pousr]_[A-Za-z0-9]{36,}\b/g,
  /\bxox[baprs]-[A-Za-z0-9-]{10,}/g,
  /\bAIza[0-9A-Za-z_-]{35}\b/g,
];

/** Por encima de este tamaño no se escanea (el difuminado es una ayuda visual, no debe frenar el editor). */
const MAX_SCAN = 1_500_000;

export function patternSecretRanges(text: string): SecretRange[] {
  if (text.length > MAX_SCAN) return [];
  const out: SecretRange[] = [];
  for (const re of PATTERNS) {
    re.lastIndex = 0;
    let m: RegExpExecArray | null;
    while ((m = re.exec(text))) {
      // Si hay grupo de captura se difumina solo el valor; si no, todo el match.
      const v = m[1] ?? m[0];
      const from = m.index + m[0].lastIndexOf(v);
      out.push({ from, to: from + v.length });
      if (m[0].length === 0) re.lastIndex++;
    }
  }
  // PEM: del encabezado a la línea END (o hasta el final).
  const pem = /-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z ]*PRIVATE KEY-----|$)/g;
  let m: RegExpExecArray | null;
  while ((m = pem.exec(text))) out.push({ from: m.index, to: m.index + m[0].length });
  return out.sort((a, b) => a.from - b.from);
}

/** Une rangos solapados (CodeMirror exige rangos ordenados y sin retroceder). */
export function mergeRanges(rs: SecretRange[]): SecretRange[] {
  const s = [...rs].sort((a, b) => a.from - b.from || a.to - b.to);
  const out: SecretRange[] = [];
  for (const r of s) {
    const last = out[out.length - 1];
    if (last && r.from <= last.to) last.to = Math.max(last.to, r.to);
    else out.push({ ...r });
  }
  return out;
}
