import { useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { buildCommands, type Command } from '../../lib/commands';
import { fuzzyFilter } from '../../lib/fuzzy';
import { useUi } from '../../store/ui';

function Highlighted({ text, indices }: { text: string; indices: Set<number> }) {
  return (
    <>
      {Array.from(text).map((c, i) =>
        indices.has(i) ? (
          <span key={i} className="text-accent">{c}</span>
        ) : (
          <span key={i}>{c}</span>
        ),
      )}
    </>
  );
}

/** Paleta de comandos (Cmd/Ctrl+Shift+P): estilo QuickOpen, comandos declarados en `lib/commands.ts`. */
export function CommandPalette() {
  const visible = useUi((s) => !!s.modals.commandPalette);
  const close = useUi((s) => s.closeModal);
  const [query, setQuery] = useState('');
  const [sel, setSel] = useState(0);
  const [cmds, setCmds] = useState<{ cmd: Command; title: string }[]>([]);
  const listRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!visible) return;
    setQuery('');
    setSel(0);
    // Los títulos pueden depender del estado (p. ej. mostrar/ocultar secretos): se resuelven al abrir.
    setCmds(buildCommands().filter((c) => c.when?.() !== false).map((cmd) => ({ cmd, title: cmd.title })));
    requestAnimationFrame(() => inputRef.current?.focus());
  }, [visible]);

  const results = useMemo(() => fuzzyFilter(query, cmds, (c) => c.title), [query, cmds]);

  useEffect(() => setSel(0), [query]);
  useEffect(() => {
    listRef.current?.querySelector('[data-selected="true"]')?.scrollIntoView({ block: 'nearest' });
  }, [sel, results]);

  if (!visible) return null;

  const pick = (i: number) => {
    const r = results[i];
    if (!r) return;
    close('commandPalette');
    void Promise.resolve(r.item.cmd.run());
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      close('commandPalette');
    } else if (e.key === 'ArrowDown') {
      e.preventDefault();
      setSel((s) => (results.length ? (s + 1) % results.length : 0));
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      setSel((s) => (results.length ? (s - 1 + results.length) % results.length : 0));
    } else if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
      e.preventDefault();
      pick(sel);
    }
  };

  return createPortal(
    <div
      className="fixed inset-0 z-[90] flex items-start justify-center bg-black/50 pt-[12vh] backdrop-blur-sm"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) close('commandPalette');
      }}
    >
      <div
        role="dialog"
        aria-label="Paleta de comandos"
        onKeyDown={onKeyDown}
        className="w-[600px] max-w-[92vw] overflow-hidden rounded-xl border border-border-strong bg-elevated shadow-2xl"
      >
        <input
          ref={inputRef}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="Escribe un comando…"
          spellCheck={false}
          autoComplete="off"
          className="h-10 w-full border-b border-border bg-transparent px-3 font-mono text-[13px] text-fg outline-none placeholder:text-muted"
        />
        <div ref={listRef} role="listbox" className="max-h-[50vh] overflow-auto py-1">
          {results.map((r, i) => (
            <div
              key={r.item.cmd.id}
              role="option"
              aria-selected={i === sel}
              data-selected={i === sel}
              onMouseMove={() => setSel(i)}
              onClick={() => pick(i)}
              className={`mx-1.5 flex h-7 cursor-pointer items-center gap-2 rounded-md px-2 ${i === sel ? 'bg-accent/12' : ''}`}
            >
              <span className="min-w-0 flex-1 truncate font-mono text-[12px] text-fg">
                <Highlighted text={r.item.title} indices={new Set(r.match.indices)} />
              </span>
              <span className="shrink-0 rounded bg-hover px-1.5 font-mono text-[10px] text-muted">{r.item.cmd.category}</span>
            </div>
          ))}
          {results.length === 0 && <div className="px-3 py-2 text-ui text-muted">Sin coincidencias.</div>}
        </div>
      </div>
    </div>,
    document.body,
  );
}
