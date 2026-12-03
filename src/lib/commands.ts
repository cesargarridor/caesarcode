import { decompileInstall, lspRestart, quickOpen, runStart } from './ipc';
import { toMessage } from './errors';
import { dirname, isSameOrInside } from './paths';
import { lspLanguage } from '../components/editor/languages';
import { useEditor } from '../store/editor';
import { usePrivacy } from '../store/privacy';
import { useServices } from '../store/services';
import { useUi } from '../store/ui';
import { useWorkspace } from '../store/workspace';
import type { ServiceConfig } from './types';

export interface Command {
  id: string;
  title: string;
  category: string;
  run: () => void | Promise<void>;
  /** Si devuelve `false` el comando no aparece en la paleta. */
  when?: () => boolean;
}

const toast = (m: string, kind: 'error' | 'info' = 'error') => useUi.getState().pushToast(m, kind);
const isWindows = () => typeof navigator !== 'undefined' && navigator.userAgent.includes('Windows');

/** Módulo Maven (carpeta con pom.xml) más cercano al archivo activo; si no hay, la raíz primaria. */
export async function findMavenModule(activePath: string | null, root: string | null): Promise<{ cwd: string; wrapper: boolean } | null> {
  if (!root) return null;
  let cwd = root;
  let poms = await quickOpen('pom.xml', 200).catch(() => []);
  poms = poms.filter((p) => /(^|[\/])pom\.xml$/i.test(p.path));
  if (activePath) {
    const dirs = poms.map((p) => dirname(p.path)).filter((d) => isSameOrInside(d, activePath));
    dirs.sort((a, b) => b.length - a.length);
    if (dirs[0]) cwd = dirs[0];
  }
  // mvnw en el módulo o en algún ancestro dentro del workspace.
  const wrappers = await quickOpen('mvnw', 100).catch(() => []);
  const wrapperDirs = wrappers.filter((p) => /(^|[\/])mvnw(\.cmd)?$/i.test(p.path)).map((p) => dirname(p.path));
  const wrapper = wrapperDirs.some((d) => d === cwd);
  return { cwd, wrapper };
}

export function mavenCommandLine(args: string, wrapper: boolean, windows: boolean): string {
  const bin = wrapper ? (windows ? 'mvnw.cmd' : './mvnw') : 'mvn';
  return `${bin} ${args}`;
}

async function runMaven(label: string, args: string) {
  const ws = useWorkspace.getState();
  const mod = await findMavenModule(useEditor.getState().active, ws.root);
  if (!mod) {
    toast('Abre una carpeta primero');
    return;
  }
  const service: ServiceConfig = {
    id: `palette-maven:${Date.now().toString(36)}`,
    name: label,
    command: mavenCommandLine(args, mod.wrapper, isWindows()),
    cwd: mod.cwd,
    env: {},
    envFile: null,
    port: null,
    kind: 'maven',
    root: ws.root ?? undefined,
  };
  try {
    const started = await runStart({ type: 'detected', service }, ws.root ?? undefined);
    useUi.getState().openRunTab(started.runtimeId, started.label || label);
  } catch (e) {
    toast(toMessage(e));
  }
}

export function buildCommands(): Command[] {
  return [
    { id: 'maven.installSkip', category: 'Maven', title: 'Maven: Clean Install (-DskipTests)', run: () => runMaven('Maven: Clean Install (-DskipTests)', 'clean install -DskipTests') },
    { id: 'maven.install', category: 'Maven', title: 'Maven: Clean Install', run: () => runMaven('Maven: Clean Install', 'clean install') },
    { id: 'maven.test', category: 'Maven', title: 'Maven: Test', run: () => runMaven('Maven: Test', 'test') },
    {
      id: 'lsp.restart',
      category: 'LSP',
      title: 'LSP: Reiniciar servidor activo',
      run: async () => {
        const active = useEditor.getState().active;
        const lang = active ? lspLanguage(active) : null;
        if (!lang) {
          toast('El archivo activo no tiene servidor de lenguaje', 'info');
          return;
        }
        try {
          await lspRestart(lang);
          toast(`Servidor ${lang} reiniciado`, 'info');
        } catch (e) {
          toast(toMessage(e));
        }
      },
    },
    { id: 'editor.split', category: 'Editor', title: 'Editor: Dividir pantalla', run: () => useEditor.getState().splitToggle() },
    { id: 'editor.closeExternal', category: 'Editor', title: 'Editor: Cerrar pestañas externas', run: () => useEditor.getState().closeExternalTabs() },
    {
      id: 'services.stopAll',
      category: 'Servicios',
      title: 'Servicios: Detener todos',
      run: async () => {
        try {
          await useServices.getState().stopAll();
        } catch (e) {
          toast(toMessage(e));
        }
      },
    },
    {
      id: 'privacy.toggleSecrets',
      category: 'Privacidad',
      get title() {
        return usePrivacy.getState().hideSecrets ? 'Privacidad: Mostrar secretos' : 'Privacidad: Ocultar secretos';
      },
      run: () => usePrivacy.getState().toggle(),
    },
    {
      id: 'java.installCfr',
      category: 'Java',
      title: 'Java: Descargar decompilador (CFR)',
      run: async () => {
        toast('Descargando CFR…', 'info');
        try {
          const st = await decompileInstall();
          toast(st.cfrInstalled ? 'Decompilador CFR instalado' : 'No se pudo instalar CFR', st.cfrInstalled ? 'info' : 'error');
        } catch (e) {
          toast(toMessage(e));
        }
      },
    },
  ];
}
