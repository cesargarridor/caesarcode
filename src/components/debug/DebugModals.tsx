import { useEffect, useMemo, useState } from 'react';
import { Trash2 } from 'lucide-react';
import { Modal } from '../ui/Modal';
import { useDebug } from '../../store/debug';
import { useUi } from '../../store/ui';
import { useEditor } from '../../store/editor';
import { registry } from '../../store/editorRegistry';
import { useWorkspace } from '../../store/workspace';
import { basename, relativeTo, samePath } from '../../lib/paths';
import { describeBreakpoint } from '../../lib/debugLogic';
import { toMessage } from '../../lib/errors';
import { debugInstallAdapter, type DebugInstallProgress } from '../../lib/ipc';

const INPUT = 'w-full rounded-md border border-border bg-canvas px-2 py-1 font-mono text-[12px] text-fg outline-none focus:border-accent/60';
const BTN = 'rounded-md px-3 py-1 text-ui outline-none focus-visible:ring-1 focus-visible:ring-accent';

function BreakpointsModal({ onClose }: { onClose: () => void }) {
  const bps = useDebug((s) => s.bps);
  const filters = useDebug((s) => s.exceptionFilters);
  const caps = useDebug((s) => s.caps);
  const root = useWorkspace((s) => s.root);
  const [sel, setSel] = useState<string | null>(null);
  const cur = bps.find((b) => b.id === sel) ?? null;
  const sorted = useMemo(() => [...bps].sort((a, b) => a.path.localeCompare(b.path) || a.line - b.line), [bps]);
  const st = useDebug.getState;
  const declared = caps?.exceptionBreakpointFilters ?? [];
  const known = declared.length ? declared : Object.keys(filters).map((f) => ({ filter: f, label: f }));
  return (
    <Modal title="Breakpoints" onClose={onClose} width={720}>
      <div className="grid gap-3" style={{ gridTemplateColumns: '1fr 1fr' }}>
        <div className="max-h-[300px] overflow-auto rounded-md border border-border" role="listbox" aria-label="Lista de breakpoints">
          {sorted.length === 0 && <div className="p-3 text-ui text-muted">Sin breakpoints. Haz clic en el margen del editor.</div>}
          {sorted.map((b) => (
            <div
              key={b.id}
              role="option"
              aria-selected={b.id === sel}
              data-testid="bp-row"
              onClick={() => setSel(b.id)}
              onDoubleClick={() => {
                void useEditor.getState().openFileAt(b.path, b.line, 1);
                onClose();
              }}
              className={`flex cursor-pointer items-center gap-2 px-2 py-1 text-[12px] ${b.id === sel ? 'bg-accent/15' : 'hover:bg-hover'}`}
            >
              <input
                type="checkbox"
                aria-label="Activar"
                checked={b.enabled}
                onClick={(e) => e.stopPropagation()}
                onChange={(e) => st().setBp(b.path, b.line, { enabled: e.target.checked })}
              />
              <span className="min-w-0 flex-1 truncate" title={b.path}>
                {basename(b.path)}:{b.line}
                <span className="ml-2 text-muted">{describeBreakpoint(b)}</span>
              </span>
              <button type="button" aria-label="Eliminar" onClick={(e) => { e.stopPropagation(); st().removeBp(b.id); }} className="text-muted hover:text-stop-text">
                <Trash2 size={13} />
              </button>
            </div>
          ))}
        </div>
        <div className="space-y-2">
          {cur ? (
            <BpFields key={cur.id} path={cur.path} line={cur.line} />
          ) : (
            <div className="text-ui text-muted">Selecciona un breakpoint para editar su condición, hit count o mensaje de log.</div>
          )}
          {root && cur && <div className="truncate text-[11px] text-muted">{relativeTo(root, cur.path)}</div>}
        </div>
      </div>
      <div className="mt-4">
        <div className="mb-1 text-[11px] uppercase tracking-wider text-muted">Excepciones</div>
        {known.length === 0 ? (
          <div className="text-ui text-muted">Los filtros de excepción los declara el adaptador al iniciar una sesión.</div>
        ) : (
          <div className="flex flex-wrap gap-x-5 gap-y-1">
            {known.map((f) => (
              <label key={f.filter} className="flex items-center gap-1.5 text-ui text-fg">
                <input type="checkbox" checked={!!filters[f.filter]?.enabled} onChange={(e) => st().setExceptionFilter(f.filter, e.target.checked, filters[f.filter]?.condition)} />
                {f.label}
              </label>
            ))}
          </div>
        )}
      </div>
      <div className="mt-4 flex justify-between">
        <button type="button" className={`${BTN} text-stop-text hover:bg-stop/15`} disabled={bps.length === 0} onClick={() => st().clearBps()}>
          Eliminar todos
        </button>
        <button type="button" className={`${BTN} bg-accent/15 text-accent-text hover:bg-accent/25`} onClick={onClose}>Cerrar</button>
      </div>
    </Modal>
  );
}

