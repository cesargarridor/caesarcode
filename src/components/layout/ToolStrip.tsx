import { Bot, Bug, FolderTree, GitBranch, Search, SquareTerminal, Workflow } from 'lucide-react';
import { MavenIcon } from '../icons/MavenIcon';
import type { ReactNode } from 'react';
import { panelRefs, togglePanel } from './panelRefs';
import { useUi } from '../../store/ui';

function StripButton({ label, active, onClick, children }: { label: string; active?: boolean; onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      aria-pressed={!!active}
      onClick={onClick}
      className={`flex h-8 w-8 items-center justify-center rounded-md outline-none transition-colors focus-visible:ring-1 focus-visible:ring-accent ${
        active ? 'bg-hover-strong text-fg-strong' : 'text-muted hover:bg-hover hover:text-fg'
      }`}
    >
      {children}
    </button>
  );
}

/** Barra de herramientas lateral de 40 px (tool windows), como en IntelliJ. */
export function ToolStrip({ side }: { side: 'left' | 'right' }) {
  const sidebarView = useUi((s) => s.sidebarView);
  const setSidebarView = useUi((s) => s.setSidebarView);
  const centerView = useUi((s) => s.centerView);
  const setCenterView = useUi((s) => s.setCenterView);
  const bottomTab = useUi((s) => s.bottomTab);
  const setBottomTab = useUi((s) => s.setBottomTab);
  const rightView = useUi((s) => s.rightView);
  const rightOpen = useUi((s) => s.rightOpen);
  const border = side === 'left' ? 'border-r' : 'border-l';

  /** Un mismo panel derecho aloja Agentes y Maven: el botón de la vista activa lo pliega, el otro cambia de vista. */
  const showRight = (view: 'agents' | 'maven') => {
    const same = rightView === view && rightOpen;
    useUi.getState().setRightView(view);
    togglePanel(panelRefs.agents, same ? false : true);
  };

  const showSidebar = (view: 'files' | 'search') => {
    const same = sidebarView === view && panelRefs.sidebar && !panelRefs.sidebar.isCollapsed();
    setSidebarView(view);
    togglePanel(panelRefs.sidebar, same ? false : true);
  };
  const showBottom = (tab: 'terminal' | 'services' | 'debug') => {
    const same = bottomTab === tab && panelRefs.bottom && !panelRefs.bottom.isCollapsed();
    setBottomTab(tab);
    togglePanel(panelRefs.bottom, same ? false : true);
  };

  if (side === 'right') {
    return (
      <nav aria-label="Herramientas (derecha)" className={`flex w-10 shrink-0 flex-col items-center gap-1 ${border} border-[var(--cc-divider)] bg-panel py-2`}>
        <StripButton label="Agentes IA" active={rightOpen && rightView === 'agents'} onClick={() => showRight('agents')}>
          <Bot size={17} />
        </StripButton>
        <StripButton label="Maven" active={rightOpen && rightView === 'maven'} onClick={() => showRight('maven')}>
          <MavenIcon size={17} />
        </StripButton>
      </nav>
    );
  }
  return (
    <nav aria-label="Herramientas" className={`flex w-10 shrink-0 flex-col items-center justify-between ${border} border-[var(--cc-divider)] bg-panel py-2`}>
      <div className="flex flex-col items-center gap-1">
        <StripButton label="Project" active={sidebarView === 'files'} onClick={() => showSidebar('files')}>
          <FolderTree size={17} />
        </StripButton>
        <StripButton label="Buscar en archivos" active={sidebarView === 'search'} onClick={() => showSidebar('search')}>
          <Search size={17} />
        </StripButton>
        <StripButton label="Git" active={centerView === 'git'} onClick={() => setCenterView(centerView === 'git' ? 'editor' : 'git')}>
          <GitBranch size={17} />
        </StripButton>
      </div>
      <div className="flex flex-col items-center gap-1">
        <StripButton label="Services" active={bottomTab === 'services'} onClick={() => showBottom('services')}>
          <Workflow size={17} />
        </StripButton>
        <StripButton label="Debug" active={bottomTab === 'debug'} onClick={() => showBottom('debug')}>
          <Bug size={17} />
        </StripButton>
        <StripButton label="Terminal" active={bottomTab === 'terminal'} onClick={() => showBottom('terminal')}>
          <SquareTerminal size={17} />
        </StripButton>
      </div>
    </nav>
  );
}
