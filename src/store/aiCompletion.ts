import { create } from 'zustand';
import type { AiDeviceCode, AiProvider, AiStatus } from '../lib/types';
import { completionSetProvider, copilotCheckStatus, copilotSignIn } from '../lib/ipc';
import { toMessage } from '../lib/errors';

const KEY = 'cc.ai.v1';
const PROVIDERS: AiProvider[] = ['off', 'copilot', 'gemini', 'ollama', 'openai', 'claude'];

function load(): { provider: AiProvider; paused: boolean } {
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) ?? '{}') as { provider?: string; paused?: unknown };
    const provider = PROVIDERS.includes(raw.provider as AiProvider) ? (raw.provider as AiProvider) : 'off';
    return { provider, paused: raw.paused === true };
  } catch {
    return { provider: 'off', paused: false };
  }
}
function save(provider: AiProvider, paused: boolean) {
  try { localStorage.setItem(KEY, JSON.stringify({ provider, paused })); } catch { /* sin storage */ }
}

const errStatus = (e: unknown): AiStatus => ({ state: 'error', message: toMessage(e) });

interface State {
  /** Desactivado por defecto: sin proveedor no se envía código a ningún sitio. */
  provider: AiProvider;
  /** Pausa temporal desde la barra de estado (conserva el proveedor). */
  paused: boolean;
  /** Último estado conocido del proveedor activo (lo alimentan las peticiones y los botones de ajustes). */
  status: AiStatus | null;
  /** Código del Device Flow de GitHub mientras se espera la autorización. */
  device: AiDeviceCode | null;
  busy: boolean;
  setProvider: (p: AiProvider) => Promise<void>;
  togglePause: () => void;
  report: (s: AiStatus | null) => void;
  /** Inicia el Device Flow de Copilot. */
  signIn: () => Promise<void>;
  /** Confirma/consulta la cuenta de Copilot. */
  refreshCopilot: () => Promise<void>;
}

export const useAiCompletion = create<State>((set, get) => ({
  ...load(),
  status: null,
  device: null,
  busy: false,
  setProvider: async (provider) => {
    set({ provider, paused: false, status: null, device: null });
    save(provider, false);
    try { await completionSetProvider(provider); } catch (e) { set({ status: errStatus(e) }); return; }
    if (provider === 'copilot') await get().refreshCopilot();
  },
  togglePause: () => {
    const paused = !get().paused;
    set({ paused });
    save(get().provider, paused);
  },
  report: (status) => set({ status }),
  signIn: async () => {
    set({ busy: true, status: null });
    try {
      const r = await copilotSignIn();
      set({ device: r.device, status: r.device ? { state: 'notSignedIn' } : r.status });
    } catch (e) {
      set({ status: errStatus(e) });
    } finally {
      set({ busy: false });
    }
  },
  refreshCopilot: async () => {
    set({ busy: true });
    try {
      const st = await copilotCheckStatus();
      // Con un flujo pendiente "no ha iniciado sesión" significa "aún esperando": se conserva el código.
      set({ status: st, device: st.state === 'ready' ? null : get().device });
    } catch (e) {
      set({ status: errStatus(e) });
    } finally {
      set({ busy: false });
    }
  },
}));

/** Rust arranca siempre en `off`: se le comunica el proveedor guardado (sin red ni procesos). */
export function syncAiProvider() {
  const { provider } = useAiCompletion.getState();
  if (provider !== 'off') void completionSetProvider(provider).catch(() => {});
}
