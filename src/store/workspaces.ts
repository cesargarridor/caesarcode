import { create } from 'zustand';
import { workspaceCreate, workspaceDelete, workspaceList, workspaceUpdate } from '../lib/ipc';
import { toMessage } from '../lib/errors';
import type { WorkspaceDef, WorkspaceInput } from '../lib/types';
import { useUi } from './ui';

interface WorkspacesStore {
  list: WorkspaceDef[];
  activeId: string | null;
  refresh: () => Promise<void>;
  create: (input: WorkspaceInput) => Promise<WorkspaceDef | null>;
  update: (id: string, patch: WorkspaceInput) => Promise<boolean>;
  remove: (id: string) => Promise<boolean>;
}

const fail = (e: unknown) => useUi.getState().pushToast(toMessage(e));

export const useWorkspaces = create<WorkspacesStore>((set, get) => ({
  list: [],
  activeId: null,
  refresh: async () => {
    try {
      const r = await workspaceList();
      set({ list: r.workspaces, activeId: r.activeId });
    } catch (e) {
      fail(e);
    }
  },
  create: async (input) => {
    try {
      const d = await workspaceCreate(input);
      await get().refresh();
      return d;
    } catch (e) {
      fail(e);
      return null;
    }
  },
  update: async (id, patch) => {
    try {
      await workspaceUpdate(id, patch);
      await get().refresh();
      return true;
    } catch (e) {
      fail(e);
      return false;
    }
  },
  remove: async (id) => {
    try {
      await workspaceDelete(id);
      await get().refresh();
      return true;
    } catch (e) {
      fail(e);
      return false;
    }
  },
}));
