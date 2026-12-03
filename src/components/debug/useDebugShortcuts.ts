import { useEffect } from 'react';
import { isDebugging, useDebug } from '../../store/debug';
import { registry } from '../../store/editorRegistry';
import { useEditor } from '../../store/editor';
import { useUi } from '../../store/ui';

/** Atajos de IntelliJ del depurador (fase de captura: ganan al editor y al resto de la app). */
export function useDebugShortcuts() {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const d = useDebug.getState();
      const k = e.key;
      const run = (fn: () => void) => {
        e.preventDefault();
        e.stopPropagation();
        fn();
      };
      const paused = !!d.paused;
      const noMod = !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey;
      if (k === 'F9' && noMod) return paused ? run(() => void d.control('continue')) : undefined;
      if (k === 'F8' && noMod) return paused ? run(() => void d.control('next')) : undefined;
      if (k === 'F7' && noMod) return paused ? run(() => void d.control('stepIn')) : undefined;
      if (k === 'F8' && e.shiftKey && !e.ctrlKey && !e.altKey) return paused ? run(() => void d.control('stepOut')) : undefined;
      if (k === 'F7' && e.shiftKey && e.altKey) return paused ? run(() => void d.control('forceStepIn')) : undefined;
      if (k === 'F9' && e.altKey && !e.shiftKey) return paused ? run(() => void d.runToCursor()) : undefined;
      if (k === 'F8' && e.altKey && !e.shiftKey) return isDebugging(d) ? run(() => useUi.getState().openModal('debugEvaluate')) : undefined;
      if (k === 'F10' && e.altKey) return paused ? run(() => d.showExecutionPoint()) : undefined;
      if (k === 'F5' && e.ctrlKey) return d.lastStart ? run(() => void d.rerun()) : undefined;
      if (k === 'F9' && e.shiftKey && !e.ctrlKey && !e.altKey) return run(() => void d.startFromSelection());
      if (k === 'F8' && e.ctrlKey && e.shiftKey) return run(() => useUi.getState().openModal('debugBreakpoints'));
      if (k === 'F8' && e.ctrlKey && !e.shiftKey && !e.altKey) {
        const path = useEditor.getState().active;
        const view = registry.view;
        if (!path || !view || registry.shownPath !== path) return;
        return run(() => d.toggleBp(path, view.state.doc.lineAt(view.state.selection.main.head).number));
      }
      if (k === 'F2' && e.ctrlKey && isDebugging(d)) {
        // Ctrl+F2 también detiene la sesión de depuración (además del Stop del Run).
        void d.stop();
      }
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, []);
}
