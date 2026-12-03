import { describe, expect, it } from 'vitest';
import { mergeRanges, patternSecretRanges } from './secretPatterns';

describe('patternSecretRanges', () => {
  it('detecta una access key de AWS en cualquier texto', () => {
    const t = 'const k = "AKIAIOSFODNN7EXAMPLE";';
    const [r] = patternSecretRanges(t);
    expect(t.slice(r.from, r.to)).toBe('AKIAIOSFODNN7EXAMPLE');
  });
  it('difumina solo el valor del secret key', () => {
    const t = 'aws_secret_access_key = wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY';
    const [r] = patternSecretRanges(t);
    expect(t.slice(r.from, r.to)).toBe('wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY');
  });
  it('cubre bloques PEM y no marca texto normal', () => {
    const t = 'a\n-----BEGIN RSA PRIVATE KEY-----\nAAAA\n-----END RSA PRIVATE KEY-----\nb';
    const [r] = patternSecretRanges(t);
    expect(t.slice(r.from, r.to).endsWith('PRIVATE KEY-----')).toBe(true);
    expect(patternSecretRanges('nada que ocultar AKIA')).toEqual([]);
  });
  it('mergeRanges une solapes', () => {
    expect(mergeRanges([{ from: 5, to: 9 }, { from: 0, to: 6 }])).toEqual([{ from: 0, to: 9 }]);
  });
});
