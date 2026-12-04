import { useEffect, useState } from 'react';
import { appInfo } from '../../lib/ipc';
import { useUi } from '../../store/ui';
import { toMessage } from '../../lib/errors';
import type { AppInfo } from '../../lib/types';
import { useEditor } from '../../store/editor';
import { runningCount, useServices } from '../../store/services';
import { countsFor, useLsp } from '../../store/lsp';
import { lspLanguage } from '../editor/languages';
import { Breadcrumbs } from '../editor/Breadcrumbs';
import { ShieldAlert, Sparkles } from 'lucide-react';
import { ContextMenu, type MenuItem } from '../ui/ContextMenu';
import { useAiCompletion } from '../../store/aiCompletion';
import { PROVIDER_SHORT } from '../../editor/ghostLogic';
import { useWorkspace } from '../../store/workspace';
import { SecretsToggle } from './SecretsToggle';

const SERVER_BIN: Record<string, string> = {
  python: 'pyright-langserver',
  typescript: 'typescript-language-server',
  rust: 'rust-analyzer',
  java: 'jdtls',
};

/** Indicador discreto del servidor LSP del archivo activo. Sin lenguaje LSP no muestra nada. */
function LspIndicator() {
  const active = useEditor((s) => s.active);
  const doc = useLsp((s) => (active ? s.docs[active] : undefined));
  const lang = active ? lspLanguage(active) : null;
  const status = useLsp((s) => (lang ? s.statuses[lang] : undefined));
  const counts = useLsp((s) => countsFor(s.counts, active));
  const installing = useLsp((s) => s.installing);
  const reindexing = useLsp((s) => s.reindexing);
  if (!lang) return null;

  const bin = SERVER_BIN[lang];
  let dot = '●';
  let color = 'text-accent';
  let label = status?.server ?? doc?.server ?? bin;
  let title = `Language server (${lang}): arrancando…`;
  let canInstall = false;
  if (doc && !doc.available) {
    dot = '○';
    color = 'text-muted';
    const reason = doc.message ?? status?.message ?? '';
    // Sin confianza ≠ no instalado: el aviso debe decir lo que realmente pasa.
    const untrusted = !doc.server;
    label = untrusted ? 'LSP desactivado (workspace sin confianza)' : `LSP no disponible (${status?.server ?? doc.server ?? bin})`;
    title = reason || `Instala ${bin} para tener autocompletado, diagnósticos y definición.`;
    canInstall = lang === 'java' && !untrusted && /instal/i.test(reason);
  } else if (status?.state === 'ready') {
    if (status.progress || status.message) {
      label = `${label}: indexando…`;
      title = `Language server (${lang}) ${status.progress ?? status.message}`;
    } else {
      color = 'text-run-text';
      title = `Language server (${lang}) listo`;
    }
  } else if (status?.state === 'starting') {
    label = `${label}: arrancando…`;
    title = status.message ?? title;
  } else if (status?.state === 'crashed') {
    dot = '✕';
    color = 'text-stop-text';
    label = `${label}: falló`;
    title = `El servidor (${lang}) se cerró${status.message ? `: ${status.message}` : ''}`;
  } else if (status?.state === 'unavailable') {
    dot = '○';
    color = 'text-muted';
    label = `LSP no disponible (${status.server})`;
    title = status.message ?? title;
    canInstall = lang === 'java' && /instal/i.test(status.message ?? '');
  }
  // Errores que el servidor ha comunicado (importación Maven fallida, JDK incompatible…): explican un classpath vacío.
  const problems = status?.problems ?? [];
  if (problems.length > 0) title += `\n\nAvisos del servidor:\n- ${problems.join('\n- ')}`;
  const canReindex = lang === 'java' && status?.state === 'ready';
  return (
    <>
      <span title={title} className={`flex items-center gap-1 ${color === 'text-muted' ? 'text-faint' : ''}`}>
        <span className={color}>{dot}</span>
        <span>{label}</span>
      </span>
      {problems.length > 0 && (
        <span className="text-amber-400" title={problems.join('\n')}>
          ⚠ {problems.length}
        </span>
      )}
      {canReindex && (
        <button
          type="button"
          disabled={reindexing}
          onClick={() => void useLsp.getState().reindexJava()}
          className="rounded px-1.5 text-muted outline-none hover:bg-hover disabled:opacity-60"
          title="Borra la caché de jdtls y vuelve a importar los módulos Maven/Gradle"
        >
          {reindexing ? 'Reindexando…' : 'Reindexar'}
        </button>
      )}
      {canInstall && (
        <button
          type="button"
          disabled={installing}
          onClick={() => void useLsp.getState().installJdtls()}
          className="rounded px-1.5 text-accent outline-none hover:bg-hover disabled:opacity-60"
          title="Descarga Eclipse JDT Language Server (~50 MB) a la carpeta de datos de CaesarCode"
        >
          {installing ? 'Instalando jdtls…' : 'Instalar jdtls'}
        </button>
      )}
      {(counts.errors > 0 || counts.warnings > 0) && (
        <span title="Diagnósticos del archivo">
          {counts.errors > 0 && <span className="text-stop-text">{counts.errors} err</span>}
          {counts.errors > 0 && counts.warnings > 0 && ' '}
          {counts.warnings > 0 && <span className="text-accent">{counts.warnings} warn</span>}
        </span>
      )}
    </>
  );
}

