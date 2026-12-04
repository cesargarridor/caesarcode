// Mock de Tauri SOLO para desarrollo en navegador (`npm run dev` + `?mock`): permite verificar la UI
// sin el backend. No se incluye en producción (main.tsx lo importa bajo `import.meta.env.DEV`).
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';

const ROOT = '/demo';
const APP_PY = `import sys

def compute(n):
    total = n * 2
    name = "ana"
    items = [n, total, 7]
    config = {"debug": True, "retries": 3}
    result = total + len(items)
    return result

def main():
    n = 21
    value = compute(n)
    print("result", value)

if __name__ == "__main__":
    main()
`;
const FILES: Record<string, string> = {
  [`${ROOT}/app.py`]: APP_PY,
  [`${ROOT}/README.md`]: '# Demo\n\nProyecto de prueba del depurador.\n',
  [`${ROOT}/ventas.xlsx`]: '',
};

const SPRING = ['CecaDataServiceApplication:8064', 'ClienteServiceApplication:8029', 'Merchant:8080', 'NotifyServiceApplication:8081'].map((n) => ({
  id: n.split(':')[0].toLowerCase(), name: n.split(':')[0], command: './mvnw spring-boot:run', cwd: `${ROOT}/${n.split(':')[0]}`,
  env: { SPRING_PROFILES_ACTIVE: 'dev', AWS_JAVA_V1_DISABLE_DEPRECATION_ANNOUNCEMENT: 'true' }, envFile: null, port: Number(n.split(':')[1]),
  kind: 'maven', tech: 'spring', root: ROOT,
}));

let wsActive = 'demo';
let WS: any[] = [
  { id: 'demo', name: 'demo', color: 'amber', roots: [ROOT], defaultEnv: {}, openTabs: [], activeTab: null, expandedFolders: [] },
  { id: 'backend-gps', name: 'Backend GPS', color: 'emerald', roots: ['/demo', '/gps/api', '/gps/web'], defaultEnv: { AWS_PROFILE: 'dev' }, openTabs: [], activeTab: null, expandedFolders: [] },
];

const aiKeys = new Set<string>();
type Chan = { onmessage: (m: unknown) => void };
let chan: Chan | null = null;
const emit = (ev: Record<string, unknown>) => chan?.onmessage?.(ev);
const SID = 'dbg-1';
let started = false;
const installed = new Set<string>();
let line = 4;
let bpLines: number[] = [];
const caps = {
  supportsConfigurationDoneRequest: true, supportsSetVariable: true, supportsRestartFrame: false, supportsConditionalBreakpoints: true,
  supportsLogPoints: true, supportsHitConditionalBreakpoints: true, supportsExceptionInfoRequest: true,
  exceptionBreakpointFilters: [
    { filter: 'raised', label: 'Raised Exceptions', default: false },
    { filter: 'uncaught', label: 'Uncaught Exceptions', default: true },
  ],
};
const session = (state: string, message: string | null = null) =>
  emit({ type: 'session', sessionId: SID, parentId: null, name: 'app.py', adapter: 'python', state, message, capabilities: caps });
const stopAt = (l: number, reason = 'breakpoint') => {
  line = l;
  emit({ type: 'stopped', sessionId: SID, threadId: 1, reason, description: null, text: null, allThreadsStopped: true });
};
const vars: Record<number, { name: string; value: string; type?: string; variablesReference: number }[]> = {
  1: [
    { name: 'n', value: '21', type: 'int', variablesReference: 0 },
    { name: 'total', value: '42', type: 'int', variablesReference: 0 },
    { name: 'name', value: "'ana'", type: 'str', variablesReference: 0 },
    { name: 'items', value: '[21, 42, 7]', type: 'list', variablesReference: 2 },
    { name: 'config', value: "{'debug': True, 'retries': 3}", type: 'dict', variablesReference: 3 },
  ],
  2: [
    { name: '0', value: '21', type: 'int', variablesReference: 0 },
    { name: '1', value: '42', type: 'int', variablesReference: 0 },
    { name: '2', value: '7', type: 'int', variablesReference: 0 },
  ],
  3: [
    { name: "'debug'", value: 'True', type: 'bool', variablesReference: 0 },
    { name: "'retries'", value: '3', type: 'int', variablesReference: 0 },
  ],
};

