import { create } from 'zustand';
import { companionApps } from '../lib/ipc';
import type { CompanionApps } from '../lib/types';

interface CompanionStore {
  apps: CompanionApps;
  loaded: boolean;
  /** Consulta una vez (el backend cachea 60 s); `force` vuelve a preguntar. */
  load: (force?: boolean) => Promise<void>;
}

let inflight: Promise<void> | null = null;

export const useCompanion = create<CompanionStore>((set, get) => ({
  apps: { caesarApi: false, caesarDb: false },
  loaded: false,
  load: (force = false) => {
    if (get().loaded && !force) return Promise.resolve();
    if (inflight) return inflight;
    inflight = companionApps()
      .then((apps) => set({ apps, loaded: true }))
      .catch(() => set({ loaded: true }))
      .finally(() => { inflight = null; });
    return inflight;
  },
}));
