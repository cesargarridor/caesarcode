import {
  snippet,
  type Completion,
  type CompletionContext,
  type CompletionResult,
  type CompletionSource,
} from '@codemirror/autocomplete';
import type { EditorView } from '@codemirror/view';
import { lspCompletion, lspCompletionResolve } from '../../../lib/ipc';
import type { CompletionDto, ResolvedCompletionDto, TextEditDto } from '../../../lib/types';
import { pathOfView, registry } from '../../../store/editorRegistry';
import { lspToOffset, offsetToLsp } from './diagnostics';
import { renderHover } from './hover';
import { lspSnippetToCm } from './snippet';
import { showSignatureHelp } from './signature';
import { flushChange, lspAvailable } from './sync';
import { collectLocalSymbols } from './localSymbols';

const WORD = /[\w$]+$/;
/** `.` (miembros), `@` (anotaciones), `::` y `->` (referencias a método / acceso a puntero). */
const TRIGGER = /(?:\.|@|::|->)$/;
const VALID_FOR = /^[\w$]*$/;

/** Carácter que dispara la consulta (`textDocument/completion` con `triggerKind: 2`), o `undefined`. */
export function triggerCharBefore(text: string): string | undefined {
  const m = /(?:\.|@)$/.exec(text);
  return m ? m[0] : undefined;
}

export const isCallable = (kind: string | null | undefined) => kind === 'method' || kind === 'function';

/** Documentación resuelta (Javadoc) por ítem; el panel de info la pide al seleccionar. */
const resolved = new WeakMap<object, Promise<ResolvedCompletionDto | null>>();

function resolveItem(path: string, item: CompletionDto): Promise<ResolvedCompletionDto | null> {
  if (item.raw == null) return Promise.resolve(null);
  const key = item as object;
  let p = resolved.get(key);
  if (!p) {
    p = lspCompletionResolve(path, item.raw).catch(() => null);
    resolved.set(key, p);
  }
  return p;
}

/** Posición tras la edición principal para una posición anterior (los imports van encima y no se mueven). */
export function shiftAfter(pos: number, from: number, to: number, insertedLen: number): number {
  if (pos <= from) return pos;
  if (pos >= to) return pos + insertedLen - (to - from);
  return from;
}

/** Aplica ediciones adicionales (imports automáticos) calculadas contra el documento ANTERIOR a la inserción. */
function applyAdditional(
  view: EditorView,
  before: EditorView['state']['doc'],
  edits: TextEditDto[],
  main: { from: number; to: number; len: number },
) {
  if (edits.length === 0) return;
  const max = view.state.doc.length;
  const changes = edits.map((e) => {
    const f = shiftAfter(lspToOffset(before, e.fromLine, e.fromChar), main.from, main.to, main.len);
    const t = shiftAfter(lspToOffset(before, e.toLine, e.toChar), main.from, main.to, main.len);
    return { from: Math.min(f, max), to: Math.min(Math.max(t, f), max), insert: e.newText };
  });
  view.dispatch({ changes, userEvent: 'input.complete' });
}