/** Pill del autocompletado IA: `✦ Copilot`, `✦ Gemini`, `✦ IA Off`. Clic: pausar/reanudar o abrir ajustes. */
function AiPill() {
  const provider = useAiCompletion((s) => s.provider);
  const paused = useAiCompletion((s) => s.paused);
  const status = useAiCompletion((s) => s.status);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);

  const off = provider === 'off';
  const label = off ? 'IA Off' : PROVIDER_SHORT[provider];
  let color = off || paused ? 'text-faint' : 'text-accent-text';
  let title = off ? 'Autocompletado IA desactivado' : paused ? `Autocompletado IA en pausa (${label})` : `Autocompletado IA: ${label}`;
  if (!off && !paused && status && status.state !== 'ready') {
    color = status.state === 'quotaExceeded' || status.state === 'noCopilotAccess' || status.state === 'notSignedIn' ? 'text-gold' : 'text-stop-text';
    title += status.state === 'error' ? ` — ${status.message}` : ` — ${status.state === 'quotaExceeded' ? 'cuota agotada' : status.state === 'notSignedIn' ? 'falta iniciar sesión' : 'sin acceso a Copilot'}`;
  }
  const items: MenuItem[] = [
    ...(off ? [] : [{ label: paused ? 'Reanudar autocompletado' : 'Pausar autocompletado', onSelect: () => useAiCompletion.getState().togglePause() }]),
    { label: off ? 'Activar autocompletado IA…' : 'Ajustes de autocompletado IA…', onSelect: () => useUi.getState().openSettings('ai') },
  ];
  return (
    <>
      <button
        type="button"
        title={title}
        aria-label={title}
        onClick={(e) => {
          const r = e.currentTarget.getBoundingClientRect();
          setMenu({ x: r.left, y: r.top - 4 });
        }}
        className={`flex shrink-0 items-center gap-1 rounded px-1.5 text-[12px] outline-none hover:bg-hover focus-visible:ring-1 focus-visible:ring-accent ${color}`}
      >
        <Sparkles size={11} /> {label}{!off && paused ? ' ⏸' : ''}
      </button>
      {menu && <ContextMenu x={menu.x} y={menu.y} items={items} onClose={() => setMenu(null)} />}
    </>
  );
}

export function StatusBar() {
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  const cursor = useEditor((s) => s.cursor);
  const root = useWorkspace((s) => s.root);
  const trusted = useWorkspace((s) => s.trusted);
  const configs = useServices((s) => s.configs);
  const statuses = useServices((s) => s.statuses);
  const [running, total] = runningCount(statuses, configs);

  useEffect(() => {
    let alive = true;
    appInfo()
      .then((i) => alive && setInfo(i))
      .catch((e) => alive && setError(toMessage(e)));
    return () => {
      alive = false;
    };
  }, []);

  return (
    <div className="flex h-6 shrink-0 items-center justify-between gap-4 bg-panel px-3 text-[12px] text-muted">
      <div className="flex min-w-0 items-center gap-3">
        {root && !trusted && (
          <button
            type="button"
            onClick={() => void useWorkspace.getState().setTrusted(true).catch((e) => useUi.getState().pushToast(toMessage(e)))}
            title="Modo restringido: no se ejecuta código de esta carpeta. Clic para confiar en ella."
            className="flex shrink-0 items-center gap-1 rounded px-1.5 text-[12px] text-gold outline-none hover:bg-hover focus-visible:ring-1 focus-visible:ring-accent"
          >
            <ShieldAlert size={12} /> Modo restringido
          </button>
        )}
        <Breadcrumbs />
        <span title="Servicios en ejecución" className={`shrink-0 ${running > 0 ? 'text-run-text' : ''}`}>
          {running > 0 ? `${running}/${total} services running` : ''}
        </span>
        <SecretsToggle />
        <LspIndicator />
        <AiPill />
      </div>
      <div className="flex shrink-0 items-center gap-4">
        <span title="Posición del cursor">{cursor ? `${cursor.line}:${cursor.col}` : ''}</span>
        <span title="Codificación">UTF-8</span>
        {error ? (
          <span className="text-stop-text">{error}</span>
        ) : info ? (
          <span>
            v{info.version} · {info.platform}
          </span>
        ) : (
          <span>…</span>
        )}
      </div>
    </div>
  );
}
