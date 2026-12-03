import { useEffect, useState } from 'react';
import { AlertTriangle, Check, Copy, ExternalLink } from 'lucide-react';
import { Button } from './Button';
import { TextInput } from './TextInput';
import { useAiCompletion } from '../../store/aiCompletion';
import { useWorkspace } from '../../store/workspace';
import { useUi } from '../../store/ui';
import { completionKeyClear, completionKeyExists, completionKeySet, completionOpenUrl, completionTest } from '../../lib/ipc';
import { copyText } from '../../lib/clipboard';
import { toMessage } from '../../lib/errors';
import type { AiProvider, AiStatus } from '../../lib/types';
import { PROVIDER_LABEL, describeStatus } from '../../editor/ghostLogic';

const OPTIONS: { id: AiProvider; hint: string }[] = [
  { id: 'off', hint: 'No se envía código a nadie' },
  { id: 'copilot', hint: 'Cuenta de GitHub' },
  { id: 'gemini', hint: 'Gratis con tu clave' },
  { id: 'ollama', hint: 'Local, sin red externa' },
  { id: 'openai', hint: 'gpt-4.1-mini · tu clave' },
  { id: 'claude', hint: 'claude-haiku-4-5 · tu clave' },
];
const KEY_HINT: Partial<Record<AiProvider, string>> = {
  gemini: 'Crea una clave gratuita en Google AI Studio y pégala aquí.',
  openai: 'Pega tu API key de OpenAI (platform.openai.com).',
  claude: 'Pega tu API key de Anthropic (console.anthropic.com).',
};
const open = (url: string) => void completionOpenUrl(url).catch((e) => useUi.getState().pushToast(toMessage(e)));

function Notice({ tone, title, children }: { tone: 'warn' | 'ok' | 'info'; title: string; children?: React.ReactNode }) {
  const cls =
    tone === 'warn' ? 'border-gold/40 bg-gold/10' : tone === 'ok' ? 'border-run/40 bg-run/10' : 'border-border bg-panel';
  return (
    <div className={`flex flex-col gap-2 rounded-md border px-3 py-2 text-ui-lg text-fg ${cls}`}>
      <div className="flex items-center gap-2 font-medium text-fg-strong">
        {tone === 'warn' ? <AlertTriangle size={14} className="text-gold" /> : tone === 'ok' ? <Check size={14} className="text-run-text" /> : null}
        {title}
      </div>
      {children}
    </div>
  );
}

