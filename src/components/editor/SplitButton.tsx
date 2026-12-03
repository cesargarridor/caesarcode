import { Columns2 } from 'lucide-react';
import { useEditor } from '../../store/editor';

/** Divide el editor en dos paneles o los fusiona (Ctrl/Cmd + \). Va a la derecha de la barra de pestañas. */
export function SplitButton() {
  const split = useEditor((s) => s.split);
  const splitToggle = useEditor((s) => s.splitToggle);
  const label = split ? 'Fusionar paneles (Ctrl+\)' : 'Dividir editor (Ctrl+\)';
  return (
    <button
      type="button"
      aria-label={label}
      aria-pressed={split}
      title={label}
      data-testid="split-button"
      onClick={splitToggle}
      className={`flex h-full w-9 shrink-0 items-center justify-center border-l border-[var(--cc-divider)] outline-none hover:bg-hover ${
        split ? 'text-accent' : 'text-muted hover:text-fg'
      }`}
    >
      <Columns2 size={14} />
    </button>
  );
}
