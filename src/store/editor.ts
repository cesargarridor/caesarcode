import { create } from 'zustand';
import { EditorState, Transaction } from '@codemirror/state';
import type { ViewUpdate } from '@codemirror/view';
import { fsReadFile, fsWriteFile } from '../lib/ipc';
import { toMessage } from '../lib/errors';
import { basename, extOf, isSameOrInside } from '../lib/paths';
import { createEditorState, languageCompartment, type EditorHandlers } from '../components/editor/extensions';
import { languageFor } from '../components/editor/languages';
import { lspClose, lspOpen, lspResetSync, lspSave, scheduleDidChange } from '../components/editor/lsp/sync';
import { forgetPath, normalizeSplit, paneForNew, pickNeighborPath, registry, rekeyPath, toggleSplit, viewFor, type SplitState } from './editorRegistry';
import { useUi } from './ui';

export type TabKind = 'text' | 'binary' | 'tooLarge' | 'tabular' | 'media';
export interface Tab {
  path: string; name: string; dirty: boolean; kind: TabKind; isExternal: boolean;
  readOnly?: boolean; badge?: 'decompiled'; pane: 0 | 1;
}
/** Opciones de apertura: `readOnly`/`badge` solo se aplican al crear la pestaña; `pane` fuerza el panel. */
export interface OpenOpts { readOnly?: boolean; badge?: 'decompiled'; pane?: 0 | 1 }

import { tabularSavers } from './tabularSave';
const TABULAR_EXT = new Set(['csv', 'tsv', 'xlsx', 'xls', 'ods']);
const MEDIA_EXT = new Set([
  'png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp', 'ico', 'avif', 'svg',
  'mp3', 'wav', 'ogg', 'oga', 'flac', 'm4a', 'aac', 'opus',
  'mp4', 'webm', 'mov', 'm4v', 'ogv', 'mkv',
  'pdf',
]);

function kindByExt(path: string): 'tabular' | 'media' | null {
  const ext = (extOf(path) ?? '').toLowerCase();
  if (TABULAR_EXT.has(ext)) return 'tabular';
  if (MEDIA_EXT.has(ext)) return 'media';
  return null;
}

/** Externo = fuera de todas las raíces del workspace (cualquier raíz cuenta como interno). */
function externalFor(roots: string[], path: string): boolean {
  return !roots.some((r) => isSameOrInside(r, path));
}
export interface Cursor { line: number; col: number }
export interface RevealRequest { path: string; line: number; column: number; nonce: number }

interface EditorStore {
  tabs: Tab[];
  active: string | null;
  cursor: Cursor | null;
  reveal: RevealRequest | null;
  /** Raíces del workspace (las fija App.tsx); recalcula `isExternal`. */
  rootPaths: string[];
  setRoots: (roots: string[]) => void;
  openFile: (path: string, opts?: OpenOpts) => Promise<void>;
  /** `line` 1-based, `column` 0-based UTF-16. */
  openFileAt: (path: string, line: number, column: number, opts?: OpenOpts) => Promise<void>;
  /** Panel enfocado; `active` es siempre la pestaña activa de ese panel. */
  focusedPane: 0 | 1;
  /** Hay dos paneles visibles. */
  split: boolean;
  /** Pestaña activa de cada panel. */
  activeByPane: [string | null, string | null];
  /** Enfoca un panel (lo llama la UI al recibir foco o clic). */
  focusPane: (pane: 0 | 1) => void;
  /** Cmd+\ y botón de la cabecera de pestañas: divide (mueve la activa al panel 1) o fusiona. */
  splitToggle: () => void;
  /** Cierra las pestañas externas o con badge (pide confirmación si hay cambios sin guardar). */
  closeExternalTabs: () => void;
  setActive: (path: string) => void;
  save: (path: string) => Promise<void>;
  /** Cierra pidiendo confirmación si hay cambios sin guardar. */
  requestClose: (path: string) => Promise<void>;
  close: (path: string) => void;
  closeAll: () => void;
  /** Pestaña siguiente (+1) o anterior (-1), circular. */
  cycleTab: (delta: 1 | -1) => void;
  clearReveal: (nonce: number) => void;
  /** El archivo cambió en disco: recarga el contenido si no hay cambios sin guardar. */
  reloadFromDisk: (path: string) => Promise<void>;
  onPathRenamed: (oldPath: string, newPath: string) => void;
  onPathDeleted: (path: string) => void;
  refreshCursor: () => void;
}

