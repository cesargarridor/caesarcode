// Extensión de CodeMirror del depurador: gutter de breakpoints, línea de ejecución,
// valores en línea y evaluación al pasar el ratón. El estado real vive en `store/debug.ts`;
// aquí solo se refleja (efectos) y se avisa de los movimientos que provoca editar el texto.
import { EditorState, Facet, RangeSet, RangeSetBuilder, StateEffect, StateField, type Extension } from '@codemirror/state';
import { Decoration, EditorView, GutterMarker, WidgetType, gutter, hoverTooltip, type DecorationSet } from '@codemirror/view';
import { samePath } from '../../lib/paths';
import { describeBreakpoint, type InlineValue } from '../../lib/debugLogic';
import { useDebug, type Bp } from '../../store/debug';

export const pathFacet = Facet.define<string, string>({ combine: (v) => v[0] ?? '' });

interface BpView { line: number; enabled: boolean; verified?: boolean; kind: 'line' | 'cond' | 'log'; title: string; muted: boolean }
const setBps = StateEffect.define<BpView[]>();
const setExec = StateEffect.define<number | null>();
const setInline = StateEffect.define<InlineValue[]>();

class BpMarker extends GutterMarker {
  constructor(readonly v: BpView) {
    super();
  }
  eq(o: GutterMarker) {
    const b = (o as BpMarker).v;
    return o instanceof BpMarker && b.enabled === this.v.enabled && b.verified === this.v.verified && b.kind === this.v.kind && b.title === this.v.title && b.muted === this.v.muted;
  }
  toDOM() {
    const el = document.createElement('div');
    const v = this.v;
    el.className = `cc-bp cc-bp-${v.kind}${v.enabled && !v.muted ? '' : ' cc-bp-off'}${v.verified === false ? ' cc-bp-unverified' : ''}`;
    el.title = v.title;
    el.setAttribute('data-testid', 'breakpoint');
    return el;
  }
}
class ExecMarker extends GutterMarker {
  toDOM() {
    const el = document.createElement('div');
    el.className = 'cc-exec-arrow';
    el.setAttribute('data-testid', 'exec-arrow');
    return el;
  }
}
const EXEC = new ExecMarker();

function titleOf(b: Bp, muted: boolean): string {
  const extra = describeBreakpoint(b);
  const base = b.verified === false ? `Breakpoint sin verificar${b.message ? `: ${b.message}` : ''}` : muted ? 'Breakpoints silenciados' : b.enabled ? 'Breakpoint' : 'Breakpoint desactivado';
  return extra ? `${base}\n${extra}` : base;
}

function toViews(path: string): BpView[] {
  const s = useDebug.getState();
  const live = s.rootSession != null;
  return s.bps
    .filter((b) => samePath(b.path, path))
    .map((b) => ({
      line: b.line,
      enabled: b.enabled,
      verified: live && b.enabled ? b.verified : undefined,
      kind: b.logMessage ? 'log' : b.condition || b.hitCondition ? 'cond' : 'line',
      title: titleOf(b, s.muteAll),
      muted: s.muteAll,
    }));
}

function buildSet(state: EditorState, views: BpView[]): RangeSet<GutterMarker> {
  const b = new RangeSetBuilder<GutterMarker>();
  const sorted = [...views].sort((x, y) => x.line - y.line);
  let last = -1;
  for (const v of sorted) {
    if (v.line < 1 || v.line > state.doc.lines || v.line === last) continue;
    last = v.line;
    b.add(state.doc.line(v.line).from, state.doc.line(v.line).from, new BpMarker(v));
  }
  return b.finish();
}

const bpField = StateField.define<RangeSet<GutterMarker>>({
  create: (state) => buildSet(state, toViews(state.facet(pathFacet))),
  update(value, tr) {
    for (const e of tr.effects) if (e.is(setBps)) return buildSet(tr.state, e.value);
    return tr.docChanged ? value.map(tr.changes) : value;
  },
});

const execField = StateField.define<number | null>({
  create: () => null,
  update(v, tr) {
    for (const e of tr.effects) if (e.is(setExec)) return e.value;
    return v;
  },
});

const execLineDeco = EditorView.decorations.compute([execField], (state) => {
  const l = state.field(execField);
  if (l == null || l < 1 || l > state.doc.lines) return Decoration.none;
  return Decoration.set([Decoration.line({ class: 'cc-exec-line' }).range(state.doc.line(l).from)]);
});

class InlineWidget extends WidgetType {
  constructor(readonly text: string) {
    super();
  }
  eq(o: InlineWidget) {
    return o.text === this.text;
  }
  toDOM() {
    const el = document.createElement('span');
    el.className = 'cc-inline-value';
    el.textContent = this.text;
    return el;
  }
  ignoreEvent() {
    return true;
  }
}

