import { useEffect, useRef, useState } from 'react';
import { ChevronDown, Pencil, Trash2 } from 'lucide-react';
import { WORKSPACE_COLORS } from '../../lib/workspaceColors';
import { NewWorkspaceModal } from './NewWorkspaceModal';
import { addRootDialog, useWorkspace } from '../../store/workspace';
import { useWorkspaces } from '../../store/workspaces';
import { useProjects } from '../../store/projects';
import { useUi } from '../../store/ui';
import type { WorkspaceDef } from '../../lib/types';

/** Píldora superior izquierda: punto de color + nombre + badge `N repos`; popover con la lista de workspaces. */
export function WorkspaceSwitcher() {
  const name = useWorkspace((s) => s.name);
  const roots = useWorkspace((s) => s.roots);
  const list = useWorkspaces((s) => s.list);
  const activeId = useWorkspaces((s) => s.activeId);
  const active = list.find((w) => w.id === activeId);
  const [open, setOpen] = useState(false);
  const [modal, setModal] = useState<null | { edit?: WorkspaceDef }>(null);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    void useWorkspaces.getState().refresh();
  }, [name, roots.length]);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && setOpen(false);
    document.addEventListener('mousedown', onDown);
    document.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('mousedown', onDown);
      document.removeEventListener('keydown', onKey);
    };
  }, [open]);

  const color = active ? WORKSPACE_COLORS[active.color] : WORKSPACE_COLORS.amber;
  const label = active?.name ?? name ?? 'CaesarCode';

  const remove = async (w: WorkspaceDef) => {
    const c = await useUi.getState().ask('Eliminar workspace', `¿Eliminar «${w.name}»? Las carpetas no se borran, solo el workspace.`, [
      { label: 'Cancelar', value: 'cancel' },
      { label: 'Eliminar', value: 'delete', variant: 'danger' },
    ]);
    if (c === 'delete') await useWorkspaces.getState().remove(w.id);
  };

  return (
    <div ref={ref} className="relative min-w-0">
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        title="Workspaces"
        aria-haspopup="listbox"
        aria-expanded={open}
        data-testid="workspace-switcher"
        className="flex min-w-0 items-center gap-1.5 rounded-md px-2 py-1 text-fg outline-none hover:bg-hover focus-visible:ring-1 focus-visible:ring-accent"
      >
        <span className="h-2 w-2 shrink-0 rounded-full" style={{ background: color }} />
        <span className="truncate text-ui-lg">{label}</span>
        {roots.length > 1 && (
          <span className="shrink-0 rounded bg-ink/[0.08] px-1.5 font-mono text-[10px] text-muted">{roots.length} repos</span>
        )}
        <ChevronDown size={12} className="shrink-0 text-muted" />
      </button>
      {open && (
        <div role="listbox" aria-label="Workspaces" className="absolute left-0 top-full z-[80] mt-1 w-[300px] rounded-xl border border-border-strong bg-elevated py-1 shadow-2xl">
          <div className="max-h-[50vh] overflow-auto">
            {list.map((w) => (
              <div
                key={w.id}
                role="option"
                aria-selected={w.id === activeId}
                onClick={() => {
                  setOpen(false);
                  if (w.id !== activeId) void useWorkspace.getState().switchTo(w.id);
                }}
                className={`group mx-1 flex h-8 cursor-pointer items-center gap-2 rounded-md px-2 text-ui-lg ${w.id === activeId ? 'bg-accent/15 text-fg-strong' : 'text-fg hover:bg-hover'}`}
              >
                <span className="h-2 w-2 shrink-0 rounded-full" style={{ background: WORKSPACE_COLORS[w.color] }} />
                <span className="min-w-0 flex-1 truncate">{w.name}</span>
                {w.roots.length > 1 && <span className="font-mono text-[10px] text-muted">{w.roots.length} repos</span>}
                <button
                  type="button"
                  aria-label={`Editar ${w.name}`}
                  title="Editar nombre, color y variables por defecto"
                  onClick={(e) => { e.stopPropagation(); setOpen(false); setModal({ edit: w }); }}
                  className="rounded p-0.5 text-muted opacity-0 outline-none hover:text-fg group-hover:opacity-100 focus-visible:opacity-100"
                >
                  <Pencil size={12} />
                </button>
                {w.id !== activeId && (
                  <button
                    type="button"
                    aria-label={`Eliminar ${w.name}`}
                    title="Eliminar workspace"
                    onClick={(e) => { e.stopPropagation(); void remove(w); }}
                    className="rounded p-0.5 text-muted opacity-0 outline-none hover:text-stop-text group-hover:opacity-100 focus-visible:opacity-100"
                  >
                    <Trash2 size={12} />
                  </button>
                )}
              </div>
            ))}
            {list.length === 0 && <div className="px-3 py-2 text-ui text-muted">Sin workspaces todavía</div>}
          </div>
          <div className="my-1 h-px bg-border" />
          <button type="button" onClick={() => { setOpen(false); void addRootDialog(); }} className="mx-1 flex h-7 w-[calc(100%-8px)] items-center rounded-md px-2 text-left text-ui text-muted outline-none hover:bg-hover hover:text-fg">
            + Añadir carpeta al workspace
          </button>
          <button type="button" onClick={() => { setOpen(false); setModal({}); }} className="mx-1 flex h-7 w-[calc(100%-8px)] items-center rounded-md px-2 text-left text-ui text-muted outline-none hover:bg-hover hover:text-fg">
            + Nuevo Workspace...
          </button>
          <button type="button" onClick={() => { setOpen(false); useProjects.getState().openScreen(); }} className="mx-1 flex h-7 w-[calc(100%-8px)] items-center rounded-md px-2 text-left text-ui text-muted outline-none hover:bg-hover hover:text-fg">
            Proyectos…
          </button>
        </div>
      )}
      {modal && <NewWorkspaceModal edit={modal.edit} onClose={() => setModal(null)} />}
    </div>
  );
}