const inflight = new Map<string, Promise<void>>();
let revealSeq = 0;

function cursorOf(state: EditorState): Cursor {
  const head = state.selection.main.head;
  const line = state.doc.lineAt(head);
  return { line: line.number, col: head - line.from + 1 };
}

function sameCursor(a: Cursor | null, b: Cursor | null) {
  return a === b || (!!a && !!b && a.line === b.line && a.col === b.col);
}

/** Estado de paneles tras aplicar un parche, normalizado (sin paneles vacíos) y con `active` derivado. */
function withPanes(s: EditorStore, patch: Partial<SplitState<Tab>>): Partial<EditorStore> {
  const n = normalizeSplit<Tab>({
    tabs: patch.tabs ?? s.tabs,
    split: patch.split ?? s.split,
    focusedPane: patch.focusedPane ?? s.focusedPane,
    activeByPane: patch.activeByPane ?? s.activeByPane,
  });
  return { ...n, active: n.activeByPane[n.focusedPane] };
}

// Cada view muestra un estado a la vez (registry.shown[pane]), así que los handlers no necesitan
// capturar la ruta: se resuelve en el momento y sobreviven a renombrados. Cmd+S solo salta en el
// view que tiene el foco, es decir, el del panel enfocado.
const handlers: EditorHandlers = {
  onSave: () => {
    const p = registry.shownPath;
    if (p) void useEditor.getState().save(p);
  },
  onUpdate: (u: ViewUpdate) => {
    const pane = registry.views.indexOf(u.view);
    const path = pane < 0 ? registry.shownPath : registry.shown[pane];
    if (!path) return;
    registry.states.set(path, u.state);
    const st = useEditor.getState();
    if (u.docChanged) {
      scheduleDidChange(path);
      const saved = registry.saved.get(path);
      const dirty = saved ? !u.state.doc.eq(saved) : true;
      const tab = st.tabs.find((t) => t.path === path);
      if (tab && tab.dirty !== dirty) {
        useEditor.setState({ tabs: st.tabs.map((t) => (t.path === path ? { ...t, dirty } : t)) });
      }
    }
    if ((u.docChanged || u.selectionSet) && (pane < 0 || pane === registry.focus)) {
      const c = cursorOf(u.state);
      if (!sameCursor(useEditor.getState().cursor, c)) useEditor.setState({ cursor: c });
    }
  },
};

