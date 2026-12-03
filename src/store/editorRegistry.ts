// Estado de CodeMirror FUERA de zustand: los EditorState son grandes y mutables por transacción.
// Hay hasta DOS EditorView (uno por panel del split); cada pestaña guarda su EditorState y se
// intercambia con view.setState(). `registry.view`/`shownPath` siguen apuntando a la vista ENFOCADA.
import type { EditorState, StateEffect, Text } from '@codemirror/state';
import type { EditorView } from '@codemirror/view';

export type PaneIdx = 0 | 1;

export const registry = {
  /** EditorState por ruta (siempre el último conocido). */
  states: new Map<string, EditorState>(),
  /** Documento tal como está en disco, para calcular `dirty` (deshacer hasta el original limpia el punto). */
  saved: new Map<string, Text>(),
  /** Posición de scroll por pestaña. */
  scroll: new Map<string, StateEffect<unknown>>(),
  /** EditorView de cada panel (los crea CodeEditor). */
  views: [null, null] as [EditorView | null, EditorView | null],
  /** Ruta cuyo estado está mostrando ahora cada view. */
  shown: [null, null] as [string | null, string | null],
  /** Panel enfocado (lo sincroniza el store del editor). */
  focus: 0 as PaneIdx,
  /** Vista del panel enfocado (alias de compatibilidad). */
  get view(): EditorView | null {
    return this.views[this.focus];
  },
  /** Ruta mostrada en el panel enfocado (alias de compatibilidad). */
  get shownPath(): string | null {
    return this.shown[this.focus];
  },
};

/** Ruta que muestra `view` (a diferencia de `shownPath`, correcta también en el panel no enfocado). */
export function pathOfView(view: EditorView | null | undefined): string | null {
  if (!view) return null;
  const i = registry.views.indexOf(view);
  return i < 0 ? null : registry.shown[i];
}

/** Vista que muestra ahora `path`, si alguna. */
export function viewFor(path: string): EditorView | null {
  for (const i of [0, 1] as const) {
    if (registry.shown[i] === path && registry.views[i]) return registry.views[i];
  }
  return null;
}

export function forgetPath(path: string) {
  registry.states.delete(path);
  registry.saved.delete(path);
  registry.scroll.delete(path);
  for (const i of [0, 1] as const) if (registry.shown[i] === path) registry.shown[i] = null;
}

/** Re-asigna las entradas de `oldPath` a `newPath` (renombrado de archivo o carpeta). */
export function rekeyPath(oldPath: string, newPath: string) {
  for (const map of [registry.states, registry.saved, registry.scroll] as Map<string, unknown>[]) {
    const v = map.get(oldPath);
    if (v !== undefined) {
      map.delete(oldPath);
      map.set(newPath, v);
    }
  }
  for (const i of [0, 1] as const) if (registry.shown[i] === oldPath) registry.shown[i] = newPath;
}

// ---------------------------------------------------------------------------------------------
// Lógica pura del split (sin DOM ni CodeMirror): se prueba en editorRegistry.test.ts.
// ---------------------------------------------------------------------------------------------

export interface PaneTab { path: string; pane: PaneIdx }
export interface SplitState<T extends PaneTab> {
  tabs: T[];
  split: boolean;
  focusedPane: PaneIdx;
  activeByPane: [string | null, string | null];
}

/** Pestaña vecina dentro de la lista `paneTabs` al cerrar `closing` (la misma posición, o la última). */
export function pickNeighborPath(paneTabs: { path: string }[], closing: string): string | null {
  const i = paneTabs.findIndex((t) => t.path === closing);
  const rest = paneTabs.filter((t) => t.path !== closing);
  if (rest.length === 0) return null;
  return rest[Math.min(Math.max(i, 0), rest.length - 1)].path;
}

/**
 * Normaliza: sin split todo vive en el panel 0; un panel vacío deshace el split; la pestaña activa
 * de cada panel existe y pertenece a ese panel.
 */
export function normalizeSplit<T extends PaneTab>(s: SplitState<T>): SplitState<T> {
  let { tabs, split } = s;
  const n0 = tabs.filter((t) => t.pane === 0).length;
  const n1 = tabs.length - n0;
  if (split && (n0 === 0 || n1 === 0)) split = false;
  if (!split) tabs = tabs.map((t) => (t.pane === 0 ? t : { ...t, pane: 0 as const }));
  const act: [string | null, string | null] = [s.activeByPane[0], s.activeByPane[1]];
  for (const p of [0, 1] as const) {
    const inPane = tabs.filter((t) => t.pane === p);
    if (!split && p === 1) {
      act[1] = null;
    } else if (!act[p] || !inPane.some((t) => t.path === act[p])) {
      act[p] = inPane.length ? inPane[inPane.length - 1].path : null;
    }
  }
  // Al deshacer el split se conserva como activa la que estaba enfocada.
  if (!split && s.split && s.activeByPane[s.focusedPane] && tabs.some((t) => t.path === s.activeByPane[s.focusedPane])) {
    act[0] = s.activeByPane[s.focusedPane];
  }
  return { tabs, split, focusedPane: split ? s.focusedPane : 0, activeByPane: act };
}

/** Con split lo deshace (todo al panel 0); sin split mueve la pestaña activa al panel 1 (necesita ≥ 2 pestañas). */
export function toggleSplit<T extends PaneTab>(s: SplitState<T>, active: string | null): SplitState<T> | null {
  if (s.split) {
    const r = normalizeSplit({ ...s, split: false });
    const keep = s.activeByPane[s.focusedPane];
    // Al fusionar queda activa la pestaña que estaba enfocada.
    return keep && r.tabs.some((t) => t.path === keep) ? { ...r, activeByPane: [keep, null] } : r;
  }
  if (!active || s.tabs.length < 2 || !s.tabs.some((t) => t.path === active)) return null;
  const tabs = s.tabs.map((t) => (t.path === active ? { ...t, pane: 1 as const } : t));
  const left = pickNeighborPath(s.tabs.filter((t) => t.pane === 0), active);
  return normalizeSplit({ tabs, split: true, focusedPane: 1, activeByPane: [left, active] });
}

/** Panel en el que se abre una pestaña nueva. */
export function paneForNew(split: boolean, focusedPane: PaneIdx, wanted?: PaneIdx): PaneIdx {
  if (wanted === 1) return 1;
  if (wanted === 0) return 0;
  return split ? focusedPane : 0;
}
