import { AlertTriangle, CircleAlert } from 'lucide-react';
import { useLsp } from '../../store/lsp';
import { useEditor } from '../../store/editor';
import { useUi } from '../../store/ui';

/** Contador de errores/avisos arriba a la derecha del editor (como IntelliJ). Abre Problems. */
export function DiagnosticsBadge() {
  const active = useEditor((s) => s.active);
  const diags = useLsp((s) => (active ? s.diagnostics[active] : undefined));
  if (!diags || diags.length === 0) return null;
  const errors = diags.filter((d) => d.severity === 'error').length;
  const warnings = diags.filter((d) => d.severity === 'warning').length;
  return (
    <button
      type="button"
      title="Mostrar problemas"
      data-testid="diag-badge"
      onClick={() => useUi.getState().setBottomTab('problems')}
      className="absolute right-4 top-1 z-10 flex items-center gap-2 rounded-md bg-elevated/80 px-2 py-0.5 text-xs outline-none hover:bg-hover"
    >
      {errors > 0 && <span className="flex items-center gap-1 text-stop-text"><CircleAlert size={12} />{errors}</span>}
      {warnings > 0 && <span className="flex items-center gap-1 text-amber-400"><AlertTriangle size={12} />{warnings}</span>}
    </button>
  );
}
