import { create } from 'zustand';
import { composeAction, composeList } from '../lib/ipc';
import { toMessage } from '../lib/errors';
import type { ComposeProject } from '../lib/types';
import { useUi } from './ui';

interface ComposeState {
  projects: ComposeProject[];
  loading: boolean;
  /** `file::service` con una acción en curso. */
  busy: Set<string>;
  refresh: () => Promise<void>;
  act: (file: string, service: string, action: 'start' | 'stop' | 'restart') => Promise<void>;
}

export const useCompose = create<ComposeState>((set, get) => ({
  projects: [],
  loading: false,
  busy: new Set(),
  refresh: async () => {
    set({ loading: true });
    try {
      set({ projects: await composeList() });
    } catch (e) {
      useUi.getState().pushToast(toMessage(e));
    } finally {
      set({ loading: false });
    }
  },
  act: async (file, service, action) => {
    const key = `${file}::${service}`;
    set((s) => ({ busy: new Set(s.busy).add(key) }));
    try {
      await composeAction(file, service, action);
    } catch (e) {
      useUi.getState().pushToast(toMessage(e));
    } finally {
      set((s) => {
        const b = new Set(s.busy);
        b.delete(key);
        return { busy: b };
      });
      await get().refresh();
    }
  },
}));
