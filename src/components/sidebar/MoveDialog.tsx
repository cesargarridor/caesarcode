import { useEffect, useMemo, useRef, useState } from 'react';
import { Modal } from '../ui/Modal';
import { Button } from '../ui/Button';
import { useWorkspace } from '../../store/workspace';
import { transfer } from '../../store/fileClipboard';
import { basename, dirname, isSameOrInside, relativeTo, rootFor } from '../../lib/paths';

interface Props {
  paths: string[];
  onClose: () => void;
}

/** Diálogo compacto "Mover…" (F6): ruta destino con autocompletado de carpetas del proyecto. */
export function MoveDialog({ paths, onClose }: Props) {
  const roots = useWorkspace((s) => s.roots);
  const children = useWorkspace((s) => s.children);
  const [value, setValue] = useState(() => dirname(paths[0]));
  const [active, setActive] = useState(-1);
  const [busy, setBusy] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    inputRef.current?.focus();
    inputRef.current?.select();
  }, []);

  // Carpetas conocidas (raíces + listados cargados) que no son origen ni están dentro de él.
  const dirs = useMemo(() => {
    const set = new Set<string>(roots.filter((r) => r.exists).map((r) => r.path));
    for (const list of Object.values(children)) for (const e of list) if (e.isDir) set.add(e.compact?.path ?? e.path);
    return [...set].filter((d) => !paths.some((p) => isSameOrInside(p, d)));
  }, [roots, children, paths]);

  const q = value.trim().toLowerCase().replace(/\\/g, '/');
  const suggestions = useMemo(() => {
    if (!q) return [];
    return dirs
      .map((d) => ({ d, rel: rootFor(roots, d) ? `${rootFor(roots, d)!.name}/${relativeTo(rootFor(roots, d)!.path, d)}`.replace(/\/$/, '') : d }))
      .filter(({ d, rel }) => d.toLowerCase().replace(/\\/g, '/').includes(q) || rel.toLowerCase().includes(q))
      .sort((a, b) => a.d.length - b.d.length)
      .slice(0, 8);
  }, [q, dirs, roots]);

  const exact = dirs.find((d) => d.toLowerCase().replace(/\\/g, '/') === q.replace(/\/$/, ''));
  const dest = (active >= 0 ? suggestions[active]?.d : undefined) ?? exact ?? value.trim().replace(/[\\/]+$/, '');

  const confirm = async () => {
    if (!dest || busy) return;
    setBusy(true);
    await transfer(paths, dest, 'move');
    onClose();
  };

  const title = paths.length === 1 ? `Mover «${basename(paths[0])}»` : `Mover ${paths.length} elementos`;

  return (
    <Modal title={title} width={520} onClose={onClose}>
      <label className="mb-1 block text-ui text-muted">Carpeta destino</label>
      <input
        ref={inputRef}
        value={value}
        spellCheck={false}
        onChange={(e) => {
          setValue(e.target.value);
          setActive(-1);
        }}
        onKeyDown={(e) => {
          if (e.key === 'ArrowDown' && suggestions.length) {
            e.preventDefault();
            setActive((a) => (a + 1) % suggestions.length);
          } else if (e.key === 'ArrowUp' && suggestions.length) {
            e.preventDefault();
            setActive((a) => (a <= 0 ? suggestions.length - 1 : a - 1));
          } else if (e.key === 'Tab' && suggestions.length) {
            e.preventDefault();
            const s = suggestions[active >= 0 ? active : 0];
            if (s) {
              setValue(s.d);
              setActive(-1);
            }
          } else if (e.key === 'Enter') {
            e.preventDefault();
            void confirm();
          } else if (e.key === 'Escape') {
            e.stopPropagation();
            onClose();
          }
        }}
        className="w-full rounded-md border border-border-strong bg-card px-2 py-1.5 font-mono text-ui-lg text-fg outline-none focus:border-accent"
      />
      {suggestions.length > 0 && (
        <ul className="mt-1 max-h-48 overflow-auto rounded-md border border-border bg-elevated py-1" role="listbox">
          {suggestions.map((s, i) => (
            <li
              key={s.d}
              role="option"
              aria-selected={i === active}
              onMouseDown={(e) => {
                e.preventDefault();
                setValue(s.d);
                setActive(-1);
                inputRef.current?.focus();
              }}
              className={`cursor-pointer truncate px-2 py-0.5 text-ui-lg ${i === active ? 'bg-hover text-fg-strong' : 'text-fg'}`}
              title={s.d}
            >
              {s.rel}
            </li>
          ))}
        </ul>
      )}
      <p className="mt-2 text-ui text-muted">Si algo ya existe en el destino se te preguntará antes de sobrescribir.</p>
      <div className="mt-4 flex justify-end gap-2">
        <Button onClick={onClose}>Cancelar</Button>
        <Button variant="primary" disabled={!dest || busy} onClick={() => void confirm()}>
          Mover
        </Button>
      </div>
    </Modal>
  );
}
