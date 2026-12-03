import { ChevronDown, ChevronsDownUp, FilePlus, FolderOpen, FolderPlus, PackagePlus } from 'lucide-react';
import { FileTree } from './FileTree';
import { GlobalSearch } from '../palette/GlobalSearch';
import { Button } from '../ui/Button';
import { IconButton } from '../ui/IconButton';
import { addRootDialog, openFolderDialog, useWorkspace } from '../../store/workspace';
import { useUi } from '../../store/ui';

export function Sidebar() {
  const root = useWorkspace((s) => s.root);
  const collapseAll = useWorkspace((s) => s.collapseAll);
  const startInlineEdit = useWorkspace((s) => s.startInlineEdit);
  const view = useUi((s) => s.sidebarView);

  // Destino de "New ...": carpeta seleccionada, o la carpeta del archivo seleccionado, o la raíz.
  const newIn = (type: 'new-file' | 'new-dir') => {
    const { root: r, roots, selected, children } = useWorkspace.getState();
    if (!r) return;
    let parent = r;
    if (selected && roots.some((x) => x.path === selected && x.exists)) {
      parent = selected;
    } else if (selected) {
      for (const [dir, list] of Object.entries(children)) {
        const e = list.find((x) => x.path === selected);
        if (e) {
          parent = e.isDir ? e.path : dir;
          break;
        }
      }
    }
    startInlineEdit({ type, parent });
  };

  return (
    <div className="flex h-full flex-col">
      {!root ? (
        <div className="flex flex-1 flex-col gap-3 p-3">
          <Button variant="primary" onClick={() => void openFolderDialog()}>
            <FolderOpen size={13} />
            Open Folder
          </Button>
          <div className="text-ui text-muted">Ninguna carpeta abierta.</div>
        </div>
      ) : (
        <>
          <div className={view === 'files' ? 'flex min-h-0 flex-1 flex-col' : 'hidden'}>
            <div className="flex h-9 shrink-0 items-center justify-between pl-3 pr-2">
              <span className="flex min-w-0 items-center gap-1 text-ui-lg font-medium text-fg-strong" title={root}>
                <span className="truncate">Project</span>
                <ChevronDown size={12} className="shrink-0 text-muted" />
              </span>
              <div className="flex shrink-0 items-center gap-0.5">
                <IconButton label="Añadir proyecto al workspace" onClick={() => void addRootDialog()}>
                  <PackagePlus size={13} />
                </IconButton>
                <IconButton label="Nuevo archivo" onClick={() => newIn('new-file')}>
                  <FilePlus size={13} />
                </IconButton>
                <IconButton label="Nueva carpeta" onClick={() => newIn('new-dir')}>
                  <FolderPlus size={13} />
                </IconButton>
                <IconButton label="Contraer todo" onClick={collapseAll}>
                  <ChevronsDownUp size={13} />
                </IconButton>
              </div>
            </div>
            <FileTree />
          </div>
          <div className={view === 'search' ? 'flex min-h-0 flex-1 flex-col' : 'hidden'}>
            <GlobalSearch />
          </div>
        </>
      )}
    </div>
  );
}
