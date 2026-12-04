import type { MavenModule, MavenRunRequest } from './types';

/** Fases del ciclo de vida por defecto de Maven, en el orden del panel de IntelliJ. */
export const LIFECYCLE = ['clean', 'validate', 'compile', 'test', 'package', 'verify', 'install', 'site', 'deploy'] as const;

/** Combinaciones del menú contextual de un módulo. */
export const QUICK_GOALS: string[][] = [['clean', 'install'], ['clean', 'package']];
export const SPRING_RUN = 'spring-boot:run';

export const moduleKey = (root: string, dir: string) => `${root}::${dir}`;

/** Divide un texto libre ("clean install -DskipTests") en tokens. */
export function splitGoalInput(text: string): string[] {
  return text.split(/\s+/).filter(Boolean);
}

/** Caracteres que el backend acepta en un argumento (la línea pasa por un shell). */
export function isSafeToken(t: string): boolean {
  return /^[\p{L}\p{N}_.:=,/@+![\]-]+$/u.test(t);
}

/** Primer token no permitido o `null` si el texto es válido. Texto vacío = inválido (`''`). */
export function invalidToken(text: string): string | null {
  const toks = splitGoalInput(text);
  if (toks.length === 0) return '';
  return toks.find((t) => !isSafeToken(t)) ?? null;
}

/** Efectivo = override del usuario o `activeByDefault`. Devuelve los `-P` a pasar (`id` activa, `!id` desactiva). */
export function profileArgs(profiles: MavenModule['profiles'], overrides: Record<string, boolean>): string[] {
  const out: string[] = [];
  for (const p of profiles) {
    const eff = overrides[p.id] ?? p.activeByDefault;
    if (eff && !p.activeByDefault) out.push(p.id);
    else if (!eff && p.activeByDefault) out.push(`!${p.id}`);
  }
  return out;
}

/** Línea equivalente de consola (vista previa; el backend arma la real y valida). */
export function commandPreview(req: MavenRunRequest, exe = 'mvn'): string {
  const parts = [exe, '-B'];
  if (req.offline) parts.push('-o');
  if (req.skipTests) parts.push('-DskipTests');
  if (req.profiles.length) parts.push('-P', req.profiles.join(','));
  parts.push(...req.goals.flatMap(splitGoalInput));
  return parts.join(' ');
}

/** Añade `goals` al historial del módulo (más reciente primero, sin duplicados, máx. `max`). */
export function pushRecent(list: string[], goals: string, max = 8): string[] {
  const g = splitGoalInput(goals).join(' ');
  if (!g) return list;
  return [g, ...list.filter((x) => x !== g)].slice(0, max);
}

/** Árbol de módulos: raíces = los que ningún otro declara en `<modules>`; los Spring Boot arrancables primero. */
export interface ModuleNode { module: MavenModule; children: ModuleNode[] }
export function buildModuleTree(modules: MavenModule[], isService: (m: MavenModule) => boolean): ModuleNode[] {
  const byDir = new Map(modules.map((m) => [m.dir, m]));
  const childDirs = new Set<string>();
  for (const m of modules) for (const c of m.children) if (byDir.has(c) && c !== m.dir) childDirs.add(c);
  const seen = new Set<string>();
  const build = (m: MavenModule): ModuleNode => {
    seen.add(m.dir);
    return {
      module: m,
      children: m.children
        .map((c) => byDir.get(c))
        .filter((c): c is MavenModule => !!c && !seen.has(c.dir))
        .map(build),
    };
  };
  const tops = modules.filter((m) => !childDirs.has(m.dir)).map(build);
  for (const m of modules) if (!seen.has(m.dir)) tops.push(build(m)); // ciclos raros: no perder módulos
  const rank = (n: ModuleNode) => (isService(n.module) ? 0 : 1);
  return tops.map((t, i) => ({ t, i })).sort((a, b) => rank(a.t) - rank(b.t) || a.i - b.i).map((x) => x.t);
}

/** Quita el prefijo de la raíz de una ruta de servicio si es absoluta (los servicios de la app llevan `cwd` relativo). */
export function relativeDir(root: string, cwd: string): string {
  const n = (s: string) => s.replace(/\\/g, '/').replace(/\/+$/, '');
  const r = n(root);
  let c = n(cwd);
  if (c === r) return '';
  if (c.startsWith(r + '/')) c = c.slice(r.length + 1);
  return c.replace(/^\.\//, '');
}
