/** Parser CSV mínimo (RFC 4180: comillas, comillas dobles escapadas, saltos dentro de comillas). */
export function parseCsv(text: string, delimiter: string): string[][] {
  const out: string[][] = [];
  let row: string[] = [];
  let cell = '';
  let q = false;
  const src = text.replace(/^﻿/, '');
  for (let i = 0; i < src.length; i++) {
    const ch = src[i];
    if (q) {
      if (ch === '"') {
        if (src[i + 1] === '"') { cell += '"'; i++; } else q = false;
      } else cell += ch;
    } else if (ch === '"' && cell === '') q = true;
    else if (ch === delimiter) { row.push(cell); cell = ''; }
    else if (ch === '\n' || ch === '\r') {
      if (ch === '\r' && src[i + 1] === '\n') i++;
      row.push(cell); cell = '';
      out.push(row); row = [];
    } else cell += ch;
  }
  if (cell !== '' || row.length > 0) { row.push(cell); out.push(row); }
  return out;
}

/** Cabecera + filas → texto CSV con el separador dado (comilla solo cuando hace falta). */
export function stringifyCsv(headers: string[], rows: string[][], delimiter: string): string {
  const esc = (v: string) => (v.includes(delimiter) || /["\n\r]/.test(v) ? `"${v.replace(/"/g, '""')}"` : v);
  return [headers, ...rows].map((r) => r.map(esc).join(delimiter)).join('\n') + '\n';
}

/** Pegado desde Excel/Sheets/CSV: filas por salto de línea y celdas por tabulador. */
export function parseClipboardGrid(text: string): string[][] {
  const t = text.replace(/\r\n/g, '\n').replace(/\n$/, '');
  return t.split('\n').map((l) => l.split('\t'));
}
