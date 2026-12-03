import { describe, expect, it } from 'vitest';
import { findSymbolLine } from './definition';

const SRC = `package org.demo;

import org.demo.Util;

/*
 * Util docs
 */
public class Util {
    private int count;

    public static String trim(String s) {
        return trim(s, 1);
    }

    public static String trim(String s, int n) {
        return s;
    }
}
`;

describe('findSymbolLine', () => {
  it('prefiere la declaración de clase', () => {
    expect(findSymbolLine(SRC, 'Util')).toBe(8);
  });
  it('encuentra el primer método declarado, no sus llamadas', () => {
    expect(findSymbolLine(SRC, 'trim')).toBe(11);
  });
  it('encuentra campos', () => {
    expect(findSymbolLine(SRC, 'count')).toBe(9);
  });
  it('cae a la línea 1 si no está', () => {
    expect(findSymbolLine(SRC, 'nope')).toBe(1);
    expect(findSymbolLine(SRC, '')).toBe(1);
  });
});
