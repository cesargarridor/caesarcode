/** Lectura ligera de endpoints Spring (@XxxMapping) a partir del texto Java. Sin parser completo. */
export interface SpringEndpoint {
  /** Línea (1-based) de la anotación. */
  line: number;
  method: 'GET' | 'POST' | 'PUT' | 'DELETE' | 'PATCH';
  /** Ruta completa: prefijo de clase + ruta del método, siempre con `/` inicial. */
  path: string;
}

const ANN = /@(Get|Post|Put|Delete|Patch|Request)Mapping\b/g;
const VERB: Record<string, SpringEndpoint['method']> = { Get: 'GET', Post: 'POST', Put: 'PUT', Delete: 'DELETE', Patch: 'PATCH' };

/** Devuelve el contenido entre paréntesis que empieza en `i` (que debe apuntar a `(`), respetando cadenas. */
function balanced(text: string, i: number): { body: string; end: number } | null {
  if (text[i] !== '(') return null;
  let depth = 0;
  let inStr = false;
  for (let j = i; j < text.length; j++) {
    const c = text[j];
    if (inStr) {
      if (c === '\\') j++;
      else if (c === '"') inStr = false;
    } else if (c === '"') inStr = true;
    else if (c === '(') depth++;
    else if (c === ')' && --depth === 0) return { body: text.slice(i + 1, j), end: j + 1 };
  }
  return null;
}

/** Primer literal de ruta de los argumentos: `"/x"`, `value = "/x"`, `path = {"/x"}`. */
export function firstPath(args: string): string {
  const named = /\b(?:value|path)\s*=\s*\{?\s*"((?:[^"\\]|\\.)*)"/.exec(args);
  if (named) return named[1];
  const bare = /^\s*\{?\s*"((?:[^"\\]|\\.)*)"/.exec(args);
  return bare ? bare[1] : '';
}

export function joinPaths(...parts: string[]): string {
  const segs = parts.flatMap((p) => p.split('/')).filter(Boolean);
  return '/' + segs.join('/');
}

export function parseSpringEndpoints(text: string): SpringEndpoint[] {
  const out: SpringEndpoint[] = [];
  let prefix = '';
  ANN.lastIndex = 0;
  let m: RegExpExecArray | null;
  while ((m = ANN.exec(text))) {
    // Ignora menciones dentro de comentarios de línea.
    const ls = text.lastIndexOf('\n', m.index) + 1;
    if (/\/\/|^\s*\*/.test(text.slice(ls, m.index))) continue;
    let j = m.index + m[0].length;
    while (text[j] === ' ' || text[j] === '\t') j++;
    const call = balanced(text, j);
    const args = call?.body ?? '';
    const after = call ? call.end : j;
    const line = text.slice(0, m.index).split('\n').length;
    const kind = m[1];
    if (kind === 'Request') {
      // ¿Anotación de clase? Lo siguiente hasta `{` o `;` contiene class/interface.
      const rest = text.slice(after, after + 400);
      const stop = rest.search(/[{;]/);
      const decl = stop < 0 ? rest : rest.slice(0, stop);
      if (/\b(class|interface|record)\b/.test(decl)) {
        prefix = firstPath(args);
        continue;
      }
      const rm = /RequestMethod\.(GET|POST|PUT|DELETE|PATCH)/.exec(args);
      out.push({ line, method: (rm?.[1] as SpringEndpoint['method']) ?? 'GET', path: joinPaths(prefix, firstPath(args)) });
    } else {
      out.push({ line, method: VERB[kind], path: joinPaths(prefix, firstPath(args)) });
    }
  }
  return out;
}

export interface ServerConfig { port?: number; contextPath?: string }

/** Valor con posible placeholder `${X:def}` -> def. */
function plain(v: string): string {
  let s = v.trim().replace(/\s+#.*$/, '').replace(/^["']|["']$/g, '');
  const ph = /^\$\{[^:}]*:([^}]*)\}$/.exec(s);
  if (ph) s = ph[1];
  return s.trim();
}

/** Lee `server.port` y `server.servlet.context-path` de application.yml/.yaml/.properties. */
export function parseServerConfig(text: string, ext: string): ServerConfig {
  const flat: Record<string, string> = {};
  if (ext === 'properties') {
    for (const raw of text.split(/\r?\n/)) {
      const m = /^\s*([^\s#!=:]+)\s*[=:]\s*(.*)$/.exec(raw);
      if (m) flat[m[1]] = m[2];
    }
  } else {
    const stack: { indent: number; key: string }[] = [];
    for (const raw of text.split(/\r?\n/)) {
      if (/^\s*(#|$)/.test(raw)) continue;
      if (/^---/.test(raw)) { stack.length = 0; continue; }
      const m = /^(\s*)([\w.\-]+)\s*:\s*(.*)$/.exec(raw);
      if (!m) continue;
      const indent = m[1].length;
      while (stack.length && stack[stack.length - 1].indent >= indent) stack.pop();
      const path = [...stack.map((s) => s.key), m[2]].join('.');
      if (m[3].trim() === '' || m[3].trim().startsWith('#')) stack.push({ indent, key: m[2] });
      else flat[path] = m[3];
    }
  }
  const out: ServerConfig = {};
  if (flat['server.port'] !== undefined) {
    const n = Number(plain(flat['server.port']));
    if (Number.isInteger(n) && n > 0 && n < 65536) out.port = n;
  }
  const cp = flat['server.servlet.context-path'] ?? flat['server.servlet.contextPath'];
  if (cp !== undefined) {
    const v = plain(cp);
    if (v && v !== '/') out.contextPath = v;
  }
  return out;
}

export function buildUrl(port: number, contextPath: string | undefined, path: string): string {
  return `http://localhost:${port}${contextPath ? joinPaths(contextPath) : ''}${path === '/' ? '' : path}` || `http://localhost:${port}`;
}
