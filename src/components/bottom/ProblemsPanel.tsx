import { useMemo, useState } from 'react';
import { AlertTriangle, CircleAlert, Info } from 'lucide-react';
import { useLsp } from '../../store/lsp';
import { useEditor } from '../../store/editor';
import { basename } from '../../lib/paths';
import type { DiagnosticDto } from '../../lib/types';

const ICON = {
  error: <CircleAlert size={13} className="shrink-0 text-stop-text" />,
  warning: <AlertTriangle size={13} className="shrink-0 text-amber-400" />,
  info: <Info size={13} className="shrink-0 text-accent" />,
  hint: <Info size={13} className="shrink-0 text-muted" />,
};
const ORDER = { error: 0, warning: 1, info: 2, hint: 3 } as const;

/** Lista de problemas y avisos estilo IntelliJ: pestaña «File» y «Project Errors». */
export function ProblemsPanel() {
  const diagnostics = useLsp((s) => s.diagnostics);
  const active = useEditor((s) => s.active);
  const [scope, setScope] = useState<'file' | 'project'>('file');

  const groups = useMemo(() => {
    const entries = Object.entries(diagnostics).filter(([p, d]) => d.length > 0 && (scope === 'project' || p === active));
    return entries.map(([path, list]) => ({
      path,
      list: [...list].sort((a, b) => ORDER[a.severity] - ORDER[b.severity] || a.fromLine - b.fromLine),
    }));
  }, [diagnostics, scope, active]);
  const fileCount = active ? (diagnostics[active]?.length ?? 0) : 0;
  const projectCount = Object.values(diagnostics).reduce((n, d) => n + d.length, 0);

  const go = (path: string, d: DiagnosticDto) => void useEditor.getState().openFileAt(path, d.fromLine + 1, d.fromChar);

  return (
    <div className="flex h-full flex-col" data-testid="problems-panel">
      <div className="flex h-7 shrink-0 items-center gap-1 px-2">
        {(['file', 'project'] as const).map((s) => (
          <button
            key={s}
            type="button"
            onClick={() => setScope(s)}
            className={`h-5 rounded px-2 text-xs outline-none ${scope === s ? 'bg-hover-strong text-fg-strong' : 'text-muted hover:bg-hover'}`}
          >
            {s === 'file' ? 'File' : 'Project Errors'} <span className="text-muted">{s === 'file' ? fileCount : projectCount}</span>
          </button>
        ))}
      </div>
      <div className="min-h-0 flex-1 overflow-auto pb-1">
        {groups.length === 0 && (
          <div className="px-3 py-3 text-ui text-muted">
            {scope === 'file' && !active ? 'Abre un archivo' : 'Sin problemas detectados'}
          </div>
        )}
        {groups.map((g) => (
          <div key={g.path}>
            <div className="px-3 pt-1 text-[11px] text-muted">
              <span className="text-fg">{basename(g.path)}</span> {g.path} · {g.list.length} problems
            </div>
            {g.list.map((d, i) => (
              <button
                key={i}
                type="button"
                onClick={() => go(g.path, d)}
                className="flex h-6 w-full items-center gap-2 px-4 text-left text-ui-lg outline-none hover:bg-hover"
              >
                {ICON[d.severity]}
                <span className="min-w-0 truncate">{d.message}</span>
                <span className="shrink-0 text-muted">:{d.fromLine + 1}</span>
                {d.source && <span className="ml-auto shrink-0 pr-2 text-[10px] text-muted">{d.source}</span>}
              </button>
            ))}
          </div>
        ))}
      </div>
    </div>
  );
}
