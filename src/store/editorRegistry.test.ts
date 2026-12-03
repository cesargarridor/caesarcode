import { describe, expect, it } from 'vitest';
import { normalizeSplit, paneForNew, pickNeighborPath, toggleSplit, type PaneTab, type SplitState } from './editorRegistry';

const tab = (path: string, pane: 0 | 1 = 0): PaneTab => ({ path, pane });
const st = (tabs: PaneTab[], over: Partial<SplitState<PaneTab>> = {}): SplitState<PaneTab> => ({
  tabs, split: false, focusedPane: 0, activeByPane: [tabs.length ? tabs[tabs.length - 1].path : null, null], ...over,
});

describe('pickNeighborPath', () => {
  it('elige la misma posición o la última', () => {
    const t = [tab('a'), tab('b'), tab('c')];
    expect(pickNeighborPath(t, 'b')).toBe('c');
    expect(pickNeighborPath(t, 'c')).toBe('b');
    expect(pickNeighborPath([tab('a')], 'a')).toBeNull();
  });
});

describe('toggleSplit', () => {
  it('mueve la activa al panel 1 y la enfoca', () => {
    const r = toggleSplit(st([tab('a'), tab('b'), tab('c')]), 'b')!;
    expect(r.split).toBe(true);
    expect(r.tabs.find((t) => t.path === 'b')!.pane).toBe(1);
    expect(r.focusedPane).toBe(1);
    expect(r.activeByPane).toEqual(['c', 'b']);
  });
  it('no divide con menos de 2 pestañas', () => {
    expect(toggleSplit(st([tab('a')]), 'a')).toBeNull();
    expect(toggleSplit(st([]), null)).toBeNull();
  });
  it('con split fusiona todo en el panel 0 y conserva la enfocada', () => {
    const s = st([tab('a'), tab('b', 1)], { split: true, focusedPane: 1, activeByPane: ['a', 'b'] });
    const r = toggleSplit(s, 'b')!;
    expect(r.split).toBe(false);
    expect(r.tabs.every((t) => t.pane === 0)).toBe(true);
    expect(r.activeByPane).toEqual(['b', null]);
    expect(r.focusedPane).toBe(0);
  });
});

describe('normalizeSplit', () => {
  it('un panel vacío deshace el split', () => {
    const r = normalizeSplit(st([tab('a')], { split: true, focusedPane: 1, activeByPane: ['a', null] }));
    expect(r.split).toBe(false);
    expect(r.focusedPane).toBe(0);
    expect(r.activeByPane).toEqual(['a', null]);
  });
  it('cierra el panel 1 al quedarse sin pestañas y conserva la activa del 0', () => {
    const r = normalizeSplit(st([tab('a'), tab('b')], { split: true, focusedPane: 1, activeByPane: ['a', null] }));
    expect(r.split).toBe(false);
    expect(r.tabs.every((t) => t.pane === 0)).toBe(true);
  });
  it('corrige activas que no pertenecen a su panel', () => {
    const r = normalizeSplit(st([tab('a'), tab('b'), tab('c', 1)], { split: true, activeByPane: ['c', 'zzz'] }));
    expect(r.activeByPane).toEqual(['b', 'c']);
  });
  it('sin pestañas todo queda a null', () => {
    expect(normalizeSplit(st([], { split: true })).activeByPane).toEqual([null, null]);
  });
});

describe('paneForNew', () => {
  it('usa el panel pedido, el enfocado con split o el 0', () => {
    expect(paneForNew(false, 0, 1)).toBe(1);
    expect(paneForNew(true, 1)).toBe(1);
    expect(paneForNew(false, 1)).toBe(0);
    expect(paneForNew(true, 1, 0)).toBe(0);
  });
});
