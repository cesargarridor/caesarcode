import { RangeSetBuilder, StateEffect, type Extension } from '@codemirror/state';
import { Decoration, EditorView, ViewPlugin, type DecorationSet, type ViewUpdate } from '@codemirror/view';
import { secretExt, secretRanges } from '../../lib/secretRanges';
import { mergeRanges, patternSecretRanges } from '../../lib/secretPatterns';
import { usePrivacy } from '../../store/privacy';

const refresh = StateEffect.define<null>();
const mark = Decoration.mark({ class: 'cm-secret' });

const theme = EditorView.baseTheme({
  '.cm-secret': { filter: 'blur(5px)', transition: 'filter 120ms ease' },
  '.cm-secret:hover': { filter: 'none' },
});

/** Difumina los valores secretos de .env/.yml/.yaml/.properties mientras `usePrivacy.hideSecrets` esté activo. */
export function hideSecretsExtension(path: string): Extension {
  const ext = secretExt(path);

  const plugin = ViewPlugin.fromClass(
    class {
      decorations: DecorationSet;
      unsub: () => void;
      constructor(view: EditorView) {
        this.decorations = this.build(view);
        this.unsub = usePrivacy.subscribe((s, prev) => {
          if (s.hideSecrets !== prev.hideSecrets) queueMicrotask(() => view.dom.isConnected && view.dispatch({ effects: refresh.of(null) }));
        });
      }
      build(view: EditorView): DecorationSet {
        if (!usePrivacy.getState().hideSecrets) return Decoration.none;
        const b = new RangeSetBuilder<Decoration>();
        const text = view.state.doc.toString();
        const all = [...(ext ? secretRanges(text, ext) : []), ...patternSecretRanges(text)];
        for (const r of mergeRanges(all)) b.add(r.from, r.to, mark);
        return b.finish();
      }
      update(u: ViewUpdate) {
        if (u.docChanged || u.transactions.some((t) => t.effects.some((e) => e.is(refresh)))) this.decorations = this.build(u.view);
      }
      destroy() { this.unsub(); }
    },
    { decorations: (v) => v.decorations },
  );
  return [plugin, theme];
}
