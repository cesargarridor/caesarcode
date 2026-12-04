import { describe, expect, it } from 'vitest';
import { Text } from '@codemirror/state';
import { lspToOffset, toCmDiagnostics } from './diagnostics';
import type { DiagnosticDto } from '../../../lib/types';

const dto = (o: Partial<DiagnosticDto>): DiagnosticDto => ({
  fromLine: 0, fromChar: 0, toLine: 0, toChar: 0, severity: 'error', message: 'm', source: null, ...o,
});

describe('diagnostics LSP → CodeMirror', () => {
  const doc = Text.of(['int a = 1', 'int b = 2;', 'é😀x']);

  it('convierte línea/carácter a offsets con clamp', () => {
    expect(lspToOffset(doc, 1, 4)).toBe(doc.line(2).from + 4);
    expect(lspToOffset(doc, 1, 999)).toBe(doc.line(2).to);
    expect(lspToOffset(doc, 99, 0)).toBe(doc.length);
    expect(lspToOffset(doc, -1, 0)).toBe(0);
  });

  it('cuenta UTF-16 como CodeMirror (el emoji ocupa 2 unidades)', () => {
    expect(lspToOffset(doc, 2, 3)).toBe(doc.line(3).from + 3);
  });

  it('ensancha un rango vacío al final de línea («falta ;») para que se subraye', () => {
    const [d] = toCmDiagnostics(doc, [dto({ fromLine: 0, fromChar: 9, toLine: 0, toChar: 9 })]);
    expect(d.to - d.from).toBe(1);
    expect(d.to).toBe(doc.line(1).to);
  });

  it('ensancha un rango vacío en medio de línea hacia delante', () => {
    const [d] = toCmDiagnostics(doc, [dto({ fromLine: 1, fromChar: 3, toLine: 1, toChar: 3 })]);
    expect(d.from).toBe(doc.line(2).from + 3);
    expect(d.to).toBe(d.from + 1);
  });

  it('hint pasa a info y conserva fuente y mensaje', () => {
    const [d] = toCmDiagnostics(doc, [dto({ severity: 'hint', source: 'Java', message: 'x', toChar: 3 })]);
    expect(d).toMatchObject({ severity: 'info', source: 'Java', message: 'x' });
  });
});
