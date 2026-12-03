import { RangeSetBuilder, StateField, type Extension } from '@codemirror/state';
import { Decoration, EditorView, WidgetType, type DecorationSet } from '@codemirror/view';
import { fsReadFile, openDeepLink } from '../../lib/ipc';
import { copyText } from '../../lib/clipboard';
import { toMessage } from '../../lib/errors';
import { dirname, isSameOrInside } from '../../lib/paths';
import { buildUrl, parseServerConfig, parseSpringEndpoints, type SpringEndpoint } from '../../lib/springEndpoint';
import { useCompanion } from '../../store/companion';
import { useServices } from '../../store/services';
import { useUi } from '../../store/ui';


/** Puerto y context-path del módulo que contiene el archivo. */
async function resolveBase(path: string): Promise<{ port: number; contextPath?: string }> {
  const norm = path.split('\\').join('/');
  const svc = useServices.getState().configs.find((c) => c.port && c.cwd && isSameOrInside(c.cwd, path));
  const idx = norm.lastIndexOf('/src/');
  const moduleDir = idx > 0 ? path.slice(0, idx) : dirname(path);
  let conf: { port?: number; contextPath?: string } = {};
  for (const name of ['application.yml', 'application.yaml', 'application.properties']) {
    try {
      const f = await fsReadFile(`${moduleDir}/src/main/resources/${name}`);
      if (f.isBinary) continue;
      conf = parseServerConfig(f.text, name.endsWith('.properties') ? 'properties' : 'yaml');
      if (conf.port || conf.contextPath) break;
    } catch {
      /* el archivo no existe: prueba el siguiente */
    }
  }
  return { port: svc?.port ?? conf.port ?? 8080, contextPath: conf.contextPath };
}

async function probe(path: string, ep: SpringEndpoint) {
  const ui = useUi.getState();
  try {
    const { port, contextPath } = await resolveBase(path);
    const url = buildUrl(port, contextPath, ep.path);
    await useCompanion.getState().load();
    if (useCompanion.getState().apps.caesarApi) {
      await openDeepLink(`caesarapi://request?method=${ep.method}&url=${encodeURIComponent(url)}`);
    } else {
      await copyText(`curl -X ${ep.method} ${url}`);
      ui.pushToast('cURL copiado al portapapeles', 'info');
    }
  } catch (e) {
    ui.pushToast(toMessage(e));
  }
}

class LensWidget extends WidgetType {
  constructor(readonly path: string, readonly ep: SpringEndpoint, readonly indent: number) { super(); }
  eq(o: LensWidget) { return o.path === this.path && o.ep.method === this.ep.method && o.ep.path === this.ep.path && o.indent === this.indent; }
  toDOM() {
    const el = document.createElement('div');
    el.className = 'cm-endpoint-lens';
    el.style.paddingLeft = `${this.indent}ch`;
    const b = document.createElement('span');
    b.textContent = '▶ Probar endpoint';
    b.title = `${this.ep.method} ${this.ep.path}`;
    b.addEventListener('mousedown', (e) => e.preventDefault());
    b.addEventListener('click', (e) => { e.preventDefault(); void probe(this.path, this.ep); });
    el.appendChild(b);
    return el;
  }
  ignoreEvent() { return false; }
}

function build(path: string, doc: string, state: { doc: { line: (n: number) => { from: number; text: string } } }): DecorationSet {
  const b = new RangeSetBuilder<Decoration>();
  for (const ep of parseSpringEndpoints(doc)) {
    const line = state.doc.line(ep.line);
    const indent = /^\s*/.exec(line.text)?.[0].replace(/\t/g, '    ').length ?? 0;
    b.add(line.from, line.from, Decoration.widget({ widget: new LensWidget(path, ep, indent), block: true, side: -1 }));
  }
  return b.finish();
}

const theme = EditorView.baseTheme({
  '.cm-endpoint-lens': { fontSize: '11px', lineHeight: '16px', color: 'rgb(var(--cc-faint))', userSelect: 'none' },
  '.cm-endpoint-lens span': { cursor: 'pointer' },
  '.cm-endpoint-lens span:hover': { color: 'rgb(var(--cc-accent))', textDecoration: 'underline' },
});

/** CodeLens «▶ Probar endpoint» sobre cada @XxxMapping de un controlador Spring. [] si no es .java. */
export function endpointCodeLens(path: string): Extension {
  if (!path.toLowerCase().endsWith('.java')) return [];
  const field = StateField.define<DecorationSet>({
    create: (s) => build(path, s.doc.toString(), s),
    update: (v, tr) => (tr.docChanged ? build(path, tr.state.doc.toString(), tr.state) : v),
    provide: (f) => EditorView.decorations.from(f),
  });
  return [field, theme];
}
