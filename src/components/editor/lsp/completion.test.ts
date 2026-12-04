import { describe, expect, it } from 'vitest';
import { isCallable, shiftAfter, triggerCharBefore } from './completion';

describe('completion helpers', () => {
  it('detecta el carácter disparador (. y @)', () => {
    expect(triggerCharBefore('rvice.')).toBe('.');
    expect(triggerCharBefore(' @')).toBe('@');
    expect(triggerCharBefore('ab')).toBeUndefined();
  });

  it('solo métodos/funciones llevan paréntesis', () => {
    expect(isCallable('method')).toBe(true);
    expect(isCallable('function')).toBe(true);
    expect(isCallable('class')).toBe(false);
    expect(isCallable(null)).toBe(false);
  });

  it('desplaza ediciones adicionales según la inserción principal', () => {
    // import en la línea 0 (antes de la inserción): no se mueve
    expect(shiftAfter(5, 100, 103, 20)).toBe(5);
    // posición tras la inserción: se desplaza por la diferencia de longitud
    expect(shiftAfter(200, 100, 103, 20)).toBe(217);
    expect(shiftAfter(103, 100, 103, 20)).toBe(120);
  });
});
