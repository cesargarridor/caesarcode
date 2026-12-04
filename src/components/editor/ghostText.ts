import { Prec, StateEffect, StateField, type EditorState, type Extension } from '@codemirror/state';
import { Decoration, EditorView, ViewPlugin, WidgetType, keymap, type DecorationSet, type ViewUpdate } from '@codemirror/view';
import { completionStatus } from '@codemirror/autocomplete';
import type { AiProvider } from '../../lib/types';
import { completionCancel, completionRequest } from '../../lib/ipc';
import { toMessage } from '../../lib/errors';
import { useAiCompletion } from '../../store/aiCompletion';
import { DEBOUNCE_MS, PROVIDER_SHORT, buildContext, languageName, splitFirstLine, usableSuggestion } from '../../editor/ghostLogic';

/** Sugerencia fantasma activa: texto a insertar en `pos` (el cursor). */
export interface Ghost {
  pos: number;
  text: string;
  provider: AiProvider;
}

export const setGhost = StateEffect.define<Ghost | null>();

class GhostWidget extends WidgetType {
  constructor(readonly g: Ghost) {
    super();
  }
  eq(o: GhostWidget) {
    return o.g.text === this.g.text && o.g.provider === this.g.provider;
  }
  get lineBreaks() {
    return this.g.text.split('\n').length - 1;
  }
  toDOM() {
    const root = document.createElement('span');
    root.className = 'cm-ghost-text';
    root.setAttribute('aria-hidden', 'true');
    const pill = document.createElement('span');
    pill.className = 'cm-ghost-pill';
    pill.textContent = 'Tab to complete';
    const badge = document.createElement('span');
    badge.className = 'cm-ghost-badge';
    badge.textContent = PROVIDER_SHORT[this.g.provider];
    pill.appendChild(badge);
    root.appendChild(pill);
    root.appendChild(document.createTextNode(this.g.text));
    return root;
  }
  ignoreEvent() {
    return true;
  }
}

/** Sugerencia visible; se descarta al editar el documento o mover el cursor. */
export const ghostField = StateField.define<Ghost | null>({
  create: () => null,
  update(value, tr) {
    for (const e of tr.effects) if (e.is(setGhost)) return e.value;
    if (value && (tr.docChanged || tr.selection)) return null;
    return value;
  },
  provide: (f) =>
    EditorView.decorations.from(f, (g): DecorationSet =>
      g ? Decoration.set([Decoration.widget({ widget: new GhostWidget(g), side: 1 }).range(g.pos)]) : Decoration.none,
    ),
});

export const activeGhost = (state: EditorState) => state.field(ghostField, false) ?? null;

/** Con el popup de autocompletado normal abierto, Tab/Esc le pertenecen a él. */
const popupOpen = (state: EditorState) => completionStatus(state) === 'active';

function accept(view: EditorView, firstLineOnly: boolean): boolean {
  const g = activeGhost(view.state);
  if (!g || popupOpen(view.state)) return false;
  const { chunk, rest } = firstLineOnly ? splitFirstLine(g.text) : { chunk: g.text, rest: '' };
  const end = g.pos + chunk.length;
  view.dispatch({
    changes: { from: g.pos, insert: chunk },
    selection: { anchor: end },
    effects: setGhost.of(rest ? { ...g, pos: end, text: rest } : null),
    userEvent: 'input.complete',
    scrollIntoView: true,
  });
  return true;
}

function dismiss(view: EditorView): boolean {
  if (!activeGhost(view.state) || popupOpen(view.state)) return false;
  view.dispatch({ effects: setGhost.of(null) });
  return true;
}

/** Teclas del ghost text: solo actúan con una sugerencia visible; si no, conservan su comportamiento. */
const ghostKeymap = Prec.highest(
  keymap.of([
    { key: 'Tab', run: (v) => accept(v, false) },
    { key: 'Mod-ArrowRight', run: (v) => accept(v, true) },
    { key: 'Escape', run: dismiss },
  ]),
);

