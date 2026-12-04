import { describe, expect, it } from 'vitest';
import { signatureParts } from './signature';

describe('signatureParts', () => {
  it('marca el parámetro activo dentro de la etiqueta', () => {
    const parts = signatureParts({
      label: 'findUsersById(String pool, String client)',
      documentation: null,
      parameters: ['String pool', 'String client'],
      activeParameter: 1,
    });
    expect(parts.map((p) => p[0]).join('')).toBe('findUsersById(String pool, String client)');
    expect(parts.filter((p) => p[1]).map((p) => p[0])).toEqual(['String client']);
  });

  it('sin parámetros devuelve la etiqueta entera', () => {
    expect(signatureParts({ label: 'size()', documentation: null, parameters: [], activeParameter: null })).toEqual([['size()', false]]);
  });
});
