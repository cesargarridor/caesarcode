/** Rangos de valores secretos en .env / .properties / .yml / .yaml. Puro: sin dependencias de CodeMirror. */
export interface SecretRange { from: number; to: number }

const SECRET_KEY = /password|passwd|secret|token|api[-_]?key|aws_secret_access_key|aws_access_key_id|credentials/i;

export function secretExt(path: string): 'env' | 'properties' | 'yaml' | null {
  const name = path.split(/[\\/]/).pop()?.toLowerCase() ?? '';
  if (name === '.env' || name.startsWith('.env.') || name.endsWith('.env')) return 'env';
  if (name.endsWith('.properties')) return 'properties';
  if (name.endsWith('.yml') || name.endsWith('.yaml')) return 'yaml';
  return null;
}

export function secretRanges(text: string, ext: 'env' | 'properties' | 'yaml'): SecretRange[] {
  const out: SecretRange[] = [];
  let offset = 0;
  for (const raw of text.split('\n')) {
    const lineStart = offset;
    offset += raw.length + 1;
    const line = raw.endsWith('\r') ? raw.slice(0, -1) : raw;
    if (/^\s*(#|!|\/\/|$)/.test(line)) continue;
    let m: RegExpExecArray | null;
    if (ext === 'env') m = /^(\s*(?:export\s+)?)([A-Za-z_][\w.\-]*)(\s*=\s*)(.*)$/.exec(line);
    else if (ext === 'properties') m = /^(\s*)([^\s#!=:]+)(\s*[=:]\s*)(.*)$/.exec(line);
    else m = /^(\s*(?:-\s+)?)(["']?[\w.\-\/]+["']?)(\s*:[ \t]+)(.*)$/.exec(line);
    if (!m) continue;
    const key = m[2].replace(/^["']|["']$/g, '');
    if (!SECRET_KEY.test(key)) continue;
    let value = m[4];
    if (ext !== 'properties') {
      // Quita comentario final solo en valores sin comillas.
      if (!/^["']/.test(value)) value = value.replace(/\s+#.*$/, '');
    }
    value = value.replace(/\s+$/, '');
    if (!value || /^[|>][+-]?\d*$/.test(value)) continue;
    const from = lineStart + m[1].length + m[2].length + m[3].length;
    out.push({ from, to: from + value.length });
  }
  return out;
}
