import { create } from 'zustand';
import {
  debugAdapters, debugControl, debugEvaluate, debugExceptionInfo, debugRunToCursor, debugScopes, debugSetBreakpoints,
  debugSetExceptionBreakpoints, debugSetVariable, debugStackTrace, debugStart, debugStatus, debugStop, debugSubscribe,
  debugThreads, debugVariables,
} from '../lib/ipc';
import { toMessage } from '../lib/errors';
import { adapterForFile, computeInline, stopReasonText, type InlineValue } from '../lib/debugLogic';
import { rootFor, samePath } from '../lib/paths';
import type {
  ServiceConfig, DapFrame, DapScope, DapThread, DapVariable, DebugAdapterInfo, DebugCapabilities, DebugControlAction, DebugEvent,
  DebugFileBreakpoints, DebugSessionInfo, DebugStartRequest, RunTarget,
} from '../lib/types';
import { registry } from './editorRegistry';
import { useEditor } from './editor';
import { useRunConfigStore, splitSelId, type RunSelection } from './runConfigs';
import { useServices } from './services';
import { useUi } from './ui';
import { useWorkspace } from './workspace';

export interface Bp {
  id: string;
  path: string;
  line: number;
  enabled: boolean;
  condition?: string;
  hitCondition?: string;
  logMessage?: string;
  verified?: boolean;
  actualLine?: number | null;
  message?: string | null;
}
export interface ConsoleLine { id: number; kind: 'out' | 'err' | 'in' | 'result' | 'sys'; text: string }
export interface Paused { sessionId: string; threadId: number | null; reason: string; text: string; exception?: string }
export interface WatchValue { result?: string; error?: string; variablesReference?: number; type?: string }

const BP_KEY = (root: string) => `cc.debug.bps:${root}`;
const WATCH_KEY = (root: string) => `cc.debug.watches:${root}`;
const EXC_KEY = (root: string) => `cc.debug.exc:${root}`;

function load<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw ? (JSON.parse(raw) as T) : fallback;
  } catch {
    return fallback;
  }
}
function save(key: string, value: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    /* cuota/privado: se pierde la persistencia, no la sesión */
  }
}

let seq = 0;
let consoleSeq = 0;
/** Invalida respuestas asíncronas de una parada anterior. */
let gen = 0;

interface DebugStore {
  adapters: DebugAdapterInfo[];
  adaptersLoaded: boolean;
  sessions: Record<string, DebugSessionInfo>;
  /** Sesión raíz (la que lanzó el usuario); `focus` = la que está parada (js-debug usa hijas). */
  rootSession: string | null;
  focus: string | null;
  label: string;
  starting: boolean;
  paused: Paused | null;
  threads: DapThread[];
  threadId: number | null;
  frames: DapFrame[];
  frameId: number | null;
  scopes: DapScope[];
  vars: Record<number, DapVariable[]>;
  expanded: Record<string, true>;
  watches: string[];
  watchValues: Record<string, WatchValue>;
  console: ConsoleLine[];
  inline: { path: string; values: InlineValue[] } | null;
  bps: Bp[];
  muteAll: boolean;
  exceptionFilters: Record<string, { enabled: boolean; condition?: string }>;
  caps: DebugCapabilities | null;
  lastStart: DebugStartRequest | null;
  /** Id del servicio (lista Services) que se está depurando, para mostrar el bicho en su fila. */
  debugTargetId: string | null;
  /** Breakpoint cuyo diálogo de condición/log está abierto. */
  bpEditor: { path: string; line: number } | null;
  openBpEditor: (path: string, line: number) => void;
  closeBpEditor: () => void;
  /** Rutas con breakpoints ya enviados al adaptador (para limpiar los que se borran). */
  sentPaths: string[];

  init: () => Promise<void>;
  reset: () => void;
  refreshAdapters: () => Promise<void>;
  loadForRoot: (root: string | null) => void;

