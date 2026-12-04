import { LIFECYCLE, buildModuleTree, moduleKey, type ModuleNode } from './maven';
import type { MavenDependency, MavenModule } from './types';

export type RowKind = 'root' | 'module' | 'group' | 'goal' | 'plugin' | 'pgoal' | 'dep' | 'profile' | 'action' | 'note';
export type GroupKind = 'profiles' | 'lifecycle' | 'plugins' | 'deps';

export interface Row {
  id: string;
  kind: RowKind;
  depth: number;
  label: string;
  detail?: string;
  root: string;
  mod?: MavenModule;
  /** Goal o fase a ejecutar (`goal`/`pgoal`). */
  goal?: string;
  group?: GroupKind;
  expandable: boolean;
  expanded: boolean;
  /** Perfil: estado efectivo. */
  checked?: boolean;
  /// Módulo arrancable (Services/Run).
  service?: boolean;
  tone?: 'danger' | 'muted';
}

export type DepsView = { status: 'loading' } | { status: 'ok'; deps: MavenDependency[] } | { status: 'error'; message: string } | undefined;

export interface RowsInput {
  /** Raíces con su nombre, en orden. */
  roots: { path: string; name: string }[];
  projects: Record<string, MavenModule[]>;
  expanded: Record<string, boolean>;
  services: (root: string) => Set<string>;
  profiles: Record<string, Record<string, boolean>>;
  deps: Record<string, DepsView>;
}

export const rowId = (root: string, dir: string, ...rest: string[]) => [moduleKey(root, dir), ...rest].join('\u0001');

/** Ids de todas las filas expandibles de nivel módulo (para "Expandir todo"). */
export function allExpandableIds(input: RowsInput): string[] {
  const out: string[] = [];
  for (const r of input.roots) for (const m of input.projects[r.path] ?? []) {
    out.push(rowId(r.path, m.dir), rowId(r.path, m.dir, 'lifecycle'), rowId(r.path, m.dir, 'plugins'), rowId(r.path, m.dir, 'deps'));
    if (m.profiles.length) out.push(rowId(r.path, m.dir, 'profiles'));
    for (const p of m.plugins) if (p.goals.length) out.push(rowId(r.path, m.dir, 'plugin', p.artifactId));
  }
  return out;
}

