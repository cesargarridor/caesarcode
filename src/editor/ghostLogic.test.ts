import { describe, expect, it } from 'vitest';
import { Text } from '@codemirror/state';
import { buildContext, languageName, splitFirstLine, usableSuggestion } from './ghostLogic';

describe('ghostLogic', () => {
  it('recorta ~100 líneas de prefijo y ~30 de sufijo', () => {
    const doc = Text.of(Array.from({ length: 300 }, (_, i) => `l${i}`));
    const pos = doc.line(150).from + 2; // "l1|49"
    const c = buildContext(doc, pos);
    expect(c.line).toBe(149);
    expect(c.character).toBe(2);
    expect(c.prefix.split('\n').length).toBe(101);
    expect(c.prefix.startsWith('l49\n')).toBe(true);
    expect(c.prefix.endsWith('l1')).toBe(true);
    expect(c.suffix.split('\n').length).toBe(31);
    expect(c.suffix.startsWith('49\n')).toBe(true);
  });
  it('maneja el inicio y el final del documento', () => {
    const doc = Text.of(['a', 'b']);
    expect(buildContext(doc, 0)).toEqual({ prefix: '', suffix: 'a\nb', line: 0, character: 0 });
    expect(buildContext(doc, 3).prefix).toBe('a\nb');
  });
  it('separa la primera línea del fantasma', () => {
    expect(splitFirstLine('a\nb\nc')).toEqual({ chunk: 'a', rest: '\nb\nc' });
    expect(splitFirstLine('solo')).toEqual({ chunk: 'solo', rest: '' });
    expect(splitFirstLine('\nb\nc')).toEqual({ chunk: '\nb', rest: '\nc' });
  });
  it('descarta sugerencias vacías y detecta el lenguaje', () => {
    expect(usableSuggestion('  \n')).toBeNull();
    expect(usableSuggestion(null)).toBeNull();
    expect(usableSuggestion('a\r\nb')).toBe('a\nb');
    expect(languageName('C:\\x\\Main.java')).toBe('java');
    expect(languageName('Makefile')).toBe('plaintext');
  });
});
