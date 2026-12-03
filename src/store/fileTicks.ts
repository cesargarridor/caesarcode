import { create } from 'zustand';

/** Contador por ruta que sube cuando el watcher avisa de que el archivo cambió en disco.
 *  Los visores que cargan por su cuenta (tablas) lo observan para recargar solos. */
interface FileTicks {
  ticks: Record<string, number>;
  bump: (paths: string[]) => void;
}

export const useFileTicks = create<FileTicks>((set) => ({
  ticks: {},
  bump: (paths) =>
    set((s) => {
      const next = { ...s.ticks };
      for (const p of paths) next[p] = (next[p] ?? 0) + 1;
      return { ticks: next };
    }),
}));
