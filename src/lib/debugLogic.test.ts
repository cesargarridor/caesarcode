import { describe, expect, it } from 'vitest';
import { adapterForFile, adapterForRunKind, computeInline, describeBreakpoint, stopReasonText } from './debugLogic';
import { samePath } from './paths';

const v = (name: string, value: string) => ({ name, value, variablesReference: 0 });

describe('computeInline', () => {
  const lines = ['def f(n):', '    total = n * 2  # n doble', '    msg = "total vale total"', '    return obj.total + total'];
  it('pinta variables conocidas al final de cada línea, sin strings ni comentarios ni miembros', () => {
    const r = computeInline(lines, [v('n', '21'), v('total', '42'), v('msg', "'x'"), v('obj', '<Foo>')], 4);
    expect(r).toEqual([
      { line: 1, text: 'n = 21' },
      { line: 2, text: 'total = 42, n = 21' },
      { line: 3, text: "msg = 'x'" },
      { line: 4, text: 'obj = <Foo>, total = 42' },
    ]);
  });
  it('no va más allá de la línea actual ni usa self/dunder/funciones', () => {
    const r = computeInline(lines, [v('n', '1'), v('self', 'x'), v('__name__', "'m'"), v('total', '<function total>')], 2);
    expect(r).toEqual([{ line: 1, text: 'n = 1' }, { line: 2, text: 'n = 1' }]);
  });
  it('trunca valores largos y respeta la ventana', () => {
    const r = computeInline(['a', 'a', 'a'], [v('a', 'x'.repeat(100))], 3, 0);
    expect(r).toHaveLength(1);
    expect(r[0].line).toBe(3);
    expect(r[0].text.length).toBeLessThan(50);
    expect(r[0].text.endsWith('…')).toBe(true);
  });
  it('sin variables no devuelve nada', () => {
    expect(computeInline(lines, [], 3)).toEqual([]);
  });
});

describe('selección de adaptador', () => {
  it('por tipo de Run', () => {
    expect(adapterForRunKind('springBoot')).toBe('java');
    expect(adapterForRunKind('maven')).toBe('java');
    expect(adapterForRunKind('python')).toBe('python');
    expect(adapterForRunKind('node')).toBe('node');
    expect(adapterForRunKind('rust')).toBeNull();
  });
  it('por extensión', () => {
    expect(adapterForFile('C:\\x\\main.PY')).toBe('python');
    expect(adapterForFile('/a/b.ts')).toBe('node');
    expect(adapterForFile('/a/App.java')).toBe('java');
    expect(adapterForFile('/a/readme.md')).toBeNull();
  });
});

describe('textos', () => {
  it('describe condiciones y motivos de parada', () => {
    expect(describeBreakpoint({ condition: 'x>1', logMessage: 'hi' })).toBe('Log: hi · Condición: x>1');
    expect(stopReasonText('breakpoint')).toBe('Detenido en un punto de ruptura');
    expect(stopReasonText('exception', null, 'ValueError')).toBe('Excepción: ValueError');
    expect(stopReasonText('x', 'Paused on exception', 'boom')).toBe('Paused on exception: boom');
  });
  it('samePath ignora separadores y la letra de unidad', () => {
    expect(samePath('C:\\a\\b.py', 'c:/a/b.py')).toBe(true);
    expect(samePath('/a/b.py', '/a/c.py')).toBe(false);
  });
});