function CopilotPanel() {
  const { status, device, busy, signIn, refreshCopilot, setProvider } = useAiCompletion();
  const trusted = useWorkspace((s) => s.trusted);
  const [copied, setCopied] = useState(false);

  // Mientras se espera la autorización en GitHub, se consulta cada 4 s.
  useEffect(() => {
    if (!device) return;
    const t = setInterval(() => void useAiCompletion.getState().refreshCopilot(), 4000);
    return () => clearInterval(t);
  }, [device]);

  if (!trusted) {
    return (
      <Notice tone="warn" title="Modo restringido">
        <span className="text-muted">Copilot ejecuta un servidor local: confía en la carpeta para usarlo.</span>
        <div><Button onClick={() => void useWorkspace.getState().setTrusted(true).then(() => refreshCopilot()).catch((e) => useUi.getState().pushToast(toMessage(e)))}>Confiar en esta carpeta</Button></div>
      </Notice>
    );
  }
  if (status?.state === 'noCopilotAccess') {
    return (
      <Notice tone="warn" title="Tu cuenta de GitHub aún no tiene Copilot">
        <span className="text-muted">Activa Copilot Free (gratis) en GitHub y pulsa Reintentar.</span>
        <div className="flex flex-wrap gap-2">
          <Button variant="primary" onClick={() => open('https://github.com/features/copilot')}><ExternalLink size={13} /> Activar Copilot Free en GitHub</Button>
          <Button disabled={busy} onClick={() => void refreshCopilot()}>Reintentar</Button>
          <Button onClick={() => void setProvider('gemini')}>Usar Google Gemini gratis en su lugar</Button>
        </div>
      </Notice>
    );
  }
  if (status?.state === 'quotaExceeded') {
    return (
      <Notice tone="warn" title="Se agotó la cuota de Copilot">
        <span className="text-muted">Cambia de proveedor con un clic; puedes volver cuando se renueve.</span>
        <div className="flex flex-wrap gap-2">
          <Button variant="primary" onClick={() => void setProvider('gemini')}>Cambiar a Google Gemini</Button>
          <Button onClick={() => void setProvider('ollama')}>Cambiar a Ollama</Button>
        </div>
      </Notice>
    );
  }
  if (status?.state === 'ready') {
    return <Notice tone="ok" title="Conectado a GitHub Copilot" />;
  }
  if (device) {
    return (
      <Notice tone="info" title="Autoriza este equipo en GitHub">
        <span className="text-muted">Abre la página, introduce este código y vuelve aquí:</span>
        <div className="flex items-center gap-2">
          <code className="select-text rounded-md border border-border-strong bg-elevated px-3 py-1 font-mono text-[18px] tracking-[0.2em] text-fg-strong">{device.userCode}</code>
          <Button
            aria-label="Copiar código"
            onClick={() => void copyText(device.userCode).then(() => { setCopied(true); setTimeout(() => setCopied(false), 1500); })}
          >
            {copied ? <Check size={13} /> : <Copy size={13} />} {copied ? 'Copiado' : 'Copiar'}
          </Button>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Button variant="primary" onClick={() => open(device.verificationUri)}><ExternalLink size={13} /> Abrir github.com/login/device</Button>
          <Button disabled={busy} onClick={() => void refreshCopilot()}>Ya lo autoricé</Button>
          <span className="text-[12px] text-muted">{busy ? 'Comprobando…' : 'Esperando autorización…'}</span>
        </div>
      </Notice>
    );
  }
  return (
    <div className="flex flex-col gap-2">
      {status?.state === 'error' && <div className="text-ui-lg text-stop-text">{status.message}</div>}
      <div className="flex items-center gap-2">
        <Button variant="primary" disabled={busy} onClick={() => void signIn()}>Conectar con GitHub</Button>
        <Button disabled={busy} onClick={() => void refreshCopilot()}>Comprobar estado</Button>
      </div>
      <span className="text-[12px] text-muted">El servidor de Copilot (Node.js) se inicia solo al elegir este proveedor.</span>
    </div>
  );
}

function KeyPanel({ provider }: { provider: AiProvider }) {
  const [saved, setSaved] = useState<boolean | null>(null);
  const [value, setValue] = useState('');
  const [test, setTest] = useState<AiStatus | 'running' | null>(null);
  const toast = (e: unknown) => useUi.getState().pushToast(toMessage(e));

  useEffect(() => {
    setSaved(null); setValue(''); setTest(null);
    void completionKeyExists(provider).then(setSaved).catch(() => setSaved(false));
  }, [provider]);

  const save = async () => {
    try { await completionKeySet(provider, value); setValue(''); setSaved(true); setTest(null); } catch (e) { toast(e); }
  };
  const clear = async () => {
    try { await completionKeyClear(provider); setSaved(false); setTest(null); } catch (e) { toast(e); }
  };
  const probe = async () => {
    setTest('running');
    try { setTest(await completionTest(provider)); } catch (e) { setTest({ state: 'error', message: toMessage(e) }); }
  };

  return (
    <div className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center gap-2 text-ui-lg text-muted">
        <span>{KEY_HINT[provider]}</span>
        {provider === 'gemini' && (
          <button type="button" onClick={() => open('https://aistudio.google.com/apikey')} className="inline-flex items-center gap-1 text-accent-text underline-offset-2 hover:underline">
            Obtener clave gratis <ExternalLink size={12} />
          </button>
        )}
      </div>
      <div className="flex items-center gap-2">
        <TextInput
          type="password"
          autoComplete="off"
          spellCheck={false}
          aria-label={`API key de ${PROVIDER_LABEL[provider]}`}
          placeholder={saved ? '•••••••• (clave guardada)' : 'Pega tu API key'}
          value={value}
          onChange={(e) => setValue(e.target.value)}
          className="min-w-0 flex-1"
        />
        <Button variant="primary" disabled={!value.trim()} onClick={() => void save()}>Guardar</Button>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <Button disabled={!saved || test === 'running'} onClick={() => void probe()}>Probar conexión</Button>
        {saved && <Button variant="danger" onClick={() => void clear()}>Borrar clave</Button>}
        <span className="text-[12px] text-muted">La clave se guarda en el llavero del sistema, no en la configuración.</span>
      </div>
      <TestResult test={test} />
      {test && test !== 'running' && test.state === 'quotaExceeded' && provider !== 'ollama' && (
        <div className="flex gap-2"><Button onClick={() => void useAiCompletion.getState().setProvider('ollama')}>Cambiar a Ollama</Button></div>
      )}
    </div>
  );
}

