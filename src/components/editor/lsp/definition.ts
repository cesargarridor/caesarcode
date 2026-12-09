import { RangeSetBuilder, type Extension } from '@codemirror/state';
import { Decoration, EditorView, ViewPlugin, type DecorationSet, type ViewUpdate } from '@codemirror/view';
import { decompileClass, decompileStatus, fsReadFile, lspDefinition } from '../../../lib/ipc';
import { isMod } from '../../../lib/keys';
import { findEnvDefinition, looksLikeEnvKey } from '../../../lib/envLookup';
import { toMessage } from '../../../lib/errors';
import { registry } from '../../../store/editorRegistry';
import { useEditor } from '../../../store/editor';
import { useUi } from '../../../store/ui';
import { offsetToLsp } from './diagnostics';
import { flushChange, lspAvailable } from './sync';

/**
 * Línea (1-based) donde CFR declara `symbol`. La línea de jdtls no sirve: CFR reformatea el código.
 * Prefiere declaraciones (`class X`, `tipo X(`, `tipo X;`) y cae a la primera aparición.
 */
export function findSymbolLine(text: string, symbol: string): number {
  if (!symbol) return 1;
  const sym = symbol.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const decl = new RegExp(
    `\\b(?:class|interface|enum|record)\\s+${sym}\\b|^\\s*(?:[\\w<>\\[\\],.?@ ]+\\s)?${sym}\\s*[(;=]`,
  );
  const word = new RegExp(`\\b${sym}\\b`);
  const skip = /^\s*(?:\/\/|\/?\*|import\s|package\s)/;
  const notDecl = /^\s*(?:return|throw|new|else)\b/;
  const lines = text.split('\n');
  let first = 0;
  for (let i = 0; i < lines.length; i++) {
    const l = lines[i];
    if (skip.test(l)) continue;
    if (decl.test(l) && !notDecl.test(l)) return i + 1;
    if (!first && word.test(l)) first = i + 1;
  }
  return first || 1;
}

/** Abre la clase de un jar (`jdt://`) decompilada con CFR, en solo lectura. */
async function openDecompiled(uri: string, symbol: string): Promise<void> {
  const ui = useUi.getState();
  const st = await decompileStatus();
  if (!st.cfrInstalled) {
    ui.pushToast('Descompilar requiere CFR (~2 MB). Ve a la paleta: "Descargar decompilador"', 'info');
    return;
  }
  if (!st.javaFound) {
    ui.pushToast('Descompilar requiere Java en el PATH o en JAVA_HOME', 'info');
    return;
  }
  const dec = await decompileClass(uri);
  let line = 1;
  try {
    line = findSymbolLine((await fsReadFile(dec.path)).text, symbol);
  } catch {
    /* sin texto: se abre al principio */
  }
  await useEditor.getState().openFileAt(dec.path, line, 0, { readOnly: true, badge: 'decompiled' });
}

/** Va a la definición del símbolo en `pos`. `false` si no hay servidor o no encontró nada. */
export async function goToDefinitionAt(view: EditorView, pos: number): Promise<boolean> {
  const path = registry.shownPath;
  if (!lspAvailable(path)) return false;
  try {
    await flushChange(path);
    const { line, character } = offsetToLsp(view.state.doc, pos);
    const locs = await lspDefinition(path, line, character);
    const loc = locs[0];
    if (!loc) return false;
    if (loc.uri?.startsWith('jdt://')) {
      const range = view.state.wordAt(pos);
      await openDecompiled(loc.uri, range ? view.state.sliceDoc(range.from, range.to) : '');
      return true;
    }
    if (!loc.path) return false;
    await useEditor.getState().openFileAt(loc.path, loc.line + 1, loc.character);
    return true;
  } catch (e) {
    useUi.getState().pushToast(toMessage(e));
    return false;
  }
}

/** Abre el `.env` donde se define `key`, en la línea de su valor. `false` si ningún `.env` cercano la define. */
async function goToEnvValue(file: string, key: string): Promise<boolean> {
  try {
    const hit = await findEnvDefinition(file, key);
    if (!hit) return false;
    await useEditor.getState().openFileAt(hit.path, hit.line, hit.column);
    return true;
  } catch (e) {
    useUi.getState().pushToast(toMessage(e));
    return false;
  }
}

/** Comando F12. */
export function goToDefinition(view: EditorView): boolean {
  void goToDefinitionAt(view, view.state.selection.main.head);
  return true;
}

const linkMark = Decoration.mark({ class: 'cm-lsp-link' });

/** Subraya la palabra bajo el ratón mientras Mod está pulsado. */
const linkPlugin = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet = Decoration.none;
    private x = 0;
    private y = 0;
    mod = false;

    set(view: EditorView, mod: boolean, x = this.x, y = this.y) {
      this.x = x;
      this.y = y;
      this.mod = mod;
      let next: DecorationSet = Decoration.none;
      if (mod) {
        const pos = view.posAtCoords({ x, y });
        const range = pos == null ? null : view.state.wordAt(pos);
        const envLike = !!range && looksLikeEnvKey(view.state.sliceDoc(range.from, range.to));
        if (range && (envLike || lspAvailable(registry.shownPath))) {
          const b = new RangeSetBuilder<Decoration>();
          b.add(range.from, range.to, linkMark);
          next = b.finish();
        }
      }
      this.decorations = next;
      view.update([]); // redibuja las decoraciones
    }

    update(_u: ViewUpdate) {
      /* las decoraciones solo cambian con el ratón / teclado */
    }
  },
  { decorations: (v) => v.decorations },
);

export function definitionExtension(): Extension {
  return [
    // Alt+clic añade cursores; Mod+clic queda libre para ir a la definición.
    EditorView.clickAddsSelectionRange.of((e) => e.altKey),
    linkPlugin,
    EditorView.domEventHandlers({
      mousedown(e, view) {
        if (e.button !== 0 || !isMod(e)) return false;
        const pos = view.posAtCoords({ x: e.clientX, y: e.clientY });
        if (pos == null) return false;
        const word = view.state.wordAt(pos);
        const text = word ? view.state.sliceDoc(word.from, word.to) : '';
        const path = registry.shownPath;
        const envLike = looksLikeEnvKey(text);
        if (!envLike && !lspAvailable(path)) return false;
        e.preventDefault();
        void (async () => {
          // Variable de entorno (os.getenv("X"), process.env.X…): primero su valor en el .env más cercano.
          if (envLike && path && (await goToEnvValue(path, text))) return;
          if (lspAvailable(path)) await goToDefinitionAt(view, pos);
        })();
        return true;
      },
      mousemove(e, view) {
        const p = view.plugin(linkPlugin);
        if (p && (isMod(e) || p.mod)) p.set(view, isMod(e), e.clientX, e.clientY);
        return false;
      },
      keydown(e, view) {
        const p = view.plugin(linkPlugin);
        if (p && isMod(e)) p.set(view, true);
        return false;
      },
      keyup(e, view) {
        const p = view.plugin(linkPlugin);
        if (p && p.mod && !isMod(e)) p.set(view, false);
        return false;
      },
      blur(_e, view) {
        const p = view.plugin(linkPlugin);
        if (p && p.mod) p.set(view, false);
        return false;
      },
    }),
  ];
}
