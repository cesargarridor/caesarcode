/** Detección de nombres de tablas DynamoDB en application.yml/.properties y beans del SDK enhanced. */
export interface DynamoTable {
  /** Línea (1-based) donde colocar el marcador. */
  line: number;
  table: string;
}

const TABLE_KEY = /table[-_.]?name|tablename|^table$/i;

function plainValue(v: string): string | null {
  let s = v.trim().replace(/\s+#.*$/, '').replace(/^["']|["']$/g, '').trim();
  const ph = /^\$\{[^:}]*:([^}]*)\}$/.exec(s);
  if (ph) s = ph[1].trim();
  if (!s || s.includes('${')) return null;
  return /^[A-Za-z0-9_.\-]{3,255}$/.test(s) ? s : null;
}

export function dynamoTablesFromConfig(text: string): DynamoTable[] {
  const out: DynamoTable[] = [];
  text.split(/\r?\n/).forEach((raw, i) => {
    if (/^\s*(#|!|$)/.test(raw)) return;
    const m = /^\s*(?:-\s+)?["']?([\w.\-]+)["']?\s*[:=]\s*(.*)$/.exec(raw);
    if (!m) return;
    const key = m[1].split('.').pop() ?? m[1];
    if (!TABLE_KEY.test(key) && !(/table/i.test(m[1]) && /name/i.test(m[1]))) return;
    const v = plainValue(m[2]);
    if (v) out.push({ line: i + 1, table: v });
  });
  return out;
}

export function dynamoTablesFromJava(text: string): DynamoTable[] {
  const out: DynamoTable[] = [];
  const re = /@DynamoDbBean\b/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text))) {
    const line = text.slice(0, m.index).split('\n').length;
    const rest = text.slice(m.index);
    const cls = /\bclass\s+(\w+)[^{]*\{/.exec(rest);
    if (!cls) continue;
    const header = rest.slice(0, cls.index);
    const ann = /@DynamoDbTable\s*\(\s*(?:\w+\s*=\s*)?"([^"]+)"/.exec(header);
    const body = rest.slice(cls.index + cls[0].length);
    const konst = /\bTABLE_NAME\s*=\s*"([^"]+)"/.exec(body);
    out.push({ line, table: ann?.[1] ?? konst?.[1] ?? cls[1] });
  }
  return out;
}

export function findDynamoTables(path: string, text: string): DynamoTable[] {
  const lower = path.toLowerCase();
  if (lower.endsWith('.java')) return dynamoTablesFromJava(text);
  if (/\.(ya?ml|properties)$/.test(lower)) return dynamoTablesFromConfig(text);
  return [];
}

export function dynamoDeepLink(table: string): string {
  return `caesardb://table/${encodeURIComponent(table)}`;
}
