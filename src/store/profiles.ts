import { create } from 'zustand';
import { profilesDetect, servicesSetProfiles } from '../lib/ipc';
import { toMessage } from '../lib/errors';
import type { ProfilesInfo } from '../lib/types';
import { useUi } from './ui';

interface Saved { spring: string | null; aws: string | null }

const keyOf = (root: string) => `cc.profiles.${root}`;

function readSaved(root: string): Saved {
  try {
    const raw = localStorage.getItem(keyOf(root));
    if (raw) {
      const v = JSON.parse(raw) as Partial<Saved>;
      return { spring: v.spring ?? null, aws: v.aws ?? null };
    }
  } catch {
    /* almacenamiento no disponible o corrupto */
  }
  return { spring: null, aws: null };
}

interface ProfilesState {
  root: string | null;
  info: ProfilesInfo;
  spring: string | null;
  aws: string | null;
  /** Detecta los perfiles de la raíz, restaura la elección guardada y la aplica al backend. */
  load: (root: string | null) => Promise<void>;
  setSpring: (p: string | null) => void;
  setAws: (p: string | null) => void;
}

let token = 0;

export const useProfiles = create<ProfilesState>((set, get) => {
  const apply = () => {
    const { root, spring, aws } = get();
    if (root) {
      try {
        localStorage.setItem(keyOf(root), JSON.stringify({ spring, aws }));
      } catch {
        /* sin persistencia */
      }
    }
    servicesSetProfiles(spring, aws).catch((e) => useUi.getState().pushToast(toMessage(e)));
  };
  return {
    root: null,
    info: { spring: [], aws: [] },
    spring: null,
    aws: null,
    load: async (root) => {
      const my = ++token;
      if (!root) {
        set({ root: null, info: { spring: [], aws: [] }, spring: null, aws: null });
        void servicesSetProfiles(null, null).catch(() => undefined);
        return;
      }
      const saved = readSaved(root);
      let info: ProfilesInfo = { spring: [], aws: [] };
      try {
        info = await profilesDetect(root);
      } catch {
        /* sin perfiles detectables */
      }
      if (my !== token) return;
      set({
        root,
        info,
        // Una elección guardada que ya no existe se descarta.
        spring: saved.spring && info.spring.includes(saved.spring) ? saved.spring : null,
        aws: saved.aws && info.aws.includes(saved.aws) ? saved.aws : null,
      });
      apply();
    },
    setSpring: (p) => {
      set({ spring: p });
      apply();
    },
    setAws: (p) => {
      set({ aws: p });
      apply();
    },
  };
});
