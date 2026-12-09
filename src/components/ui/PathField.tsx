import { open } from '@tauri-apps/plugin-dialog';
import { FolderOpen } from 'lucide-react';
import { IconButton } from './IconButton';
import { TextInput } from './TextInput';
import { useUi } from '../../store/ui';
import { isSameOrInside, relativeTo } from '../../lib/paths';
import { toMessage } from '../../lib/errors';

/** Une carpeta base y un relativo con `/` (la base puede venir con `\`). */
export function joinBase(base: string, rel: string): string {
  const b = base.replace(/\\/g, '/').replace(/\/+$/, '');
  const r = rel.replace(/\\/g, '/').replace(/^\/+|\/+$/g, '');
  return r ? `${b}/${r}` : b;
}

/**
 * Abre el selector de archivos/carpetas del sistema (como el icono de carpeta de IntelliJ) y devuelve la
 * ruta relativa a `base` con `/`. Si la elección cae fuera de `base` avisa y devuelve null.
 */
export async function pickRelativePath(opts: {
  base: string;
  directory?: boolean;
  title: string;
  filters?: { name: string; extensions: string[] }[];
  outsideMessage?: string;
}): Promise<string | null> {
  try {
    const sel = await open({
      directory: !!opts.directory,
      multiple: false,
      defaultPath: opts.base,
      title: opts.title,
      filters: opts.filters,
    });
    if (typeof sel !== 'string') return null;
    if (!isSameOrInside(opts.base, sel)) {
      useUi.getState().pushToast(opts.outsideMessage ?? (opts.directory ? 'La carpeta debe estar dentro de la carpeta del servicio' : 'El archivo debe estar dentro de la carpeta del servicio'));
      return null;
    }
    return relativeTo(opts.base, sel).replace(/\\/g, '/');
  } catch (e) {
    useUi.getState().pushToast(toMessage(e));
    return null;
  }
}

interface Props {
  value: string;
  onChange: (v: string) => void;
  /** Carpeta (absoluta) respecto a la que se guarda la ruta. Sin ella no hay botón de carpeta. */
  base: string | null;
  directory?: boolean;
  title: string;
  placeholder?: string;
  filters?: { name: string; extensions: string[] }[];
  ariaLabel?: string;
  /** Convierte la ruta elegida en el valor del campo (p. ej. `python script.py`). */
  transform?: (rel: string) => string;
}

/** Campo de ruta con el icono de carpeta al lado para elegirla con el selector del sistema. */
export function PathField({ value, onChange, base, directory, title, placeholder, filters, ariaLabel, transform }: Props) {
  return (
    <div className="flex gap-1">
      <TextInput className="font-mono" value={value} onChange={(e) => onChange(e.target.value)} placeholder={placeholder} aria-label={ariaLabel} />
      {base && (
        <IconButton
          label={directory ? 'Elegir carpeta' : 'Elegir archivo'}
          onClick={() => {
            void pickRelativePath({ base, directory, title, filters }).then((p) => {
              if (p !== null) onChange(transform ? transform(p) : p);
            });
          }}
          className="h-7 w-7 border border-border-strong"
        >
          <FolderOpen size={14} />
        </IconButton>
      )}
    </div>
  );
}
