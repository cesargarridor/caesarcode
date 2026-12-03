import { useEffect, useRef, useState } from 'react';
import {
  ArrowDownToDot, ArrowUpFromDot, Bug, CircleDot, CornerDownRight, EyeOff, ListTree, MousePointerClick, Pause, Play,
  Plus, RotateCw, Square, StepForward, Undo, X, Eraser,
} from 'lucide-react';
import { IconButton } from '../ui/IconButton';
import { VariablesTree } from './VariablesTree';
import { isDebugging, useDebug } from '../../store/debug';
import { useUi } from '../../store/ui';
import { useWorkspace } from '../../store/workspace';
import { basename } from '../../lib/paths';

const SEP = <span className="mx-1 h-4 w-px bg-border" />;

function Toolbar() {
  const s = useDebug();
  const paused = !!s.paused;
  const live = isDebugging(s);
  const caps = s.caps;
  const mute = s.muteAll;
  const nBps = s.bps.length;
  return (
    <div className="flex items-center gap-0.5" role="toolbar" aria-label="Depurador">
      <IconButton label="Rerun  (Ctrl+F5)" disabled={!s.lastStart} onClick={() => void s.rerun()}>
        <RotateCw size={14} className="text-run-text" />
      </IconButton>
      <IconButton label="Resume  (F9)" disabled={!paused} onClick={() => void s.control('continue')}>
        <Play size={14} className={paused ? 'text-run-text' : ''} fill="currentColor" />
      </IconButton>
      <IconButton label="Pause" disabled={!live || paused} onClick={() => void s.control('pause')}>
        <Pause size={14} />
      </IconButton>
      <IconButton label="Stop  (Ctrl+F2)" disabled={!live} onClick={() => void s.stop()}>
        <Square size={13} className={live ? 'text-stop-text' : ''} fill="currentColor" />
      </IconButton>
      {SEP}
      <IconButton label="Step Over  (F8)" disabled={!paused} onClick={() => void s.control('next')}>
        <StepForward size={14} />
      </IconButton>
      <IconButton label="Step Into  (F7)" disabled={!paused} onClick={() => void s.control('stepIn')}>
        <ArrowDownToDot size={14} />
      </IconButton>
      <IconButton label="Force Step Into  (Alt+Shift+F7)" disabled={!paused} onClick={() => void s.control('forceStepIn')}>
        <CornerDownRight size={14} />
      </IconButton>
      <IconButton label="Step Out  (Shift+F8)" disabled={!paused} onClick={() => void s.control('stepOut')}>
        <ArrowUpFromDot size={14} />
      </IconButton>
      <IconButton label="Run to Cursor  (Alt+F9)" disabled={!paused} onClick={() => void s.runToCursor()}>
        <MousePointerClick size={14} />
      </IconButton>
      <IconButton
        label={caps?.supportsRestartFrame ? 'Drop Frame' : 'Drop Frame (el adaptador no lo soporta)'}
        disabled={!paused || !caps?.supportsRestartFrame}
        onClick={() => void s.control('restartFrame')}
      >
        <Undo size={14} />
      </IconButton>
      {SEP}
      <IconButton label="Evaluate Expression  (Alt+F8)" disabled={!live} onClick={() => useUi.getState().openModal('debugEvaluate')}>
        <CircleDot size={14} />
      </IconButton>
      <IconButton label={`Breakpoints (${nBps})  (Ctrl+Shift+F8)`} onClick={() => useUi.getState().openModal('debugBreakpoints')}>
        <ListTree size={14} />
      </IconButton>
      <IconButton label="Silenciar breakpoints" active={mute} onClick={() => s.toggleMute()}>
        <EyeOff size={14} />
      </IconButton>
    </div>
  );
}

