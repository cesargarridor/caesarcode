import { describe, expect, it } from 'vitest';
import { parseClipboardGrid, parseCsv, stringifyCsv } from './csvText';

describe('csvText', () => {
  it('parsea comillas, saltos y comillas dobles', () => {
    expect(parseCsv('a,b\n1,"x,\n""y"""\n', ',')).toEqual([['a', 'b'], ['1', 'x,\n"y"']]);
  });
  it('quita BOM y soporta CRLF y ;', () => {
    expect(parseCsv('﻿a;b\r\n1;2', ';')).toEqual([['a', 'b'], ['1', '2']]);
  });
  it('ida y vuelta', () => {
    const h = ['id', 'n'];
    const r = [['1', 'a,"b"'], ['2', '']];
    const [hh, ...rr] = parseCsv(stringifyCsv(h, r, ','), ',');
    expect([hh, rr]).toEqual([h, r]);
  });
  it('pegado de Excel', () => {
    expect(parseClipboardGrid('a\tb\r\nc\td\r\n')).toEqual([['a', 'b'], ['c', 'd']]);
  });
});
