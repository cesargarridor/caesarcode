import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import { ArrowDownToLine, Braces, Trash2 } from 'lucide-react';
import { JsonLine } from './JsonLine';
import { PortBanner } from './PortBanner';
import { detectPortInUse, parseJsonLine, parseStackFrame, pickBySuffix, type StackFrame } from '../../lib/logParse';
import { quickOpen } from '../../lib/ipc';
import { useEditor } from '../../store/editor';
import { useUi } from '../../store/ui';
import { Select } from '../ui/Select';
import { IconButton } from '../ui/IconButton';
import { BuildMenu } from '../maven/BuildMenu';
import { TextInput } from '../ui/TextInput';
import { getLines, useLogsTick } from '../../store/logs';
import { useServices } from '../../store/services';
import { useWorkspace } from '../../store/workspace';
import { relativeDir } from '../../lib/maven';
import { palette } from '../../lib/palette';
import type { LogLevel, LogLine } from '../../lib/types';

type LevelFilter = 'all' | 'error' | 'warn' | 'info';

const LEVEL_OPTIONS: { value: LevelFilter; label: string }[] = [
  { value: 'info', label: 'INFO+' },
  { value: 'warn', label: 'WARN+' },
  { value: 'error', label: 'ERROR' },
];
const RANK: Record<LogLevel, number> = { info: 0, warn: 1, error: 2 };
const LEVEL_MIN: Record<LevelFilter, number> = { all: 0, info: 0, warn: 1, error: 2 };

const LEVEL_COLOR: Record<LogLevel, string> = {
  error: 'text-stop-text',
  warn: 'text-accent',
  info: 'text-fg',
};

const PALETTE = palette.serviceColors;
function colorFor(id: string): string {
  let h = 0;
  for (let i = 0; i < id.length; i++) h = (h * 31 + id.charCodeAt(i)) >>> 0;
  return PALETTE[h % PALETTE.length];
}

function hhmmss(ts: number): string {
  const d = new Date(ts);
  const p = (n: number) => String(n).padStart(2, '0');
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}

/** Abre el archivo de un frame de stacktrace: busca por nombre y filtra por sufijo de ruta. */
async function openFrame(f: StackFrame) {
  try {
    const items = await quickOpen(f.file, 50);
    const path = pickBySuffix(items.map((i) => i.path), f.pathSuffix);
    if (!path) {
      useUi.getState().pushToast(`No se encontró ${f.pathSuffix} en el workspace`, 'info');
      return;
    }
    await useEditor.getState().openFileAt(path, f.line, 0);
  } catch {
    useUi.getState().pushToast(`No se pudo abrir ${f.file}`);
  }
}

const LINE_H = 18;

interface Props {
  /** Servicio a mostrar o `'all'` (con selector de servicio propio). */
  serviceId: string;
}