const inlineField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(v, tr) {
    for (const e of tr.effects) {
      if (e.is(setInline)) {
        const b = new RangeSetBuilder<Decoration>();
        for (const iv of [...e.value].sort((a, c) => a.line - c.line)) {
          if (iv.line < 1 || iv.line > tr.state.doc.lines) continue;
          b.add(tr.state.doc.line(iv.line).to, tr.state.doc.line(iv.line).to, Decoration.widget({ widget: new InlineWidget(iv.text), side: 1 }));
        }
        return b.finish();
      }
    }
    return tr.docChanged ? Decoration.none : v; // tras editar, los valores ya no son fiables
  },
  provide: (f) => EditorView.decorations.from(f),
});

const WORD = /[A-Za-z_$][\w$]*/;

const hoverEval = hoverTooltip(
  async (view, pos) => {
    const s = useDebug.getState();
    if (!s.paused) return null;
    const line = view.state.doc.lineAt(pos);
    let from = pos - line.from;
    let to = from;
    const t = line.text;
    while (from > 0 && /[\w$]/.test(t[from - 1])) from--;
    while (to < t.length && /[\w$]/.test(t[to])) to++;
    const word = t.slice(from, to);
    if (!WORD.test(word)) return null;
    // `obj.campo`: evalúa la cadena completa hacia atrás.
    let start = from;
    while (start > 1 && t[start - 1] === '.' && /[\w$]/.test(t[start - 2])) {
      start--;
      while (start > 0 && /[\w$]/.test(t[start - 1])) start--;
    }
    const expr = t.slice(start, to);
    try {
      const r = await s.evaluate(expr, 'hover');
      return {
        pos: line.from + start,
        end: line.from + to,
        above: true,
        create() {
          const dom = document.createElement('div');
          dom.className = 'cc-debug-hover';
          dom.setAttribute('data-testid', 'debug-hover');
          const k = document.createElement('span');
          k.className = 'cc-debug-hover-name';
          k.textContent = `${expr} = `;
          const v = document.createElement('span');
          v.textContent = r.result;
          dom.append(k, v);
          return { dom };
        },
      };
    } catch {
      return null;
    }
  },
  { hideOnChange: true, hoverTime: 250 },
);

const bpGutter = gutter({
  class: 'cc-bp-gutter',
  markers: (v) => v.state.field(bpField),
  lineMarker: (view, line, others) => {
    if (others.some((m) => m instanceof BpMarker)) return null;
    const ex = view.state.field(execField);
    return ex != null && view.state.doc.lineAt(line.from).number === ex ? EXEC : null;
  },
  lineMarkerChange: (u) => u.transactions.some((t) => t.effects.some((e) => e.is(setExec))),
  initialSpacer: () => new BpMarker({ line: 0, enabled: true, kind: 'line', title: '', muted: false }),
  domEventHandlers: {
    mousedown(view, block, e) {
      const m = e as MouseEvent;
      const line = view.state.doc.lineAt(block.from).number;
      const path = view.state.facet(pathFacet);
      if (m.button === 2 || m.shiftKey) {
        m.preventDefault();
        useDebug.getState().openBpEditor(path, line);
        return true;
      }
      if (m.button !== 0) return false;
      useDebug.getState().toggleBp(path, line);
      return true;
    },
    contextmenu(view, block, e) {
      e.preventDefault();
      useDebug.getState().openBpEditor(view.state.facet(pathFacet), view.state.doc.lineAt(block.from).number);
      return true;
    },
  },
});

/** Avisa al store de los breakpoints que se movieron por editar el documento. */
const reportMoves = EditorView.updateListener.of((u) => {
  if (!u.docChanged || u.transactions.some((t) => t.effects.some((e) => e.is(setBps)))) return;
  const lines: number[] = [];
  u.state.field(bpField).between(0, u.state.doc.length, (from) => {
    lines.push(u.state.doc.lineAt(from).number);
  });
  useDebug.getState().setBpsForFile(u.state.facet(pathFacet), lines);
});

export function debugExtension(path: string): Extension[] {
  return [pathFacet.of(path), bpField, execField, execLineDeco, inlineField, bpGutter, reportMoves, hoverEval];
}

/** Refleja en el editor el estado del depurador para la ruta mostrada (llamar al cambiar el store o de pestaña). */
export function syncDebugEditor(view: EditorView, path: string) {
  const s = useDebug.getState();
  const frame = s.paused ? s.frames.find((f) => f.id === s.frameId) : undefined;
  const exec = frame?.source?.path && samePath(frame.source.path, path) ? frame.line : null;
  const inline = s.paused && s.inline && samePath(s.inline.path, path) ? s.inline.values : [];
  const effects = [setBps.of(toViews(path)), setExec.of(exec), setInline.of(inline)];
  view.dispatch({ effects });
  if (exec != null && view.state.doc.lines >= exec && s.paused) {
    const pos = view.state.doc.line(exec).from;
    const vis = view.visibleRanges.some((r) => pos >= r.from && pos <= r.to);
    if (!vis) view.dispatch({ effects: EditorView.scrollIntoView(pos, { y: 'center' }) });
  }
}
