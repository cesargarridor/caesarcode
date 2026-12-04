import { create } from 'zustand';
import { mavenResolveDeps, mavenRun, mavenScan, serviceStop } from '../lib/ipc';
import { toMessage } from '../lib/errors';
import { moduleKey, profileArgs, pushRecent, relativeDir, splitGoalInput } from '../lib/maven';
import type { MavenDependency, MavenModule } from '../lib/types';
import { useRunConfigStore } from './runConfigs';
import { useServices } from './services';
import { useUi } from './ui';
import { useWorkspace } from './workspace';
import { techOf } from '../lib/tech';

const LS_KEY = 'cc.maven.v1';

interface Persisted {
  skipTests: boolean;
  offline: boolean;
  recent: Record<string, string[]>;
  profiles: Record<string, Record<string, boolean>>;
}

function loadPersisted(): Persisted {
  try {
    const raw = JSON.parse(localStorage.getItem(LS_KEY) ?? '{}') as Partial<Persisted>;
    return { skipTests: !!raw.skipTests, offline: !!raw.offline, recent: raw.recent ?? {}, profiles: raw.profiles ?? {} };
  } catch {
    return { skipTests: false, offline: false, recent: {}, profiles: {} };
  }
}

export type DepsState = { status: 'loading' } | { status: 'ok'; deps: MavenDependency[] } | { status: 'error'; message: string };

interface MavenStore extends Persisted {
  /** Módulos por raíz del workspace. */
  projects: Record<string, MavenModule[]>;
  loading: boolean;
  scanned: boolean;
  /** Nodos del árbol expandidos (ids de fila). */
  expanded: Record<string, boolean>;
  /** Goals seleccionados (ids de fila), en orden de selección. */
  selection: string[];
  /** Dependencias resueltas con `mvn dependency:list`, por módulo. */
  deps: Record<string, DepsState>;
  /** Servicio efímero de la última ejecución, por módulo. */
  runtimes: Record<string, string>;

  scan: () => Promise<void>;
  toggle: (id: string, open?: boolean) => void;
  expandAll: (ids: string[]) => void;
  collapseAll: () => void;
  setSelection: (ids: string[]) => void;
  setSkipTests: (v: boolean) => void;
  setOffline: (v: boolean) => void;
  setProfile: (root: string, dir: string, id: string, on: boolean) => void;
  /** Ejecuta `goals` (tokens ya separados o textos con espacios) en un módulo. */
  run: (root: string, dir: string, goals: string[], extra?: { skipTests?: boolean; offline?: boolean }) => Promise<void>;
  stop: (root: string, dir: string) => Promise<void>;
  resolveDeps: (root: string, dir: string) => Promise<void>;
}

const fail = (e: unknown) => useUi.getState().pushToast(toMessage(e));

function save(s: Persisted) {
  try {
    localStorage.setItem(LS_KEY, JSON.stringify({ skipTests: s.skipTests, offline: s.offline, recent: s.recent, profiles: s.profiles }));
  } catch {
    /* sin almacenamiento: las preferencias solo duran la sesión */
  }
}

let scanToken = 0;

export const useMaven = create<MavenStore>((set, get) => ({
  ...loadPersisted(),
  projects: {},
  loading: false,
  scanned: false,
  expanded: {},
  selection: [],
  deps: {},
  runtimes: {},

  scan: async () => {
    const token = ++scanToken;
    const ws = useWorkspace.getState();
    const roots = ws.roots.filter((r) => r.exists).map((r) => r.path);
    const list = roots.length > 0 ? roots : ws.root ? [ws.root] : [];
    set({ loading: true });
    const results = await Promise.all(list.map((r) => mavenScan(r).then((p) => [r, p.modules] as const).catch((e) => { fail(e); return [r, [] as MavenModule[]] as const; })));
    if (token !== scanToken) return;
    set((s) => ({
      projects: Object.fromEntries(results),
      loading: false,
      scanned: true,
      deps: {},
      // La selección y los desplegados que ya no existan se descartan; el resto se conserva al reimportar.
      selection: s.selection.filter((id) => list.some((r) => id.startsWith(`${r}::`))),
    }));
  },

  toggle: (id, open) => set((s) => ({ expanded: { ...s.expanded, [id]: open ?? !s.expanded[id] } })),
  expandAll: (ids) => set({ expanded: Object.fromEntries(ids.map((i) => [i, true])) }),
  collapseAll: () => set({ expanded: {} }),
  setSelection: (ids) => set({ selection: ids }),
  setSkipTests: (v) => {
    set({ skipTests: v });
    save(get());
  },
  setOffline: (v) => {
    set({ offline: v });
    save(get());
  },
  setProfile: (root, dir, id, on) => {
    const k = moduleKey(root, dir);
    set((s) => ({ profiles: { ...s.profiles, [k]: { ...s.profiles[k], [id]: on } } }));
    save(get());
  },

  run: async (root, dir, goals, extra) => {
    const mod = get().projects[root]?.find((m) => m.dir === dir);
    const k = moduleKey(root, dir);
    const text = goals.flatMap(splitGoalInput).join(' ');
    if (!text) return;
    try {
      const started = await mavenRun(
        {
          module: dir,
          goals: [text],
          profiles: profileArgs(mod?.profiles ?? [], get().profiles[k] ?? {}),
          skipTests: extra?.skipTests ?? get().skipTests,
          offline: extra?.offline ?? get().offline,
        },
        root,
      );
      set((s) => ({ recent: { ...s.recent, [k]: pushRecent(s.recent[k] ?? [], text) }, runtimes: { ...s.runtimes, [k]: started.runtimeId } }));
      save(get());
      useUi.getState().openRunTab(started.runtimeId, started.label);
    } catch (e) {
      fail(e);
    }
  },

  stop: async (root, dir) => {
    const id = get().runtimes[moduleKey(root, dir)];
    if (!id) return;
    try {
      await serviceStop(id);
    } catch (e) {
      fail(e);
    }
  },

  resolveDeps: async (root, dir) => {
    const k = moduleKey(root, dir);
    if (get().deps[k]?.status === 'loading') return;
    set((s) => ({ deps: { ...s.deps, [k]: { status: 'loading' } } }));
    try {
      const deps = await mavenResolveDeps(dir, root);
      set((s) => ({ deps: { ...s.deps, [k]: { status: 'ok', deps } } }));
    } catch (e) {
      set((s) => ({ deps: { ...s.deps, [k]: { status: 'error', message: toMessage(e) } } }));
    }
  },
}));

/** Carpetas de módulo (relativas) de una raíz que son servicios Spring Boot arrancables (Services / Run). */
export function serviceDirs(root: string): Set<string> {
  const out = new Set<string>();
  for (const c of useServices.getState().configs) {
    const r = c.root ?? useWorkspace.getState().root;
    if (r === root && techOf(c) === 'spring') out.add(relativeDir(root, c.cwd));
  }
  const rc = useRunConfigStore.getState();
  for (const d of rc.detected) {
    if ((d.root ?? useWorkspace.getState().root) === root && techOf(d) === 'spring') out.add(relativeDir(root, d.cwd));
  }
  for (const c of rc.files[root]?.configs ?? []) {
    if (c.java) out.add(relativeDir(root, c.java.module));
  }
  return out;
}