export const useEditor = create<EditorStore>((set, get) => ({
  tabs: [],
  active: null,
  cursor: null,
  reveal: null,
  rootPaths: [],
  focusedPane: 0,
  split: false,
  activeByPane: [null, null],

  setRoots: (roots) => {
    set((s) => ({
      rootPaths: roots,
      tabs: s.tabs.map((t) => {
        const isExternal = externalFor(roots, t.path);
        return t.isExternal === isExternal ? t : { ...t, isExternal };
      }),
    }));
  },

  openFile: async (path, opts) => {
    if (get().tabs.some((t) => t.path === path)) {
      get().setActive(path);
      return;
    }
    const pending = inflight.get(path);
    if (pending) return pending.then(() => get().setActive(path));
    /** Añade la pestaña al panel pedido (o al enfocado) y la activa; si ya existe, solo la activa. */
    const addTab = (kind: TabKind) =>
      set((s) => {
        const act: [string | null, string | null] = [s.activeByPane[0], s.activeByPane[1]];
        const existing = s.tabs.find((t) => t.path === path);
        if (existing) {
          act[existing.pane] = path;
          return withPanes(s, { focusedPane: existing.pane, activeByPane: act });
        }
        const pane = paneForNew(s.split, s.focusedPane, s.tabs.length > 0 ? opts?.pane : 0);
        act[pane] = path;
        const tab: Tab = {
          path, name: basename(path), dirty: false, kind, isExternal: externalFor(s.rootPaths, path), pane,
          ...(opts?.readOnly ? { readOnly: true } : {}),
          ...(opts?.badge ? { badge: opts.badge } : {}),
        };
        return withPanes(s, { tabs: [...s.tabs, tab], split: s.split || pane === 1, focusedPane: pane, activeByPane: act });
      });
    const job = (async () => {
      try {
        const byExt = kindByExt(path);
        if (byExt) {
          // Tabular y multimedia: el visor carga el contenido; aquí no se lee el archivo.
          addTab(byExt);
          get().refreshCursor();
          return;
        }
        const fc = await fsReadFile(path);
        const kind: TabKind = fc.isBinary ? 'binary' : fc.tooLarge ? 'tooLarge' : 'text';
        if (kind === 'text' && !registry.states.has(path)) {
          const state = createEditorState(path, fc.text, handlers, { readOnly: fc.truncated || !!opts?.readOnly });
          registry.states.set(path, state);
          registry.saved.set(path, state.doc);
          // Las pestañas de solo lectura (código descompilado) no se abren en el servidor LSP.
          if (!opts?.readOnly) lspOpen(path, fc.text);
        }
        addTab(kind);
        get().refreshCursor();
      } catch (e) {
        useUi.getState().pushToast(toMessage(e));
      } finally {
        inflight.delete(path);
      }
    })();
    inflight.set(path, job);
    return job;
  },

  openFileAt: async (path, line, column, opts) => {
    await get().openFile(path, opts);
    if (get().active !== path) return; // falló la apertura
    set({ reveal: { path, line, column, nonce: ++revealSeq } });
  },

  setActive: (path) => {
    const tab = get().tabs.find((t) => t.path === path);
    if (!tab) return;
    set((s) => {
      const act: [string | null, string | null] = [s.activeByPane[0], s.activeByPane[1]];
      act[tab.pane] = path;
      return withPanes(s, { focusedPane: tab.pane, activeByPane: act });
    });
    get().refreshCursor();
  },

  focusPane: (pane) => {
    const s = get();
    if (pane === s.focusedPane || (pane === 1 && !s.split)) return;
    set(withPanes(s, { focusedPane: pane }));
    get().refreshCursor();
  },

  save: async (path) => {
    const tabular = tabularSavers.get(path);
    if (tabular) {
      await tabular();
      return;
    }
    const state = registry.states.get(path);
    if (!state) return;
    const doc = state.doc;
    try {
      await fsWriteFile(path, state.sliceDoc());
    } catch (e) {
      useUi.getState().pushToast(toMessage(e));
      return;
    }
    registry.saved.set(path, doc);
    lspSave(path, state.sliceDoc());
    const current = registry.states.get(path)?.doc ?? doc;
    const dirty = !current.eq(doc);
    set((s) => ({ tabs: s.tabs.map((t) => (t.path === path ? { ...t, dirty } : t)) }));
  },

  requestClose: async (path) => {
    const tab = get().tabs.find((t) => t.path === path);
    if (!tab) return;
    if (tab.dirty) {
      const choice = await useUi.getState().ask(
        'Cambios sin guardar',
        `${tab.name} tiene cambios sin guardar. ¿Quieres guardarlos antes de cerrar?`,
        [
          { label: 'Cancelar', value: 'cancel' },
          { label: 'No guardar', value: 'discard', variant: 'danger' },
          { label: 'Guardar', value: 'save', variant: 'primary' },
        ],
      );
      if (choice === null || choice === 'cancel') return;
      if (choice === 'save') {
        await get().save(path);
        if (get().tabs.find((t) => t.path === path)?.dirty) return; // el guardado falló
      }
    }
    get().close(path);
  },

  close: (path) => {
    const { tabs, activeByPane } = get();
    const tab = tabs.find((t) => t.path === path);
    if (!tab) return;
    const act: [string | null, string | null] = [activeByPane[0], activeByPane[1]];
    if (act[tab.pane] === path) act[tab.pane] = pickNeighborPath(tabs.filter((t) => t.pane === tab.pane), path);
    lspClose(path);
    forgetPath(path);
    set((s) => withPanes(s, { tabs: s.tabs.filter((t) => t.path !== path), activeByPane: act }));
    if (!get().active) set({ cursor: null });
    get().refreshCursor();
  },

  splitToggle: () => {
    const s = get();
    const r = toggleSplit<Tab>({ tabs: s.tabs, split: s.split, focusedPane: s.focusedPane, activeByPane: s.activeByPane }, s.active);
    if (!r) {
      if (!s.split) useUi.getState().pushToast('Abre al menos dos archivos para dividir el editor', 'info');
      return;
    }
    set({ ...r, active: r.activeByPane[r.focusedPane] });
    get().refreshCursor();
  },

  closeExternalTabs: () => {
    void (async () => {
      const targets = get().tabs.filter((t) => t.isExternal || t.badge);
      if (targets.length === 0) return;
      const dirty = targets.filter((t) => t.dirty);
      if (dirty.length > 0) {
        const choice = await useUi.getState().ask(
          'Cambios sin guardar',
          `${dirty.map((t) => t.name).join(', ')} tiene cambios sin guardar. Se perderán si cierras las pestañas externas.`,
          [
            { label: 'Cancelar', value: 'cancel' },
            { label: 'Cerrar sin guardar', value: 'discard', variant: 'danger' },
          ],
        );
        if (choice !== 'discard') return;
      }
      for (const t of targets) get().close(t.path);
    })();
  },

  closeAll: () => {
    for (const t of get().tabs) forgetPath(t.path);
    lspResetSync();
    set({ tabs: [], active: null, activeByPane: [null, null], split: false, focusedPane: 0, cursor: null, reveal: null });
  },

  cycleTab: (delta) => {
    const { tabs, active, focusedPane } = get();
    const mine = tabs.filter((t) => t.pane === focusedPane);
    if (mine.length < 2) return;
    const i = mine.findIndex((t) => t.path === active);
    const next = mine[(i + delta + mine.length) % mine.length];
    get().setActive(next.path);
  },

  clearReveal: (nonce) => {
    if (get().reveal?.nonce === nonce) set({ reveal: null });
  },

  reloadFromDisk: async (path) => {
    const tab = get().tabs.find((t) => t.path === path);
    if (!tab || tab.dirty || tab.kind !== 'text') return;
    let text: string;
    try {
      const fc = await fsReadFile(path);
      if (fc.isBinary || fc.tooLarge) return;
      text = fc.text;
    } catch {
      return; // borrado o ilegible: se deja la pestaña tal cual
    }
    // Releer el estado tras el await: el usuario pudo editar mientras tanto.
    if (get().tabs.find((t) => t.path === path)?.dirty) return;
    const view = viewFor(path);
    const st = view ? view.state : registry.states.get(path);
    if (!st) return;
    if (st.sliceDoc() === text) return; // eco de nuestro propio guardado
    const tr = st.update({
      changes: { from: 0, to: st.doc.length, insert: text },
      annotations: Transaction.addToHistory.of(false),
    });
    registry.saved.set(path, tr.newDoc);
    if (view) view.dispatch(tr);
    else registry.states.set(path, tr.state);
    scheduleDidChange(path);
  },

  onPathRenamed: (oldPath, newPath) => {
    const map = (p: string) => (isSameOrInside(oldPath, p) ? newPath + p.slice(oldPath.length) : p);
    for (const t of get().tabs) {
      if (!isSameOrInside(oldPath, t.path)) continue;
      const to = map(t.path);
      // El servidor conoce el documento por su URI: se cierra el viejo y se abre el nuevo.
      lspClose(t.path);
      rekeyPath(t.path, to);
      const st = registry.states.get(to);
      if (st) {
        // El lenguaje puede cambiar con la extensión.
        registry.states.set(to, st.update({ effects: languageCompartment.reconfigure(languageFor(to)) }).state);
        lspOpen(to, st.sliceDoc());
      }
    }
    // Con un view mostrando el estado renombrado hay que reflejar el nuevo estado.
    for (const i of [0, 1] as const) {
      const shown = registry.shown[i];
      const view = registry.views[i];
      const shownState = shown ? registry.states.get(shown) : undefined;
      if (view && shownState && view.state !== shownState) {
        const snap = view.scrollSnapshot();
        view.setState(shownState);
        view.dispatch({ effects: snap });
      }
    }
    set((s) => ({
      tabs: s.tabs.map((t) => (isSameOrInside(oldPath, t.path) ? { ...t, path: map(t.path), name: basename(map(t.path)) } : t)),
      active: s.active ? map(s.active) : null,
      activeByPane: [s.activeByPane[0] ? map(s.activeByPane[0]) : null, s.activeByPane[1] ? map(s.activeByPane[1]) : null],
      reveal: null,
    }));
  },

  onPathDeleted: (path) => {
    for (const t of get().tabs.filter((x) => isSameOrInside(path, x.path))) get().close(t.path);
  },

  refreshCursor: () => {
    const { active } = get();
    const st = active ? registry.states.get(active) : undefined;
    const c = st ? cursorOf(st) : null;
    if (!sameCursor(get().cursor, c)) set({ cursor: c });
  },
}));

// El alias registry.view/shownPath sigue al panel enfocado.
useEditor.subscribe((st) => {
  registry.focus = st.focusedPane;
});
