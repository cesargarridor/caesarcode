import { PanelResizeHandle } from 'react-resizable-panels';

/** Divisor de 1 px (color de borde del tema) con zona de agarre más ancha y acento al arrastrar. */
export function ResizeHandle({ direction }: { direction: 'horizontal' | 'vertical' }) {
  const h = direction === 'horizontal';
  return (
    <PanelResizeHandle className={`group relative flex items-center justify-center bg-[var(--cc-divider)] ${h ? 'w-px' : 'h-px'}`}>
      <div
        className={`absolute z-10 transition-colors group-hover:bg-accent/70 group-data-[resize-handle-state=drag]:bg-accent ${
          h ? 'inset-y-0 -left-[2px] w-[5px]' : 'inset-x-0 -top-[2px] h-[5px]'
        }`}
      />
    </PanelResizeHandle>
  );
}
