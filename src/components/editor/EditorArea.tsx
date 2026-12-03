import { Panel, PanelGroup } from 'react-resizable-panels';
import { TabBar } from './TabBar';
import { CodeEditor } from './CodeEditor';
import { WelcomeView } from '../layout/WelcomeView';
import { ResizeHandle } from '../layout/ResizeHandle';
import { TabularViewer } from '../viewers/TabularViewer';
import { MediaViewer } from '../viewers/MediaViewer';
import { useEditor } from '../../store/editor';

function Notice({ title, text }: { title: string; text: string }) {
  return (
    <div className="absolute inset-0 z-10 flex flex-col items-center justify-center gap-1 bg-base">
      <div className="text-ui-lg text-fg">{title}</div>
      <div className="font-mono text-[11px] text-muted">{text}</div>
    </div>
  );
}

/** Un panel del editor: su barra de pestañas, su EditorView y las capas de visores. */
function EditorPane({ pane }: { pane: 0 | 1 }) {
  const hasTabs = useEditor((s) => s.tabs.some((t) => t.pane === pane));
  const activeTab = useEditor((s) => s.tabs.find((t) => t.path === s.activeByPane[pane]) ?? null);
  const focused = useEditor((s) => s.focusedPane === pane);
  const split = useEditor((s) => s.split);
  const focusPane = useEditor((s) => s.focusPane);

  return (
    <div
      className={`flex h-full min-w-0 flex-col bg-base ${split ? `border-t-2 ${focused ? 'border-t-accent/60' : 'border-t-transparent'}` : ''}`}
      // El foco (teclado o ratón, también sobre visores sin EditorView) decide el panel enfocado.
      onFocusCapture={() => focusPane(pane)}
      onMouseDownCapture={() => focusPane(pane)}
    >
      {hasTabs && <TabBar pane={pane} />}
      <div className="relative min-h-0 flex-1">
        {/* El EditorView del panel siempre está montado; las capas lo tapan cuando no aplica. */}
        <CodeEditor pane={pane} />
        {!activeTab && (
          <div className="absolute inset-0 z-10">
            <WelcomeView />
          </div>
        )}
        {activeTab?.kind === 'binary' && <Notice title="Archivo binario" text="No se puede mostrar en el editor." />}
        {activeTab?.kind === 'tabular' && (
          <div className="absolute inset-0 z-10 bg-base">
            <TabularViewer key={activeTab.path} path={activeTab.path} />
          </div>
        )}
        {activeTab?.kind === 'media' && (
          <div className="absolute inset-0 z-10 bg-base">
            <MediaViewer key={activeTab.path} path={activeTab.path} />
          </div>
        )}
        {activeTab?.kind === 'tooLarge' && <Notice title="Archivo demasiado grande" text="El límite del editor es 10 MB." />}
      </div>
    </div>
  );
}

export function EditorArea() {
  const split = useEditor((s) => s.split);
  // El panel 0 es siempre el mismo elemento (no se remonta al dividir); el 1 aparece y desaparece.
  return (
    <PanelGroup direction="horizontal" autoSaveId="cc-editor-split" className="bg-base">
      <Panel id="editor-pane-0" order={1} minSize={20}>
        <EditorPane pane={0} />
      </Panel>
      {split && (
        <>
          <ResizeHandle direction="horizontal" />
          <Panel id="editor-pane-1" order={2} minSize={20}>
            <EditorPane pane={1} />
          </Panel>
        </>
      )}
    </PanelGroup>
  );
}
