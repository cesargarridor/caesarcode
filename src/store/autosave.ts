import { useEditor } from './editor';
import { useSettings } from './settings';

/** Autoguardado de pestañas de texto: tras `autoSaveDelay` ms sin cambios en una pestaña sucia
 *  se guarda sola. Se puede desactivar en Ajustes. */
const timers = new Map<string, ReturnType<typeof setTimeout>>();

function schedule(path: string) {
  clearTimeout(timers.get(path));
  timers.set(
    path,
    setTimeout(() => {
      timers.delete(path);
      const { autoSave } = useSettings.getState();
      const tab = useEditor.getState().tabs.find((t) => t.path === path);
      if (autoSave && tab?.dirty && tab.kind === 'text') void useEditor.getState().save(path);
    }, useSettings.getState().autoSaveDelay),
  );
}

let prev = new Map<string, unknown>();
useEditor.subscribe((s) => {
  const { autoSave } = useSettings.getState();
  const live = new Set(s.tabs.map((t) => t.path));
  for (const [p, t] of timers) {
    if (!live.has(p) || !autoSave) {
      clearTimeout(t);
      timers.delete(p);
    }
  }
  if (!autoSave) {
    prev = new Map();
    return;
  }
  const next = new Map<string, unknown>();
  for (const t of s.tabs) {
    if (t.kind !== 'text' || !t.dirty) continue;
    next.set(t.path, t);
    // Se reprograma solo cuando la pestaña pasa a sucia (los cambios siguientes los recoge `save`).
    if (!prev.has(t.path)) schedule(t.path);
  }
  prev = next;
});

// Al volver el foco a otra ventana también se guarda lo pendiente (como los IDE).
if (typeof window !== 'undefined') {
  window.addEventListener('blur', () => {
    if (!useSettings.getState().autoSave) return;
    for (const t of useEditor.getState().tabs) if (t.dirty && t.kind === 'text') void useEditor.getState().save(t.path);
  });
}
