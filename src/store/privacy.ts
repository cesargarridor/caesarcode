import { create } from 'zustand';

const KEY = 'cc.hideSecrets';

function load(): boolean {
  try {
    return localStorage.getItem(KEY) === '1';
  } catch {
    return false;
  }
}

function save(v: boolean) {
  try {
    localStorage.setItem(KEY, v ? '1' : '0');
  } catch {
    /* sin almacenamiento disponible */
  }
}

interface PrivacyStore {
  hideSecrets: boolean;
  toggle: () => void;
  set: (v: boolean) => void;
}

export const usePrivacy = create<PrivacyStore>((set, get) => ({
  hideSecrets: load(),
  toggle: () => get().set(!get().hideSecrets),
  set: (v) => {
    save(v);
    set({ hideSecrets: v });
  },
}));