function TestResult({ test }: { test: AiStatus | 'running' | null }) {
  if (!test) return null;
  if (test === 'running') return <div className="text-ui-lg text-muted">Probando…</div>;
  return <div className={`text-ui-lg ${test.state === 'ready' ? 'text-run-text' : 'text-stop-text'}`}>{describeStatus(test)}</div>;
}

function OllamaPanel() {
  const [test, setTest] = useState<AiStatus | 'running' | null>(null);
  return (
    <div className="flex flex-col gap-2">
      <span className="text-ui-lg text-muted">
        Usa el modelo <code className="font-mono text-fg">qwen2.5-coder:1.5b</code> de tu Ollama local (<code className="font-mono">localhost:11434</code>). Instálalo con <code className="font-mono text-fg">ollama pull qwen2.5-coder:1.5b</code>.
      </span>
      <div><Button disabled={test === 'running'} onClick={() => { setTest('running'); completionTest('ollama').then(setTest).catch((e) => setTest({ state: 'error', message: toMessage(e) })); }}>Probar conexión</Button></div>
      <TestResult test={test} />
    </div>
  );
}

/** Ajustes → Autocompletado IA. Desactivado por defecto. */
export function AiCompletionSettings() {
  const provider = useAiCompletion((s) => s.provider);
  const setProvider = useAiCompletion((s) => s.setProvider);
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-col gap-2">
        <div className="text-[11px] font-medium uppercase tracking-wider text-muted">Proveedor</div>
        <div className="grid grid-cols-3 gap-1.5" role="radiogroup" aria-label="Proveedor de autocompletado IA">
          {OPTIONS.map((o) => {
            const on = provider === o.id;
            return (
              <button
                key={o.id}
                role="radio"
                aria-checked={on}
                onClick={() => void setProvider(o.id)}
                className={`flex flex-col rounded-md border px-2 py-1.5 text-left ${on ? 'border-accent/60 bg-accent/10' : 'border-border hover:bg-hover'}`}
              >
                <span className="text-ui-lg text-fg-strong">{PROVIDER_LABEL[o.id]}</span>
                <span className="text-[11px] text-muted">{o.hint}</span>
              </button>
            );
          })}
        </div>
      </div>
      {provider === 'off' && (
        <div className="text-ui-lg text-muted">
          El autocompletado fantasma está desactivado: no se envía código a ningún servicio y no se ejecuta ningún proceso adicional.
        </div>
      )}
      {provider === 'copilot' && <CopilotPanel />}
      {provider === 'ollama' && <OllamaPanel />}
      {(provider === 'gemini' || provider === 'openai' || provider === 'claude') && <KeyPanel provider={provider} />}
      {provider !== 'off' && (
        <div className="text-[12px] text-muted">
          Al teclear, el fragmento de código alrededor del cursor se envía a <b className="text-fg">{PROVIDER_LABEL[provider]}</b>. <kbd>Tab</kbd> acepta, <kbd>Ctrl/Cmd+→</kbd> acepta una línea, <kbd>Esc</kbd> descarta.
        </div>
      )}
    </div>
  );
}