export function buildRows(input: RowsInput): Row[] {
  const rows: Row[] = [];
  const withProjects = input.roots.filter((r) => (input.projects[r.path] ?? []).length > 0);
  const showRoots = withProjects.length > 1;
  const isOpen = (id: string) => !!input.expanded[id];

  const pushModule = (root: string, node: ModuleNode, depth: number, services: Set<string>) => {
    const m = node.module;
    const id = rowId(root, m.dir);
    const open = isOpen(id);
    const service = services.has(m.dir);
    rows.push({ id, kind: 'module', depth, label: m.name, detail: m.packaging === 'pom' ? 'pom' : undefined, root, mod: m, expandable: true, expanded: open, service, tone: m.error ? 'danger' : undefined });
    if (!open) return;
    if (m.error) {
      rows.push({ id: rowId(root, m.dir, 'error'), kind: 'note', depth: depth + 1, label: m.error, root, mod: m, expandable: false, expanded: false, tone: 'danger' });
    }
    const ov = input.profiles[moduleKey(root, m.dir)] ?? {};
    if (m.profiles.length) {
      const gid = rowId(root, m.dir, 'profiles');
      const g = isOpen(gid);
      rows.push({ id: gid, kind: 'group', group: 'profiles', depth: depth + 1, label: 'Profiles', root, mod: m, expandable: true, expanded: g });
      if (g) {
        for (const p of m.profiles) {
          rows.push({ id: rowId(root, m.dir, 'profile', p.id), kind: 'profile', depth: depth + 2, label: p.id, detail: p.activeByDefault ? 'por defecto' : undefined, root, mod: m, expandable: false, expanded: false, checked: ov[p.id] ?? p.activeByDefault });
        }
      }
    }
    const lid = rowId(root, m.dir, 'lifecycle');
    const l = isOpen(lid);
    rows.push({ id: lid, kind: 'group', group: 'lifecycle', depth: depth + 1, label: 'Lifecycle', root, mod: m, expandable: true, expanded: l });
    if (l) for (const g of LIFECYCLE) rows.push({ id: rowId(root, m.dir, 'goal', g), kind: 'goal', depth: depth + 2, label: g, goal: g, root, mod: m, expandable: false, expanded: false });

    const plugins = m.plugins;
    const pid = rowId(root, m.dir, 'plugins');
    const p = isOpen(pid);
    rows.push({ id: pid, kind: 'group', group: 'plugins', depth: depth + 1, label: 'Plugins', detail: plugins.length ? String(plugins.length) : undefined, root, mod: m, expandable: true, expanded: p });
    if (p) {
      if (plugins.length === 0) rows.push({ id: rowId(root, m.dir, 'plugins-empty'), kind: 'note', depth: depth + 2, label: 'Sin plugins declarados en el pom', root, mod: m, expandable: false, expanded: false, tone: 'muted' });
      for (const pl of plugins) {
        const plId = rowId(root, m.dir, 'plugin', pl.artifactId);
        const o = isOpen(plId);
        rows.push({ id: plId, kind: 'plugin', depth: depth + 2, label: pl.prefix, detail: pl.version || undefined, root, mod: m, expandable: pl.goals.length > 0, expanded: o });
        if (o) for (const g of pl.goals) rows.push({ id: rowId(root, m.dir, 'pgoal', g), kind: 'pgoal', depth: depth + 3, label: g, goal: g, root, mod: m, expandable: false, expanded: false });
      }
    }

    const did = rowId(root, m.dir, 'deps');
    const d = isOpen(did);
    const resolved = input.deps[moduleKey(root, m.dir)];
    const list = resolved?.status === 'ok' ? resolved.deps : m.dependencies;
    rows.push({ id: did, kind: 'group', group: 'deps', depth: depth + 1, label: 'Dependencies', detail: list.length ? String(list.length) : undefined, root, mod: m, expandable: true, expanded: d });
    if (d) {
      if (resolved?.status === 'loading') rows.push({ id: rowId(root, m.dir, 'deps-loading'), kind: 'note', depth: depth + 2, label: 'Resolviendo con mvn dependency:list…', root, mod: m, expandable: false, expanded: false, tone: 'muted' });
      else if (resolved?.status === 'error') rows.push({ id: rowId(root, m.dir, 'deps-error'), kind: 'note', depth: depth + 2, label: resolved.message, root, mod: m, expandable: false, expanded: false, tone: 'danger' });
      if (resolved?.status !== 'ok' && resolved?.status !== 'loading') {
        rows.push({ id: rowId(root, m.dir, 'deps-resolve'), kind: 'action', depth: depth + 2, label: 'Resolver todas (transitivas)…', root, mod: m, expandable: false, expanded: false });
      }
      for (const dep of list) {
        rows.push({ id: rowId(root, m.dir, 'dep', `${dep.groupId}:${dep.artifactId}`), kind: 'dep', depth: depth + 2, label: `${dep.groupId ? dep.groupId + ':' : ''}${dep.artifactId}`, detail: [dep.version, dep.scope].filter(Boolean).join(' · ') || undefined, root, mod: m, expandable: false, expanded: false });
      }
    }
    for (const c of node.children) pushModule(root, c, depth + 1, services);
  };

  for (const r of input.roots) {
    const mods = input.projects[r.path] ?? [];
    if (mods.length === 0) continue;
    const services = input.services(r.path);
    const tree = buildModuleTree(mods, (m) => services.has(m.dir));
    let depth = 0;
    if (showRoots) {
      const open = input.expanded[`root\u0001${r.path}`] ?? true;
      rows.push({ id: `root\u0001${r.path}`, kind: 'root', depth: 0, label: r.name, root: r.path, expandable: true, expanded: open });
      if (!open) continue;
      depth = 1;
    }
    for (const n of tree) pushModule(r.path, n, depth, services);
  }
  return rows;
}