/** Visor de logs virtualizado con filtro de texto, nivel, follow y Clear. */
export function LogViewer({ serviceId }: Props) {
  const configs = useServices((s) => s.configs);
  const statuses = useServices((s) => s.statuses);
  const clearLogs = useServices((s) => s.clearLogs);
  const tick = useLogsTick((s) => s.tick);

  const [picked, setPicked] = useState<string>('all');
  const [text, setText] = useState('');
  const [query, setQuery] = useState('');
  const [level, setLevel] = useState<LevelFilter>('info');
  const [follow, setFollow] = useState(true);
  const scrollRef = useRef<HTMLDivElement>(null);

  const isAll = serviceId === 'all';
  const source = isAll ? picked : serviceId;
  // Servicio persistido seleccionado: su carpeta es la del build (Maven/Gradle).
  const wsRoot = useWorkspace((s) => s.root);
  const svc = configs.find((c) => c.id === source);
  const buildTarget = svc ? { root: svc.root ?? wsRoot ?? '', dir: relativeDir(svc.root ?? wsRoot ?? '', svc.cwd) } : null;
  const names = useMemo(() => {
    const m = new Map(configs.map((c) => [c.id, c.name]));
    // Servicios efímeros de Run (no están en configs): el nombre viene en el estado.
    for (const st of Object.values(statuses)) if (st.ephemeral && st.name && !m.has(st.id)) m.set(st.id, st.name);
    return m;
  }, [configs, statuses]);

  // Si el servicio elegido desaparece de la config, vuelve a "all".
  useEffect(() => {
    if (picked !== 'all' && !names.has(picked)) setPicked('all');
  }, [picked, names]);

  useEffect(() => {
    const t = setTimeout(() => setQuery(text.trim().toLowerCase()), 150);
    return () => clearTimeout(t);
  }, [text]);

  const lines: LogLine[] = useMemo(() => {
    void tick; // los buffers son mutables: el tick invalida
    const src = getLines(source);
    const min = LEVEL_MIN[level];
    if (!query && min === 0) return src;
    return src.filter((l) => RANK[l.level] >= min && (!query || l.text.toLowerCase().includes(query)));
  }, [tick, source, query, level]);

  // JSON expandible: `expanded` guarda los seq abiertos; `pretty` cachea el JSON indentado por seq.
  const [expanded, setExpanded] = useState<Set<number>>(new Set());
  const prettyCache = useRef(new Map<number, string | null>());
  const prettyOf = (l: LogLine): string | null => {
    const c = prettyCache.current;
    if (c.has(l.seq)) return c.get(l.seq) ?? null;
    const v = parseJsonLine(l.text);
    if (c.size > 5000) c.clear();
    c.set(l.seq, v);
    return v;
  };
  const toggleJson = (seq: number) =>
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(seq)) next.delete(seq);
      else next.add(seq);
      return next;
    });

  const virt = useVirtualizer({
    count: lines.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: (i) => {
      const l = lines[i];
      if (!l || !expanded.has(l.seq)) return LINE_H;
      const p = prettyOf(l);
      return p ? (p.split('\n').length) * LINE_H : LINE_H;
    },
    overscan: 20,
  });
  // Al expandir/contraer hay que recalcular las alturas ya medidas.
  useEffect(() => {
    virt.measure();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [expanded]);

  // Banner «puerto en uso»: última coincidencia reciente de un servicio ya parado o en error.
  const [dismissedBanner, setDismissedBanner] = useState<number | null>(null);
  const portHit = useMemo(() => {
    void tick;
    const src = getLines(source);
    for (let i = src.length - 1, n = 0; i >= 0 && n < 300; i--, n++) {
      const p = detectPortInUse(src[i].text);
      if (p !== null) return { port: p, seq: src[i].seq, serviceId: src[i].serviceId };
    }
    return null;
  }, [tick, source]);
  const portState = portHit ? statuses[portHit.serviceId]?.state : undefined;
  const showPortBanner = !!portHit && (portState === 'error' || portState === 'stopped') && dismissedBanner !== portHit.seq;

  // Follow: pegado al final mientras el usuario no suba.
  useLayoutEffect(() => {
    if (!follow) return;
    const el = scrollRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [lines.length, tick, follow, source]);

  const onScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
    setFollow((f) => (f === atBottom ? f : atBottom));
  };

  const serviceOptions = useMemo(
    () => [{ value: 'all', label: 'All Services' }, ...configs.map((c) => ({ value: c.id, label: c.name }))],
    [configs],
  );

  return (
    <div className="flex h-full min-w-0 flex-col">
      <div className="flex h-10 shrink-0 items-center gap-2 px-2">
        {isAll && (
          <Select className="w-36 shrink-0" ariaLabel="Servicio" value={picked} options={serviceOptions} onChange={setPicked} />
        )}
        <TextInput
          className="max-w-[260px] flex-1"
          placeholder="Filtrar texto…"
          aria-label="Filtrar logs"
          value={text}
          onChange={(e) => setText(e.target.value)}
        />
        <Select<LevelFilter>
          className="w-24 shrink-0"
          ariaLabel="Nivel"
          value={level}
          options={LEVEL_OPTIONS}
          onChange={setLevel}
        />
        <span className="ml-auto font-mono text-[11px] text-muted">
          {lines.length.toLocaleString()} líneas
        </span>
        {buildTarget && <BuildMenu root={buildTarget.root} dir={buildTarget.dir} />}
        <IconButton
          label={follow ? 'Follow activado' : 'Follow desactivado (ir al final)'}
          active={follow}
          onClick={() => {
            setFollow(true);
            const el = scrollRef.current;
            if (el) el.scrollTop = el.scrollHeight;
          }}
        >
          <ArrowDownToLine size={14} />
        </IconButton>
        <IconButton label="Limpiar logs" onClick={() => void clearLogs(source)}>
          <Trash2 size={14} />
        </IconButton>
      </div>
      {showPortBanner && portHit && (
        <PortBanner
          port={portHit.port}
          onKill={() => void useServices.getState().killPort(portHit.port)}
          onDismiss={() => setDismissedBanner(portHit.seq)}
        />
      )}
      <div ref={scrollRef} onScroll={onScroll} className="min-h-0 flex-1 overflow-auto font-mono text-[12px]">
        {lines.length === 0 ? (
          <div className="flex h-full items-center justify-center text-ui text-muted">Sin logs</div>
        ) : (
          <div style={{ height: virt.getTotalSize(), position: 'relative', width: '100%' }}>
            {virt.getVirtualItems().map((vi) => {
              const l = lines[vi.index];
              if (!l) return null;
              const pretty = prettyOf(l);
              const isOpen = !!pretty && expanded.has(l.seq);
              const frame = isOpen ? null : parseStackFrame(l.text);
              return (
                <div
                  key={l.seq}
                  data-index={vi.index}
                  ref={virt.measureElement}
                  title={isOpen ? undefined : l.text}
                  className={`absolute left-0 flex w-max min-w-full select-text gap-2 px-2 hover:bg-hover ${
                    isOpen ? 'items-start whitespace-pre-wrap' : 'items-center whitespace-pre'
                  }`}
                  style={{
                    ...(isOpen ? {} : { height: LINE_H }),
                    transform: `translateY(${vi.start}px)`,
                    lineHeight: `${LINE_H}px`,
                  }}
                >
                  <span className="shrink-0 text-muted">{hhmmss(l.ts)}</span>
                  {pretty ? (
                    <button
                      type="button"
                      aria-label={isOpen ? 'Contraer JSON' : 'Expandir JSON'}
                      title={isOpen ? 'Contraer JSON' : 'Expandir JSON'}
                      onClick={() => toggleJson(l.seq)}
                      className={`inline-flex h-[18px] w-4 shrink-0 items-center justify-center rounded outline-none hover:bg-hover-strong focus-visible:ring-1 focus-visible:ring-accent ${
                        isOpen ? 'text-accent' : 'text-faint'
                      }`}
                    >
                      <Braces size={12} />
                    </button>
                  ) : null}
                  {isAll && source === 'all' && (
                    <span className="shrink-0 truncate" style={{ color: colorFor(l.serviceId), maxWidth: 120 }}>
                      {names.get(l.serviceId) ?? l.serviceId}
                    </span>
                  )}
                  {isOpen && pretty ? (
                    <span className={`min-w-0 flex-1 break-all ${LEVEL_COLOR[l.level]}`}>
                      <JsonLine pretty={pretty} />
                    </span>
                  ) : frame ? (
                    <span className={`shrink-0 whitespace-pre ${LEVEL_COLOR[l.level]}`}>
                      {l.text.slice(0, frame.start)}
                      <button
                        type="button"
                        title={`Abrir ${frame.pathSuffix}:${frame.line}`}
                        onClick={() => void openFrame(frame)}
                        className="cursor-pointer text-accent underline-offset-2 outline-none hover:underline focus-visible:underline"
                      >
                        {l.text.slice(frame.start, frame.end)}
                      </button>
                      {l.text.slice(frame.end)}
                    </span>
                  ) : (
                    <span className={`shrink-0 whitespace-pre ${LEVEL_COLOR[l.level]}`}>{l.text}</span>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
