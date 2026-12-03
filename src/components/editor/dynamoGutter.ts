import { RangeSetBuilder, StateEffect, StateField, type Extension } from '@codemirror/state';
import { EditorView, GutterMarker, ViewPlugin, gutter } from '@codemirror/view';
import { findDynamoTables, dynamoDeepLink } from '../../lib/dynamoTables';
import { openDeepLink } from '../../lib/ipc';
import { toMessage } from '../../lib/errors';
import { useCompanion } from '../../store/companion';
import { useUi } from '../../store/ui';

const setEnabled = StateEffect.define<boolean>();

const DB_SVG =
  '<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M3 5v14a9 3 0 0 0 18 0V5"/><path d="M3 12a9 3 0 0 0 18 0"/></svg>';

class TableMarker extends GutterMarker {
  constructor(readonly table: string) { super(); }
  eq(o: TableMarker) { return o.table === this.table; }
  toDOM() {
    const el = document.createElement('span');
    el.className = 'cm-dynamo-marker';
    el.title = `Abrir ${this.table} en CaesarDB`;
    el.innerHTML = DB_SVG;
    return el;
  }
}

const theme = EditorView.baseTheme({
  '.cm-dynamo-gutter .cm-gutterElement': { display: 'flex', alignItems: 'center', justifyContent: 'center', padding: '0 2px' },
  '.cm-dynamo-marker': { display: 'inline-flex', cursor: 'pointer', color: 'rgb(var(--cc-muted))' },
  '.cm-dynamo-marker:hover': { color: 'rgb(var(--cc-accent))' },
});

/** Marcador de gutter «Abrir tabla en CaesarDB». No muestra nada si CaesarDB no está instalado. */
export function dynamoTableGutter(path: string): Extension {
  if (!/\.(java|ya?ml|properties)$/i.test(path)) return [];

  const field = StateField.define<{ enabled: boolean; markers: ReturnType<typeof compute> }>({
    create: (s) => {
      const enabled = useCompanion.getState().apps.caesarDb;
      return { enabled, markers: compute(path, s.doc.toString(), enabled, s) };
    },
    update(v, tr) {
      let enabled = v.enabled;
      let changed = tr.docChanged;
      for (const e of tr.effects) if (e.is(setEnabled)) { enabled = e.value; changed = true; }
      return changed ? { enabled, markers: compute(path, tr.state.doc.toString(), enabled, tr.state) } : v;
    },
  });

  const sync = ViewPlugin.define((view) => {
    void useCompanion.getState().load();
    const unsub = useCompanion.subscribe((s, prev) => {
      if (s.apps.caesarDb !== prev.apps.caesarDb) view.dispatch({ effects: setEnabled.of(s.apps.caesarDb) });
    });
    // Si la carga terminó antes de montar la vista, alinea el estado.
    queueMicrotask(() => {
      const now = useCompanion.getState().apps.caesarDb;
      if (view.dom.isConnected && view.state.field(field).enabled !== now) view.dispatch({ effects: setEnabled.of(now) });
    });
    return { destroy: unsub };
  });

  return [
    field,
    sync,
    theme,
    gutter({
      class: 'cm-dynamo-gutter',
      markers: (v) => v.state.field(field).markers,
      domEventHandlers: {
        click(view, line) {
          const marker = view.state.field(field).markers;
          let table: string | null = null;
          marker.between(line.from, line.from, (_f, _t, m) => { table = (m as TableMarker).table; });
          if (table) openDeepLink(dynamoDeepLink(table)).catch((e) => useUi.getState().pushToast(toMessage(e)));
          return !!table;
        },
      },
    }),
  ];
}

function compute(path: string, text: string, enabled: boolean, state: { doc: { line: (n: number) => { from: number }; lines: number } }) {
  const b = new RangeSetBuilder<GutterMarker>();
  if (enabled) {
    const seen = new Set<number>();
    for (const t of findDynamoTables(path, text)) {
      if (t.line > state.doc.lines || seen.has(t.line)) continue;
      seen.add(t.line);
      const from = state.doc.line(t.line).from;
      b.add(from, from, new TableMarker(t.table));
    }
  }
  return b.finish();
}
