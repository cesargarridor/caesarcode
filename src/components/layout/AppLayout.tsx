import { Panel, PanelGroup } from 'react-resizable-panels';
import { ResizeHandle } from './ResizeHandle';
import { StatusBar } from './StatusBar';
import { panelRefs } from './panelRefs';
import { Sidebar } from '../sidebar/Sidebar';
import { EditorArea } from '../editor/EditorArea';
import { GitView } from '../git/GitView';
import { SettingsModal } from '../ui/SettingsModal';
import { ErrorBoundary } from '../ui/ErrorBoundary';
import { useUi } from '../../store/ui';
import { BottomPanel } from '../bottom/BottomPanel';
import { AppHeader } from './AppHeader';
import { Island } from './Island';
import { DebugModals } from '../debug/DebugModals';
import { RunConfigModal } from '../run/RunConfigModal';
import { useRunConfigStore } from '../../store/runConfigs';
import { AgentsPanel } from '../agents/AgentsPanel';
import { ServiceModal } from '../bottom/ServiceModal';
import { ToolStrip } from './ToolStrip';
import { MavenPanel } from '../maven/MavenPanel';

export function AppLayout() {
  const editorOpen = useRunConfigStore((s) => s.editor.open);
  const centerView = useUi((s) => s.centerView);
  const serviceEdit = useUi((s) => s.serviceEdit);
  const settingsOpen = useUi((s) => !!s.modals.settings);
  const rightView = useUi((s) => s.rightView);
  return (
    <div className="flex h-full flex-col bg-panel">
      {serviceEdit && <ServiceModal state={{ mode: 'edit', config: serviceEdit }} onClose={() => useUi.getState().editService(null)} />}
      <AppHeader />
      <div className="flex min-h-0 flex-1">
        <ToolStrip side="left" />
        <div className="min-w-0 flex-1">
        <PanelGroup direction="horizontal" autoSaveId="cc-main-v2">
          <Panel ref={(r) => { panelRefs.sidebar = r; }} id="sidebar" order={1} defaultSize={20} minSize={12} collapsible>
            <Island className="bg-canvas">
              <Sidebar />
            </Island>
          </Panel>
          <ResizeHandle direction="horizontal" />
          <Panel id="center" order={2} defaultSize={80} minSize={30}>
            <PanelGroup direction="vertical" autoSaveId="cc-center-v2">
              <Panel id="editor" order={1} defaultSize={70} minSize={20}>
                {/* El editor sigue montado (estado CM intacto) y solo se oculta en la vista Git. */}
                <Island>
                  <div className={centerView === 'git' ? 'hidden' : 'h-full'}>
                    <EditorArea />
                  </div>
                  {centerView === 'git' && <ErrorBoundary label="Error en la vista Git"><GitView /></ErrorBoundary>}
                </Island>
              </Panel>
              <ResizeHandle direction="vertical" />
              <Panel ref={(r) => { panelRefs.bottom = r; }} id="bottom" order={2} defaultSize={30} minSize={10} collapsible>
                <Island className="bg-canvas">
                  <BottomPanel />
                </Island>
              </Panel>
            </PanelGroup>
          </Panel>
          <ResizeHandle direction="horizontal" />
          <Panel ref={(r) => { panelRefs.agents = r; }} id="agents" order={3} defaultSize={0} minSize={15} collapsible onCollapse={() => useUi.getState().setRightOpen(false)} onExpand={() => useUi.getState().setRightOpen(true)}>
            <Island className="bg-canvas">
              {/* Agentes sigue montado (sus terminales no se pierden) y solo se oculta al ver Maven. */}
              <div className={rightView === 'agents' ? 'h-full' : 'hidden'}>
                <ErrorBoundary label="Error en el panel de agentes"><AgentsPanel /></ErrorBoundary>
              </div>
              {rightView === 'maven' && <ErrorBoundary label="Error en el panel Maven"><MavenPanel /></ErrorBoundary>}
            </Island>
          </Panel>
        </PanelGroup>
        </div>
        <ToolStrip side="right" />
      </div>
      <StatusBar />
      {editorOpen && <RunConfigModal />}
      {settingsOpen && <SettingsModal />}
      <DebugModals />
    </div>
  );
}
