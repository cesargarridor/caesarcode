import { useEffect, useState } from 'react';
import { ChevronDown, ChevronRight, Container, FileText, Play, RefreshCw, RotateCw, Square } from 'lucide-react';
import { IconButton } from '../ui/IconButton';
import { useCompose } from '../../store/compose';
import { useWorkspace } from '../../store/workspace';
import { useUi } from '../../store/ui';
import { runStart } from '../../lib/ipc';
import { toMessage } from '../../lib/errors';
import { basename } from '../../lib/paths';
import type { ComposeProject, ComposeService, ServiceConfig } from '../../lib/types';

const dotClass = (state: string) =>
  state === 'running' ? 'bg-run' : state === 'exited' || state === 'dead' ? 'bg-stop' : 'bg-muted';

async function openLogs(p: ComposeProject, svc: ComposeService) {
  const service: ServiceConfig = {
    id: `compose-logs:${p.file}:${svc.name}`,
    name: `${svc.name} (logs)`,
    command: `docker compose -f "${p.file}" logs -f --tail 200 ${svc.name}`,
    cwd: p.dir,
    env: {},
    envFile: null,
    port: null,
    kind: 'docker',
  };
  try {
    const started = await runStart({ type: 'detected', service });
    useUi.getState().openRunTab(started.runtimeId, started.label);
  } catch (e) {
    useUi.getState().pushToast(toMessage(e));
  }
}

/** Sección «Docker Compose» del panel Services: contenedores con Start, Stop, Restart y Logs. */
export function ComposePanel() {
  const root = useWorkspace((s) => s.root);
  const projects = useCompose((s) => s.projects);
  const loading = useCompose((s) => s.loading);
  const busy = useCompose((s) => s.busy);
  const [open, setOpen] = useState(true);

  useEffect(() => {
    if (root) void useCompose.getState().refresh();
  }, [root]);

  // Sin docker o sin archivos compose: la sección no aparece.
  if (projects.length === 0) return null;

  return (
    <div className="border-t border-[var(--cc-divider)]">
      <div className="flex items-center pr-2">
        <button
          type="button"
          aria-expanded={open}
          onClick={() => setOpen((o) => !o)}
          className="flex min-w-0 flex-1 items-center gap-1.5 px-3 py-1 text-left text-[11px] uppercase tracking-wider text-muted outline-none hover:bg-hover focus-visible:ring-1 focus-visible:ring-accent"
        >
          {open ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
          <Container size={12} />
          <span>Docker Compose</span>
        </button>
        <IconButton label="Actualizar contenedores" onClick={() => void useCompose.getState().refresh()} disabled={loading}>
          <RefreshCw size={12} className={loading ? 'animate-spin' : ''} />
        </IconButton>
      </div>
      {open &&
        projects.map((p) => (
          <div key={p.file} className="pb-1">
            {projects.length > 1 && (
              <div className="truncate px-3 py-0.5 font-mono text-[11px] text-faint" title={p.file}>
                {basename(p.dir)}/{basename(p.file)}
              </div>
            )}
            {p.services.map((s) => {
              const isBusy = busy.has(`${p.file}::${s.name}`);
              const running = s.state === 'running';
              const act = useCompose.getState().act;
              return (
                <div key={s.name} className="group flex items-center gap-2 px-3 py-1 hover:bg-hover">
                  <span className={`h-2 w-2 shrink-0 rounded-full ${dotClass(s.state)}`} />
                  <div className="min-w-0 flex-1">
                    <div className="truncate text-ui-lg text-fg">{s.name}</div>
                    <div className="truncate text-[11px] text-muted" title={s.status || s.state}>
                      {s.status || s.state}
                    </div>
                  </div>
                  <div className="flex shrink-0 items-center opacity-70 group-hover:opacity-100">
                    {running ? (
                      <IconButton label="Stop" disabled={isBusy} onClick={() => void act(p.file, s.name, 'stop')}>
                        <Square size={12} />
                      </IconButton>
                    ) : (
                      <IconButton label="Start" disabled={isBusy} onClick={() => void act(p.file, s.name, 'start')}>
                        <Play size={12} />
                      </IconButton>
                    )}
                    <IconButton label="Restart" disabled={isBusy} onClick={() => void act(p.file, s.name, 'restart')}>
                      <RotateCw size={12} />
                    </IconButton>
                    <IconButton label="Logs" onClick={() => void openLogs(p, s)}>
                      <FileText size={12} />
                    </IconButton>
                  </div>
                </div>
              );
            })}
          </div>
        ))}
    </div>
  );
}
