import { Unplug, X } from 'lucide-react';

interface Props {
  port: number;
  onKill: () => void;
  onDismiss: () => void;
}

/** Aviso sobre los logs cuando un servicio no arrancó porque su puerto estaba ocupado. */
export function PortBanner({ port, onKill, onDismiss }: Props) {
  return (
    <div
      role="alert"
      className="flex shrink-0 items-center gap-2 border-y border-[var(--cc-divider)] bg-elevated px-3 py-1.5 text-ui text-fg"
    >
      <Unplug size={14} className="shrink-0 text-stop-text" />
      <span className="min-w-0 flex-1 truncate">
        El puerto <span className="font-mono">{port}</span> ya está en uso.
      </span>
      <button
        type="button"
        onClick={onKill}
        className="rounded-md border border-[var(--cc-divider)] px-2 py-0.5 text-ui text-stop-text outline-none transition-colors hover:bg-hover focus-visible:ring-1 focus-visible:ring-accent"
      >
        Liberar puerto :{port}
      </button>
      <button
        type="button"
        aria-label="Cerrar aviso"
        title="Cerrar aviso"
        onClick={onDismiss}
        className="inline-flex h-5 w-5 items-center justify-center rounded-md text-muted outline-none hover:bg-hover hover:text-fg focus-visible:ring-1 focus-visible:ring-accent"
      >
        <X size={12} />
      </button>
    </div>
  );
}
