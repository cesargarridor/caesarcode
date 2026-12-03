import { Bug, Pencil, Play, RotateCw, Square, Trash2, Zap } from 'lucide-react';
import { SpringIcon } from '../icons/SpringIcon';
import { TechIcon } from '../icons/SymbolIcon';
import { techOf } from '../../lib/tech';
import type { ServiceConfig, ServiceState, ServiceStatus } from '../../lib/types';

const BTN =
  'inline-flex h-5 w-5 items-center justify-center rounded text-muted outline-none transition-colors focus-visible:outline-none disabled:opacity-40';
/** Acciones secundarias: solo al pasar el ratón o con el foco dentro de la fila. */
const HOVER_ONLY = 'opacity-0 group-hover:opacity-100';

interface Props {
  config: ServiceConfig;
  status: ServiceStatus | undefined;
  selected: boolean;
  /** Este servicio se está depurando ahora (muestra el bicho en lugar del icono). */
  debugging?: boolean;
  onSelect: () => void;
  onStart: () => void;
  onDebug: () => void;
  onStop: () => void;
  onRestart: () => void;
  onEdit?: () => void;
  onDelete?: () => void;
  onKillPort: (port: number) => void;
  /** Raíz (módulo) del workspace a la que pertenece; solo con varias raíces. */
  rootLabel?: string;
}

/** Fila compacta de Services: `[icono] Nombre :puerto            [▶] [🐞] [■] [✎]`, como la lista de Run de IntelliJ. */
export function ServiceRow({ config, status, selected, debugging = false, onSelect, onStart, onDebug, onStop, onRestart, onEdit, onDelete, onKillPort, rootLabel }: Props) {
  const state: ServiceState = status?.state ?? 'stopped';
  const active = state === 'running' || state === 'starting' || debugging;
  const busy = state === 'starting' || state === 'stopping';
  const port = config.port;
  const portOpen = !!status?.portOpen && port != null;
  const tech = techOf(config);
  const isSpring = tech === 'spring';
  const tip = [
    config.name,
    config.command,
    state === 'running' && status ? `RAM ${status.memoryMb.toFixed(1)} MB · CPU ${status.cpu.toFixed(1)}%` : '',
    state === 'error' && status?.message ? status.message : '',
  ]
    .filter(Boolean)
    .join('\n');

  const nameColor = state === 'error' ? 'text-stop-text' : active ? 'font-medium text-fg-strong' : 'text-muted';
  const ring = debugging ? 'bg-accent' : state === 'error' ? 'bg-stop' : state === 'running' || state === 'starting' ? 'bg-run' : '';

  return (
    <div
      role="option"
      aria-selected={selected}
      data-testid="service-row"
      onClick={onSelect}
      onDoubleClick={onEdit}
      title={tip}
      className={`group mx-1 flex h-[26px] cursor-pointer items-center gap-1.5 rounded pl-2 pr-1 outline-none focus:outline-none ${selected ? 'bg-accent/15' : 'hover:bg-hover'}`}
    >
      <span className="relative inline-flex h-[18px] w-[18px] shrink-0 items-center justify-center">
        {debugging ? <Bug size={15} className="text-accent-text" /> : isSpring ? <SpringIcon className="h-[18px] w-[18px]" /> : <TechIcon tech={tech} className="h-4 w-4" />}
        {ring && !debugging && <span className={`absolute -bottom-0.5 -right-0.5 h-2 w-2 rounded-full ring-2 ring-[rgb(var(--cc-panel))] ${ring} ${state !== 'error' ? 'animate-pulse' : ''}`} />}
      </span>
      <span className={`min-w-0 truncate text-ui-lg ${nameColor}`}>{config.name}</span>
      {port != null && (
        <span className={`shrink-0 font-mono text-[11px] ${portOpen ? 'text-run-text' : 'text-muted/70'}`} title={portOpen ? 'Puerto activo' : 'Puerto esperado'}>
          :{port}
        </span>
      )}
      {rootLabel && <span className="min-w-0 shrink truncate rounded bg-ink/[0.06] px-1 font-mono text-[10px] text-muted" title={`Raíz: ${rootLabel}`}>{rootLabel}</span>}
      {state === 'error' && <span className="shrink-0 text-[11px] text-stop-text">error</span>}
      <span className="ml-auto flex shrink-0 items-center gap-0.5" onClick={(e) => e.stopPropagation()}>
        {portOpen && port != null && (
          <button type="button" title={`Kill Port ${port}`} aria-label="Kill Port" onClick={() => onKillPort(port)} className={`${BTN} ${HOVER_ONLY} hover:bg-stop/15 hover:text-stop-text`}>
            <Zap size={12} />
          </button>
        )}
        {onDelete && (
          <button type="button" title="Eliminar" aria-label="Eliminar" onClick={onDelete} className={`${BTN} ${HOVER_ONLY} hover:bg-stop/15 hover:text-stop-text`}>
            <Trash2 size={12} />
          </button>
        )}
        {onEdit && (
          <button type="button" title="Editar configuración (variables de entorno, puerto…)" aria-label="Editar" onClick={onEdit} className={`${BTN} ${HOVER_ONLY} hover:bg-hover-strong hover:text-fg`}>
            <Pencil size={12} />
          </button>
        )}
        {active ? (
          <>
            <button type="button" title="Restart" aria-label="Restart" onClick={onRestart} disabled={busy || debugging} className={`${BTN} hover:bg-run/15 hover:text-run-text`}>
              <RotateCw size={13} />
            </button>
            <button type="button" title="Stop" aria-label="Stop" onClick={onStop} disabled={state === 'stopping'} className={`${BTN} hover:bg-stop/15 hover:text-stop-text`}>
              <Square size={12} fill="currentColor" />
            </button>
          </>
        ) : (
          <button type="button" title="Run" aria-label="Start" onClick={onStart} className={`${BTN} text-run-text hover:bg-run/15`}>
            <Play size={13} fill="currentColor" />
          </button>
        )}
        {!debugging && (
          <button type="button" title="Debug" aria-label="Debug" data-testid="service-debug" onClick={onDebug} disabled={busy} className={`${BTN} text-accent-text hover:bg-accent/15`}>
            <Bug size={14} />
          </button>
        )}
      </span>
    </div>
  );
}
