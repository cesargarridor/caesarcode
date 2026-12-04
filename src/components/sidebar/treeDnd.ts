import { useCallback, useEffect, useRef } from 'react';
import { create } from 'zustand';
import { useWorkspace } from '../../store/workspace';
import { topLevelOnly, transfer } from '../../store/fileClipboard';
import { dirname, isSameOrInside } from '../../lib/paths';

interface DndState {
  dragging: string[];
  over: string | null;
  set: (patch: Partial<Pick<DndState, 'dragging' | 'over'>>) => void;
}

export const useTreeDnd = create<DndState>((set) => ({ dragging: [], over: null, set: (p) => set(p) }));

function isDirPath(path: string): boolean {
  const ws = useWorkspace.getState();
  if (ws.roots.some((r) => r.path === path)) return true;
  for (const list of Object.values(ws.children)) {
    const e = list.find((x) => x.path === path || x.compact?.path === path);
    if (e) return e.isDir;
  }
  return false;
}

/** Un drop es válido si ningún elemento es una raíz, se mete en sí mismo/subcarpeta o ya vive en `dest`. */
export function canDropOn(dest: string): boolean {
  const items = topLevelOnly(useTreeDnd.getState().dragging);
  if (items.length === 0) return false;
  const roots = useWorkspace.getState().roots;
  return items.some(
    (p) => !roots.some((r) => r.path === p) && !(isDirPath(p) && isSameOrInside(p, dest)) && dirname(p) !== dest,
  );
}

export const EXPAND_DELAY_MS = 500;

/** Props de arrastre para una fila: se puede arrastrar y es destino de drop (archivos → su carpeta padre). */
export function useTreeNodeDnd(key: string, isDir: boolean, expanded: boolean, draggable: boolean) {
  const dest = isDir ? key : dirname(key);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const clearTimer = () => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
  };
  useEffect(() => clearTimer, []);

  const onDragStart = useCallback(
    (e: React.DragEvent) => {
      const ws = useWorkspace.getState();
      const paths = ws.selection.includes(key) ? ws.selection : [key];
      if (!ws.selection.includes(key)) ws.select(key);
      useTreeDnd.getState().set({ dragging: paths });
      e.dataTransfer.effectAllowed = 'move';
      e.dataTransfer.setData('text/plain', paths.join('\n'));
    },
    [key],
  );

  const onDragOver = useCallback(
    (e: React.DragEvent) => {
      if (!canDropOn(dest)) return;
      e.preventDefault();
      e.stopPropagation();
      e.dataTransfer.dropEffect = 'move';
      const st = useTreeDnd.getState();
      if (st.over !== dest) st.set({ over: dest });
      if (isDir && !expanded && !timer.current) {
        timer.current = setTimeout(() => {
          timer.current = null;
          useWorkspace.getState().expandDir(key);
        }, EXPAND_DELAY_MS);
      }
    },
    [dest, isDir, expanded, key],
  );

  const onDragLeave = useCallback(() => {
    clearTimer();
    const st = useTreeDnd.getState();
    if (st.over === dest) st.set({ over: null });
  }, [dest]);

  const onDrop = useCallback(
    (e: React.DragEvent) => {
      clearTimer();
      const st = useTreeDnd.getState();
      const paths = st.dragging;
      st.set({ dragging: [], over: null });
      if (!canDropOnWith(paths, dest)) return;
      e.preventDefault();
      e.stopPropagation();
      void transfer(paths, dest, 'move');
    },
    [dest],
  );

  const onDragEnd = useCallback(() => {
    clearTimer();
    useTreeDnd.getState().set({ dragging: [], over: null });
  }, []);

  return { draggable, onDragStart, onDragOver, onDragLeave, onDrop, onDragEnd };
}

function canDropOnWith(paths: string[], dest: string): boolean {
  const prev = useTreeDnd.getState().dragging;
  useTreeDnd.setState({ dragging: paths });
  const ok = canDropOn(dest);
  useTreeDnd.setState({ dragging: prev });
  return ok;
}

/** Drop sobre el espacio vacío del árbol → raíz principal. */
export function useTreeBackgroundDnd(rootPath: string) {
  return {
    onDragOver: (e: React.DragEvent) => {
      if (!canDropOn(rootPath)) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = 'move';
      const st = useTreeDnd.getState();
      if (st.over !== rootPath) st.set({ over: rootPath });
    },
    onDrop: (e: React.DragEvent) => {
      const st = useTreeDnd.getState();
      const paths = st.dragging;
      st.set({ dragging: [], over: null });
      if (!canDropOnWith(paths, rootPath)) return;
      e.preventDefault();
      void transfer(paths, rootPath, 'move');
    },
  };
}
