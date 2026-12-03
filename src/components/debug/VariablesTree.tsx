import { useState } from 'react';
import { ChevronDown, ChevronRight } from 'lucide-react';
import { useDebug } from '../../store/debug';
import type { DapVariable } from '../../lib/types';

function valueClass(v: DapVariable): string {
  const t = (v.type ?? '').toLowerCase();
  if (/^["'<]/.test(v.value) && !v.value.startsWith('<')) return 'text-[#c3e88d]';
  if (/^-?\d/.test(v.value) || /int|float|double|long|number/.test(t)) return 'text-[#f78c6c]';
  if (/^(true|false|none|null|undefined)$/i.test(v.value)) return 'text-[#c792ea]';
  return 'text-fg';
}

interface RowProps { v: DapVariable; parentRef: number; depth: number; path: string }

function VarRow({ v, parentRef, depth, path }: RowProps) {
  const expanded = useDebug((s) => !!s.expanded[path]);
  const children = useDebug((s) => (v.variablesReference ? s.vars[v.variablesReference] : undefined));
  const canSet = useDebug((s) => !!s.caps?.supportsSetVariable);
  const [editing, setEditing] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const expandable = v.variablesReference > 0;

  const commit = async () => {
    if (editing == null) return;
    const val = editing;
    setEditing(null);
    if (val === v.value) return;
    setErr(await useDebug.getState().setVariable(parentRef, v, val));
  };

  return (
    <>
      <div
        role="treeitem"
        aria-expanded={expandable ? expanded : undefined}
        data-testid="var-row"
        className="group flex h-[22px] items-center gap-1 pr-2 font-mono text-[12px] hover:bg-hover"
        style={{ paddingLeft: 6 + depth * 14 }}
      >
        <button
          type="button"
          tabIndex={-1}
          aria-label={expanded ? 'Contraer' : 'Expandir'}
          onClick={() => expandable && void useDebug.getState().toggleExpand(path, v.variablesReference)}
          className={`inline-flex h-4 w-4 shrink-0 items-center justify-center text-muted ${expandable ? '' : 'invisible'}`}
        >
          {expanded ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
        </button>
        <span className="shrink-0 text-[#82aaff]">{v.name}</span>
        <span className="text-muted">=</span>
        {editing != null ? (
          <input
            autoFocus
            value={editing}
            onChange={(e) => setEditing(e.target.value)}
            onBlur={() => void commit()}
            onKeyDown={(e) => {
              e.stopPropagation();
              if (e.key === 'Enter') void commit();
              if (e.key === 'Escape') setEditing(null);
            }}
            className="min-w-0 flex-1 rounded border border-accent/50 bg-canvas px-1 text-fg outline-none"
          />
        ) : (
          <span
            className={`min-w-0 flex-1 truncate ${valueClass(v)}`}
            title={`${v.value}${v.type ? `\n(${v.type})` : ''}${canSet ? '\nDoble clic para editar' : ''}`}
            onDoubleClick={() => canSet && setEditing(v.value)}
          >
            {v.value}
          </span>
        )}
        {err && <span className="shrink-0 truncate text-stop-text" title={err}>{err}</span>}
        {v.type && editing == null && <span className="hidden shrink-0 text-[11px] text-muted group-hover:inline">{v.type}</span>}
      </div>
      {expanded &&
        (children ?? []).map((c) => (
          <VarRow key={c.name} v={c} parentRef={v.variablesReference} depth={depth + 1} path={`${path}/${c.name}`} />
        ))}
      {expanded && !children && (
        <div className="py-0.5 font-mono text-[11px] text-muted" style={{ paddingLeft: 26 + depth * 14 }}>Cargando…</div>
      )}
    </>
  );
}

/** Árbol de variables del frame seleccionado (scopes → variables → hijos). */
export function VariablesTree() {
  const scopes = useDebug((s) => s.scopes);
  const vars = useDebug((s) => s.vars);
  const paused = useDebug((s) => !!s.paused);
  if (!paused) return <div className="px-3 py-3 text-ui text-muted">Las variables aparecen al detenerse en un breakpoint.</div>;
  if (scopes.length === 0) return <div className="px-3 py-3 text-ui text-muted">Cargando…</div>;
  return (
    <div role="tree" aria-label="Variables" className="py-1">
      {scopes.map((sc) => {
        const key = `s:${sc.variablesReference}`;
        return <ScopeRow key={key} name={sc.name} refId={sc.variablesReference} path={key} list={vars[sc.variablesReference]} />;
      })}
    </div>
  );
}

function ScopeRow({ name, refId, path, list }: { name: string; refId: number; path: string; list: DapVariable[] | undefined }) {
  const expanded = useDebug((s) => !!s.expanded[path]);
  return (
    <>
      <button
        type="button"
        onClick={() => void useDebug.getState().toggleExpand(path, refId)}
        className="flex h-[22px] w-full items-center gap-1 px-1.5 text-left text-[11px] uppercase tracking-wider text-muted outline-none hover:bg-hover"
      >
        {expanded ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
        {name}
      </button>
      {expanded && (list ? list.map((v) => <VarRow key={v.name} v={v} parentRef={refId} depth={1} path={`${path}/${v.name}`} />) : <div className="px-6 py-0.5 text-[11px] text-muted">Cargando…</div>)}
    </>
  );
}