const MOCK_TABLES: Record<string, unknown> = {
  '/mock/ventas.xlsx': {
    sheets: ['Ventas', 'Resumen'], sheet: 'Ventas',
    headers: ['Producto', 'Categoría', 'Unidades', 'Precio', 'Comentario largo de la fila'],
    rows: Array.from({ length: 60 }, (_, i) => ['Leche ' + (i + 1), i % 3 ? 'Lácteos' : 'Bebidas', String(10 + i), (1.5 + i / 10).toFixed(2), 'Texto bastante largo para probar el autoajuste de columnas ' + i]),
    totalRows: 60, fileSize: 12000, delimiter: null, origin: [0, 0],
    styles: [
      ...[0, 1, 2, 3, 4].map((c) => ({ r: 0, c, bg: '#1F4E78', fg: '#FFFFFF', bold: true, italic: false })),
      { r: 2, c: 2, bg: '#FFFF00', fg: null, bold: false, italic: false },
      { r: 3, c: 1, bg: '#C6EFCE', fg: '#006100', bold: false, italic: false },
      { r: 4, c: 3, bg: '#FFC7CE', fg: '#9C0006', bold: true, italic: true },
    ],
  },
};

export async function installTauriMock() {
  // Atajo de depuración en el navegador: window.__cc.{registry,debug}
  const [{ registry }, { useDebug }] = await Promise.all([import('../store/editorRegistry'), import('../store/debug')]);
  (window as unknown as Record<string, unknown>).__cc = { registry, debug: useDebug };
  if ((window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__) return;
  localStorage.setItem('cc.lastWorkspace', ROOT);
  mockWindows('main');
  mockIPC((cmd, args) => {
    const a = (args ?? {}) as Record<string, any>;
    switch (cmd) {
      case 'workspace_current':
      case 'workspace_open':
        return { root: ROOT, name: 'demo', roots: [{ path: ROOT, name: 'demo', exists: true }] };
      case 'workspace_trust_get':
      case 'workspace_trust_set':
        return cmd === 'workspace_trust_set' ? a.trusted : true;
      case 'workspace_list':
        return { workspaces: WS, activeId: wsActive };
      case 'workspace_create': {
        const d = { id: String(a.input.name).toLowerCase().replace(/[^a-z0-9]+/g, '-'), name: a.input.name, color: a.input.color ?? 'sky', roots: a.input.roots ?? [], defaultEnv: a.input.defaultEnv ?? {}, openTabs: [], activeTab: null, expandedFolders: [] };
        WS.push(d);
        return d;
      }
      case 'workspace_update': {
        const w = WS.find((x) => x.id === a.id);
        if (w) Object.assign(w, a.patch);
        return w;
      }
      case 'workspace_delete':
        WS = WS.filter((x) => x.id !== a.id);
        return null;
      case 'workspace_save_session':
        return null;
      case 'switch_workspace': {
        const w = WS.find((x) => x.id === a.workspaceId);
        if (!w) throw { kind: 'NotFound', message: 'workspace' };
        wsActive = w.id;
        const roots = w.roots.map((p: string) => ({ path: p, name: p.split('/').pop(), exists: true }));
        return { workspace: w, info: { root: w.roots[0], name: w.name, roots }, keptServices: 0 };
      }
      case 'workspace_roots':
        return [{ path: ROOT, name: 'demo', exists: true }];
      case 'fs_read_dir':
        return Object.keys(FILES).map((p) => ({ name: p.split('/').pop(), path: p, isDir: false, isSymlink: false, size: FILES[p].length, ext: p.split('.').pop() }));
      case 'fs_read_file':
        return { path: a.path, text: FILES[a.path] ?? '', isBinary: false, tooLarge: false, truncated: false };
      case 'read_tabular_file': {
        const T = MOCK_TABLES;
        const t = T[a.path as string] ?? T['/mock/ventas.xlsx'];
        return JSON.parse(JSON.stringify(t));
      }
      case 'quick_open':
        return Object.keys(FILES).map((path) => ({ path, relPath: path.replace(ROOT + '/', ''), root: '', indices: [] }));
      case 'search_global': {
        const q = String(a.query).toLowerCase();
        const matches: unknown[] = [];
        for (const [path, text] of Object.entries(FILES)) {
          text.split("\n").forEach((line, i) => {
            const at = line.toLowerCase().indexOf(q);
            if (at >= 0) matches.push({ path, relPath: path.replace(ROOT + '/', ''), root: '', line: i + 1, column: at, preview: line, matchStart: at, matchEnd: at + q.length });
          });
        }
        return { matches, truncated: false, filesSearched: Object.keys(FILES).length, cancelled: false };
      }
      case 'write_tabular_file':
      case 'write_xlsx_cells':
        return null;
      case 'fs_write_file':
        FILES[a.path] = a.text;
        return null;
      case 'git_repos':
        return { repos: [], truncated: false };
      case 'services_load':
        return SPRING;
      case 'git_repos_summary':
      case 'lsp_status':
      case 'agents_detect':
      case 'run_templates':
      case 'service_logs':
        return [];
      case 'run_configs_load':
        return { version: 1, configs: [{ id: 'cliente', name: 'ClienteServiceApplication', kind: 'springBoot', cwd: '', command: 'java', args: '', env: { AWS_JAVA_V1_DISABLE_DEPRECATION_ANNOUNCEMENT: 'true' }, envFile: null, port: 8080, showInServices: true, java: { mainClass: 'com.service.ClienteService.ClienteServiceApplication', module: 'Cliente-service', javaHome: null, vmOptions: '', activeProfiles: '', shorten: 'jar', includeProvided: false } }], fileRunners: {} };
      case 'run_java_inspect':
        return { sdks: [{ home: 'C:/jdk8', version: '1.8.0_392', label: '1.8.0_392 — jdk8' }, { home: 'C:/jdk17', version: '17.0.9', label: '17.0.9 — jdk17' }], modules: [{ dir: 'Cliente-service', name: 'Cliente-service', mains: ['com.service.ClienteService.ClienteServiceApplication'] }, { dir: 'Merchant', name: 'Merchant', mains: ['com.merchant.MerchantApplication'] }] };
      case 'run_python_inspect':
        return { interpreters: [{ path: 'C:/proj/.venv/Scripts/python.exe', label: '3.11.4 — .venv' }, { path: 'C:/Python312/python.exe', label: '3.12.1 — Python312' }] };
      case 'run_lambda_event':
        return 'C:/proj/.caesar/lambda-events/x.json';
      case 'run_detect':
        return [{ id: 'auto:users-lambda', name: 'users-lambda', command: 'python lambda_function.py', cwd: 'users-lambda', env: {}, envFile: null, port: null, kind: 'python', tech: 'python', framework: 'aws-lambda' }];
        return [];
      case 'maven_scan': {
        const mk = (dir: string, over: Record<string, unknown> = {}) => ({
          dir, name: dir, groupId: 'com.gps', version: '1.0.0-SNAPSHOT', packaging: 'jar', children: [], profiles: [], plugins: [], dependencies: [],
          springBoot: false, wrapper: false, error: null, ...over,
        });
        const sb = { groupId: 'org.springframework.boot', artifactId: 'spring-boot-maven-plugin', version: '2.7.18', prefix: 'spring-boot', goals: ['spring-boot:run', 'spring-boot:repackage', 'spring-boot:build-image', 'spring-boot:start', 'spring-boot:stop'] };
        const sf = { groupId: 'org.apache.maven.plugins', artifactId: 'maven-surefire-plugin', version: '2.22.2', prefix: 'surefire', goals: ['surefire:test'] };
        const deps = [
          { groupId: 'org.springframework.boot', artifactId: 'spring-boot-starter-web', version: '', scope: '' },
          { groupId: 'com.amazonaws', artifactId: 'aws-java-sdk-dynamodb', version: '1.12.500', scope: '' },
          { groupId: 'org.projectlombok', artifactId: 'lombok', version: '', scope: 'provided' },
          { groupId: 'junit', artifactId: 'junit', version: '4.13.2', scope: 'test' },
        ];
        return {
          root: a.root ?? ROOT,
          modules: [
            mk('CecaData', { springBoot: true, plugins: [sb], dependencies: deps }),
            mk('Cliente-service', { springBoot: true, wrapper: true, plugins: [sb, sf], dependencies: deps, profiles: [{ id: 'dev', activeByDefault: true }, { id: 'prod', activeByDefault: false }] }),
            mk('core-usersCognito-service', { springBoot: true, plugins: [sb], dependencies: deps }),
            mk('Merchant', { springBoot: true, plugins: [sb], dependencies: deps, profiles: [{ id: 'local', activeByDefault: false }] }),
            mk('libs', { packaging: 'pom', children: ['libs/common'] }),
            mk('libs/common', { name: 'common', dependencies: deps.slice(2) }),
            mk('broken', { error: 'pom.xml inválido: etiqueta sin cerrar' }),
          ],
        };
      }
      case 'maven_run': {
        const slug = String(a.req.module || 'root').replace(/[^\w.-]/g, '_');
        return { runtimeId: `maven:${slug}`, label: `Maven: ${a.req.module || 'root'} [${String(a.req.goals.join(' ')).split(' ').filter((g: string) => !g.startsWith('-')).join(' ')}]`, command: `mvn -B ${a.req.goals.join(' ')}` };
      }
      case 'build_detect':
        return a.module === 'broken-none' ? null : { tool: String(a.module).startsWith('gr') ? 'gradle' : 'maven', wrapper: a.module === 'Cliente-service' };
      case 'build_run': {
        const slug = String(a.module || 'root').replace(/[^\w.-]/g, '_');
        return { runtimeId: `build:${slug}`, label: `${a.action}: ${a.module || 'root'}`, command: `mvn -B ${a.action}` };
      }
      case 'maven_resolve_deps':
        return [
          { groupId: 'org.springframework.boot', artifactId: 'spring-boot-starter-web', version: '2.7.18', scope: 'compile' },
          { groupId: 'org.springframework', artifactId: 'spring-webmvc', version: '5.3.31', scope: 'compile' },
          { groupId: 'com.fasterxml.jackson.core', artifactId: 'jackson-databind', version: '2.13.5', scope: 'compile' },
          { groupId: 'junit', artifactId: 'junit', version: '4.13.2', scope: 'test' },
        ];
      case 'plugin:event|listen':
        return 1;
      // --- Autocompletado IA (mock: sin red) ---
      case 'completion_set_provider':
      case 'completion_cancel':
      case 'completion_open_url':
      case 'completion_key_clear':
        if (cmd === 'completion_open_url') (window as any).__lastUrl = a.url;
        if (cmd === 'completion_key_clear') aiKeys.delete(a.provider);
        return null;
      case 'completion_key_set':
        aiKeys.add(a.provider);
        return null;
      case 'completion_key_exists':
        return aiKeys.has(a.provider);
      case 'completion_test':
        return (window as any).__aiTest ?? { state: 'ready' };
      case 'completion_request':
        (window as any).__aiReqs = ((window as any).__aiReqs ?? 0) + 1;
        (window as any).__aiLast = a.request;
        return new Promise((res) => setTimeout(() => res({ provider: a.request.provider, status: (window as any).__aiStatus ?? { state: 'ready' }, text: '    return a + b\n\n\ndef sub(a, b):\n    return a - b', cancelled: false }), 60));
      case 'copilot_sign_in':
        return { status: { state: 'notSignedIn' }, device: { userCode: 'ABCD-1234', verificationUri: 'https://github.com/login/device' } };
      case 'copilot_check_status':
        return (window as any).__copilot ?? { state: 'notSignedIn' };
      case 'app_info':
        return { version: 'dev', name: 'CaesarCode' };
      case 'debug_subscribe':
        chan = a.onEvent as Chan;
        return null;
      case 'debug_install_adapter':
        installed.add(a.adapter);
        return new Promise((res) => setTimeout(() => res(`${a.adapter} instalado (mock)`), 1200));
      case 'debug_adapters':
        return [
          { id: 'python', name: 'Python (debugpy)', languages: ['python'], available: true, detail: 'python 3.12 + debugpy 1.8', install: 'pip install debugpy', experimental: false },
          { id: 'node', name: 'Node.js (js-debug)', languages: ['javascript', 'typescript'], available: true, detail: 'js-debug', install: '', experimental: false },
          { id: 'java', name: 'Java / Spring (java-debug)', languages: ['java'], available: installed.has('java'), detail: null, install: 'Instala la extensión Debugger for Java de VS Code\no define CAESAR_JAVA_DEBUG_ADAPTER.', experimental: true },
        ];
      case 'debug_status':
        return started ? [{ sessionId: SID, parentId: null, name: 'app.py', adapter: 'python', state: 'running', capabilities: caps }] : [];
      case 'debug_start': {
        started = true;
        bpLines = (a.request.breakpoints as { path: string; breakpoints: { line: number }[] }[]).flatMap((f) => f.breakpoints.map((b) => b.line));
        setTimeout(() => session('starting'), 20);
        setTimeout(() => {
          session('running');
          emit({ type: 'output', sessionId: SID, category: 'console', text: 'python -m debugpy app.py', path: null, line: null, variablesReference: 0 });
        }, 120);
        setTimeout(() => stopAt(bpLines[0] ?? 4), 500);
        return { sessionId: SID, label: 'app.py', adapter: 'python', command: 'python -m debugpy app.py' };
      }
      case 'debug_stop':
        started = false;
        setTimeout(() => emit({ type: 'terminated', sessionId: SID, exitCode: null }), 30);
        return null;
      case 'debug_set_breakpoints': {
        const bps = a.breakpoints as { line: number }[];
        return bps.map((b) => ({ path: a.path, line: b.line, verified: true, actualLine: b.line, message: null }));
      }
      case 'debug_set_exception_breakpoints':
        return null;
      case 'debug_control':
        if (a.action === 'pause') return null;
        emit({ type: 'continued', sessionId: SID, threadId: 1, allThreadsContinued: true });
        if (a.action === 'continue') {
          const next = bpLines.find((l) => l > line);
          setTimeout(() => {
            if (next) stopAt(next);
            else {
              emit({ type: 'output', sessionId: SID, category: 'stdout', text: 'result 45', path: null, line: null, variablesReference: 0 });
              started = false;
              emit({ type: 'terminated', sessionId: SID, exitCode: 0 });
            }
          }, 150);
        } else {
          setTimeout(() => stopAt(Math.min(line + 1, 8), 'step'), 120);
        }
        return null;
      case 'debug_run_to_cursor':
        setTimeout(() => stopAt(a.line, 'step'), 120);
        return null;
      case 'debug_threads':
        return { threads: [{ id: 1, name: 'MainThread' }] };
      case 'debug_stack_trace':
        return {
          stackFrames: [
            { id: 10, name: 'compute', line, column: 1, source: { name: 'app.py', path: `${ROOT}/app.py` } },
            { id: 11, name: 'main', line: 13, column: 1, source: { name: 'app.py', path: `${ROOT}/app.py` } },
            { id: 12, name: '<module>', line: 17, column: 1, source: { name: 'app.py', path: `${ROOT}/app.py` } },
          ],
        };
      case 'debug_scopes':
        return { scopes: [{ name: 'Locals', variablesReference: 1 }, { name: 'Globals', variablesReference: 4, expensive: true }] };
      case 'debug_variables':
        return { variables: vars[a.variablesReference] ?? [] };
      case 'debug_set_variable': {
        const v = vars[a.variablesReference]?.find((x) => x.name === a.name);
        if (v) v.value = a.value;
        return { value: a.value };
      }
      case 'debug_evaluate': {
        const e = String(a.expression).trim();
        const hit = vars[1].find((v) => v.name === e);
        if (hit) return { result: hit.value, type: hit.type, variablesReference: hit.variablesReference };
        if (e === 'n * 2') return { result: '42', type: 'int', variablesReference: 0 };
        throw new Error(`NameError: name '${e}' is not defined`);
      }
      case 'debug_exception_info':
        return {};
      case 'decompile_status':
        return { javaFound: true, cfrInstalled: false, cfrPath: '' };
      case 'compose_list':
        return [{
          file: `${ROOT}/docker-compose.yml`, dir: ROOT,
          services: [
            { name: 'postgres', state: 'running', status: 'Up 2 hours' },
            { name: 'localstack', state: 'exited', status: 'Exited (0) 1 hour ago' },
          ],
        }];
      case 'profiles_detect':
        return { spring: ['dev', 'prod'], aws: ['default', 'dev'] };
      case 'companion_apps':
        return { caesarApi: false, caesarDb: true };
      case 'services_set_profiles':
      case 'lsp_restart':
      case 'compose_action':
      case 'open_deep_link':
        return null;
      default:
        console.info('[mock] comando sin simular:', cmd, args);
        return null;
    }
  });
}