function toCompletion(item: CompletionDto, rank: number, path: string): Completion {
  const callable = isCallable(item.kind);
  const base: Completion = {
    label: item.label,
    type: item.kind ?? undefined,
    // Firma a la derecha: `(String, String) -> ClientsUsersModel`; sin ella, el detalle del servidor.
    detail: item.signature ?? item.detail ?? undefined,
    boost: Math.max(-90, 50 - rank),
  };
  // Panel lateral: Javadoc. Sin `documentation` en la lista, se pide con completionItem/resolve al seleccionar.
  base.info = async () => {
    const doc = item.documentation ?? (await resolveItem(path, item))?.documentation ?? null;
    const header = item.signature && item.detail ? `${item.label}${item.signature}\n${item.detail}` : null;
    const text = [header, doc].filter(Boolean).join('\n\n');
    return text.trim() ? renderHover(text) : null;
  };

  base.apply = (view: EditorView, completion: Completion, from: number, to: number) => {
    const doc = view.state.doc;
    const edit = item.textEdit;
    let start = from;
    let end = to;
    let text = item.insertText;
    if (edit) {
      start = Math.min(lspToOffset(doc, edit.fromLine, edit.fromChar), from);
      // El usuario pudo seguir escribiendo tras pedir la lista: el final nunca queda por detrás del cursor.
      end = Math.max(lspToOffset(doc, edit.toLine, edit.toChar), to);
      text = edit.newText;
    }
    // Método sin paréntesis en el texto a insertar: se añaden con el cursor dentro (salvo que ya haya uno).
    const nextIsParen = view.state.sliceDoc(end, end + 1) === '(';
    let asSnippet = item.isSnippet;
    if (callable && !text.includes('(') && !nextIsParen) {
      text = `${text}($0)`;
      asSnippet = true;
    }
    const inserted = asSnippet ? lspSnippetToCm(text) : text;
    // Longitud real insertada (sin marcas de snippet), para desplazar las ediciones adicionales.
    const len = asSnippet ? text.replace(/\$\{\d+:([^}]*)\}|\$\{?\d+\}?/g, '$1').length : inserted.length;
    if (asSnippet) {
      snippet(inserted)(view, completion, start, end);
    } else {
      view.dispatch({
        changes: { from: start, to: end, insert: inserted },
        selection: { anchor: start + inserted.length },
        userEvent: 'input.complete',
      });
    }
    const main = { from: start, to: end, len };
    // Imports automáticos: los del propio ítem o, si el servidor los difiere, los de completionItem/resolve.
    if (item.additionalEdits && item.additionalEdits.length > 0) {
      applyAdditional(view, doc, item.additionalEdits, main);
    } else if (item.raw != null) {
      void resolveItem(path, item).then((r) => {
        if (r) applyAdditional(view, doc, r.additionalEdits, main);
      });
    }
    // Signature Help justo después de aceptar un método.
    if (callable) setTimeout(() => void showSignatureHelp(view), 30);
  };
  return base;
}

function sortByServer(items: CompletionDto[]): CompletionDto[] {
  return items
    .map((it, i) => ({ it, i }))
    .sort((a, b) => {
      const ka = a.it.sortText ?? a.it.label;
      const kb = b.it.sortText ?? b.it.label;
      return ka < kb ? -1 : ka > kb ? 1 : a.i - b.i;
    })
    .map((x) => x.it);
}

/** Completion del lenguaje (palabras locales, palabras clave...) cuando el servidor no aporta nada. */
async function languageFallback(ctx: CompletionContext): Promise<CompletionResult | null> {
  for (const src of ctx.state.languageDataAt<CompletionSource>('autocomplete', ctx.pos)) {
    if (typeof src !== 'function') continue;
    const r = await src(ctx);
    if (r && r.options.length > 0) return r;
  }
  return null;
}

/** Fuente única: LSP primero; si no hay servidor o no devuelve nada, la del lenguaje. */
export const lspCompletionSource: CompletionSource = async (ctx) => {
  const word = ctx.matchBefore(WORD);
  const before = ctx.state.sliceDoc(Math.max(0, ctx.pos - 2), ctx.pos);
  if (!ctx.explicit && !word && !TRIGGER.test(before)) return null;

  const path = pathOfView(ctx.view) ?? registry.shownPath;
  // Java: campos inyectados, locales y parámetros del archivo, aunque jdtls no esté listo o no los devuelva.
  const isJava = !!path && /\.java$/i.test(path);
  const locals = (): Completion[] =>
    isJava && word && ctx.state.sliceDoc(Math.max(0, word.from - 1), word.from) !== '.'
      ? collectLocalSymbols(ctx.state.doc.toString(), word.from, word.to)
      : [];
  if (lspAvailable(path)) {
    try {
      await flushChange(path);
      if (ctx.aborted) return null;
      const { line, character } = offsetToLsp(ctx.state.doc, ctx.pos);
      // Tras `.`/`@` (sin palabra aún) se informa del carácter disparador, como hace VS Code.
      const trigger = word ? undefined : triggerCharBefore(before);
      const items = await lspCompletion(path, line, character, trigger);
      if (ctx.aborted) return null;
      if (items.length > 0) {
        const opts = sortByServer(items).map((it, i) => toCompletion(it, i, path));
        const seen = new Set(opts.map((o) => o.label));
        return {
          from: word ? word.from : ctx.pos,
          options: [...opts, ...locals().filter((o) => !seen.has(o.label))],
          // jdtls devuelve listas incompletas (clases, tipos): en Java se vuelve a consultar al escribir en lugar
          // de filtrar en el cliente. Con otros servidores el filtrado local basta.
          ...(isJava ? {} : { validFor: VALID_FOR }),
        };
      }
    } catch {
      /* un fallo del servidor nunca debe romper el editor: se usa la del lenguaje */
    }
  }
  const own = locals();
  if (own.length > 0) return { from: word!.from, options: own, validFor: VALID_FOR };
  return languageFallback(ctx);
};
