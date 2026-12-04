import { useState } from 'react';
import { Hammer } from 'lucide-react';
import { ContextMenu, type MenuItem } from '../ui/ContextMenu';
import { IconButton } from '../ui/IconButton';
import { BUILD_ACTIONS } from '../../lib/build';
import { useBuild } from '../../store/build';

/** Build global: la misma acción en todos los servicios del workspace con pom.xml / build.gradle, uno tras otro. */
export function BuildAllMenu() {
  const busy = useBuild((s) => s.busyAll);
  const [pos, setPos] = useState<{ x: number; y: number } | null>(null);
  const items: MenuItem[] = BUILD_ACTIONS.map((a) => ({
    label: `${a.label} — todos`,
    title: `${a.hint} en cada servicio (secuencial; se detiene al primer fallo)`,
    onSelect: () => void useBuild.getState().runAll(a.action),
  }));
  return (
    <>
      <IconButton
        label={busy ? 'Build global en curso…' : 'Build de todos los servicios'}
        disabled={busy}
        aria-haspopup="menu"
        onClick={(e) => {
          const r = e.currentTarget.getBoundingClientRect();
          setPos({ x: r.left, y: r.bottom + 2 });
        }}
      >
        <Hammer size={14} className={busy ? 'animate-pulse text-accent' : ''} />
      </IconButton>
      {pos && <ContextMenu x={pos.x} y={pos.y} items={items} onClose={() => setPos(null)} />}
    </>
  );
}
