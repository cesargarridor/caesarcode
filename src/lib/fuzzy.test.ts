import { describe, expect, it } from 'vitest';
import { fuzzyFilter, fuzzyMatch } from './fuzzy';

describe('fuzzyMatch', () => {
  it('vacío coincide con todo', () => {
    expect(fuzzyMatch('', 'Maven: Test')).toEqual({ score: 0, indices: [] });
  });
  it('no subsecuencia => null', () => {
    expect(fuzzyMatch('xyz', 'Maven: Test')).toBeNull();
    expect(fuzzyMatch('tsm', 'Maven: Test')).toBeNull();
  });
  it('ignora mayúsculas y acentos', () => {
    expect(fuzzyMatch('dividir', 'Editor: DÍVIDIR pantalla')).not.toBeNull();
    expect(fuzzyMatch('SERV', 'Servicios')?.indices).toEqual([0, 1, 2, 3]);
  });
  it('devuelve índices ordenados', () => {
    const m = fuzzyMatch('mct', 'Maven: Clean Test')!;
    expect(m.indices).toEqual([...m.indices].sort((a, b) => a - b));
    expect(m.indices.map((i) => 'Maven: Clean Test'[i].toLowerCase()).join('')).toBe('mct');
  });
  it('inicio de palabra puntúa más que mitad de palabra', () => {
    const a = fuzzyMatch('ct', 'Clean Test')!;
    const b = fuzzyMatch('ct', 'Direct tap')!; // c en mitad
    expect(a.score).toBeGreaterThan(b.score);
  });
  it('contiguas puntúan más que dispersas', () => {
    expect(fuzzyMatch('test', 'atest')!.score).toBeGreaterThan(fuzzyMatch('test', 'atbecsdt')!.score);
  });
  it('los espacios de la consulta se ignoran', () => {
    expect(fuzzyMatch('mvn test', 'Maven: Test')).not.toBeNull();
  });
});

describe('fuzzyFilter', () => {
  const cmds = ['Maven: Clean Install', 'Maven: Test', 'Editor: Dividir pantalla', 'LSP: Reiniciar servidor'];
  it('sin consulta conserva el orden', () => {
    expect(fuzzyFilter('', cmds, (c) => c).map((r) => r.item)).toEqual(cmds);
  });
  it('ordena por mejor coincidencia', () => {
    const r = fuzzyFilter('test', cmds, (c) => c).map((r) => r.item);
    expect(r[0]).toBe('Maven: Test');
  });
  it('filtra no coincidentes', () => {
    expect(fuzzyFilter('lsp', cmds, (c) => c).map((r) => r.item)).toEqual(['LSP: Reiniciar servidor']);
  });
});
