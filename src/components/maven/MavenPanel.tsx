import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  Boxes,
  ChevronDown,
  ChevronRight,
  ChevronsDownUp,
  ChevronsUpDown,
  FlaskConicalOff,
  FolderTree,
  Hammer,
  Library,
  Play,
  Plug,
  RefreshCw,
  Square,
  SquareTerminal,
  WifiOff,
  Workflow,
} from 'lucide-react';
import { IconButton } from '../ui/IconButton';
import { ContextMenu, type MenuItem } from '../ui/ContextMenu';
import { SpringIcon } from '../icons/SpringIcon';
import { MavenGoalDialog } from './MavenGoalDialog';
import { BuildMenu } from './BuildMenu';
import { SPRING_RUN } from '../../lib/maven';
import { allExpandableIds, buildRows, rowId, type Row, type RowsInput } from '../../lib/mavenRows';
import { moduleKey } from '../../lib/maven';
import { serviceDirs, useMaven } from '../../store/maven';
import { useServices } from '../../store/services';
import { useRunConfigStore } from '../../store/runConfigs';
import { useWorkspace } from '../../store/workspace';
import { useEditor } from '../../store/editor';
import { basename } from '../../lib/paths';

const INDENT = 14;
const domId = (id: string) => `mvn-${id.replace(/[^\w-]/g, '_')}`;

function RowIcon({ row }: { row: Row }) {
  if (row.kind === 'module') return row.service ? <SpringIcon className="h-3.5 w-3.5" title="Servicio Spring Boot" /> : <Boxes size={13} className="shrink-0 text-accent-text" />;
  if (row.kind === 'root') return <FolderTree size={13} className="shrink-0 text-muted" />;
  if (row.kind === 'group') {
    if (row.group === 'lifecycle') return <Hammer size={13} className="shrink-0 text-muted" />;
    if (row.group === 'plugins') return <Plug size={13} className="shrink-0 text-muted" />;
    if (row.group === 'deps') return <Library size={13} className="shrink-0 text-muted" />;
    return <Workflow size={13} className="shrink-0 text-muted" />;
  }
  if (row.kind === 'goal' || row.kind === 'pgoal') return <SquareTerminal size={13} className="shrink-0 text-accent-text" />;
  if (row.kind === 'plugin') return <Plug size={13} className="shrink-0 text-muted" />;
  if (row.kind === 'dep') return <Library size={12} className="shrink-0 text-faint" />;
  return null;
}

interface Menu { x: number; y: number; row: Row }