function BpFields({ path, line }: { path: string; line: number }) {
  const bp = useDebug((s) => s.bps.find((b) => samePath(b.path, path) && b.line === line));
  const caps = useDebug((s) => s.caps);
  const set = (p: Parameters<ReturnType<typeof useDebug.getState>['setBp']>[2]) => useDebug.getState().setBp(path, line, p);
  const unsupported = (ok: boolean | undefined) => (caps && ok === false ? ' (el adaptador no lo soporta)' : '');
  return (
    <div className="space-y-2">
      <label className="block text-ui text-muted">
        Condición{unsupported(caps?.supportsConditionalBreakpoints)}
        <input className={INPUT} defaultValue={bp?.condition ?? ''} placeholder="p. ej. i > 5" aria-label="Condición" onBlur={(e) => set({ condition: e.target.value.trim() || undefined })} />
      </label>
      <label className="block text-ui text-muted">
        Mensaje de log (logpoint, no detiene){unsupported(caps?.supportsLogPoints)}
        <input className={INPUT} defaultValue={bp?.logMessage ?? ''} placeholder="valor = {x}" aria-label="Mensaje de log" onBlur={(e) => set({ logMessage: e.target.value.trim() || undefined })} />
      </label>
      <label className="block text-ui text-muted">
        Hit count{unsupported(caps?.supportsHitConditionalBreakpoints)}
        <input className={INPUT} defaultValue={bp?.hitCondition ?? ''} placeholder="p. ej. 3 o >=3" aria-label="Hit count" onBlur={(e) => set({ hitCondition: e.target.value.trim() || undefined })} />
      </label>
      {bp?.verified === false && <div className="text-[11px] text-stop-text">Sin verificar{bp.message ? `: ${bp.message}` : ''}</div>}
    </div>
  );
}

function BpEditModal() {
  const target = useDebug((s) => s.bpEditor);
  const close = useDebug((s) => s.closeBpEditor);
  const exists = useDebug((s) => (target ? s.bps.some((b) => samePath(b.path, target.path) && b.line === target.line) : false));
  useEffect(() => {
    // Crea el breakpoint si se abre el diálogo sobre una línea sin él (clic derecho / Shift+clic).
    if (target && !exists) useDebug.getState().setBp(target.path, target.line, {});
  }, [target, exists]);
  if (!target) return null;
  return (
    <Modal title={`Breakpoint · ${basename(target.path)}:${target.line}`} onClose={close} width={420}>
      <BpFields path={target.path} line={target.line} />
      <div className="mt-4 flex justify-between">
        <button type="button" className={`${BTN} text-stop-text hover:bg-stop/15`} onClick={() => { const b = useDebug.getState().bps.find((x) => samePath(x.path, target.path) && x.line === target.line); if (b) useDebug.getState().removeBp(b.id); close(); }}>
          Eliminar
        </button>
        <button type="button" className={`${BTN} bg-accent/15 text-accent-text hover:bg-accent/25`} onClick={close}>Hecho</button>
      </div>
    </Modal>
  );
}

function EvaluateModal({ onClose }: { onClose: () => void }) {
  const [expr, setExpr] = useState(() => {
    const st = registry.view?.state;
    const r = st?.selection.main;
    return st && r && !r.empty ? st.sliceDoc(r.from, r.to) : '';
  });
  const [out, setOut] = useState<{ text: string; err?: boolean } | null>(null);
  const run = async () => {
    if (!expr.trim()) return;
    try {
      const r = await useDebug.getState().evaluate(expr, 'repl');
      setOut({ text: `${r.result}${r.type ? `  (${r.type})` : ''}` });
    } catch (e) {
      setOut({ text: toMessage(e), err: true });
    }
  };
  return (
    <Modal title="Evaluate Expression" onClose={onClose} width={560}>
      <textarea
        autoFocus
        rows={3}
        value={expr}
        onChange={(e) => setExpr(e.target.value)}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (e.key === 'Enter' && !e.shiftKey) {
            e.preventDefault();
            void run();
          }
          if (e.key === 'Escape') onClose();
        }}
        aria-label="Expresión"
        placeholder="Expresión (Enter para evaluar)"
        className={`${INPUT} resize-none`}
      />
      <div data-testid="eval-result" className={`mt-2 min-h-[48px] whitespace-pre-wrap break-words rounded-md border border-border bg-canvas p-2 font-mono text-[12px] ${out?.err ? 'text-stop-text' : 'text-fg'}`}>
        {out ? out.text : <span className="text-muted">El resultado aparece aquí</span>}
      </div>
      <div className="mt-3 flex justify-end gap-2">
        <button type="button" className={`${BTN} text-fg hover:bg-hover`} disabled={!expr.trim()} onClick={() => { useDebug.getState().addWatch(expr); }}>
          Añadir a watches
        </button>
        <button type="button" className={`${BTN} bg-accent/15 text-accent-text hover:bg-accent/25`} onClick={() => void run()}>Evaluar</button>
      </div>
    </Modal>
  );
}

