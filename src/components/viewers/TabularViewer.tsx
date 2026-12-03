import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import { Check, Columns3, Copy, EyeOff, Pin, PinOff, Plus, Redo2, Save, Trash2, Undo2, X } from 'lucide-react';
import { fsReadFile, fsWriteFile, readTabularFile, writeTabularFile, writeXlsxCells } from '../../lib/ipc';
import { copyText } from '../../lib/clipboard';
import { toMessage } from '../../lib/errors';
import { extOf } from '../../lib/paths';
import { parseClipboardGrid, parseCsv } from '../../lib/csvText';
import { useUi } from '../../store/ui';
import { useEditor } from '../../store/editor';
import { useSettings } from '../../store/settings';
import { useFileTicks } from '../../store/fileTicks';
import { tabularSavers } from '../../store/tabularSave';
import type { CellEdit, CellStyle, TabularData } from '../../lib/types';

const LIMIT = 100000;
const ROW_H = 26;
const COL_W = 160;
const NUM_W = 56;
const MIN_W = 40;
const MAX_W = 800;
const CHAR_W = 7.4; // ancho aproximado de un carácter mono de 12 px
const FIT_SAMPLE = 500;
const UNDO_MAX = 100;

interface Grid { headers: string[]; rows: string[][] }
interface MenuState { x: number; y: number; row: number; col: number }
interface Entry { i: number; row: string[] }

