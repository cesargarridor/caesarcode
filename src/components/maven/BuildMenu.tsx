import { useEffect, useState } from 'react';
import { ChevronDown, Hammer } from 'lucide-react';
import { ContextMenu, type MenuItem } from '../ui/ContextMenu';
import { BUILD_ACTIONS } from '../../lib/build';
import { moduleKey } from '../../lib/maven';
import { useBuild } from '../../store/build';

interface Props {
  root: string;
  /** Carpeta del módulo/servicio relativa a la raíz. */
  dir: string;
  className?: string;
}

/** Botón «Build» con las acciones rápidas (Clean, Clean & Compile, Clean & Install, Build) de un módulo. */
export function BuildMenu({ root, dir, className = '' }: Props) {
  const info = useBuild((s) => s.info[moduleKey(root, dir)]);
  const [pos, setPos] = useState<{ x: number; y: number } | null>(null);
  useEffect(() => {
    void useBuild.getState().detect(root, dir);
  }, [root, dir]);
  if (info === null) return null; // ni Maven ni Gradle
  const tool = info?.tool === 'gradle' ? 'Gradle' : 'Maven';

  const items: MenuItem[] = [
    ...BUILD_ACTIONS.map((a) => ({ label: a.label, title: a.hint, onSelect: () => void useBuild.getState().run(root, dir, a.action) })),
    { label: 'Clean (forzado: borra target/build)', separator: true, title: 'Borra target/ y build/ directamente, aunque haya archivos de solo lectura', onSelect: () => void useBuild.getState().run(root, dir, 'clean', true) },
  ];
  return (
    <>
      <button
        type="button"
        title={`Build (${tool}${info?.wrapper ? ' wrapper' : ''})`}
        aria-label="Build"
        aria-haspopup="menu"
        onClick={(e) => {
          const r = e.currentTarget.getBoundingClientRect();
          setPos({ x: r.left, y: r.bottom + 2 });
        }}
        className={`inline-flex h-6 items-center gap-1 rounded-md px-1.5 text-ui text-muted outline-none transition-colors hover:bg-hover hover:text-fg focus-visible:ring-1 focus-visible:ring-accent ${className}`}
      >
        <Hammer size={13} />
        Build
        <ChevronDown size={11} />
      </button>
      {pos && <ContextMenu x={pos.x} y={pos.y} items={items} onClose={() => setPos(null)} />}
    </>
  );
}
