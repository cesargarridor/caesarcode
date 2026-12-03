import type { ReactNode } from 'react';

/** Panel plano a ras (estilo IntelliJ clásico): sin bordes redondeados ni huecos. */
export function Island({ children, className = 'bg-panel' }: { children: ReactNode; className?: string }) {
  return <div className={`h-full overflow-hidden ${className}`}>{children}</div>;
}