function SetupModal({ onClose }: { onClose: () => void }) {
  const adapters = useDebug((s) => s.adapters);
  const [busy, setBusy] = useState<Record<string, DebugInstallProgress | null>>({});
  const [result, setResult] = useState<Record<string, { ok: boolean; text: string }>>({});
  const install = async (id: string) => {
    setBusy((b) => ({ ...b, [id]: { adapter: id, message: 'Preparando…', done: 0, total: null } }));
    setResult((r) => { const { [id]: _drop, ...rest } = r; return rest; });
    try {
      const text = await debugInstallAdapter(id, (p) => setBusy((b) => ({ ...b, [id]: p })));
      setResult((r) => ({ ...r, [id]: { ok: true, text } }));
    } catch (e) {
      setResult((r) => ({ ...r, [id]: { ok: false, text: toMessage(e) } }));
    } finally {
      setBusy((b) => ({ ...b, [id]: null }));
      await useDebug.getState().refreshAdapters();
    }
  };
  return (
    <Modal title="Adaptadores de depuración" onClose={onClose} width={640}>
      <div className="space-y-3">
        {adapters.map((a) => (
          <div key={a.id} className="rounded-lg border border-border p-3">
            <div className="flex items-center gap-2">
              <span className={`h-2 w-2 rounded-full ${a.available ? 'bg-run' : 'bg-stop'}`} />
              <span className="text-ui-lg text-fg">{a.name}</span>
              <span className="text-[11px] text-muted">{a.languages.join(', ')}</span>
              {a.experimental && <span className="rounded-full bg-accent/15 px-2 py-0.5 text-[10px] text-accent-text">experimental</span>}
              <span className={`ml-auto text-[11px] ${a.available ? 'text-run-text' : 'text-stop-text'}`}>{a.available ? 'Disponible' : 'No encontrado'}</span>
            </div>
            {a.detail && <div className="mt-1 break-all font-mono text-[11px] text-muted">{a.detail}</div>}
            {!a.available && <pre className="mt-2 whitespace-pre-wrap rounded-md bg-canvas p-2 font-mono text-[11px] text-fg">{a.install}</pre>}
            {busy[a.id] && (
              <div className="mt-2" data-testid={`install-progress-${a.id}`}>
                <div className="text-[11px] text-muted">
                  {busy[a.id]!.message}
                  {busy[a.id]!.total ? ` · ${Math.round(busy[a.id]!.done / 1024 / 1024 * 10) / 10} / ${Math.round(busy[a.id]!.total! / 1024 / 1024 * 10) / 10} MB` : ''}
                </div>
                <div className="mt-1 h-1 overflow-hidden rounded bg-hover">
                  <div
                    className={`h-full bg-accent ${busy[a.id]!.total ? '' : 'w-1/3 animate-pulse'}`}
                    style={busy[a.id]!.total ? { width: `${Math.min(100, (busy[a.id]!.done / busy[a.id]!.total!) * 100)}%` } : undefined}
                  />
                </div>
              </div>
            )}
            {result[a.id] && (
              <div className={`mt-2 text-[11px] ${result[a.id].ok ? 'text-run-text' : 'text-stop-text'}`} data-testid={`install-result-${a.id}`}>
                {result[a.id].text}
              </div>
            )}
            {!a.available && (
              <div className="mt-2 flex justify-end">
                <button
                  type="button"
                  data-testid={`install-${a.id}`}
                  disabled={!!busy[a.id]}
                  className={`${BTN} bg-accent/15 text-accent-text hover:bg-accent/25 disabled:opacity-50`}
                  onClick={() => void install(a.id)}
                >
                  {busy[a.id] ? 'Instalando…' : 'Instalar'}
                </button>
              </div>
            )}
          </div>
        ))}
        {adapters.length === 0 && <div className="text-ui text-muted">Detectando…</div>}
      </div>
      <div className="mt-4 flex justify-between">
        <button type="button" className={`${BTN} text-fg hover:bg-hover`} onClick={() => void useDebug.getState().refreshAdapters()}>Volver a detectar</button>
        <button type="button" className={`${BTN} bg-accent/15 text-accent-text hover:bg-accent/25`} onClick={onClose}>Cerrar</button>
      </div>
    </Modal>
  );
}

export function DebugModals() {
  const modals = useUi((s) => s.modals);
  const close = useUi((s) => s.closeModal);
  return (
    <>
      {modals.debugBreakpoints && <BreakpointsModal onClose={() => close('debugBreakpoints')} />}
      {modals.debugEvaluate && <EvaluateModal onClose={() => close('debugEvaluate')} />}
      {modals.debugSetup && <SetupModal onClose={() => close('debugSetup')} />}
      <BpEditModal />
    </>
  );
}
