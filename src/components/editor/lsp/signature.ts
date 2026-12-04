// Signature Help (textDocument/signatureHelp): tooltip con la firma del método y el parámetro activo en negrita.
// Se abre al escribir «(» o «,», y tras aceptar un método del autocompletado; se cierra con «)» o Esc.
import { StateEffect, StateField, type Extension, type Transaction } from '@codemirror/state';
import { EditorView, keymap, showTooltip, type Tooltip } from '@codemirror/view';
import { lspSignatureHelp } from '../../../lib/ipc';
import type { SignatureDto } from '../../../lib/types';
import { pathOfView, registry } from '../../../store/editorRegistry';
import { offsetToLsp } from './diagnostics';
import { flushChange, lspAvailable } from './sync';

interface SigState {
  pos: number;
  sig: SignatureDto;
}

const setSignature = StateEffect.define<SigState | null>();

/** Trozos de la etiqueta: [texto, esParámetroActivo]. Los parámetros se buscan en orden dentro de la etiqueta. */
export function signatureParts(sig: SignatureDto): Array<[string, boolean]> {
  const { label, parameters, activeParameter } = sig;
  const active = activeParameter ?? -1;
  const parts: Array<[string, boolean]> = [];
  let cursor = 0;
  parameters.forEach((p, i) => {
    if (!p) return;
    const at = label.indexOf(p, cursor);
    if (at < 0) return;
    if (at > cursor) parts.push([label.slice(cursor, at), false]);
    parts.push([p, i === active]);
    cursor = at + p.length;
  });
  if (cursor < label.length) parts.push([label.slice(cursor), false]);
  return parts.length ? parts : [[label, false]];
}

function renderSignature(sig: SignatureDto): HTMLElement {
  const dom = document.createElement('div');
  dom.className = 'cm-lsp-signature';
  const head = document.createElement('div');
  for (const [text, on] of signatureParts(sig)) {
    const span = document.createElement('span');
    span.textContent = text;
    if (on) span.className = 'cm-lsp-signature-active';
    head.appendChild(span);
  }
  dom.appendChild(head);
  if (sig.documentation?.trim()) {
    const doc = document.createElement('div');
    doc.className = 'cm-lsp-signature-doc';
    doc.textContent = sig.documentation.trim();
    dom.appendChild(doc);
  }
  return dom;
}

const signatureField = StateField.define<SigState | null>({
  create: () => null,
  update(value, tr) {
    for (const e of tr.effects) if (e.is(setSignature)) return e.value;
    if (value && tr.docChanged) return { ...value, pos: tr.changes.mapPos(value.pos) };
    return value;
  },
  provide: (f) =>
    showTooltip.compute([f], (state): Tooltip | null => {
      const v = state.field(f);
      if (!v) return null;
      return { pos: v.pos, above: true, strictSide: true, create: () => ({ dom: renderSignature(v.sig) }) };
    }),
});

let seq = 0;

/** Pide la firma en el cursor y la muestra; si no hay ninguna (fuera de una llamada) la oculta. */
export async function showSignatureHelp(view: EditorView): Promise<void> {
  const path = pathOfView(view) ?? registry.shownPath;
  const mine = ++seq;
  if (!lspAvailable(path)) return;
  try {
    await flushChange(path);
    const head = view.state.selection.main.head;
    const { line, character } = offsetToLsp(view.state.doc, head);
    const sig = await lspSignatureHelp(path, line, character);
    if (mine !== seq) return; // llegó otra petición más reciente
    view.dispatch({ effects: setSignature.of(sig ? { pos: view.state.selection.main.head, sig } : null) });
  } catch {
    /* el servidor puede no soportarlo: no se muestra nada */
  }
}

export function hideSignatureHelp(view: EditorView): boolean {
  if (!view.state.field(signatureField, false)) return false;
  seq++;
  view.dispatch({ effects: setSignature.of(null) });
  return true;
}

/** Texto insertado por la transacción. */
function insertedChars(tr: Transaction): string {
  let s = '';
  tr.changes.iterChanges((_fa, _ta, _fb, _tb, ins) => {
    s += ins.toString();
  });
  return s;
}

export function signatureHelpExtension(): Extension {
  let timer: ReturnType<typeof setTimeout> | undefined;
  return [
    signatureField,
    keymap.of([{ key: 'Escape', run: hideSignatureHelp }]),
    EditorView.updateListener.of((u) => {
      const active = !!u.state.field(signatureField, false);
      let trigger = false;
      let close = false;
      if (u.docChanged) {
        for (const tr of u.transactions) {
          if (!tr.isUserEvent('input.type') && !tr.isUserEvent('input.complete')) continue;
          const ins = insertedChars(tr);
          if (ins.endsWith('(') || ins.endsWith(',')) trigger = true;
          if (ins === ')') close = true;
        }
      }
      if (close) {
        // No se puede despachar dentro de un update de CodeMirror.
        setTimeout(() => hideSignatureHelp(u.view), 0);
        return;
      }
      if (trigger || (active && (u.docChanged || u.selectionSet))) {
        clearTimeout(timer);
        timer = setTimeout(() => void showSignatureHelp(u.view), 60);
      }
    }),
  ];
}
