import { useEffect, useMemo, useRef, useState } from 'react';
import { Lock, X } from 'lucide-react';
import { SplitButton } from './SplitButton';
import { FileIcon } from '../icons/SymbolIcon';
import { isClassifiable, useSymbols } from '../../store/symbols';
import { useEditor } from '../../store/editor';
import { countsFor, useLsp } from '../../store/lsp';
import { ContextMenu, type MenuItem } from '../ui/ContextMenu';
import { toggleBlame } from './blame';
import { useGit } from '../../store/git';
import { useWorkspace } from '../../store/workspace';
import { relativeTo, rootFor } from '../../lib/paths';

/** Icono de pestaña: pide la clasificación Java/Kotlin si aún no está en caché. */
function TabIcon({ path, name }: { path: string; name: string }) {
  const symbol = useSymbols((s) => s.symbols[path]);
  const request = useSymbols((s) => s.request);
  useEffect(() => {
    if (isClassifiable(path)) request([path]);
  }, [path, request]);
  return <FileIcon filename={name} path={path} symbol={symbol} />;
}

/** Tooltip de pestaña: con varias raíces, `raíz/ruta/relativa`; si no, la ruta completa. */
function tabTitle(roots: { path: string; name: string }[], path: string): string {
  const r = roots.length > 1 ? rootFor(roots, path) : null;
  return r ? `${r.name}/${relativeTo(r.path, path)}\n${path}` : path;
}

export function TabBar({ pane = 0 }: { pane?: 0 | 1 }) {
  const allTabs = useEditor((s) => s.tabs);
  const tabs = useMemo(() => allTabs.filter((t) => t.pane === pane), [allTabs, pane]);
  const active = useEditor((s) => s.activeByPane[pane]);
  const split = useEditor((s) => s.split);
  const setActive = useEditor((s) => s.setActive);
  const requestClose = useEditor((s) => s.requestClose);
  const counts = useLsp((s) => s.counts);
  const roots = useWorkspace((s) => s.roots);
  const activeRef = useRef<HTMLDivElement>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuItem[] } | null>(null);

  useEffect(() => {
    activeRef.current?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  }, [active]);

  return (
    <div className="flex h-10 shrink-0 items-stretch border-b border-[var(--cc-divider)] bg-canvas">
    <div role="tablist" className="flex min-w-0 flex-1 items-stretch overflow-x-auto">
      {tabs.map((t) => {
        const ext = t.isExternal && !t.badge; // el código descompilado no se pinta como «externo»
        const isActive = t.path === active;
        const diag = countsFor(counts, t.path);
        return (
          <div
            key={t.path}
            ref={isActive ? activeRef : undefined}
            role="tab"
            aria-selected={isActive}
            title={t.badge ? `Código descompilado (solo lectura)\n${t.path}` : t.isExternal ? `Archivo externo al proyecto: ${t.path}` : tabTitle(roots, t.path)}
            onClick={() => setActive(t.path)}
            onContextMenu={(e) => {
              e.preventDefault();
              setMenu({
                x: e.clientX,
                y: e.clientY,
                items: [
                  {
                    label: 'Annotate with Git Blame',
                    onSelect: () => {
                      setActive(t.path);
                      setTimeout(() => void toggleBlame(t.path), 60);
                    },
                  },
                  {
                    label: 'Git: Show History',
                    onSelect: () => {
                      useGit.getState().showFileHistory(t.path);
                    },
                  },
                  { label: 'Close', separator: true, onSelect: () => void requestClose(t.path) },
                ],
              });
            }}
            // Clic medio cierra (mousedown evita el autoscroll del navegador).
            onMouseDown={(e) => {
              if (e.button === 1) e.preventDefault();
            }}
            onAuxClick={(e) => {
              if (e.button === 1) {
                e.preventDefault();
                void requestClose(t.path);
              }
            }}
            className={`group relative flex shrink-0 cursor-pointer items-center gap-2 px-3.5 text-ui-lg ${
              ext
                ? 'bg-orange-500/12 text-orange-300'
                : isActive
                  ? "bg-canvas text-fg-strong after:absolute after:inset-x-0 after:bottom-0 after:h-[3px] after:bg-accent"
                  : 'text-muted hover:bg-hover hover:text-fg'
            }`}
          >
            {ext && <span aria-hidden className="h-1.5 w-1.5 shrink-0 rounded-full bg-orange-400" />}
            <TabIcon path={t.path} name={t.name} />
            <span className="max-w-[200px] truncate">{t.name}</span>
            {t.badge === 'decompiled' && (
              <span className="flex shrink-0 items-center gap-1 rounded bg-elevated px-1.5 py-0.5 text-[10px] leading-none text-accent">
                <Lock size={9} aria-hidden />
                Decompiled
              </span>
            )}
            {(diag.errors > 0 || diag.warnings > 0) && (
              <span
                aria-hidden
                title={`${diag.errors} errores, ${diag.warnings} avisos`}
                className={`h-1.5 w-1.5 shrink-0 rounded-full ${diag.errors > 0 ? 'bg-danger' : 'bg-accent'}`}
              />
            )}
            <button
              type="button"
              aria-label={t.dirty ? 'Cerrar (cambios sin guardar)' : 'Cerrar'}
              onClick={(e) => {
                e.stopPropagation();
                void requestClose(t.path);
              }}
              className="relative flex h-4 w-4 items-center justify-center rounded text-muted outline-none hover:bg-hover-strong hover:text-fg"
            >
              {t.dirty && <span className="absolute text-[14px] leading-none text-accent group-hover:hidden">•</span>}
              <X size={11} className={t.dirty ? 'hidden group-hover:block' : isActive ? '' : 'opacity-0 group-hover:opacity-100'} />
            </button>
          </div>
        );
      })}
      {menu && <ContextMenu x={menu.x} y={menu.y} items={menu.items} onClose={() => setMenu(null)} />}
    </div>
    {pane === (split ? 1 : 0) && <SplitButton />}
    </div>
  );
}
