import { useState } from 'react';
import { Minus, Plus } from 'lucide-react';
import { IconButton } from './IconButton';
import { TextInput } from './TextInput';
import { PathField } from './PathField';

export interface EnvRow {
  k: string;
  v: string;
}

export const rowsFromEnv = (env: Record<string, string> | undefined): EnvRow[] =>
  Object.entries(env ?? {}).map(([k, v]) => ({ k, v }));

export function envFromRows(rows: EnvRow[]): Record<string, string> {
  const out: Record<string, string> = {};
  for (const r of rows) if (r.k.trim()) out[r.k.trim()] = r.v;
  return out;
}

/** `A=1;B=2` (formato de IntelliJ). Un valor con `;` no cabe en este formato: usa la tabla. */
export function envToText(rows: EnvRow[]): string {
  return rows
    .filter((r) => r.k.trim())
    .map((r) => `${r.k.trim()}=${r.v}`)
    .join(';');
}
export function rowsFromText(text: string): EnvRow[] {
  const rows: EnvRow[] = [];
  for (const part of text.split(/[;\n]/)) {
    const i = part.indexOf('=');
    if (i > 0 && part.slice(0, i).trim()) rows.push({ k: part.slice(0, i).trim(), v: part.slice(i + 1) });
  }
  return rows;
}

interface Props {
  rows: EnvRow[];
  onRows: (rows: EnvRow[]) => void;
  envFile: string;
  /** Carpeta absoluta del servicio: con ella el .env se elige con el icono de carpeta. */
  baseDir?: string | null;
  onEnvFile: (v: string) => void;
}

/** Editor de variables de entorno: archivo .env (relativo al directorio) + filas clave/valor. */
export function EnvEditor({ rows, onRows, envFile, onEnvFile, baseDir = null }: Props) {
  const [asText, setAsText] = useState(false);
  const [text, setText] = useState('');
  return (
    <>
      <label className="block">
        <span className="mb-1 block text-ui text-muted">Archivo .env (relativo al directorio)</span>
        <PathField value={envFile} onChange={onEnvFile} base={baseDir} title="Archivo .env" placeholder=".env" ariaLabel="Archivo .env" />
      </label>
      <div>
        <div className="mb-1 flex items-center justify-between">
          <span className="text-ui text-muted">Variables de entorno</span>
          <span className="flex items-center gap-1">
            <button
              type="button"
              onClick={() => {
                if (asText) onRows(rowsFromText(text));
                else setText(envToText(rows));
                setAsText(!asText);
              }}
              className="rounded-md px-1.5 py-0.5 text-[11px] text-muted outline-none hover:bg-hover hover:text-fg focus-visible:ring-1 focus-visible:ring-accent"
            >
              {asText ? 'Ver como tabla' : 'Editar como texto'}
            </button>
            <IconButton label="Añadir variable" onClick={() => { setAsText(false); onRows([...rows, { k: '', v: '' }]); }}>
              <Plus size={14} />
            </IconButton>
          </span>
        </div>
        {asText ? (
          <>
            <TextInput
              className="font-mono"
              value={text}
              onChange={(e) => {
                setText(e.target.value);
                onRows(rowsFromText(e.target.value));
              }}
              placeholder="VAR=valor;VAR1=valor1"
              aria-label="Variables de entorno como texto"
            />
            <p className="mt-1 text-[11px] text-muted">Separadas por punto y coma: VAR=valor;VAR1=valor1</p>
          </>
        ) : (
        <div className="space-y-1">
          {rows.map((r, i) => (
            <div key={i} className="flex items-center gap-1">
              <TextInput
                className="w-2/5 font-mono"
                placeholder="CLAVE"
                value={r.k}
                onChange={(e) => onRows(rows.map((x, j) => (j === i ? { ...x, k: e.target.value } : x)))}
              />
              <TextInput
                className="font-mono"
                placeholder="valor"
                value={r.v}
                onChange={(e) => onRows(rows.map((x, j) => (j === i ? { ...x, v: e.target.value } : x)))}
              />
              <IconButton label="Quitar variable" onClick={() => onRows(rows.filter((_, j) => j !== i))}>
                <Minus size={14} />
              </IconButton>
            </div>
          ))}
        </div>
        )}
      </div>
    </>
  );
}
