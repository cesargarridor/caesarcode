import { dirname, isSameOrInside, rootFor } from './paths';
import { fsReadFile } from './ipc';
import { useWorkspace } from '../store/workspace';

/** Ficheros de entorno que se miran en cada carpeta, de más a menos específico. */
export const ENV_FILE_NAMES = ['.env', '.env.local', '.env.dev', '.env.development', '.env.prod', '.env.production'];

/** `AWS_REGION`, `DYNAMODB_TABLE`, `SPRING_PROFILES_ACTIVE`: mayúsculas, dígitos y `_`, 3+ caracteres. */
export function looksLikeEnvKey(word: string): boolean {
  return /^[A-Z][A-Z0-9_]{2,}$/.test(word);
}

/** Línea (1-based) y columna del valor donde `.env` define `key` (`KEY=…` o `export KEY=…`); null si no la define. */
export function findKeyInEnvText(text: string, key: string): { line: number; column: number } | null {
  const lines = text.split(/\r?\n/);
  const re = new RegExp('^(\\s*(?:export\\s+)?' + key.replace(/[^A-Za-z0-9_]/g, '') + '\\s*=\\s*)');
  for (let i = 0; i < lines.length; i++) {
    const m = re.exec(lines[i]);
    if (m) return { line: i + 1, column: m[1].length };
  }
  return null;
}

/** Carpetas donde buscar `.env` para `file`: la del fichero y sus padres hasta la raíz del workspace. */
export function envSearchDirs(file: string, rootPath: string | null): string[] {
  const out: string[] = [];
  let dir = dirname(file);
  for (let i = 0; i < 12 && dir; i++) {
    if (rootPath && !isSameOrInside(rootPath, dir)) break;
    out.push(dir);
    if (rootPath && dir === rootPath) break;
    const up = dirname(dir);
    if (!up || up === dir) break;
    dir = up;
  }
  return out;
}

/** Busca la definición de la variable `key` en los `.env` cercanos a `file`. */
export async function findEnvDefinition(file: string, key: string): Promise<{ path: string; line: number; column: number } | null> {
  const roots = useWorkspace.getState().roots;
  const root = rootFor(roots, file)?.path ?? null;
  const sep = file.includes('\\') ? '\\' : '/';
  for (const dir of envSearchDirs(file, root)) {
    for (const name of ENV_FILE_NAMES) {
      const path = dir.replace(/[\\/]+$/, '') + sep + name;
      try {
        const f = await fsReadFile(path);
        if (f.isBinary) continue;
        const hit = findKeyInEnvText(f.text, key);
        if (hit) return { path, ...hit };
      } catch {
        /* no existe o no se puede leer: siguiente candidato */
      }
    }
  }
  return null;
}