/** Panel Maven (tool window derecha, estilo IntelliJ): módulos → Profiles / Lifecycle / Plugins / Dependencies. */
export function MavenPanel() {
  const m = useMaven();
  const roots = useWorkspace((s) => s.roots);
  const rootPath = useWorkspace((s) => s.root);
  const statuses = useServices((s) => s.statuses);
  const svcConfigs = useServices((s) => s.configs);
  const detected = useRunConfigStore((s) => s.detected);
  const runFiles = useRunConfigStore((s) => s.files);
  const [cursor, setCursor] = useState<string | null>(null);
  const [menu, setMenu] = useState<Menu | null>(null);
  const [dialog, setDialog] = useState<{ root: string; dir: string; goals?: string } | null>(null);
  const treeRef = useRef<HTMLDivElement>(null);
  const initialized = useRef(false);

  // Escaneo al montar y cuando cambian las raíces (los poms se releen también con "Reimport").
  const rootKey = roots.map((r) => r.path).join('|') + '|' + (rootPath ?? '');
  useEffect(() => {
    initialized.current = false;
    void m.scan();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [rootKey]);

  const rootList = useMemo(() => {
    const list = roots.filter((r) => r.exists).map((r) => ({ path: r.path, name: r.name || basename(r.path) }));
    return list.length > 0 ? list : rootPath ? [{ path: rootPath, name: basename(rootPath) }] : [];
  }, [roots, rootPath]);

  const input: RowsInput = useMemo(
    () => ({ roots: rootList, projects: m.projects, expanded: m.expanded, services: serviceDirs, profiles: m.profiles, deps: m.deps }),
    // svcConfigs/detected/runFiles: invalidan los módulos marcados como servicio.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [rootList, m.projects, m.expanded, m.profiles, m.deps, svcConfigs, detected, runFiles],
  );
  const rows = useMemo(() => buildRows(input), [input]);

  // Primera carga: desplegar los módulos (un nivel) para que se vea Lifecycle/Plugins/Dependencies.
  useEffect(() => {
    if (!m.scanned || initialized.current) return;
    initialized.current = true;
    const ids: Record<string, boolean> = {};
    for (const r of rootList) for (const mod of m.projects[r.path] ?? []) ids[rowId(r.path, mod.dir)] = true;
    useMaven.setState((s) => ({ expanded: { ...ids, ...s.expanded } }));
  }, [m.scanned, m.projects, rootList]);

  const byId = useMemo(() => new Map(rows.map((r) => [r.id, r])), [rows]);
  const cur = (cursor && byId.get(cursor)) || rows[0] || null;
  const selected = useMemo(() => new Set(m.selection.filter((id) => byId.has(id))), [m.selection, byId]);
  const selectedRows = rows.filter((r) => selected.has(r.id));

  const runtimeState = (r: Row) => {
    const id = m.runtimes[moduleKey(r.root, r.mod?.dir ?? '')];
    return id ? statuses[id]?.state : undefined;
  };
  const isRunning = (r: Row) => {
    const s = runtimeState(r);
    return s === 'running' || s === 'starting';
  };

  const runRows = useCallback(
    (list: Row[]) => {
      const first = list[0];
      if (!first?.mod) return;
      const same = list.filter((r) => r.mod?.dir === first.mod!.dir && r.root === first.root && r.goal);
      void m.run(first.root, first.mod.dir, same.map((r) => r.goal!));
    },
    [m],
  );

  const activate = (row: Row, withSelection = true) => {
    if (row.kind === 'goal' || row.kind === 'pgoal') {
      runRows(withSelection && selected.has(row.id) && selectedRows.length > 1 ? selectedRows : [row]);
    } else if (row.kind === 'profile') {
      m.setProfile(row.root, row.mod!.dir, row.label, !row.checked);
    } else if (row.kind === 'action') {
      void m.resolveDeps(row.root, row.mod!.dir);
    } else if (row.expandable) {
      m.toggle(row.id, !row.expanded);
    }
  };

  const clickRow = (row: Row, e: React.MouseEvent) => {
    setCursor(row.id);
    treeRef.current?.focus();
    if (row.kind === 'goal' || row.kind === 'pgoal') {
      const sameModule = selectedRows.every((r) => r.root === row.root && r.mod?.dir === row.mod?.dir);
      if ((e.ctrlKey || e.metaKey) && sameModule) m.setSelection(selected.has(row.id) ? m.selection.filter((i) => i !== row.id) : [...m.selection, row.id]);
      else m.setSelection([row.id]);
      return;
    }
    m.setSelection([]);
    if (row.kind === 'profile') m.setProfile(row.root, row.mod!.dir, row.label, !row.checked);
    else if (row.expandable) m.toggle(row.id, !row.expanded);
  };

  const openMenu = (row: Row, x: number, y: number) => {
    setCursor(row.id);
    setMenu({ x, y, row });
  };

  const menuItems = (row: Row): MenuItem[] => {
    const mod = row.mod;
    if (!mod) {
      return [{ label: 'Reimport All Maven Projects', onSelect: () => void m.scan() }];
    }
    const run = (goals: string) => () => void m.run(row.root, mod.dir, [goals]);
    if (row.kind === 'goal' || row.kind === 'pgoal') {
      const multi = selected.has(row.id) && selectedRows.length > 1;
      return [
        { label: multi ? `Run ${selectedRows.map((r) => r.goal).join(' ')}` : `Run ${row.goal}`, onSelect: () => runRows(multi ? selectedRows : [row]) },
        { label: 'Run Maven Goal…', onSelect: () => setDialog({ root: row.root, dir: mod.dir, goals: row.goal }) },
      ];
    }
    const k = moduleKey(row.root, mod.dir);
    const items: MenuItem[] = [
      { label: 'Run: clean install', onSelect: run('clean install') },
      { label: 'Run: clean package', onSelect: run('clean package') },
    ];
    if (mod.springBoot || mod.plugins.some((p) => p.artifactId === 'spring-boot-maven-plugin')) items.push({ label: `Run: ${SPRING_RUN}`, onSelect: run(SPRING_RUN) });
    items.push({ label: 'Run Maven Goal…', onSelect: () => setDialog({ root: row.root, dir: mod.dir }) });
    if (isRunning(row)) items.push({ label: 'Stop', danger: true, onSelect: () => void m.stop(row.root, mod.dir) });
    for (const [i, g] of (m.recent[k] ?? []).slice(0, 5).entries()) items.push({ label: `Reciente: ${g}`, separator: i === 0, onSelect: run(g) });
    items.push({ label: 'Reimport', separator: true, onSelect: () => void m.scan() });
    items.push({ label: 'Abrir pom.xml', onSelect: () => void useEditor.getState().openFile(`${row.root.replace(/[\\/]+$/, '')}/${mod.dir ? mod.dir + '/' : ''}pom.xml`) });
    return items;
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (!cur) return;
    const i = rows.findIndex((r) => r.id === cur.id);
    const go = (n: number) => {
      const r = rows[Math.max(0, Math.min(rows.length - 1, n))];
      if (r) {
        setCursor(r.id);
        document.getElementById(domId(r.id))?.scrollIntoView({ block: 'nearest' });
      }
    };
    switch (e.key) {
      case 'ArrowDown': e.preventDefault(); go(i + 1); break;
      case 'ArrowUp': e.preventDefault(); go(i - 1); break;
      case 'Home': e.preventDefault(); go(0); break;
      case 'End': e.preventDefault(); go(rows.length - 1); break;
      case 'ArrowRight':
        e.preventDefault();
        if (cur.expandable && !cur.expanded) m.toggle(cur.id, true);
        else go(i + 1);
        break;
      case 'ArrowLeft': {
        e.preventDefault();
        if (cur.expandable && cur.expanded) m.toggle(cur.id, false);
        else {
          for (let j = i - 1; j >= 0; j--) if (rows[j].depth < cur.depth) { go(j); break; }
        }
        break;
      }
      case 'Enter': e.preventDefault(); activate(cur); break;
      case ' ':
        e.preventDefault();
        if (cur.kind === 'goal' || cur.kind === 'pgoal') m.setSelection(selected.has(cur.id) ? m.selection.filter((x) => x !== cur.id) : [...m.selection, cur.id]);
        else activate(cur);
        break;
      case 'F10':
        if (e.shiftKey) {
          e.preventDefault();
          const el = document.getElementById(domId(cur.id))?.getBoundingClientRect();
          openMenu(cur, el?.left ?? 0, (el?.bottom ?? 0));
        }
        break;
      case 'ContextMenu': {
        e.preventDefault();
        const el = document.getElementById(domId(cur.id))?.getBoundingClientRect();
        openMenu(cur, el?.left ?? 0, (el?.bottom ?? 0));
        break;
      }
    }
  };

  const toolbarModule = cur?.mod ? { root: cur.root, dir: cur.mod.dir } : null;
  const canRun = selectedRows.length > 0 || (cur && (cur.kind === 'goal' || cur.kind === 'pgoal'));
  const running = !!cur && isRunning(cur);
  const allIds = useMemo(() => allExpandableIds(input), [input]);

  return (
    <div className="flex h-full min-h-0 flex-col" data-testid="maven-panel">
      <div className="flex flex-wrap items-center gap-0.5 border-b border-border px-1.5 py-1" role="toolbar" aria-label="Maven">
        <IconButton label="Reimport All Maven Projects" onClick={() => void m.scan()} disabled={m.loading}>
          <RefreshCw size={13} className={m.loading ? 'animate-spin' : ''} />
        </IconButton>
        <IconButton
          label={selectedRows.length > 1 ? `Run Maven Goals (${selectedRows.map((r) => r.goal).join(' ')})` : 'Run Maven Goal'}
          disabled={!canRun}
          onClick={() => (selectedRows.length > 0 ? runRows(selectedRows) : cur && runRows([cur]))}
        >
          <Play size={13} className={canRun ? 'text-run-text' : ''} />
        </IconButton>
        <IconButton label="Stop" disabled={!running} onClick={() => toolbarModule && void m.stop(toolbarModule.root, toolbarModule.dir)}>
          <Square size={12} className={running ? 'text-stop-text' : ''} />
        </IconButton>
        <IconButton label="Run Maven Goal…" disabled={!toolbarModule} onClick={() => toolbarModule && setDialog({ ...toolbarModule })}>
          <SquareTerminal size={13} />
        </IconButton>
        {toolbarModule && <BuildMenu root={toolbarModule.root} dir={toolbarModule.dir} />}
        <span className="mx-1 h-4 w-px bg-border" aria-hidden />
        <IconButton label="Skip Tests (-DskipTests)" active={m.skipTests} aria-pressed={m.skipTests} onClick={() => m.setSkipTests(!m.skipTests)}>
          <FlaskConicalOff size={13} />
        </IconButton>
        <IconButton label="Offline (-o)" active={m.offline} aria-pressed={m.offline} onClick={() => m.setOffline(!m.offline)}>
          <WifiOff size={13} />
        </IconButton>
        <span className="mx-1 h-4 w-px bg-border" aria-hidden />
        <IconButton label="Expandir todo" onClick={() => m.expandAll(allIds)}>
          <ChevronsUpDown size={13} />
        </IconButton>
        <IconButton label="Contraer todo" onClick={() => m.collapseAll()}>
          <ChevronsDownUp size={13} />
        </IconButton>
      </div>

      <div
        ref={treeRef}
        role="tree"
        aria-label="Proyectos Maven"
        aria-multiselectable
        aria-activedescendant={cur ? domId(cur.id) : undefined}
        tabIndex={0}
        onKeyDown={onKeyDown}
        className="min-h-0 flex-1 overflow-auto py-1 outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-accent"
      >
        {rows.length === 0 && (
          <div className="px-3 py-4 text-ui text-muted">
            {m.loading || !m.scanned ? 'Buscando proyectos Maven…' : rootList.length === 0 ? 'Abre una carpeta para ver sus proyectos Maven.' : 'No hay ningún pom.xml en el workspace (hasta 4 niveles).'}
          </div>
        )}
        {rows.map((row) => {
          const isCursor = cur?.id === row.id;
          const sel = selected.has(row.id);
          const runnable = row.kind === 'goal' || row.kind === 'pgoal';
          const modRunning = row.kind === 'module' && isRunning(row);
          return (
            <div
              key={row.id}
              id={domId(row.id)}
              role="treeitem"
              aria-level={row.depth + 1}
              aria-expanded={row.expandable ? row.expanded : undefined}
              aria-selected={runnable ? sel : undefined}
              data-testid={`maven-${row.kind}`}
              title={row.kind === 'module' ? `${row.mod?.groupId}:${row.mod?.name}:${row.mod?.version} · ${row.mod?.packaging}${row.service ? ' · servicio Spring Boot' : ''}${row.mod?.wrapper ? ' · mvnw' : ''}` : row.label}
              onClick={(e) => clickRow(row, e)}
              onDoubleClick={() => { if (runnable) activate(row); }}
              onContextMenu={(e) => { e.preventDefault(); openMenu(row, e.clientX, e.clientY); }}
              style={{ paddingLeft: 6 + row.depth * INDENT }}
              className={`group mx-1 flex h-[24px] cursor-pointer items-center gap-1 rounded pr-1 text-ui-lg ${sel ? 'bg-accent/20' : isCursor ? 'bg-hover-strong' : 'hover:bg-hover'} ${isCursor ? 'ring-1 ring-inset ring-accent/40' : ''}`}
            >
              <span className="flex h-4 w-4 shrink-0 items-center justify-center text-muted">
                {row.expandable ? (row.expanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />) : null}
              </span>
              {row.kind === 'profile' && <input type="checkbox" tabIndex={-1} checked={!!row.checked} readOnly aria-label={`Perfil ${row.label}`} className="pointer-events-none h-3 w-3 accent-[rgb(var(--cc-accent))]" />}
              <RowIcon row={row} />
              <span className={`min-w-0 truncate ${row.tone === 'danger' ? 'text-stop-text' : row.tone === 'muted' ? 'text-muted' : row.kind === 'module' ? (row.service ? 'font-medium text-fg-strong' : 'text-fg-strong') : 'text-fg'}`}>{row.label}</span>
              {row.detail && <span className="ml-1 shrink-0 truncate font-mono text-[10px] text-faint">{row.detail}</span>}
              {modRunning && <span className="ml-1 h-1.5 w-1.5 shrink-0 rounded-full bg-run" title="Ejecutándose" />}
              <span className="flex-1" />
              {runnable && (
                <button type="button" tabIndex={-1} aria-label={`Run ${row.goal}`} title={`Run ${row.goal}`} onClick={(e) => { e.stopPropagation(); activate(row); }} className="inline-flex h-5 w-5 items-center justify-center rounded text-run-text opacity-0 outline-none hover:bg-hover group-hover:opacity-100">
                  <Play size={11} />
                </button>
              )}
              {row.kind === 'module' && (
                <button
                  type="button"
                  tabIndex={-1}
                  aria-label={modRunning ? `Detener ${row.label}` : `Menú de ${row.label}`}
                  title={modRunning ? 'Detener' : 'Ejecutar…'}
                  onClick={(e) => {
                    e.stopPropagation();
                    if (modRunning) void m.stop(row.root, row.mod!.dir);
                    else openMenu(row, e.clientX, e.clientY);
                  }}
                  className={`inline-flex h-5 w-5 items-center justify-center rounded outline-none hover:bg-hover ${modRunning ? 'text-stop-text' : 'text-run-text opacity-0 group-hover:opacity-100'}`}
                >
                  {modRunning ? <Square size={11} /> : <Play size={11} />}
                </button>
              )}
            </div>
          );
        })}
      </div>

      {(m.skipTests || m.offline) && (
        <div className="flex gap-1.5 border-t border-border px-2 py-1 text-[10px] text-muted">
          {m.skipTests && <span className="rounded bg-ink/[0.05] px-1.5 font-mono">-DskipTests</span>}
          {m.offline && <span className="rounded bg-ink/[0.05] px-1.5 font-mono">-o</span>}
        </div>
      )}

      {menu && <ContextMenu x={menu.x} y={menu.y} items={menuItems(menu.row)} onClose={() => setMenu(null)} />}
      {dialog && <MavenGoalDialog root={dialog.root} dir={dialog.dir} initialGoals={dialog.goals} onClose={() => setDialog(null)} />}
    </div>
  );
}
