import { useEffect, useRef } from 'react';
import { syncDebugEditor } from './debug';
import { useDebug } from '../../store/debug';
import { EditorState } from '@codemirror/state';
import { EditorView } from '@codemirror/view';
import { registry, type PaneIdx } from '../../store/editorRegistry';
import { useEditor } from '../../store/editor';
import { useLsp } from '../../store/lsp';
import { DiagnosticsBadge } from './DiagnosticsBadge';
import { graphiteTheme } from './theme';
import { applyDiagnostics } from './lsp/diagnostics';

/**
 * Un EditorView por panel del split: al cambiar de pestaña se intercambia el EditorState con
 * view.setState(). El estado vive en `registry`, no en zustand.
 */
export function CodeEditor({ pane = 0 }: { pane?: PaneIdx }) {
  const hostRef = useRef<HTMLDivElement>(null);
  const active = useEditor((s) => s.activeByPane[pane]);
  const activeKind = useEditor((s) => s.tabs.find((t) => t.path === s.activeByPane[pane])?.kind ?? null);
  const readOnlyView = useEditor((s) => {
    const t = s.tabs.find((x) => x.path === s.activeByPane[pane]);
    // El código descompilado es de solo lectura por diseño: ya lo indica su chip, no el aviso de 5 MB.
    return t?.kind === 'text' && !t.readOnly && !!registry.states.get(t.path)?.readOnly;
  });
  const isFocused = useEditor((s) => s.focusedPane === pane);
  const reveal = useEditor((s) => s.reveal);
  const clearReveal = useEditor((s) => s.clearReveal);

  useEffect(() => {
    const view = new EditorView({
      parent: hostRef.current!,
      state: EditorState.create({ doc: '', extensions: [graphiteTheme, EditorState.readOnly.of(true)] }),
    });
    registry.views[pane] = view;
    return () => {
      // Guarda el scroll para que la pestaña conserve su posición al pasar al otro panel.
      const shown = registry.shown[pane];
      if (shown && registry.states.has(shown)) registry.scroll.set(shown, view.scrollSnapshot());
      if (registry.views[pane] === view) registry.views[pane] = null;
      registry.shown[pane] = null;
      view.destroy();
    };
  }, [pane]);

  // Cambio de pestaña: guarda scroll de la saliente y monta el estado de la entrante.
  useEffect(() => {
    const view = registry.views[pane];
    if (!view) return;
    const prev = registry.shown[pane];
    const target = active && activeKind === 'text' ? active : null;
    if (prev === target) return;
    if (prev && registry.states.has(prev)) registry.scroll.set(prev, view.scrollSnapshot());
    if (!target) {
      registry.shown[pane] = null;
      return;
    }
    const state = registry.states.get(target);
    if (!state) return;
    view.setState(state);
    registry.shown[pane] = target;
    const snap = registry.scroll.get(target);
    if (snap) view.dispatch({ effects: snap });
    // Diagnósticos que llegaron mientras la pestaña no estaba a la vista.
    applyDiagnostics(view, useLsp.getState().diagnostics[target] ?? []);
    const focused = useEditor.getState().focusedPane === pane;
    if (focused) useEditor.getState().refreshCursor();
    syncDebugEditor(view, target);
    if (focused) view.focus();
  }, [pane, active, activeKind]);

  // Diagnósticos en vivo de este panel (el store solo conoce la vista enfocada).
  useEffect(
    () =>
      useLsp.subscribe((s, prev) => {
        const path = registry.shown[pane];
        const view = registry.views[pane];
        if (path && view && s.diagnostics[path] !== prev.diagnostics[path]) applyDiagnostics(view, s.diagnostics[path] ?? []);
      }),
    [pane],
  );

  // Depurador: breakpoints, línea de ejecución y valores en línea del archivo mostrado.
  useEffect(() => {
    const sync = () => {
      const view = registry.views[pane];
      const path = registry.shown[pane];
      if (view && path) syncDebugEditor(view, path);
    };
    let prev = useDebug.getState();
    return useDebug.subscribe((s) => {
      if (s.bps !== prev.bps || s.paused !== prev.paused || s.frameId !== prev.frameId || s.frames !== prev.frames || s.inline !== prev.inline || s.muteAll !== prev.muteAll || s.rootSession !== prev.rootSession) sync();
      prev = s;
    });
  }, [pane]);

  // Salto a línea/columna (resultados de búsqueda). Va después del efecto de cambio de pestaña.
  useEffect(() => {
    const view = registry.views[pane];
    if (!reveal || !view || registry.shown[pane] !== reveal.path) return;
    const doc = view.state.doc;
    const line = doc.line(Math.min(Math.max(reveal.line, 1), doc.lines));
    const pos = line.from + Math.min(Math.max(reveal.column, 0), line.length);
    view.dispatch({ selection: { anchor: pos }, effects: EditorView.scrollIntoView(pos, { y: 'center' }) });
    view.focus();
    clearReveal(reveal.nonce);
  }, [pane, reveal, active, activeKind, clearReveal]);

  return (
    <div className="relative flex h-full w-full flex-col overflow-hidden">
      {/* El contador es del archivo activo (enfocado): solo se pinta en el panel enfocado. */}
      {isFocused && <DiagnosticsBadge />}
      {readOnlyView && (
        <div className="shrink-0 border-b border-amber-500/40 bg-amber-500/10 px-3 py-1 text-xs text-amber-300">
          Archivo &gt; 5 MB: vista parcial de solo lectura
        </div>
      )}
      <div ref={hostRef} className="min-h-0 flex-1 overflow-hidden" />
    </div>
  );
}