/** Teclear (no pegar, no aceptar sugerencia, no deshacer) es lo que dispara una sugerencia. */
function isTyping(u: ViewUpdate): boolean {
  return u.transactions.some(
    (tr) => tr.isUserEvent('input') && !tr.isUserEvent('input.complete') && !tr.isUserEvent('input.paste') && !tr.isUserEvent('input.drop'),
  );
}

function makeTrigger(path: string) {
  return ViewPlugin.fromClass(
    class {
      timer: ReturnType<typeof setTimeout> | null = null;
      gen = 0;
      version = 1;
      inflight = false;
      constructor(readonly view: EditorView) {}

      /** Invalida timer y petición en vuelo (el resultado tardío se ignora y Rust aborta la HTTP). */
      cancel() {
        this.gen++;
        if (this.timer) clearTimeout(this.timer);
        this.timer = null;
        if (this.inflight) {
          this.inflight = false;
          void completionCancel().catch(() => {});
        }
      }

      update(u: ViewUpdate) {
        if (u.docChanged) this.version++;
        if (!u.docChanged && !u.selectionSet) return;
        this.cancel();
        if (u.docChanged && isTyping(u)) this.timer = setTimeout(() => void this.run(), DEBOUNCE_MS);
      }

      async run() {
        this.timer = null;
        const { provider, paused, report } = useAiCompletion.getState();
        if (provider === 'off' || paused) return;
        const view = this.view;
        const st = view.state;
        const sel = st.selection.main;
        if (st.readOnly || !sel.empty || st.selection.ranges.length > 1 || popupOpen(st)) return;
        const ctx = buildContext(st.doc, sel.head);
        if (!ctx.prefix.trim()) return;
        const gen = ++this.gen;
        this.inflight = true;
        try {
          const res = await completionRequest({
            provider,
            path,
            language: languageName(path),
            prefix: ctx.prefix,
            suffix: ctx.suffix,
            // Solo Copilot mantiene su propia copia del documento.
            text: provider === 'copilot' ? st.doc.toString() : null,
            version: this.version,
            line: ctx.line,
            character: ctx.character,
          });
          if (gen !== this.gen) return; // llegó tarde: ya hay otra petición o se editó
          this.inflight = false;
          if (res.cancelled) return;
          const prev = useAiCompletion.getState().status;
          if (res.status.state !== 'ready' || (prev && prev.state !== 'ready')) report(res.status);
          const text = usableSuggestion(res.text);
          if (text) view.dispatch({ effects: setGhost.of({ pos: sel.head, text, provider: res.provider }) });
        } catch (e) {
          if (gen !== this.gen) return;
          this.inflight = false;
          report({ state: 'error', message: toMessage(e) });
        }
      }

      destroy() {
        this.cancel();
      }
    },
  );
}

const ghostTheme = EditorView.baseTheme({
  '.cm-ghost-text': {
    position: 'relative',
    whiteSpace: 'pre',
    pointerEvents: 'none',
    fontStyle: 'italic',
    color: 'rgb(var(--cc-fg) / 0.38)',
  },
  '.cm-ghost-pill': {
    position: 'absolute',
    left: '0',
    top: '-1.55em',
    display: 'inline-flex',
    alignItems: 'center',
    gap: '6px',
    padding: '1px 3px 1px 7px',
    borderRadius: '999px',
    border: '1px solid var(--cc-border-strong)',
    background: 'rgb(var(--cc-elevated))',
    color: 'rgb(var(--cc-muted))',
    fontFamily: 'var(--cc-ui-font)',
    fontStyle: 'normal',
    fontSize: '10.5px',
    lineHeight: '15px',
    whiteSpace: 'nowrap',
    zIndex: '10',
  },
  '.cm-ghost-badge': {
    padding: '0 6px',
    borderRadius: '999px',
    background: 'rgb(var(--cc-accent) / 0.18)',
    color: 'rgb(var(--cc-accent-text))',
    fontWeight: '600',
  },
});

/** Autocompletado fantasma multilínea. Inerte mientras el proveedor esté Desactivado. */
export function ghostTextExtension(path: string): Extension {
  return [ghostField, ghostKeymap, makeTrigger(path), ghostTheme];
}
