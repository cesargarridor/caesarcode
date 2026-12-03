import { useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { Minus, Plus } from 'lucide-react';
import { Modal } from '../ui/Modal';
import { Button } from '../ui/Button';
import { TextInput } from '../ui/TextInput';
import { IconButton } from '../ui/IconButton';
import { envFromRows, rowsFromEnv, type EnvRow } from '../ui/EnvEditor';
import { WORKSPACE_COLORS, WORKSPACE_COLOR_NAMES } from '../../lib/workspaceColors';
import { basename } from '../../lib/paths';
import { toMessage } from '../../lib/errors';
import { useUi } from '../../store/ui';
import { useWorkspace } from '../../store/workspace';
import { useWorkspaces } from '../../store/workspaces';
import type { WorkspaceColor, WorkspaceDef } from '../../lib/types';

interface Props {
  /** Si viene, edita las variables/nombre/color de ese workspace (las carpetas se gestionan desde el árbol). */
  edit?: WorkspaceDef;
  onClose: () => void;
}

/** Modal compacto: nombre, color, carpetas iniciales y variables de entorno por defecto. */
export function NewWorkspaceModal({ edit, onClose }: Props) {
  const [name, setName] = useState(edit?.name ?? '');
  const [color, setColor] = useState<WorkspaceColor>(edit?.color ?? 'sky');
  const [roots, setRoots] = useState<string[]>(edit?.roots ?? []);
  const [rows, setRows] = useState<EnvRow[]>(rowsFromEnv(edit?.defaultEnv));
  const [busy, setBusy] = useState(false);

  const addFolders = async () => {
    try {
      const sel = await open({ directory: true, multiple: true, title: 'Carpetas del workspace' });
      const paths = Array.isArray(sel) ? sel : typeof sel === 'string' ? [sel] : [];
      setRoots((r) => [...r, ...paths.filter((p) => !r.includes(p))]);
      if (!name.trim() && paths[0]) setName(basename(paths[0]));
    } catch (e) {
      useUi.getState().pushToast(toMessage(e));
    }
  };

  const submit = async () => {
    setBusy(true);
    const defaultEnv = envFromRows(rows);
    const ws = useWorkspaces.getState();
    if (edit) {
      if (await ws.update(edit.id, { name, color, defaultEnv })) onClose();
    } else {
      const d = await ws.create({ name, color, roots, defaultEnv });
      if (d) {
        onClose();
        await useWorkspace.getState().switchTo(d.id);
      }
    }
    setBusy(false);
  };

  const valid = name.trim().length > 0 && (edit || roots.length > 0);

  return (
    <Modal title={edit ? `Editar «${edit.name}»` : 'Nuevo workspace'} onClose={onClose} width={460}>
      <div className="space-y-3">
        <label className="block">
          <span className="mb-1 block text-ui text-muted">Nombre</span>
          <TextInput value={name} onChange={(e) => setName(e.target.value)} placeholder="Backend GPS" maxLength={60} autoFocus />
        </label>
        <div>
          <span className="mb-1 block text-ui text-muted">Color</span>
          <div className="flex gap-2" role="radiogroup" aria-label="Color">
            {WORKSPACE_COLOR_NAMES.map((c) => (
              <button
                key={c}
                type="button"
                role="radio"
                aria-checked={color === c}
                aria-label={c}
                title={c}
                onClick={() => setColor(c)}
                style={{ background: WORKSPACE_COLORS[c] }}
                className={`h-5 w-5 rounded-full outline-none ring-offset-2 ring-offset-[rgb(var(--cc-elevated,43_45_48))] focus-visible:ring-2 focus-visible:ring-accent ${color === c ? 'ring-2 ring-fg' : 'opacity-70 hover:opacity-100'}`}
              />
            ))}
          </div>
        </div>
        {!edit && (
          <div>
            <div className="mb-1 flex items-center justify-between">
              <span className="text-ui text-muted">Carpetas</span>
              <Button onClick={() => void addFolders()}>+ Elegir carpetas…</Button>
            </div>
            <div className="space-y-1">
              {roots.map((r) => (
                <div key={r} className="flex items-center gap-1 rounded-md bg-ink/[0.04] px-2 py-1 text-ui">
                  <span className="min-w-0 flex-1 truncate font-mono" title={r}>{r}</span>
                  <IconButton label="Quitar carpeta" onClick={() => setRoots(roots.filter((x) => x !== r))}>
                    <Minus size={14} />
                  </IconButton>
                </div>
              ))}
              {roots.length === 0 && <p className="text-[11px] text-muted">La primera carpeta es la principal.</p>}
            </div>
          </div>
        )}
        <div>
          <div className="mb-1 flex items-center justify-between">
            <span className="text-ui text-muted">Variables de entorno por defecto</span>
            <IconButton label="Añadir variable" onClick={() => setRows([...rows, { k: '', v: '' }])}>
              <Plus size={14} />
            </IconButton>
          </div>
          <div className="space-y-1">
            {rows.map((r, i) => (
              <div key={i} className="flex items-center gap-1">
                <TextInput className="w-2/5 font-mono" placeholder="CLAVE" value={r.k} onChange={(e) => setRows(rows.map((x, j) => (j === i ? { ...x, k: e.target.value } : x)))} />
                <TextInput className="font-mono" placeholder="valor" value={r.v} onChange={(e) => setRows(rows.map((x, j) => (j === i ? { ...x, v: e.target.value } : x)))} />
                <IconButton label="Quitar variable" onClick={() => setRows(rows.filter((_, j) => j !== i))}>
                  <Minus size={14} />
                </IconButton>
              </div>
            ))}
          </div>
          <p className="mt-1 text-[11px] text-muted">Se inyectan en servicios y Run; las de cada run config las sobrescriben.</p>
        </div>
        <div className="flex justify-end gap-2 pt-1">
          <Button onClick={onClose}>Cancelar</Button>
          <Button variant="primary" disabled={!valid || busy} onClick={() => void submit()}>
            {edit ? 'Guardar' : 'Crear y abrir'}
          </Button>
        </div>
      </div>
    </Modal>
  );
}
