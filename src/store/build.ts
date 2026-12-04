import { create } from 'zustand';
import { buildDetect, buildRun, lspRefreshClasspath } from '../lib/ipc';
import { toMessage } from '../lib/errors';
import { actionLabel, buildOutcome } from '../lib/build';
import { moduleKey } from '../lib/maven';
import type { BuildAction, BuildInfo } from '../lib/types';
import { serviceDirs } from './maven';
import { useServices } from './services';
import { useUi } from './ui';
import { useWorkspace } from './workspace';

interface Pending { root: string; dir: string; action: BuildAction; name: string; seenActive: boolean }

interface BuildStore {
  /** Herramienta detectada por carpeta (`null` = ni pom ni gradle). */
  info: Record<string, BuildInfo | null>;
  detect: (root: string, dir: string) => Promise<BuildInfo | null>;
  /** Lanza una acción rápida; resuelve con el id del servicio efímero (o `null` si falló al lanzar). */
  run: (root: string, dir: string, action: BuildAction, force?: boolean) => Promise<string | null>;
  /** Mismo build en todos los servicios con pom/gradle, uno tras otro. */
  runAll: (action: BuildAction) => Promise<void>;
  busyAll: boolean;
}

const pending = new Map<string, Pending>();
const fail = (e: unknown) => useUi.getState().pushToast(toMessage(e));
let watching = false;

/** Observa los servicios efímeros de build: al terminar avisa del resultado y, si fue OK, refresca el classpath de jdtls. */
function watch() {
  if (watching) return;
  watching = true;
  useServices.subscribe((s) => {
    for (const [id, p] of pending) {
      const st = s.statuses[id];
      if (!st) continue;
      if (st.state === 'running' || st.state === 'starting') {
        p.seenActive = true;
        continue;
      }
      if (!p.seenActive) continue;
      const out = buildOutcome(st.state, st.exitCode);
      if (!out) continue;
      pending.delete(id);
      if (out === 'ok') {
        useUi.getState().pushToast(`${actionLabel(p.action)} OK: ${p.name}`, 'info');
        void lspRefreshClasspath(p.root, p.dir);
      } else {
        useUi.getState().pushToast(`${actionLabel(p.action)} falló en ${p.name}${st.exitCode != null ? ` (código ${st.exitCode})` : ''}`);
      }
    }
  });
}

/** Espera a que termine el servicio `id` (máx. `timeoutMs`). */
function waitFinished(id: string, timeoutMs = 20 * 60_000): Promise<boolean> {
  return new Promise((resolve) => {
    let seen = false;
    const t = setTimeout(() => { unsub(); resolve(false); }, timeoutMs);
    const unsub = useServices.subscribe((s) => {
      const st = s.statuses[id];
      if (!st) return;
      if (st.state === 'running' || st.state === 'starting') { seen = true; return; }
      if (!seen) return;
      const out = buildOutcome(st.state, st.exitCode);
      if (out) { clearTimeout(t); unsub(); resolve(out === 'ok'); }
    });
  });
}

const nameOf = (root: string, dir: string) => (dir || root).split(/[\\/]/).filter(Boolean).pop() ?? root;

export const useBuild = create<BuildStore>((set, get) => ({
  info: {},
  busyAll: false,

  detect: async (root, dir) => {
    const k = moduleKey(root, dir);
    if (k in get().info) return get().info[k];
    try {
      const info = await buildDetect(dir, root);
      set((s) => ({ info: { ...s.info, [k]: info } }));
      return info;
    } catch {
      return null;
    }
  },

  run: async (root, dir, action, force = false) => {
    watch();
    try {
      const started = await buildRun(dir, action, force, root);
      pending.set(started.runtimeId, { root, dir, action, name: nameOf(root, dir), seenActive: false });
      useUi.getState().openRunTab(started.runtimeId, started.label);
      return started.runtimeId;
    } catch (e) {
      fail(e);
      return null;
    }
  },

  runAll: async (action) => {
    if (get().busyAll) return;
    set({ busyAll: true });
    try {
      const ws = useWorkspace.getState();
      const roots = ws.roots.filter((r) => r.exists).map((r) => r.path);
      for (const root of roots.length ? roots : ws.root ? [ws.root] : []) {
        for (const dir of [...serviceDirs(root)].sort()) {
          if (!(await get().detect(root, dir))) continue;
          const id = await get().run(root, dir, action);
          if (!id) break;
          if (!(await waitFinished(id))) return; // un fallo detiene la cadena
        }
      }
    } finally {
      set({ busyAll: false });
    }
  },
}));
