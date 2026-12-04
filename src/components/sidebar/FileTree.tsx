import { useCallback, useMemo, useState } from 'react';
import { RootNode } from './RootNode';
import { ContextMenu, type MenuItem } from '../ui/ContextMenu';
import { useWorkspace } from '../../store/workspace';
import { useUi } from '../../store/ui';
import { copyText } from '../../lib/clipboard';
import { useGit } from '../../store/git';
import { useEditor } from '../../store/editor';
import { toggleBlame } from '../editor/blame';
import { discardWithConfirm } from '../git/gitActions';
import { toMessage } from '../../lib/errors';
import { basename, dirname, relativeTo, rootFor } from '../../lib/paths';
import type { FsEntry } from '../../lib/types';
import { topLevelOnly, useFileClipboard } from '../../store/fileClipboard';
import { MoveDialog } from './MoveDialog';
import { SHORTCUT } from './shortcuts';
import { useTreeBackgroundDnd } from './treeDnd';

interface MenuState { x: number; y: number; entry: FsEntry | null }

/** Directorios que contienen (a cualquier profundidad) algún archivo con estado git, hasta la raíz dueña. */
function useDirtyDirs(roots: readonly { path: string }[], files: Record<string, unknown>): Set<string> {
  return useMemo(() => {
    const set = new Set<string>();
    for (const f of Object.keys(files)) {
      const rootLen = rootFor(roots, f)?.path.length;
      if (rootLen === undefined) continue;
      let p = dirname(f);
      while (p.length > rootLen && !set.has(p)) {
        set.add(p);
        p = dirname(p);
      }
    }
    return set;
  }, [roots, files]);
}

