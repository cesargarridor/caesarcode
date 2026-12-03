import type { ImperativePanelHandle } from 'react-resizable-panels';

/** Referencias imperativas a paneles (atajos globales y barras de herramientas laterales). */
export const panelRefs = {
  sidebar: null as ImperativePanelHandle | null,
  bottom: null as ImperativePanelHandle | null,
  agents: null as ImperativePanelHandle | null,
};

/** Alterna un panel colapsable: lo abre si está plegado y lo pliega si está abierto. */
export function togglePanel(p: ImperativePanelHandle | null, open?: boolean): void {
  if (!p) return;
  const collapsed = p.isCollapsed();
  if (open === true || (open === undefined && collapsed)) p.expand();
  else if (open === false || !collapsed) p.collapse();
}
