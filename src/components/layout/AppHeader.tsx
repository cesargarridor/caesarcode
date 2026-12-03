import { ChevronDown, Search, Settings } from 'lucide-react';
import { BrandMark } from './BrandMark';
import { WorkspaceSwitcher } from '../workspace/WorkspaceSwitcher';
import { IconButton } from '../ui/IconButton';
import { RunToolbar } from '../run/RunToolbar';
import { WindowControls } from './WindowControls';
import { isMac, TRAFFIC_LIGHTS_PAD } from '../../lib/platform';
import { useProjects } from '../../store/projects';
import { useWorkspace } from '../../store/workspace';
import { useUi } from '../../store/ui';
import { RepoBranchChip } from '../git/RepoBranchChip';

/** Barra superior de 40 px (toolbar principal de IntelliJ): proyecto y rama a la izquierda; Run, búsqueda y ajustes a la derecha. */
export function AppHeader() {
  const root = useWorkspace((s) => s.root);
  const name = useWorkspace((s) => s.name);
  return (
    <header data-tauri-drag-region className="flex h-10 shrink-0 items-center gap-2 bg-panel pl-3 text-ui">
      <div data-tauri-drag-region style={{ paddingLeft: isMac ? TRAFFIC_LIGHTS_PAD - 12 : 0 }} className="flex min-w-0 items-center gap-2">
        <BrandMark size={18} />
        {root ? (
          <WorkspaceSwitcher />
        ) : (
          <button
            type="button"
            onClick={() => useProjects.getState().openScreen()}
            title="Projects"
            className="flex min-w-0 items-center gap-1.5 rounded-md px-2 py-1 text-fg outline-none hover:bg-hover focus-visible:ring-1 focus-visible:ring-accent"
          >
            <span className="truncate text-ui-lg">{name ?? 'CaesarCode'}</span>
            <ChevronDown size={12} className="shrink-0 text-muted" />
          </button>
        )}
        {root && <RepoBranchChip />}
      </div>
      <div data-tauri-drag-region className="min-w-0 flex-1 self-stretch" />
      <div className="flex items-center gap-1">
        {root && <RunToolbar />}
        {root && (
          <IconButton label="Buscar archivos o texto (Ctrl+P)" onClick={() => useUi.getState().openModal('quickOpen')}>
            <Search size={15} />
          </IconButton>
        )}
        <IconButton label="Ajustes" onClick={() => useUi.getState().openModal('settings')}>
          <Settings size={15} />
        </IconButton>
      </div>
      <WindowControls />
    </header>
  );
}
