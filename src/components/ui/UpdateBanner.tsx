import { useEffect, useState } from 'react';
import { X } from 'lucide-react';
import { useUpdater } from '../../store/updater';
import { Button } from './Button';
import { Modal } from './Modal';
import { ReleaseNotes } from './ReleaseNotes';
import iconUrl from '../../assets/icon.png';

/** Aviso discreto de nueva versión. Comprueba al arrancar en silencio; los errores se ignoran. */
export function UpdateBanner() {
  const status = useUpdater((s) => s.status);
  const update = useUpdater((s) => s.update);
  const dismissed = useUpdater((s) => s.dismissed);
  const error = useUpdater((s) => s.error);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    void useUpdater.getState().check(true);
  }, []);
  if (!update || (status !== 'available' && status !== 'installing' && !(status === 'error' && open))) return null;
  const busy = status === 'installing';
  return (
    <>
      {!dismissed && !open && (
        <div className="fixed bottom-10 left-3 z-[120] flex items-center gap-3 rounded-lg border border-border-strong bg-elevated px-3 py-2 text-ui-lg text-fg shadow-xl" role="status">
          <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-accent" />
          <span>Nueva versión {update.version} disponible</span>
          <Button variant="primary" onClick={() => setOpen(true)}>
            Ver novedades
          </Button>
          <button type="button" aria-label="Cerrar aviso" onClick={() => useUpdater.getState().dismiss()} className="text-muted hover:text-fg">
            <X size={12} />
          </button>
        </div>
      )}
      {open && (
        <Modal title={`CaesarCode ${update.version}`} width={560} onClose={() => !busy && setOpen(false)}>
          <div className="flex flex-col gap-3 p-4 text-ui-lg text-fg">
            <div className="flex items-center gap-3">
              <img src={iconUrl} alt="" className="h-12 w-12 rounded-lg" />
              <div>
                <div className="font-semibold text-fg-strong">Novedades de la versión {update.version}</div>
                <div className="text-ui text-muted">Estás en la {update.currentVersion}. Se descargará, se instalará y la app se reiniciará.</div>
              </div>
            </div>
            <div className="max-h-[46vh] overflow-auto rounded-md border border-border bg-base px-3 py-2">
              <ReleaseNotes body={update.body} />
            </div>
            {error && <div className="text-ui text-danger">{error}</div>}
            <div className="flex justify-end gap-2">
              <Button disabled={busy} onClick={() => setOpen(false)}>
                Más tarde
              </Button>
              <Button variant="primary" disabled={busy} onClick={() => void useUpdater.getState().install()}>
                {busy ? 'Actualizando…' : 'Actualizar y reiniciar'}
              </Button>
            </div>
          </div>
        </Modal>
      )}
    </>
  );
}