export function FileTree() {
  const root = useWorkspace((s) => s.root) ?? '';
  const roots = useWorkspace((s) => s.roots);
  const gitFiles = useWorkspace((s) => s.git.files);
  const selected = useWorkspace((s) => s.selected);
  const inlineEdit = useWorkspace((s) => s.inlineEdit);
  const startInlineEdit = useWorkspace((s) => s.startInlineEdit);
  const deleteEntry = useWorkspace((s) => s.deleteEntry);
  const pushToast = useUi((s) => s.pushToast);
  const [menu, setMenu] = useState<MenuState | null>(null);
  const [moveFor, setMoveFor] = useState<string[] | null>(null);
  const canPaste = useFileClipboard((s) => s.paths.length > 0);
  const bgDnd = useTreeBackgroundDnd(root);
  const dirtyDirs = useDirtyDirs(roots, gitFiles);

  const onContext = useCallback((e: React.MouseEvent, entry: FsEntry) => {
    e.preventDefault();
    e.stopPropagation();
    useWorkspace.getState().select(entry.path);
    setMenu({ x: e.clientX, y: e.clientY, entry });
  }, []);

  const copy = (text: string) => copyText(text).catch((e) => pushToast(toMessage(e)));

  const items = useMemo<MenuItem[]>(() => {
    if (!menu) return [];
    const { entry } = menu;
    const entryRoot = entry ? rootFor(roots, entry.path)?.path ?? root : root;
    const target = entry ? (entry.isDir ? entry.path : dirname(entry.path)) : root;
    const list: MenuItem[] = [
      { label: 'New File', onSelect: () => startInlineEdit({ type: 'new-file', parent: target }) },
      { label: 'New Folder', onSelect: () => startInlineEdit({ type: 'new-dir', parent: target }) },
    ];
    // Copiar/Cortar/Pegar/Mover actúan sobre la selección si el nodo clicado forma parte de ella.
    const sel = useWorkspace.getState().selection;
    const targets = entry ? (sel.includes(entry.path) && sel.length > 1 ? sel : [entry.path]) : [];
    const clip = useFileClipboard.getState();
    list.push(
      { label: 'Copiar', separator: true, shortcut: SHORTCUT.copy, disabled: !entry, onSelect: () => clip.copy(targets) },
      { label: 'Cortar', shortcut: SHORTCUT.cut, disabled: !entry, onSelect: () => clip.cut(targets) },
      { label: 'Pegar', shortcut: SHORTCUT.paste, disabled: !canPaste, onSelect: () => void clip.paste(target) },
      { label: 'Mover…', shortcut: SHORTCUT.move, disabled: !entry, onSelect: () => setMoveFor(targets) },
    );
    if (entry) {
      list.push(
        { label: 'Rename', separator: true, onSelect: () => startInlineEdit({ type: 'rename', path: entry.path }) },
        { label: 'Delete', danger: true, onSelect: () => void deleteEntry(entry) },
      );
    }
    if (entry && !entry.isDir) {
      const st = gitFiles[entry.path];
      list.push(
        {
          label: 'Git: Show History',
          separator: true,
          onSelect: () => useGit.getState().showFileHistory(entry.path),
        },
        {
          label: 'Abrir en Git',
          onSelect: () => useGit.getState().openInGit(entry.path),
        },
        {
          label: 'Git: Annotate',
          onSelect: async () => {
            await useEditor.getState().openFile(entry.path);
            useUi.getState().setCenterView('editor');
            setTimeout(() => void toggleBlame(entry.path), 60);
          },
        },
      );
      if (st) {
        list.push({
          label: 'Git: Stage',
          onSelect: async () => {
            if (await useGit.getState().activateRepoFor(entry.path)) await useGit.getState().stage([entry.path]);
          },
        });
        list.push({ label: 'Git: Discard Changes…', danger: true, onSelect: () => void discardWithConfirm([entry.path], st === 'U') });
      }
    }
    const p = entry ? entry.path : root;
    list.push({ label: 'Copy Path', separator: true, onSelect: () => void copy(p) });
    if (entry) list.push({ label: 'Copy Relative Path', onSelect: () => void copy(relativeTo(entryRoot, entry.path)) });
    return list;
  }, [menu, root, roots, startInlineEdit, deleteEntry, gitFiles, canPaste]);

  const findEntry = (path: string): FsEntry | null => {
    const r = useWorkspace.getState().roots.find((x) => x.path === path);
    if (r) return { name: r.name, path: r.path, isDir: true, size: 0, isSymlink: false } as FsEntry;
    const all = Object.values(useWorkspace.getState().children).flat();
    const found = all.find((x) => x.path === path || x.compact?.path === path);
    if (!found) return null;
    // Cadena compactada: las acciones actúan sobre la carpeta hoja.
    return found.compact ? { ...found, path: found.compact.path, name: basename(found.compact.path) } : found;
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (inlineEdit || (e.target as HTMLElement).tagName === 'INPUT') return;
    const ws = useWorkspace.getState();
    const clip = useFileClipboard.getState();
    const mod = e.ctrlKey || e.metaKey;
    const key = e.key.toLowerCase();
    const sel = ws.selection.length ? ws.selection : ws.selected ? [ws.selected] : [];
    const realSel = sel.filter((p) => !roots.some((r) => r.path === p));

    if (mod && !e.shiftKey && !e.altKey && key === 'v') {
      if (!clip.paths.length) return;
      e.preventDefault();
      const cur = ws.selected ? findEntry(ws.selected) : null;
      void clip.paste(cur ? (cur.isDir ? cur.path : dirname(cur.path)) : root);
      return;
    }
    if (mod && !e.shiftKey && !e.altKey && (key === 'c' || key === 'x') && realSel.length) {
      e.preventDefault();
      if (key === 'c') clip.copy(realSel);
      else clip.cut(realSel);
      return;
    }
    if (e.key === 'Escape' && clip.paths.length) {
      e.preventDefault();
      clip.clear();
      return;
    }
    if (e.key === 'F6' && realSel.length) {
      e.preventDefault();
      setMoveFor(topLevelOnly(realSel));
      return;
    }
    if (!selected) return;
    const entry = findEntry(selected);
    if (!entry) return;
    if (e.key === 'F2') {
      e.preventDefault();
      startInlineEdit({ type: 'rename', path: entry.path });
    } else if (e.key === 'Delete' || (e.key === 'Backspace' && e.metaKey)) {
      e.preventDefault();
      void deleteEntry(entry);
    }
  };


  return (
    <>
      <div
        role="tree"
        tabIndex={0}
        onKeyDown={onKeyDown}
        onContextMenu={(e) => {
          e.preventDefault();
          setMenu({ x: e.clientX, y: e.clientY, entry: null });
        }}
        onClick={(e) => {
          if (e.target === e.currentTarget) useWorkspace.getState().select(null);
        }}
        onDragOver={bgDnd.onDragOver}
        onDrop={bgDnd.onDrop}
        className="min-h-0 flex-1 overflow-auto py-1 pb-6 outline-none"
      >
        {roots.map((r, i) => (
          <RootNode key={r.path} root={r} isPrimary={i === 0} dirtyDirs={dirtyDirs} onContext={onContext} />
        ))}
      </div>
      {menu && <ContextMenu x={menu.x} y={menu.y} items={items} onClose={() => setMenu(null)} />}
      {moveFor && <MoveDialog paths={moveFor} onClose={() => setMoveFor(null)} />}
    </>
  );
}