  startFromSelection: (sel?: RunSelection) => Promise<void>;
  startRequest: (req: DebugStartRequest, targetId?: string | null) => Promise<void>;
  /** Depura un servicio de la lista Services (Spring, Node, Python…). */
  startForService: (cfg: ServiceConfig) => Promise<void>;
  stop: () => Promise<void>;
  rerun: () => Promise<void>;
  control: (a: DebugControlAction) => Promise<void>;
  runToCursor: () => Promise<void>;
  selectFrame: (id: number) => Promise<void>;
  selectThread: (id: number) => Promise<void>;
  showExecutionPoint: () => void;

  toggleBp: (path: string, line: number) => void;
  setBp: (path: string, line: number, patch: Partial<Bp>) => void;
  removeBp: (id: string) => void;
  clearBps: () => void;
  setBpsForFile: (path: string, lines: number[]) => void;
  toggleMute: () => void;
  setExceptionFilter: (filter: string, enabled: boolean, condition?: string) => void;

  toggleExpand: (key: string, ref: number) => Promise<void>;
  setVariable: (parentRef: number, v: DapVariable, value: string) => Promise<string | null>;
  evaluate: (expr: string, ctx?: 'repl' | 'watch' | 'hover') => Promise<{ result: string; variablesReference: number; type?: string }>;
  addWatch: (expr: string) => void;
  removeWatch: (expr: string) => void;
  refreshWatches: () => Promise<void>;
  consoleInput: (text: string) => Promise<void>;
  clearConsole: () => void;
}

function trusted(): boolean {
  return useWorkspace.getState().trusted;
}
function rootKey(): string | null {
  return useWorkspace.getState().root;
}

function bpsToDto(bps: Bp[], mute: boolean): DebugFileBreakpoints[] {
  if (mute) return [];
  const by = new Map<string, DebugFileBreakpoints>();
  for (const b of bps) {
    if (!b.enabled) continue;
    const f = by.get(b.path) ?? { path: b.path, breakpoints: [] };
    f.breakpoints.push({
      line: b.line,
      condition: b.condition || null,
      hitCondition: b.hitCondition || null,
      logMessage: b.logMessage || null,
    });
    by.set(b.path, f);
  }
  return [...by.values()];
}

function excToDto(f: DebugStore['exceptionFilters']) {
  return Object.entries(f)
    .filter(([, v]) => v.enabled)
    .map(([filter, v]) => ({ filter, condition: v.condition || null }));
}

function addConsole(kind: ConsoleLine['kind'], text: string) {
  useDebug.setState((s) => ({ console: [...s.console, { id: ++consoleSeq, kind, text }].slice(-2000) }));
}