function Frames() {
  const frames = useDebug((s) => s.frames);
  const frameId = useDebug((s) => s.frameId);
  const threads = useDebug((s) => s.threads);
  const threadId = useDebug((s) => s.threadId);
  const paused = useDebug((s) => s.paused);
  return (
    <div className="flex h-full min-w-0 flex-col">
      <div className="flex h-7 shrink-0 items-center gap-2 px-2 text-[11px] uppercase tracking-wider text-muted">
        Frames
        {threads.length > 1 && (
          <select
            aria-label="Hilo"
            value={threadId ?? ''}
            onChange={(e) => void useDebug.getState().selectThread(Number(e.target.value))}
            className="ml-auto max-w-[140px] rounded border border-border bg-canvas px-1 py-0.5 text-[11px] normal-case text-fg outline-none"
          >
            {threads.map((t) => (
              <option key={t.id} value={t.id}>{t.name}</option>
            ))}
          </select>
        )}
      </div>
      <div role="listbox" aria-label="Call stack" className="min-h-0 flex-1 overflow-auto">
        {!paused && <div className="px-3 py-2 text-ui text-muted">Programa en ejecución…</div>}
        {frames.map((f) => (
          <div
            key={f.id}
            role="option"
            aria-selected={f.id === frameId}
            data-testid="frame-row"
            onClick={() => void useDebug.getState().selectFrame(f.id)}
            className={`flex h-[24px] cursor-pointer items-center gap-2 px-2 text-[12px] ${f.id === frameId ? 'bg-accent/15 text-fg' : 'text-fg/85 hover:bg-hover'} ${f.presentationHint === 'subtle' ? 'opacity-60' : ''}`}
          >
            <span className="min-w-0 flex-1 truncate font-mono">{f.name}</span>
            {f.source && (
              <span className="shrink-0 text-[11px] text-muted" title={f.source.path}>
                {f.source.name ?? basename(f.source.path ?? '')}:{f.line}
              </span>
            )}
          </div>
        ))}
      </div>
    </div>
  );
}

function Watches() {
  const watches = useDebug((s) => s.watches);
  const values = useDebug((s) => s.watchValues);
  const [text, setText] = useState('');
  const submit = () => {
    useDebug.getState().addWatch(text);
    setText('');
  };
  return (
    <div className="flex h-full min-w-0 flex-col">
      <div className="flex h-7 shrink-0 items-center gap-1 px-2 text-[11px] uppercase tracking-wider text-muted">Watches</div>
      <div className="min-h-0 flex-1 overflow-auto">
        {watches.map((w) => {
          const v = values[w];
          return (
            <div key={w} data-testid="watch-row" className="group flex h-[22px] items-center gap-1 px-2 font-mono text-[12px] hover:bg-hover">
              <span className="shrink-0 text-[#82aaff]">{w}</span>
              <span className="text-muted">=</span>
              <span className={`min-w-0 flex-1 truncate ${v?.error ? 'text-stop-text' : 'text-fg'}`} title={v?.error ?? v?.result}>
                {v ? (v.error ?? v.result) : '…'}
              </span>
              <button type="button" aria-label={`Quitar ${w}`} onClick={() => useDebug.getState().removeWatch(w)} className="hidden text-muted hover:text-fg group-hover:inline">
                <X size={12} />
              </button>
            </div>
          );
        })}
      </div>
      <div className="flex shrink-0 items-center gap-1 border-t border-border px-2 py-1">
        <Plus size={12} className="text-muted" />
        <input
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            e.stopPropagation();
            if (e.key === 'Enter') submit();
          }}
          placeholder="Añadir watch (Enter)"
          aria-label="Añadir watch"
          className="min-w-0 flex-1 bg-transparent font-mono text-[12px] text-fg outline-none placeholder:text-muted"
        />
      </div>
    </div>
  );
}

function ConsoleView() {
  const lines = useDebug((s) => s.console);
  const live = useDebug((s) => s.rootSession != null);
  const [text, setText] = useState('');
  const [hist, setHist] = useState<string[]>([]);
  const [hi, setHi] = useState(-1);
  const end = useRef<HTMLDivElement>(null);
  useEffect(() => end.current?.scrollIntoView({ block: 'end' }), [lines.length]);
  const color = { out: 'text-fg', err: 'text-stop-text', in: 'text-accent-text', result: 'text-[#c3e88d]', sys: 'text-muted' } as const;
  const prefix = { out: '', err: '', in: '› ', result: '← ', sys: '' } as const;
  return (
    <div className="flex h-full flex-col">
      <div className="min-h-0 flex-1 overflow-auto px-3 py-1 font-mono text-[12px]" data-testid="debug-console">
        {lines.length === 0 && <div className="py-2 text-ui text-muted">La salida del programa y el REPL aparecen aquí.</div>}
        {lines.map((l) => (
          <div key={l.id} className={`whitespace-pre-wrap break-words ${color[l.kind]}`}>{prefix[l.kind]}{l.text}</div>
        ))}
        <div ref={end} />
      </div>
      <div className="flex shrink-0 items-center gap-1 border-t border-border px-3 py-1">
        <span className="text-muted">›</span>
        <input
          value={text}
          disabled={!live}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            e.stopPropagation();
            if (e.key === 'Enter' && text.trim()) {
              void useDebug.getState().consoleInput(text);
              setHist((h) => [text, ...h]);
              setHi(-1);
              setText('');
            } else if (e.key === 'ArrowUp' && hist.length) {
              const n = Math.min(hi + 1, hist.length - 1);
              setHi(n);
              setText(hist[n]);
            } else if (e.key === 'ArrowDown') {
              const n = hi - 1;
              setHi(n);
              setText(n >= 0 ? hist[n] : '');
            }
          }}
          placeholder={live ? 'Evaluar expresión en el frame actual…' : 'Inicia una sesión para evaluar expresiones'}
          aria-label="Consola de depuración"
          className="min-w-0 flex-1 bg-transparent font-mono text-[12px] text-fg outline-none placeholder:text-muted disabled:opacity-50"
        />
        <IconButton label="Limpiar consola" onClick={() => useDebug.getState().clearConsole()}>
          <Eraser size={13} />
        </IconButton>
      </div>
    </div>
  );
}

