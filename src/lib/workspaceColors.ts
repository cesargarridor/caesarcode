import type { WorkspaceColor } from './types';

/** Colores de identidad de un workspace. Son fijos (no cambian con el tema): amber coincide con el acento Oceanic. */
export const WORKSPACE_COLORS: Record<WorkspaceColor, string> = {
  amber: '#f59e0b',
  emerald: '#10b981',
  crimson: '#e11d48',
  sky: '#38bdf8',
  violet: '#a78bfa',
};
export const WORKSPACE_COLOR_NAMES = Object.keys(WORKSPACE_COLORS) as WorkspaceColor[];