export const useDebug = create<DebugStore>((set, get) => {
  const persistBps = () => {
    const r = rootKey();
    if (r) save(BP_KEY(r), get().bps.map(({ verified: _v, actualLine: _a, message: _m, ...b }) => b));
  };

  /** Envía al adaptador los breakpoints de `path` (si hay sesión) y refleja el estado verified. */
  const syncFile = async (path: string) => {
    const sid = get().rootSession;
    if (!sid) return;
    const s = get();
    const dto = bpsToDto(s.bps, s.muteAll).find((f) => samePath(f.path, path))?.breakpoints ?? [];
    try {
      const res = await debugSetBreakpoints(path, dto);
      const active = s.bps.filter((b) => samePath(b.path, path) && b.enabled && !s.muteAll);
      set((st) => ({
        bps: st.bps.map((b) => {
          const i = active.findIndex((a) => a.id === b.id);
          if (i < 0) return samePath(b.path, path) ? { ...b, verified: undefined, actualLine: null, message: null } : b;
          const r = res[i];
          return r ? { ...b, verified: r.verified, actualLine: r.actualLine, message: r.message } : b;
        }),
      }));
    } catch (e) {
      addConsole('err', `No se pudieron enviar los breakpoints de ${path}: ${toMessage(e)}`);
    }
  };
  const syncAll = async () => {
    const s = get();
    const paths = new Set<string>([...s.bps.map((b) => b.path), ...s.sentPaths]);
    for (const p of paths) await syncFile(p);
    set({ sentPaths: [...new Set(s.bps.map((b) => b.path))] });
  };

  const clearPause = () => {
    gen++;
    set({ paused: null, threads: [], threadId: null, frames: [], frameId: null, scopes: [], vars: {}, expanded: {}, inline: null });
    refreshInline();
  };

  const refreshInline = () => {
    // Las decoraciones las lee el editor al cambiar `inline`; aquí no hay nada más que hacer.
  };

  const loadFrame = async (sid: string, frame: DapFrame, g: number) => {
    set({ frameId: frame.id });
    try {
      const { scopes } = await debugScopes(sid, frame.id);
      if (g !== gen) return;
      set({ scopes, vars: {}, expanded: {} });
      const first = scopes.find((sc) => !sc.expensive) ?? scopes[0];
      if (first) {
        const { variables } = await debugVariables(sid, first.variablesReference);
        if (g !== gen) return;
        set((s) => ({ vars: { ...s.vars, [first.variablesReference]: variables }, expanded: { ...s.expanded, [`s:${first.variablesReference}`]: true } }));
        const path = frame.source?.path;
        if (path) {
          const doc = registry.states.get(path)?.doc;
          const lines = doc ? doc.toString().split('\n') : [];
          set({ inline: { path, values: computeInline(lines, variables, frame.line) } });
        }
      }
      void get().refreshWatches();
    } catch (e) {
      if (g === gen) addConsole('err', `Variables: ${toMessage(e)}`);
    }
  };

  const onStopped = async (ev: Extract<DebugEvent, { type: 'stopped' }>) => {
    const g = ++gen;
    const sid = ev.sessionId;
    set({ focus: sid, scopes: [], vars: {}, expanded: {}, inline: null });
    let text = stopReasonText(ev.reason, ev.description, ev.text);
    set({ paused: { sessionId: sid, threadId: ev.threadId, reason: ev.reason, text } });
    try {
      const { threads } = await debugThreads(sid);
      if (g !== gen) return;
      const tid = ev.threadId ?? threads[0]?.id ?? null;
      set({ threads, threadId: tid });
      if (tid == null) return;
      const { stackFrames } = await debugStackTrace(sid, tid, 50);
      if (g !== gen) return;
      set({ frames: stackFrames });
      if (ev.reason === 'exception') {
        try {
          const info = await debugExceptionInfo(sid, tid);
          const msg = `${info.exceptionId ?? 'Excepción'}${info.details?.message ? `: ${info.details.message}` : info.description ? `: ${info.description}` : ''}`;
          text = msg;
          set((s) => (s.paused ? { paused: { ...s.paused, text: msg, exception: msg } } : s));
        } catch {
          /* el adaptador no soporta exceptionInfo */
        }
      }
      const top = stackFrames.find((f) => f.source?.path) ?? stackFrames[0];
      if (!top) return;
      if (top.source?.path) await useEditor.getState().openFileAt(top.source.path, top.line, top.column || 1);
      useUi.getState().setBottomTab('debug');
      await loadFrame(sid, top, g);
    } catch (e) {
      if (g === gen) addConsole('err', toMessage(e));
    }
  };

  const onEvent = (ev: DebugEvent) => {
    switch (ev.type) {
      case 'session': {
        const info: DebugSessionInfo = {
          sessionId: ev.sessionId, parentId: ev.parentId, name: ev.name, adapter: ev.adapter, state: ev.state, capabilities: ev.capabilities,
        };
        set((s) => {
          const sessions = { ...s.sessions, [ev.sessionId]: info };
          const caps = ev.capabilities ?? s.caps;
          let exceptionFilters = s.exceptionFilters;
          if (ev.capabilities?.exceptionBreakpointFilters) {
            exceptionFilters = { ...exceptionFilters };
            for (const f of ev.capabilities.exceptionBreakpointFilters) {
              if (!(f.filter in exceptionFilters)) exceptionFilters[f.filter] = { enabled: !!f.default };
            }
          }
          return { sessions, caps, exceptionFilters, rootSession: s.rootSession ?? (ev.parentId ? null : ev.sessionId) };
        });
        if (ev.message) addConsole('sys', ev.message);
        if (ev.state === 'running' && get().focus === ev.sessionId) clearPause();
        break;
      }
      case 'stopped':
        void onStopped(ev);
        break;
      case 'continued':
        if (!get().paused || get().paused?.sessionId === ev.sessionId) clearPause();
        break;
      case 'thread':
        break;
      case 'output':
        if (ev.category === 'telemetry') break;
        addConsole(ev.category === 'stderr' ? 'err' : ev.category === 'console' || ev.category === 'important' ? 'sys' : 'out', ev.text.replace(/\r?\n$/, ''));
        break;
      case 'breakpoint':
        set((s) => ({
          bps: s.bps.map((b) =>
            samePath(b.path, ev.status.path) && b.line === ev.status.line
              ? { ...b, verified: ev.status.verified, actualLine: ev.status.actualLine, message: ev.status.message }
              : b,
          ),
        }));
        break;
      case 'terminated': {
        const wasRoot = get().sessions[ev.sessionId]?.parentId == null;
        set((s) => {
          const sessions = { ...s.sessions };
          delete sessions[ev.sessionId];
          return { sessions };
        });
        if (wasRoot || Object.keys(get().sessions).length === 0) {
          clearPause();
          addConsole('sys', `Proceso terminado${ev.exitCode != null ? ` con código ${ev.exitCode}` : ''}`);
          set((s) => ({
            rootSession: null, focus: null, starting: false, sentPaths: [], debugTargetId: null,
            bps: s.bps.map((b) => ({ ...b, verified: undefined, actualLine: null, message: null })),
          }));
        }
        break;
      }
    }
  };

  return {
    adapters: [],
    adaptersLoaded: false,
    sessions: {},
    rootSession: null,
    focus: null,
    label: '',
    starting: false,
    paused: null,
    threads: [],
    threadId: null,
    frames: [],
    frameId: null,
    scopes: [],
    vars: {},
    expanded: {},
    watches: [],
    watchValues: {},
    console: [],
    inline: null,
    bps: [],
    muteAll: false,
    exceptionFilters: {},
    caps: null,
    lastStart: null,
    debugTargetId: null,
    bpEditor: null,
    openBpEditor: (path, line) => set({ bpEditor: { path, line } }),
    closeBpEditor: () => set({ bpEditor: null }),
    sentPaths: [],

    init: async () => {
      if (!trusted()) return;
      try {
        await debugSubscribe(onEvent);
        const cur = await debugStatus();
        if (cur.length) {
          set({
            sessions: Object.fromEntries(cur.map((c) => [c.sessionId, c])),
            rootSession: cur.find((c) => !c.parentId)?.sessionId ?? null,
          });
        }
      } catch (e) {
        addConsole('err', toMessage(e));
      }
      void get().refreshAdapters();
    },

    reset: () => {
      gen++;
      set({
        sessions: {}, rootSession: null, focus: null, paused: null, threads: [], frames: [], scopes: [], vars: {}, expanded: {},
        inline: null, console: [], starting: false, sentPaths: [], watchValues: {}, lastStart: null, caps: null,
      });
    },

    refreshAdapters: async () => {
      try {
        const adapters = await debugAdapters(rootKey() ?? undefined);
        set({ adapters, adaptersLoaded: true });
      } catch {
        set({ adaptersLoaded: true });
      }
    },

    loadForRoot: (root) => {
      if (!root) {
        set({ bps: [], watches: [], exceptionFilters: {} });
        return;
      }
      const bps = load<Bp[]>(BP_KEY(root), []);
      set({
        bps: bps.map((b) => ({ ...b, id: b.id || `bp${++seq}` })),
        watches: load<string[]>(WATCH_KEY(root), []),
        exceptionFilters: load<DebugStore['exceptionFilters']>(EXC_KEY(root), {}),
      });
    },

    startFromSelection: async (selArg) => {
      if (!trusted()) {
        useUi.getState().pushToast('Depurar requiere un workspace de confianza');
        return;
      }
      const rc = useRunConfigStore.getState();
      const ws = useWorkspace.getState();
      const root = ws.root;
      if (!root) return;
      const sel = selArg ?? rc.selection;
      let target: RunTarget | null = null;
      let targetRoot: string | undefined;
      let kind: string | null = null;
      if (sel.kind === 'file') {
        const { active, tabs } = useEditor.getState();
        const path = active && tabs.some((t) => t.path === active) ? active : null;
        if (!path) {
          useUi.getState().pushToast('No hay archivo activo para depurar');
          return;
        }
        if (tabs.find((t) => t.path === path)?.dirty) {
          await useEditor.getState().save(path);
          if (useEditor.getState().tabs.find((t) => t.path === path)?.dirty) return;
        }
        target = { type: 'file', path };
        targetRoot = rootFor(ws.roots, path)?.path;
        kind = adapterForFile(path);
      } else if (sel.kind === 'detected') {
        const { root: r, id } = splitSelId(sel.id, root);
        const service = rc.detected.find((d) => d.id === id && d.root === r);
        if (!service) return;
        target = { type: 'detected', service };
        targetRoot = r ?? undefined;
        kind = service.tech === 'spring' ? 'springBoot' : service.kind;
      } else if (sel.kind === 'config') {
        const { root: r, id } = splitSelId(sel.id, root);
        const c = r ? rc.files[r]?.configs.find((x) => x.id === id) : undefined;
        if (!c) return;
        target = { type: 'config', id: c.id };
        targetRoot = r ?? undefined;
        kind = c.kind;
      } else {
        const cfg = useServices.getState().configs.find((c) => c.id === sel.id);
        if (!cfg) return;
        target = { type: 'detected', service: cfg };
        targetRoot = cfg.root ?? undefined;
        kind = cfg.tech === 'spring' ? 'springBoot' : cfg.kind;
      }
      const adapterId = kindToAdapter(kind);
      await get().startRequest({
        target, root: targetRoot ?? root, adapterId, stopOnEntry: false, justMyCode: true,
        breakpoints: [], exceptionFilters: [],
      });
    },

    startForService: async (cfg) => {
      const kind = cfg.tech === 'spring' ? 'springBoot' : cfg.kind;
      await get().startRequest(
        { target: { type: 'detected', service: cfg }, root: cfg.root ?? rootKey(), adapterId: kindToAdapter(kind), stopOnEntry: false, justMyCode: true, breakpoints: [], exceptionFilters: [] },
        cfg.id,
      );
    },

    startRequest: async (req, targetId = null) => {
      if (!trusted()) {
        useUi.getState().pushToast('Depurar requiere un workspace de confianza');
        return;
      }
      if (get().rootSession || get().starting) await get().stop();
      await get().refreshAdapters();
      const id = req.adapterId;
      const info = id ? get().adapters.find((a) => a.id === id) : undefined;
      if (!id) {
        useUi.getState().pushToast('Este tipo de ejecución no se puede depurar todavía');
        return;
      }
      if (!info?.available) {
        useUi.getState().openModal('debugSetup');
        return;
      }
      const s = get();
      const full: DebugStartRequest = { ...req, breakpoints: bpsToDto(s.bps, s.muteAll), exceptionFilters: excToDto(s.exceptionFilters) };
      set({ starting: true, console: [], lastStart: req, debugTargetId: targetId });
      useUi.getState().setBottomTab('debug');
      try {
        const started = await debugStart(full);
        set({ label: started.label, rootSession: started.sessionId, starting: false, sentPaths: [...new Set(s.bps.map((b) => b.path))] });
        addConsole('sys', started.command);
      } catch (e) {
        set({ starting: false });
        addConsole('err', toMessage(e));
        useUi.getState().pushToast(toMessage(e));
      }
    },

    stop: async () => {
      const sid = get().rootSession;
      if (!sid) {
        set({ starting: false });
        return;
      }
      try {
        await debugStop(sid);
      } catch (e) {
        addConsole('err', toMessage(e));
      }
      clearPause();
      set({ rootSession: null, focus: null, sessions: {}, starting: false, sentPaths: [], debugTargetId: null });
    },

    rerun: async () => {
      const last = get().lastStart;
      if (last) await get().startRequest(last, get().debugTargetId);
    },

    control: async (action) => {
      const p = get().paused;
      const sid = action === 'pause' ? (get().focus ?? get().rootSession) : (p?.sessionId ?? get().focus ?? get().rootSession);
      if (!sid) return;
      const frameId = get().frameId;
      try {
        await debugControl(sid, action, get().threadId, action === 'restartFrame' ? frameId : null);
        if (action !== 'pause') clearPause();
      } catch (e) {
        useUi.getState().pushToast(toMessage(e));
      }
    },

    runToCursor: async () => {
      const p = get().paused;
      const ed = useEditor.getState();
      const path = ed.active;
      const view = registry.view;
      if (!p || !path || !view || registry.shownPath !== path) return;
      const line = view.state.doc.lineAt(view.state.selection.main.head).number;
      try {
        await debugRunToCursor(p.sessionId, path, line, get().threadId);
        clearPause();
      } catch (e) {
        useUi.getState().pushToast(toMessage(e));
      }
    },

    selectFrame: async (id) => {
      const sid = get().paused?.sessionId;
      const frame = get().frames.find((f) => f.id === id);
      if (!sid || !frame) return;
      const g = gen;
      if (frame.source?.path) await useEditor.getState().openFileAt(frame.source.path, frame.line, frame.column || 1);
      await loadFrame(sid, frame, g);
    },

    selectThread: async (id) => {
      const p = get().paused;
      if (!p) return;
      const g = ++gen;
      set({ threadId: id, frames: [], scopes: [], vars: {}, inline: null });
      try {
        const { stackFrames } = await debugStackTrace(p.sessionId, id, 50);
        if (g !== gen) return;
        set({ frames: stackFrames });
        if (stackFrames[0]) await loadFrame(p.sessionId, stackFrames[0], g);
      } catch (e) {
        addConsole('err', toMessage(e));
      }
    },

    showExecutionPoint: () => {
      const f = get().frames.find((x) => x.id === get().frameId) ?? get().frames[0];
      if (f?.source?.path) void useEditor.getState().openFileAt(f.source.path, f.line, f.column || 1);
    },

    toggleBp: (path, line) => {
      const ex = get().bps.find((b) => samePath(b.path, path) && b.line === line);
      set((s) => ({ bps: ex ? s.bps.filter((b) => b.id !== ex.id) : [...s.bps, { id: `bp${++seq}`, path, line, enabled: true }] }));
      persistBps();
      void syncFile(path);
    },

    setBp: (path, line, patch) => {
      const ex = get().bps.find((b) => samePath(b.path, path) && b.line === line);
      if (ex) set((s) => ({ bps: s.bps.map((b) => (b.id === ex.id ? { ...b, ...patch } : b)) }));
      else set((s) => ({ bps: [...s.bps, { id: `bp${++seq}`, path, line, enabled: true, ...patch }] }));
      persistBps();
      void syncFile(path);
    },

    removeBp: (id) => {
      const b = get().bps.find((x) => x.id === id);
      if (!b) return;
      set((s) => ({ bps: s.bps.filter((x) => x.id !== id) }));
      persistBps();
      void syncFile(b.path);
    },

    clearBps: () => {
      const paths = [...new Set(get().bps.map((b) => b.path))];
      set({ bps: [] });
      persistBps();
      for (const p of paths) void syncFile(p);
    },

    /** El editor reubicó los breakpoints de `path` (edición del texto): conserva ids/condiciones por orden. */
    setBpsForFile: (path, lines) => {
      const mine = get()
        .bps.filter((b) => samePath(b.path, path))
        .sort((a, b) => a.line - b.line);
      if (mine.length === lines.length && mine.every((b, i) => b.line === lines[i])) return;
      const sortedLines = [...lines].sort((a, b) => a - b);
      const next: Bp[] = [];
      // Los que mantienen su línea conservan su configuración; el resto se reparte por orden.
      const pool = mine.filter((b) => !sortedLines.includes(b.line));
      const taken = new Set<number>();
      for (const l of sortedLines) {
        if (taken.has(l)) continue;
        taken.add(l);
        const same = mine.find((b) => b.line === l);
        const moved = same ?? pool.shift();
        next.push(moved ? { ...moved, line: l } : { id: `bp${++seq}`, path, line: l, enabled: true });
      }
      set((s) => ({ bps: [...s.bps.filter((b) => !samePath(b.path, path)), ...next] }));
      persistBps();
      void syncFile(path);
    },

    toggleMute: () => {
      set((s) => ({ muteAll: !s.muteAll }));
      void syncAll();
    },

    setExceptionFilter: (filter, enabled, condition) => {
      set((s) => ({ exceptionFilters: { ...s.exceptionFilters, [filter]: { enabled, condition } } }));
      const r = rootKey();
      if (r) save(EXC_KEY(r), get().exceptionFilters);
      if (get().rootSession) void debugSetExceptionBreakpoints(excToDto(get().exceptionFilters)).catch(() => undefined);
    },

    toggleExpand: async (key, ref) => {
      const open = get().expanded[key];
      if (open) {
        set((s) => {
          const e = { ...s.expanded };
          delete e[key];
          return { expanded: e };
        });
        return;
      }
      set((s) => ({ expanded: { ...s.expanded, [key]: true } }));
      const sid = get().paused?.sessionId;
      if (!sid || get().vars[ref]) return;
      const g = gen;
      try {
        const { variables } = await debugVariables(sid, ref);
        if (g === gen) set((s) => ({ vars: { ...s.vars, [ref]: variables } }));
      } catch (e) {
        addConsole('err', toMessage(e));
      }
    },

    setVariable: async (parentRef, v, value) => {
      const sid = get().paused?.sessionId;
      if (!sid) return 'No hay sesión en pausa';
      try {
        const r = await debugSetVariable(sid, parentRef, v.name, value);
        set((s) => ({
          vars: {
            ...s.vars,
            [parentRef]: (s.vars[parentRef] ?? []).map((x) =>
              x.name === v.name ? { ...x, value: r.value, type: r.type ?? x.type, variablesReference: r.variablesReference ?? x.variablesReference } : x,
            ),
          },
        }));
        void get().refreshWatches();
        return null;
      } catch (e) {
        return toMessage(e);
      }
    },

    evaluate: async (expr, ctx = 'repl') => {
      const sid = get().paused?.sessionId ?? get().rootSession;
      if (!sid) throw new Error('No hay sesión de depuración');
      return debugEvaluate(sid, expr, get().paused ? get().frameId : null, ctx);
    },

    addWatch: (expr) => {
      const e = expr.trim();
      if (!e || get().watches.includes(e)) return;
      set((s) => ({ watches: [...s.watches, e] }));
      const r = rootKey();
      if (r) save(WATCH_KEY(r), get().watches);
      void get().refreshWatches();
    },

    removeWatch: (expr) => {
      set((s) => ({ watches: s.watches.filter((w) => w !== expr) }));
      const r = rootKey();
      if (r) save(WATCH_KEY(r), get().watches);
    },

    refreshWatches: async () => {
      const p = get().paused;
      if (!p) return;
      const g = gen;
      const values: Record<string, WatchValue> = {};
      await Promise.all(
        get().watches.map(async (w) => {
          try {
            const r = await debugEvaluate(p.sessionId, w, get().frameId, 'watch');
            values[w] = { result: r.result, type: r.type, variablesReference: r.variablesReference };
          } catch (e) {
            values[w] = { error: toMessage(e) };
          }
        }),
      );
      if (g === gen) set({ watchValues: values });
    },

    consoleInput: async (text) => {
      const t = text.trim();
      if (!t) return;
      addConsole('in', t);
      try {
        const r = await get().evaluate(t, 'repl');
        addConsole('result', r.result);
        if (get().paused) void get().refreshWatches();
      } catch (e) {
        addConsole('err', toMessage(e));
      }
    },

    clearConsole: () => set({ console: [] }),
  };
});

/** Adaptador DAP para un tipo de run (`springBoot`, `python`, `node`, `maven`, …). */
export function kindToAdapter(kind: string | null): string | null {
  switch (kind) {
    case 'python':
      return 'python';
    case 'node':
      return 'node';
    case 'springBoot':
    case 'maven':
    case 'gradle':
    case 'java':
      return 'java';
    default:
      return null;
  }
}

/** ¿Hay sesión de depuración activa (arrancando, corriendo o en pausa)? */
export function isDebugging(s: Pick<DebugStore, 'rootSession' | 'starting'>): boolean {
  return s.rootSession != null || s.starting;
}