function Empty() {
  const adapters = useDebug((s) => s.adapters);
  const trusted = useWorkspace((s) => s.trusted);
  const setTrusted = useWorkspace((s) => s.setTrusted);
  if (!trusted) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-2 text-ui text-muted">
        <Bug size={22} />
        Depurar está desactivado en modo restringido.
        <button type="button" onClick={() => void setTrusted(true)} className="rounded-md bg-accent/15 px-3 py-1 text-accent-text hover:bg-accent/25">
          Confiar en este workspace
        </button>
      </div>
    );
  }
  return (
    <div className="flex h-full flex-col items-center justify-center gap-3 px-6 text-center text-ui text-muted">
      <Bug size={24} />
      <div>
        Pulsa <b className="text-fg">Debug</b> (Shift+F9) junto a Run, o el bicho de un servicio, para depurar. Coloca breakpoints
        haciendo clic en el margen del editor.
      </div>
      <div className="flex flex-wrap justify-center gap-2">
        {adapters.map((a) => (
          <span key={a.id} title={a.detail ?? a.install} className={`rounded-full px-2 py-0.5 text-[11px] ${a.available ? 'bg-run/15 text-run-text' : 'bg-elevated-hover text-muted'}`}>
            {a.name}: {a.available ? 'listo' : 'sin instalar'}
          </span>
        ))}
      </div>
      {adapters.some((a) => !a.available) && (
        <button type="button" onClick={() => useUi.getState().openModal('debugSetup')} className="text-accent-text hover:underline">
          Cómo instalar los adaptadores que faltan
        </button>
      )}
    </div>
  );
}

export function DebugPanel() {
  const live = useDebug((s) => isDebugging(s));
  const hasConsole = useDebug((s) => s.console.length > 0);
  const paused = useDebug((s) => s.paused);
  const label = useDebug((s) => s.label);
  const [tab, setTab] = useState<'debugger' | 'console'>('debugger');
  useEffect(() => {
    if (!live && !hasConsole) setTab('debugger');
  }, [live, hasConsole]);
  if (!live && !hasConsole) return <Empty />;
  return (
    <div className="flex h-full flex-col">
      <div className="flex h-9 shrink-0 items-center gap-2 px-2">
        {(['debugger', 'console'] as const).map((t) => (
          <button
            key={t}
            type="button"
            role="tab"
            aria-selected={tab === t}
            onClick={() => setTab(t)}
            className={`h-6 rounded-md px-2.5 text-xs outline-none hover:bg-hover ${tab === t ? 'bg-hover-strong text-fg-strong' : 'text-muted'}`}
          >
            {t === 'debugger' ? 'Debugger' : 'Console'}
          </button>
        ))}
        <span className="mx-1 h-4 w-px bg-border" />
        <Toolbar />
        <span className="ml-auto min-w-0 truncate text-[11px] text-muted" data-testid="debug-status">
          {paused ? paused.text : live ? `${label || 'Sesión'} · en ejecución` : 'Terminado'}
        </span>
      </div>
      <div className="min-h-0 flex-1 border-t border-border">
        {tab === 'console' ? (
          <ConsoleView />
        ) : (
          <div className="grid h-full" style={{ gridTemplateColumns: 'minmax(180px,28%) minmax(0,1fr) minmax(180px,30%)' }}>
            <div className="min-h-0 border-r border-border"><Frames /></div>
            <div className="min-h-0 overflow-auto border-r border-border">
              <div className="flex h-7 items-center px-2 text-[11px] uppercase tracking-wider text-muted">Variables</div>
              <VariablesTree />
            </div>
            <div className="min-h-0"><Watches /></div>
          </div>
        )}
      </div>
    </div>
  );
}
