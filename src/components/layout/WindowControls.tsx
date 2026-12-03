import { useEffect, useState } from 'react';
import { Minus, Square, X, Copy } from 'lucide-react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { isMac } from '../../lib/platform';
import { toMessage } from '../../lib/errors';
import { useUi } from '../../store/ui';

const fail = (e: unknown) => useUi.getState().pushToast(toMessage(e));

/** Controles de ventana propios (Windows/Linux): la ventana se crea sin decoraciones nativas. macOS usa los semáforos. */
export function WindowControls() {
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    if (isMac) return;
    const win = getCurrentWindow();
    let un: (() => void) | null = null;
    let dead = false;
    const sync = () => void win.isMaximized().then(setMaximized).catch(() => undefined);
    sync();
    win.onResized(sync).then((f) => (dead ? f() : (un = f))).catch(() => undefined);
    return () => {
      dead = true;
      un?.();
    };
  }, []);
  if (isMac) return null;
  const win = getCurrentWindow();
  const base = 'flex h-10 w-11 items-center justify-center text-muted outline-none transition-colors focus-visible:ring-1 focus-visible:ring-accent';
  return (
    <div className="flex shrink-0 self-stretch">
      <button type="button" aria-label="Minimizar" className={`${base} hover:bg-hover-strong hover:text-fg`} onClick={() => win.minimize().catch(fail)}>
        <Minus size={14} />
      </button>
      <button
        type="button"
        aria-label={maximized ? 'Restaurar' : 'Maximizar'}
        className={`${base} hover:bg-hover-strong hover:text-fg`}
        onClick={() => win.toggleMaximize().catch(fail)}
      >
        {maximized ? <Copy size={12} /> : <Square size={12} />}
      </button>
      <button type="button" aria-label="Cerrar" className={`${base} hover:bg-[#e81123] hover:text-white`} onClick={() => win.close().catch(fail)}>
        <X size={15} />
      </button>
    </div>
  );
}