function fmtSize(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

/** Texto legible sobre un fondo de celda (negro/blanco según luminancia). */
function contrastOn(bg: string): string {
  const m = /^#([0-9a-f]{6})$/i.exec(bg);
  if (!m) return 'inherit';
  const n = parseInt(m[1], 16);
  const lum = 0.299 * ((n >> 16) & 255) + 0.587 * ((n >> 8) & 255) + 0.114 * (n & 255);
  return lum > 150 ? '#111111' : '#FFFFFF';
}

/** Ancho que cabe el contenido de una columna (cabecera + muestra de filas), como el autoajuste de Excel. */
function fitWidth(g: Grid, col: number): number {
  let max = (g.headers[col] ?? '').length;
  const n = Math.min(g.rows.length, FIT_SAMPLE);
  for (let i = 0; i < n; i++) {
    const l = (g.rows[i][col] ?? '').length;
    if (l > max) max = l;
  }
  return Math.max(MIN_W, Math.min(MAX_W, Math.ceil(max * CHAR_W) + 36));
}

/** Rellena filas cortas para que todas tengan `n` columnas. */
function pad(rows: string[][], n: number): string[][] {
  return rows.map((r) => (r.length >= n ? r : [...r, ...Array<string>(n - r.length).fill('')]));
}

export function TabularViewer({ path }: { path: string }) {
  const [data, setData] = useState<TabularData | null>(null);
  const [work, setWork] = useState<Grid | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [sheet, setSheet] = useState<string | null>(null);
  const [query, setQuery] = useState('');
  const [plain, setPlain] = useState(false);
  const [draft, setDraft] = useState<string | null>(null);
  const [dirty, setDirty] = useState(false);
  const [saving, setSaving] = useState(false);
  const [staleOnDisk, setStaleOnDisk] = useState(false);
  const [widths, setWidths] = useState<Record<number, number>>({});
  const [hidden, setHidden] = useState<Set<number>>(new Set());
  const [pinned, setPinned] = useState<Set<number>>(new Set());
  const [selRows, setSelRows] = useState<Set<number>>(new Set());
  const [cell, setCell] = useState<{ row: number; col: number } | null>(null);
  const [editing, setEditing] = useState<{ row: number; col: number; text: string } | null>(null);
  const [colsOpen, setColsOpen] = useState(false);
  const [menu, setMenu] = useState<MenuState | null>(null);
  const [undo, setUndo] = useState<Grid[]>([]);
  const [redo, setRedo] = useState<Grid[]>([]);
  const lastSel = useRef<number | null>(null);
  const widthsRef = useRef(widths);
  widthsRef.current = widths;
  const scrollRef = useRef<HTMLDivElement>(null);
  const rootRef = useRef<HTMLDivElement>(null);

  const ext = (extOf(path) ?? '').toLowerCase();
  const isText = ['csv', 'tsv'].includes(ext);
  const isXlsx = ['xlsx', 'xlsm'].includes(ext);
  const truncated = !!data && data.totalRows > data.rows.length;
  // csv/tsv: edición completa; xlsx: solo celdas (se parchea el XML); xls/ods o archivos enormes: lectura.
  const canEdit = !!data && !truncated && (isText || isXlsx);
  const structural = canEdit && isText;
  const autoSave = useSettings((s) => s.autoSave);
  const autoSaveDelay = useSettings((s) => s.autoSaveDelay);
  const tick = useFileTicks((s) => s.ticks[path] ?? 0);

  const resetView = useCallback(() => {
    setWidths({});
    setHidden(new Set());
    setPinned(new Set());
    setSelRows(new Set());
    setCell(null);
    setEditing(null);
    setMenu(null);
    setUndo([]);
    setRedo([]);
    lastSel.current = null;
  }, []);

  const load = useCallback(
    async (keepView: boolean) => {
      try {
        const d = await readTabularFile(path, sheet, LIMIT);
        setData(d);
        setWork({ headers: d.headers, rows: pad(d.rows, d.headers.length) });
        setDraft(null);
        setDirty(false);
        setStaleOnDisk(false);
        setError(null);
        if (!keepView) resetView();
      } catch (e) {
        setError(toMessage(e));
      }
    },
    [path, sheet, resetView],
  );

  // Carga inicial y al cambiar de hoja.
  useEffect(() => {
    void load(false);
  }, [load]);

  // Autocarga: el watcher avisa de cambios en disco. Sin cambios locales se recarga sola;
  // con cambios locales se avisa y se deja decidir.
  const firstTick = useRef(tick);
  useEffect(() => {
    if (tick === firstTick.current) return;
    firstTick.current = tick;
    if (saving) return;
    if (dirty) setStaleOnDisk(true);
    else void load(true);
  }, [tick, dirty, saving, load]);

  // Marca la pestaña como sucia mientras haya cambios sin guardar.
  useEffect(() => {
    useEditor.setState((s) => ({ tabs: s.tabs.map((t) => (t.path === path && t.dirty !== dirty ? { ...t, dirty } : t)) }));
  }, [dirty, path]);

  useEffect(() => {
    if (!menu) return;
    const close = () => setMenu(null);
    const key = (e: KeyboardEvent) => e.key === 'Escape' && close();
    window.addEventListener('pointerdown', close);
    window.addEventListener('keydown', key);
    return () => {
      window.removeEventListener('pointerdown', close);
      window.removeEventListener('keydown', key);
    };
  }, [menu]);

  const toast = (m: string) => useUi.getState().pushToast(m);
  const copy = (v: string, msg: string) => {
    copyText(v)
      .then(() => toast(msg))
      .catch((e) => toast(toMessage(e)));
  };

  // ---- Guardado ----
  const saveRef = useRef<() => Promise<void>>(async () => {});
  const save = useCallback(async () => {
    if (!data || !work || !dirty || saving) return;
    setSaving(true);
    try {
      if (draft !== null) {
        await fsWriteFile(path, draft); // modo texto: se guarda tal cual lo escrito
      } else if (isText) {
        await writeTabularFile(path, work.headers, work.rows, data.delimiter ?? ',');
      } else if (isXlsx && data.sheet) {
        const edits: CellEdit[] = [];
        const [or, oc] = data.origin;
        const base: Grid = { headers: data.headers, rows: pad(data.rows, data.headers.length) };
        work.headers.forEach((h, c) => {
          if (h !== (base.headers[c] ?? '')) edits.push({ row: or, col: oc + c, value: h });
        });
        work.rows.forEach((r, i) =>
          r.forEach((v, c) => {
            if (v !== (base.rows[i]?.[c] ?? '')) edits.push({ row: or + 1 + i, col: oc + c, value: v });
          }),
        );
        if (edits.length) await writeXlsxCells(path, data.sheet, edits);
      }
      setDirty(false);
      setStaleOnDisk(false);
      // Se relee para que `data` sea lo que hay en disco (diferencias de formato, números…).
      const d = await readTabularFile(path, sheet, LIMIT);
      setData(d);
      setWork({ headers: d.headers, rows: pad(d.rows, d.headers.length) });
      setDraft(null);
    } catch (e) {
      toast(toMessage(e));
    } finally {
      setSaving(false);
    }
  }, [data, work, dirty, saving, draft, isText, isXlsx, path, sheet]);
  saveRef.current = save;

  useEffect(() => {
    tabularSavers.set(path, () => saveRef.current());
    return () => {
      tabularSavers.delete(path);
    };
  }, [path]);

  // Autoguardado (se puede quitar en Ajustes).
  useEffect(() => {
    if (!autoSave || !dirty || editing) return;
    const t = setTimeout(() => void saveRef.current(), autoSaveDelay);
    return () => clearTimeout(t);
  }, [autoSave, autoSaveDelay, dirty, editing, work, draft]);

  // Al cerrar la pestaña con cambios pendientes y autoguardado activo, se guarda.
  useEffect(
    () => () => {
      if (useSettings.getState().autoSave) void saveRef.current();
    },
    [],
  );

  // ---- Modelo editable (con deshacer/rehacer) ----
  const commit = (next: Grid) => {
    if (!work) return;
    setUndo((u) => [...u.slice(-(UNDO_MAX - 1)), work]);
    setRedo([]);
    setWork(next);
    setDirty(true);
  };
  const doUndo = () => {
    if (!undo.length || !work) return;
    setRedo((r) => [...r, work]);
    setWork(undo[undo.length - 1]);
    setUndo((u) => u.slice(0, -1));
    setDirty(true);
  };
  const doRedo = () => {
    if (!redo.length || !work) return;
    setUndo((u) => [...u, work]);
    setWork(redo[redo.length - 1]);
    setRedo((r) => r.slice(0, -1));
    setDirty(true);
  };

  const setCellValue = (row: number, col: number, value: string) => {
    if (!work) return;
    if (row < 0) {
      if (work.headers[col] === value) return;
      commit({ ...work, headers: work.headers.map((h, c) => (c === col ? value : h)) });
      return;
    }
    if ((work.rows[row]?.[col] ?? '') === value) return;
    commit({ ...work, rows: work.rows.map((r, i) => (i === row ? r.map((v, c) => (c === col ? value : v)) : r)) });
  };

  const insertRow = (at: number) => {
    if (!work || !structural) return;
    const blank = Array<string>(work.headers.length).fill('');
    const rows = [...work.rows.slice(0, at), blank, ...work.rows.slice(at)];
    commit({ ...work, rows });
    setCell({ row: at, col: cell?.col ?? 0 });
  };
  const deleteRows = (idx: Set<number>) => {
    if (!work || !structural || idx.size === 0) return;
    commit({ ...work, rows: work.rows.filter((_, i) => !idx.has(i)) });
    setSelRows(new Set());
    setCell(null);
  };
  const insertColumn = (at: number) => {
    if (!work || !structural) return;
    const headers = [...work.headers.slice(0, at), `columna${work.headers.length + 1}`, ...work.headers.slice(at)];
    const rows = work.rows.map((r) => [...r.slice(0, at), '', ...r.slice(at)]);
    commit({ headers, rows });
    setWidths({});
    setHidden(new Set());
    setPinned(new Set());
  };
  const deleteColumn = (col: number) => {
    if (!work || !structural || work.headers.length <= 1) return;
    commit({ headers: work.headers.filter((_, i) => i !== col), rows: work.rows.map((r) => r.filter((_, i) => i !== col)) });
    setWidths({});
    setHidden(new Set());
    setPinned(new Set());
    setCell(null);
  };

  const headers = work?.headers ?? [];
  const nCols = headers.length;
  const w = (i: number) => widths[i] ?? COL_W;

  // El orden es el del archivo: aquí solo se filtra, nunca se reordena.
  const rows = useMemo<Entry[]>(() => {
    if (!work) return [];
    const q = query.trim().toLowerCase();
    const all = work.rows.map((row, i) => ({ i, row }));
    if (!q) return all;
    return all.filter((e) => e.row.some((c) => c.toLowerCase().includes(q)));
  }, [work, query]);

  // Colores del xlsx: clave `r:c` con r = 0 para la cabecera.
  const styleMap = useMemo(() => {
    const m = new Map<string, CellStyle>();
    for (const s of data?.styles ?? []) m.set(`${s.r}:${s.c}`, s);
    return m;
  }, [data]);

  const visible = useMemo(() => Array.from({ length: nCols }, (_, i) => i).filter((i) => !hidden.has(i)), [nCols, hidden]);
  const pinnedCols = visible.filter((i) => pinned.has(i));
  const restCols = visible.filter((i) => !pinned.has(i));
  const pinnedW = pinnedCols.reduce((a, i) => a + w(i), 0);

  const rowVirt = useVirtualizer({ count: rows.length, getScrollElement: () => scrollRef.current, estimateSize: () => ROW_H, overscan: 15 });
  const colVirt = useVirtualizer({
    horizontal: true,
    count: restCols.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: (k) => w(restCols[k]),
    overscan: 3,
  });
  useEffect(() => {
    colVirt.measure();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [widths, hidden, pinned, nCols]);

  const setW = (i: number, wd: number) => setWidths((p) => ({ ...p, [i]: Math.max(MIN_W, Math.min(MAX_W, Math.round(wd))) }));
  // Arrastrar el borde derecho de la cabecera cambia el ancho; doble clic lo autoajusta.
  const startResize = (e: React.PointerEvent, i: number) => {
    e.preventDefault();
    e.stopPropagation();
    const x0 = e.clientX;
    const w0 = widthsRef.current[i] ?? COL_W;
    const move = (ev: PointerEvent) => setW(i, w0 + ev.clientX - x0);
    const up = () => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
  };
  const autoFit = (i: number) => work && setW(i, fitWidth(work, i));
  const autoFitAll = () => work && setWidths(Object.fromEntries(visible.map((i) => [i, fitWidth(work, i)])));

  const toggleSet = (set: React.Dispatch<React.SetStateAction<Set<number>>>, i: number) =>
    set((p) => {
      const n = new Set(p);
      if (n.has(i)) n.delete(i);
      else n.add(i);
      return n;
    });
  const togglePin = (i: number) => toggleSet(setPinned, i);
  const toggleHide = (i: number) => toggleSet(setHidden, i);
  const resetCols = () => {
    setHidden(new Set());
    setPinned(new Set());
    setWidths({});
  };

  const rowObj = (row: string[]) => Object.fromEntries(visible.map((i) => [headers[i] || `col${i + 1}`, row[i] ?? '']));
  const rowTsv = (row: string[]) => visible.map((i) => row[i] ?? '').join('\t');
  const selectedEntries = () => (work ? [...selRows].sort((a, b) => a - b).map((i) => ({ i, row: work.rows[i] })) : []);

  const clickRowNum = (e: React.MouseEvent, idx: number, i: number) => {
    setSelRows((prev) => {
      const n = new Set(e.ctrlKey || e.metaKey || e.shiftKey ? prev : []);
      if (e.shiftKey && lastSel.current !== null) {
        const a = Math.min(lastSel.current, idx);
        const b = Math.max(lastSel.current, idx);
        for (let k = a; k <= b; k++) n.add(rows[k].i);
      } else if (prev.has(i) && prev.size === 1 && !(e.ctrlKey || e.metaKey)) {
        n.delete(i);
      } else if (n.has(i)) {
        n.delete(i);
      } else {
        n.add(i);
      }
      return n;
    });
    lastSel.current = idx;
  };

  const copySelection = (json: boolean) => {
    const es = selectedEntries();
    if (!es.length) return;
    const txt = json
      ? JSON.stringify(es.map((e) => rowObj(e.row)), null, 2)
      : [visible.map((i) => headers[i]).join('\t'), ...es.map((e) => rowTsv(e.row))].join('\n');
    copy(txt, `${es.length} fila${es.length === 1 ? '' : 's'} copiada${es.length === 1 ? '' : 's'}`);
  };

  // ---- Edición de celda ----
  const startEdit = (row: number, col: number, text?: string) => {
    if (!canEdit || !work) return;
    setCell({ row, col });
    setEditing({ row, col, text: text ?? (row < 0 ? headers[col] : work.rows[row]?.[col]) ?? '' });
  };
  const finishEdit = (apply: boolean, move: 'down' | 'right' | 'left' | null) => {
    const ed = editing;
    setEditing(null);
    if (!ed) return;
    if (apply) setCellValue(ed.row, ed.col, ed.text);
    if (move && work) {
      const vi = visible.indexOf(ed.col);
      if (move === 'down') setCell({ row: Math.min(ed.row + 1, work.rows.length - 1), col: ed.col });
      if (move === 'right') setCell({ row: ed.row, col: visible[Math.min(vi + 1, visible.length - 1)] ?? ed.col });
      if (move === 'left') setCell({ row: ed.row, col: visible[Math.max(vi - 1, 0)] ?? ed.col });
    }
    rootRef.current?.focus();
  };

  const pasteAt = async () => {
    if (!cell || !work || !canEdit) return;
    let txt = '';
    try {
      txt = await navigator.clipboard.readText();
    } catch {
      toast('No se pudo leer el portapapeles');
      return;
    }
    const grid = parseClipboardGrid(txt);
    const next = work.rows.map((r) => [...r]);
    grid.forEach((gr, dr) => {
      const r = cell.row + dr;
      if (r < 0 || r >= next.length) return;
      gr.forEach((v, dc) => {
        const c = cell.col + dc;
        if (c < nCols) next[r][c] = v;
      });
    });
    commit({ ...work, rows: next });
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement) return;
    const mod = e.ctrlKey || e.metaKey;
    const k = e.key.toLowerCase();
    if (mod && k === 's') {
      e.preventDefault();
      void save();
    } else if (mod && k === 'z') {
      e.preventDefault();
      if (e.shiftKey) doRedo();
      else doUndo();
    } else if (mod && k === 'y') {
      e.preventDefault();
      doRedo();
    } else if (mod && k === 'c') {
      if (selRows.size > 0) {
        e.preventDefault();
        copySelection(false);
      } else if (cell && work) {
        e.preventDefault();
        copy((cell.row < 0 ? headers[cell.col] : work.rows[cell.row]?.[cell.col]) ?? '', 'Celda copiada');
      }
    } else if (mod && k === 'v') {
      e.preventDefault();
      void pasteAt();
    } else if (mod && k === 'a') {
      e.preventDefault();
      if (work) setSelRows(new Set(rows.map((r) => r.i)));
    } else if (e.key === 'Escape') {
      setSelRows(new Set());
      setCell(null);
    } else if (cell && work) {
      const vi = visible.indexOf(cell.col);
      const ri = rows.findIndex((r) => r.i === cell.row);
      const go = (r: number, c: number) => {
        e.preventDefault();
        const rr = Math.max(0, Math.min(rows.length - 1, r));
        const cc = visible[Math.max(0, Math.min(visible.length - 1, c))];
        if (rows[rr] && cc !== undefined) {
          setCell({ row: rows[rr].i, col: cc });
          rowVirt.scrollToIndex(rr);
        }
      };
      if (e.key === 'ArrowDown') go(ri + 1, vi);
      else if (e.key === 'ArrowUp') go(ri - 1, vi);
      else if (e.key === 'ArrowRight') go(ri, vi + 1);
      else if (e.key === 'ArrowLeft') go(ri, vi - 1);
      else if (e.key === 'Tab') go(ri, vi + (e.shiftKey ? -1 : 1));
      else if (e.key === 'Enter' || e.key === 'F2') {
        e.preventDefault();
        startEdit(cell.row, cell.col);
      } else if ((e.key === 'Delete' || e.key === 'Backspace') && canEdit) {
        e.preventDefault();
        if (selRows.size > 0 && structural && e.key === 'Delete' && e.shiftKey) deleteRows(selRows);
        else setCellValue(cell.row, cell.col, '');
      } else if (canEdit && !mod && !e.altKey && e.key.length === 1) {
        e.preventDefault();
        startEdit(cell.row, cell.col, e.key); // escribir sobre una celda la reemplaza, como Excel
      }
    }
  };

  // ---- Modo texto (csv/tsv) ----
  const switchPlain = (v: boolean) => {
    if (!data || !work) return;
    if (v) {
      setPlain(true);
      if (draft === null) {
        void fsReadFile(path)
          .then((fc) => setDraft(fc.text))
          .catch((e) => toast(toMessage(e)));
      }
    } else {
      if (draft !== null && dirty) {
        const parsed = parseCsv(draft, data.delimiter ?? ',');
        const hs = parsed[0] ?? [];
        const cols = Math.max(hs.length, ...parsed.slice(1).map((r) => r.length), 1);
        setWork({ headers: pad([hs], cols)[0], rows: pad(parsed.slice(1), cols) });
        setUndo([]);
        setRedo([]);
      }
      setPlain(false);
    }
  };

  if (error) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-1 bg-base">
        <div className="text-ui-lg text-fg">No se puede leer la tabla</div>
        <div className="max-w-[80%] truncate font-mono text-[11px] text-muted">{error}</div>
      </div>
    );
  }
  if (!data || !work) return <div className="flex h-full items-center justify-center bg-base text-ui text-muted">Cargando…</div>;

  const restW = restCols.reduce((a, i) => a + w(i), 0);
  const totalW = NUM_W + pinnedW + restW;
  const sheetName = data.sheet ?? data.sheets[0];

  const cellStyle = (r: number, c: number): React.CSSProperties => {
    const st = styleMap.get(`${r}:${c}`);
    if (!st) return {};
    const out: React.CSSProperties = {};
    if (st.bg) {
      out.backgroundColor = st.bg;
      out.color = st.fg ?? contrastOn(st.bg);
    } else if (st.fg) out.color = st.fg;
    if (st.bold) out.fontWeight = 700;
    if (st.italic) out.fontStyle = 'italic';
    return out;
  };

  const renderCell = (entry: Entry, col: number, left: number, sticky: boolean) => {
    const val = entry.row[col] ?? '';
    const active = cell?.row === entry.i && cell.col === col;
    const isEd = editing?.row === entry.i && editing.col === col;
    const base = `group/cell cursor-default border-r border-border text-fg ${active ? 'outline outline-2 -outline-offset-2 outline-accent' : ''} ${
      sticky ? 'relative shrink-0' : 'absolute top-0'
    }`;
    const pos: React.CSSProperties = sticky ? { width: w(col), height: ROW_H } : { left, width: w(col), height: ROW_H };
    if (isEd && editing) {
      return (
        <div key={col} className={base} style={pos}>
          <input
            autoFocus
            value={editing.text}
            onChange={(e) => setEditing({ ...editing, text: e.target.value })}
            onBlur={() => finishEdit(true, null)}
            onKeyDown={(e) => {
              e.stopPropagation();
              if (e.key === 'Enter') {
                e.preventDefault();
                finishEdit(true, 'down');
              } else if (e.key === 'Tab') {
                e.preventDefault();
                finishEdit(true, e.shiftKey ? 'left' : 'right');
              } else if (e.key === 'Escape') {
                e.preventDefault();
                finishEdit(false, null);
              }
            }}
            className="h-full w-full bg-elevated px-2 font-mono text-[12px] text-fg outline-none"
          />
        </div>
      );
    }
    return (
      <div
        key={col}
        onClick={() => setCell({ row: entry.i, col })}
        onDoubleClick={() => startEdit(entry.i, col)}
        onContextMenu={(e) => {
          e.preventDefault();
          setCell({ row: entry.i, col });
          setMenu({ x: e.clientX, y: e.clientY, row: entry.i, col });
        }}
        title={val}
        className={`${base} truncate pl-2 pr-6 leading-[26px]`}
        style={{ ...pos, ...cellStyle(entry.i + 1, col) }}
      >
        {val}
        <button
          type="button"
          tabIndex={-1}
          title="Copiar celda"
          onClick={(e) => {
            e.stopPropagation();
            copy(val, 'Celda copiada');
          }}
          onDoubleClick={(e) => e.stopPropagation()}
          className="absolute right-1 top-1/2 hidden -translate-y-1/2 rounded bg-elevated p-0.5 text-muted shadow hover:text-accent group-hover/cell:block"
        >
          <Copy size={12} />
        </button>
      </div>
    );
  };

  const header = (col: number, extra: string, style: React.CSSProperties) => {
    const isEd = editing?.row === -1 && editing.col === col;
    return (
      <div
        key={col}
        title={headers[col]}
        onClick={() => setCell({ row: -1, col })}
        onDoubleClick={() => startEdit(-1, col)}
        onContextMenu={(e) => {
          e.preventDefault();
          setMenu({ x: e.clientX, y: e.clientY, row: -1, col });
        }}
        className={`truncate border-r border-border px-2 leading-[26px] text-fg-strong ${cell?.row === -1 && cell.col === col ? 'outline outline-2 -outline-offset-2 outline-accent' : ''} ${extra}`}
        style={{ ...style, ...cellStyle(0, col) }}
      >
        {isEd && editing ? (
          <input
            autoFocus
            value={editing.text}
            onChange={(e) => setEditing({ ...editing, text: e.target.value })}
            onBlur={() => finishEdit(true, null)}
            onKeyDown={(e) => {
              e.stopPropagation();
              if (e.key === 'Enter' || e.key === 'Tab') {
                e.preventDefault();
                finishEdit(true, null);
              } else if (e.key === 'Escape') finishEdit(false, null);
            }}
            className="absolute inset-0 w-full bg-elevated px-2 font-mono text-[12px] text-fg outline-none"
          />
        ) : (
          <>
            {pinned.has(col) && <Pin size={10} className="mr-1 inline text-accent" />}
            {headers[col]}
          </>
        )}
        <div
          role="separator"
          aria-orientation="vertical"
          title="Arrastra para cambiar el ancho · doble clic para autoajustar"
          onPointerDown={(e) => startResize(e, col)}
          onDoubleClick={(e) => {
            e.stopPropagation();
            autoFit(col);
          }}
          className="absolute right-0 top-0 h-full w-1.5 cursor-col-resize hover:bg-accent/50"
        />
      </div>
    );
  };

  const menuItems: { label: string; icon: React.ReactNode; run: () => void }[] = [];
  if (menu) {
    const rowData = menu.row >= 0 ? work.rows[menu.row] : null;
    if (canEdit) menuItems.push({ label: 'Editar celda', icon: <Check size={13} />, run: () => startEdit(menu.row, menu.col) });
    if (rowData) {
      menuItems.push({ label: 'Copiar valor', icon: <Copy size={13} />, run: () => copy(rowData[menu.col] ?? '', 'Celda copiada') });
      menuItems.push({ label: 'Copiar fila como JSON', icon: <Copy size={13} />, run: () => copy(JSON.stringify(rowObj(rowData), null, 2), 'Fila copiada') });
      menuItems.push({ label: 'Copiar fila (TSV)', icon: <Copy size={13} />, run: () => copy(rowTsv(rowData), 'Fila copiada') });
    }
    menuItems.push({
      label: 'Copiar columna',
      icon: <Copy size={13} />,
      run: () => copy(rows.map((r) => r.row[menu.col] ?? '').join('\n'), `Columna «${headers[menu.col]}» copiada`),
    });
    menuItems.push({ label: 'Autoajustar ancho', icon: <Columns3 size={13} />, run: () => autoFit(menu.col) });
    menuItems.push({
      label: pinned.has(menu.col) ? 'Desfijar columna' : 'Fijar columna',
      icon: pinned.has(menu.col) ? <PinOff size={13} /> : <Pin size={13} />,
      run: () => togglePin(menu.col),
    });
    menuItems.push({ label: 'Ocultar columna', icon: <EyeOff size={13} />, run: () => toggleHide(menu.col) });
    if (structural) {
      if (rowData) {
        menuItems.push({ label: 'Insertar fila encima', icon: <Plus size={13} />, run: () => insertRow(menu.row) });
        menuItems.push({ label: 'Insertar fila debajo', icon: <Plus size={13} />, run: () => insertRow(menu.row + 1) });
        menuItems.push({
          label: selRows.has(menu.row) && selRows.size > 1 ? `Eliminar ${selRows.size} filas` : 'Eliminar fila',
          icon: <Trash2 size={13} />,
          run: () => deleteRows(selRows.has(menu.row) ? selRows : new Set([menu.row])),
        });
      }
      menuItems.push({ label: 'Insertar columna a la izquierda', icon: <Plus size={13} />, run: () => insertColumn(menu.col) });
      menuItems.push({ label: 'Insertar columna a la derecha', icon: <Plus size={13} />, run: () => insertColumn(menu.col + 1) });
      menuItems.push({ label: 'Eliminar columna', icon: <Trash2 size={13} />, run: () => deleteColumn(menu.col) });
    }
  }

  const btn = 'flex items-center gap-1 rounded-md border border-border px-2 py-1 text-ui text-muted outline-none hover:bg-hover disabled:opacity-40 disabled:hover:bg-transparent';

  return (
    <div ref={rootRef} className="flex h-full flex-col bg-base outline-none" onKeyDown={onKeyDown} tabIndex={0}>
      <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-border px-3 py-1.5">
        {canEdit && (
          <div className="flex items-center gap-1">
            <button type="button" onClick={() => void save()} disabled={!dirty || saving} title="Guardar (Ctrl+S)" className={btn}>
              <Save size={13} /> {saving ? 'Guardando…' : 'Guardar'}
            </button>
            <button type="button" onClick={doUndo} disabled={!undo.length || plain} title="Deshacer (Ctrl+Z)" className={btn}>
              <Undo2 size={13} />
            </button>
            <button type="button" onClick={doRedo} disabled={!redo.length || plain} title="Rehacer (Ctrl+Y)" className={btn}>
              <Redo2 size={13} />
            </button>
            {structural && !plain && (
              <button type="button" onClick={() => insertRow(work.rows.length)} title="Añadir fila al final" className={btn}>
                <Plus size={13} /> Fila
              </button>
            )}
            {structural && !plain && (
              <button type="button" onClick={() => insertColumn(nCols)} title="Añadir columna al final" className={btn}>
                <Plus size={13} /> Columna
              </button>
            )}
          </div>
        )}
        <div className="relative min-w-[8rem] flex-1 sm:max-w-xs">
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Buscar en la tabla…"
            disabled={plain}
            className="w-full rounded-md border border-border bg-panel py-1 pl-2 pr-6 text-ui text-fg outline-none placeholder:text-faint focus:border-accent disabled:opacity-50"
          />
          {query && (
            <button type="button" onClick={() => setQuery('')} title="Limpiar" className="absolute right-1.5 top-1/2 -translate-y-1/2 text-muted hover:text-fg">
              <X size={12} />
            </button>
          )}
        </div>
        <span className="text-ui text-muted">
          {plain ? '' : `${rows.length.toLocaleString()} de ${work.rows.length.toLocaleString()} filas`} · {fmtSize(data.fileSize)}
          {dirty && <span className="ml-1 text-accent-text">● sin guardar{autoSave ? ' (se guarda solo)' : ''}</span>}
        </span>
        {!plain && selRows.size > 0 && (
          <span className="flex items-center gap-1 rounded-md bg-accent/10 px-2 py-0.5 text-ui text-accent-text">
            {selRows.size} seleccionada{selRows.size === 1 ? '' : 's'}
            <button type="button" onClick={() => copySelection(false)} className="rounded px-1 hover:bg-hover" title="Copiar como TSV (Ctrl+C)">TSV</button>
            <button type="button" onClick={() => copySelection(true)} className="rounded px-1 hover:bg-hover" title="Copiar como JSON">JSON</button>
            {structural && (
              <button type="button" onClick={() => deleteRows(selRows)} className="rounded px-1 hover:bg-hover" title="Eliminar filas seleccionadas">
                <Trash2 size={11} />
              </button>
            )}
            <button type="button" onClick={() => setSelRows(new Set())} className="rounded px-0.5 hover:bg-hover" title="Quitar selección"><X size={11} /></button>
          </span>
        )}
        <div className="ml-auto flex items-center gap-2">
          {!plain && (
            <div className="relative">
              <button
                type="button"
                onClick={() => setColsOpen((o) => !o)}
                title="Mostrar, ocultar y fijar columnas"
                className={`${btn} ${colsOpen ? 'bg-accent-soft text-accent-text' : ''}`}
              >
                <Columns3 size={13} /> Columnas
                {(hidden.size > 0 || pinned.size > 0) && <span className="rounded bg-accent/20 px-1 text-[10px]">{hidden.size + pinned.size}</span>}
              </button>
              {colsOpen && (
                <div className="absolute right-0 top-full z-30 mt-1 max-h-72 w-64 max-w-[90vw] overflow-auto rounded-lg border border-border-strong bg-elevated p-1 shadow-2xl">
                  <div className="flex items-center justify-between px-2 py-1 text-[11px] text-muted">
                    <span>{visible.length} de {nCols} visibles</span>
                    <button type="button" onClick={resetCols} className="text-accent hover:underline">Restablecer</button>
                  </div>
                  {headers.map((h, i) => (
                    <div key={i} className="flex items-center gap-1 rounded px-1 py-0.5 hover:bg-hover">
                      <button type="button" onClick={() => toggleHide(i)} className="flex min-w-0 flex-1 items-center gap-1.5 text-left text-ui text-fg">
                        <span className={`flex h-3.5 w-3.5 shrink-0 items-center justify-center rounded border ${hidden.has(i) ? 'border-border' : 'border-accent bg-accent/20 text-accent'}`}>
                          {!hidden.has(i) && <Check size={10} />}
                        </span>
                        <span className="truncate">{h || `col${i + 1}`}</span>
                      </button>
                      <button type="button" onClick={() => togglePin(i)} title={pinned.has(i) ? 'Desfijar' : 'Fijar a la izquierda'} className={pinned.has(i) ? 'text-accent' : 'text-faint hover:text-fg'}>
                        <Pin size={12} />
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}
          {isText && (
            <div className="flex overflow-hidden rounded-md border border-border text-ui">
              {([false, true] as const).map((v) => (
                <button
                  key={String(v)}
                  type="button"
                  onClick={() => switchPlain(v)}
                  className={`px-2.5 py-1 ${plain === v ? 'bg-accent-soft text-accent-text' : 'text-muted hover:bg-hover'}`}
                >
                  {v ? 'Texto' : 'Tabla'}
                </button>
              ))}
            </div>
          )}
        </div>
      </div>

      {(staleOnDisk || truncated || (!canEdit && !isText && !isXlsx)) && (
        <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-border bg-panel px-3 py-1 text-ui text-muted">
          {staleOnDisk && (
            <>
              <span className="text-fg">El archivo ha cambiado en disco. Tus cambios locales no se han tocado.</span>
              <button type="button" className="text-accent hover:underline" onClick={() => void load(true)}>Recargar y descartar mis cambios</button>
            </>
          )}
          {truncated && <span>Archivo muy grande: se muestran {data.rows.length.toLocaleString()} de {data.totalRows.toLocaleString()} filas en solo lectura.</span>}
          {!truncated && !canEdit && <span>Este formato (.{ext}) es de solo lectura; guarda como .xlsx o .csv para editarlo.</span>}
        </div>
      )}

      {plain ? (
        <textarea
          value={draft ?? ''}
          readOnly={!canEdit}
          spellCheck={false}
          onChange={(e) => {
            setDraft(e.target.value);
            setDirty(true);
          }}
          className="min-h-0 flex-1 resize-none bg-base p-3 font-mono text-[12px] text-fg outline-none"
        />
      ) : (
        <div ref={scrollRef} className="min-h-0 flex-1 overflow-auto font-mono text-[12px]">
          <div style={{ width: totalW, minWidth: '100%' }}>
            <div className="sticky top-0 z-20 flex border-b border-border-strong bg-panel" style={{ height: ROW_H, width: totalW }}>
              <div className="sticky left-0 z-10 flex shrink-0 bg-panel">
                <div
                  className="shrink-0 cursor-pointer border-r border-border px-2 leading-[26px] text-faint hover:text-fg"
                  style={{ width: NUM_W }}
                  title="Doble clic: autoajustar todas las columnas"
                  onDoubleClick={autoFitAll}
                >
                  #
                </div>
                {pinnedCols.map((c) => header(c, 'relative shrink-0 bg-panel', { width: w(c), height: ROW_H }))}
              </div>
              <div className="relative" style={{ width: restW }}>
                {colVirt.getVirtualItems().map((c) => header(restCols[c.index], 'absolute top-0', { left: c.start, width: c.size, height: ROW_H }))}
              </div>
            </div>
            <div className="relative" style={{ height: rowVirt.getTotalSize(), width: totalW }}>
              {rowVirt.getVirtualItems().map((r) => {
                const entry = rows[r.index];
                if (!entry) return null;
                const selected = selRows.has(entry.i);
                return (
                  <div
                    key={r.key}
                    className={`group absolute left-0 flex border-b border-border ${selected ? 'bg-accent/10' : 'hover:bg-hover'}`}
                    style={{ top: r.start, height: ROW_H, width: totalW }}
                  >
                    <div className={`sticky left-0 z-10 flex shrink-0 ${selected ? 'bg-panel' : 'bg-base'} group-hover:bg-panel`}>
                      <div
                        onClick={(e) => clickRowNum(e, r.index, entry.i)}
                        title="Clic: seleccionar fila · Ctrl/Shift: varias"
                        className={`shrink-0 cursor-pointer select-none border-r border-border px-2 leading-[26px] ${selected ? 'text-accent' : 'text-faint hover:text-fg'}`}
                        style={{ width: NUM_W }}
                      >
                        {entry.i + 1}
                      </div>
                      {pinnedCols.map((c) => renderCell(entry, c, 0, true))}
                    </div>
                    <div className="relative" style={{ width: restW }}>
                      {colVirt.getVirtualItems().map((c) => renderCell(entry, restCols[c.index], c.start, false))}
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        </div>
      )}

      {menu && (
        <div
          role="menu"
          onPointerDown={(e) => e.stopPropagation()}
          className="fixed z-[100] min-w-[200px] rounded-lg border border-border-strong bg-elevated py-1 shadow-2xl"
          style={{ left: Math.max(4, Math.min(menu.x, window.innerWidth - 220)), top: Math.max(4, Math.min(menu.y, window.innerHeight - menuItems.length * 28 - 12)) }}
        >
          {menuItems.map((m) => (
            <button
              key={m.label}
              type="button"
              role="menuitem"
              onClick={() => {
                m.run();
                setMenu(null);
              }}
              className="flex w-full items-center gap-2 px-3 py-1 text-left text-ui text-fg hover:bg-hover"
            >
              <span className="text-muted">{m.icon}</span>
              {m.label}
            </button>
          ))}
        </div>
      )}

      {data.sheets.length > 0 && (
        <div role="tablist" className="flex shrink-0 gap-1 overflow-x-auto border-t border-border bg-panel px-2 py-1">
          {data.sheets.map((s) => (
            <button
              key={s}
              type="button"
              role="tab"
              aria-selected={s === sheetName}
              onClick={async () => {
                if (s === sheetName) return;
                if (dirty) await saveRef.current(); // no se pierden cambios al cambiar de hoja
                setSheet(s);
              }}
              className={`shrink-0 rounded-md px-2.5 py-0.5 text-ui ${s === sheetName ? 'bg-accent-soft text-accent-text' : 'text-muted hover:bg-hover'}`}
            >
              {s}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
