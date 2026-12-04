import { create } from 'zustand';
import { useWorkspace } from './workspace';
import { useUi } from './ui';
import { fsCopy, fsExists, fsMove } from '../lib/ipc';
import { toMessage } from '../lib/errors';
import { basename, dirname, isSameOrInside } from '../lib/paths';

export type ClipMode = 'copy' | 'cut';

interface FileClipboard {
  mode: ClipMode | null;
  paths: string[];
  copy: (paths: string[]) => void;
  cut: (paths: string[]) => void;
  clear: () => void;
  /** Pega el portapapeles interno dentro de `destDir`. */
  paste: (destDir: string) => Promise<void>;
}

/** Quita rutas que ya están dentro de otra ruta de la lista (mover la carpeta ya las incluye). */
export function topLevelOnly(paths: string[]): string[] {
  const uniq = [...new Set(paths)];
  return uniq.filter((p) => !uniq.some((q) => q !== p && isSameOrInside(q, p)));
}

function isDirPath(path: string): boolean {
  const ws = useWorkspace.getState();
  if (ws.roots.some((r) => r.path === path)) return true;
  for (const list of Object.values(ws.children)) {
    const e = list.find((x) => x.path === path || x.compact?.path === path);
    if (e) return e.isDir;
  }
  return false;
}

/** Valida en cliente lo evidente para dar un mensaje claro antes de ir a disco. */
function checkMove(src: string, destDir: string): string | null {
  if (useWorkspace.getState().roots.some((r) => r.path === src)) return 'No se puede mover la raíz de un proyecto.';
  if (isDirPath(src) && isSameOrInside(src, destDir)) {
    return `No se puede mover «${basename(src)}» dentro de sí misma o de una de sus subcarpetas.`;
  }
  return null;
}

/** Copia (o mueve) `paths` dentro de `destDir`, preguntando ante colisiones. Devuelve las rutas resultantes. */
export async function transfer(paths: string[], destDir: string, mode: 'copy' | 'move'): Promise<string[]> {
  const ui = useUi.getState();
  const ws = useWorkspace.getState();
  const results: string[] = [];
  let all: 'overwrite' | 'cancel' | null = null;
  for (const src of topLevelOnly(paths)) {
    const name = basename(src);
    const sameDir = dirname(src) === destDir;
    try {
      if (mode === 'move') {
        if (sameDir) continue; // ya está ahí
        const bad = checkMove(src, destDir);
        if (bad) {
          ui.pushToast(bad);
          continue;
        }
      } else if (isDirPath(src) && isSameOrInside(src, destDir)) {
        ui.pushToast(`No se puede copiar «${name}» dentro de sí misma o de una de sus subcarpetas.`);
        continue;
      }
      let conflict: 'fail' | 'overwrite' | 'rename' = 'fail';
      if (mode === 'copy' && sameDir) {
        conflict = 'rename'; // copia en la misma carpeta: ArchivoCopy.java
      } else if (await fsExists(destDir, name)) {
        if (all === 'cancel') continue;
        if (all === 'overwrite') {
          conflict = 'overwrite';
        } else {
          const buttons =
            mode === 'copy'
              ? [
                  { label: 'Cancelar', value: 'cancel' },
                  { label: 'Renombrar', value: 'rename' },
                  { label: 'Sobrescribir', value: 'overwrite', variant: 'danger' as const },
                ]
              : [
                  { label: 'Cancelar', value: 'cancel' },
                  { label: 'Sobrescribir', value: 'overwrite', variant: 'danger' as const },
                ];
          const choice = await ui.ask(
            'Ya existe',
            `«${name}» ya existe en ${basename(destDir) || destDir}. ¿Qué quieres hacer?`,
            buttons,
          );
          if (choice !== 'overwrite' && choice !== 'rename') {
            all = 'cancel';
            continue;
          }
          conflict = choice;
        }
      }
      if (mode === 'copy') {
        results.push(await fsCopy(src, destDir, conflict));
      } else {
        const to = await fsMove(src, destDir, conflict === 'overwrite');
        results.push(to);
        await ws.afterMove(src, to);
      }
    } catch (e) {
      ui.pushToast(toMessage(e));
    }
  }
  if (results.length) {
    ws.expandDir(destDir);
    await ws.refreshContaining(destDir);
    if (mode === 'copy') {
      useWorkspace.setState({ selected: results[results.length - 1], selection: results });
    }
    ws.refreshGit();
  }
  return results;
}

export const useFileClipboard = create<FileClipboard>((set, get) => ({
  mode: null,
  paths: [],
  copy: (paths) => set({ mode: 'copy', paths: topLevelOnly(paths) }),
  cut: (paths) => set({ mode: 'cut', paths: topLevelOnly(paths) }),
  clear: () => set({ mode: null, paths: [] }),
  paste: async (destDir) => {
    const { mode, paths } = get();
    if (!mode || paths.length === 0) return;
    if (mode === 'cut') {
      // El corte se consume al pegar; la copia se mantiene para pegar varias veces.
      set({ mode: null, paths: [] });
      await transfer(paths, destDir, 'move');
    } else {
      await transfer(paths, destDir, 'copy');
    }
  },
}));
