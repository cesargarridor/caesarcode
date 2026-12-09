import { useEffect, useMemo, useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { ChevronDown, Copy, FolderOpen, Plus, Trash2 } from 'lucide-react';
import { Modal } from '../ui/Modal';
import { Button } from '../ui/Button';
import { IconButton } from '../ui/IconButton';
import { Select } from '../ui/Select';
import { TextInput } from '../ui/TextInput';
import { ContextMenu, type MenuItem } from '../ui/ContextMenu';
import { EnvEditor, envFromRows, rowsFromEnv, type EnvRow } from '../ui/EnvEditor';
import { TechIcon } from './TechIcon';
import { splitSelId, techForRunKind, useRunConfigStore } from '../../store/runConfigs';
import { useEditor } from '../../store/editor';
import { useUi } from '../../store/ui';
import { useWorkspace } from '../../store/workspace';
import { dirname, isSameOrInside, relativeTo, rootFor } from '../../lib/paths';
import { joinBase, PathField } from '../ui/PathField';
import { commandForScript, SCRIPT_FILTERS } from '../../lib/scriptCommand';
import { toMessage } from '../../lib/errors';
import { uniqueId } from '../../lib/slug';
import { runJavaInspect, runLambdaEvent, runPythonInspect } from '../../lib/ipc';
import type { JavaInspect, JavaRun, PyTargetType, PythonInspect, PythonRun, RunConfig, RunKind, RunTemplate, ServiceConfig, ShortenCommand } from '../../lib/types';

const EMPTY_JAVA: JavaRun = { mainClass: '', module: '', javaHome: null, vmOptions: '', activeProfiles: '', shorten: 'jar', includeProvided: false };
const EMPTY_PY: PythonRun = { interpreter: null, targetType: 'script', target: '', handler: 'lambda_handler', awsProfile: '', awsRegion: '', addContentRoots: true, addSourceRoots: true };
const PY_TARGETS: { value: PyTargetType; label: string }[] = [
  { value: 'script', label: 'Script path' },
  { value: 'module', label: 'Module name' },
  { value: 'lambda', label: 'AWS Lambda (handler)' },
];
const SHORTEN_OPTIONS: { value: ShortenCommand; label: string }[] = [
  { value: 'jar', label: 'JAR manifest — java -cp classpath.jar className [args]' },
  { value: 'argfile', label: '@argfile (Java 9+) — java @argfile className [args]' },
  { value: 'none', label: 'none — java -cp a;b;c className [args]' },
];

interface Draft {
  /** Clave local estable del borrador. */
  key: string;
  /** Id persistido; `null` = nueva (se genera del nombre al guardar). */
  id: string | null;
  /** Raíz del workspace donde vive (o vivirá) la config. */
  root: string;
  name: string;
  kind: RunKind;
  cwd: string;
  command: string;
  args: string;
  env: EnvRow[];
  envFile: string;
  port: string;
  showInServices: boolean;
  /** Spring Boot estilo IntelliJ; `null` = comando libre. */
  java: JavaRun | null;
  /** Python/Lambda estilo PyCharm; `null` = comando libre. */
  python: PythonRun | null;
  /** Servicio autodetectado del que nace (se oculta de Auto-detected). */
  detectedId: string | null;
}

const KIND_LABELS: Record<RunKind, string> = {
  springBoot: 'Spring Boot',
  python: 'Python',
  node: 'Node/TypeScript',
  go: 'Go',
  rust: 'Rust',
  shell: 'Custom Shell',
};
const KIND_OPTIONS = (Object.keys(KIND_LABELS) as RunKind[]).map((value) => ({ value, label: KIND_LABELS[value] }));

let keySeq = 0;
const newKey = () => `d${++keySeq}`;

const fromConfig = (c: RunConfig, root: string): Draft => ({
  key: newKey(),
  id: c.id,
  root,
  name: c.name,
  kind: c.kind,
  cwd: c.cwd,
  command: c.command,
  args: c.args,
  env: rowsFromEnv(c.env),
  envFile: c.envFile ?? '',
  port: c.port != null ? String(c.port) : '',
  showInServices: c.showInServices,
  java: c.java ?? null,
  python: c.python ?? null,
  detectedId: c.detectedId ?? null,
});

const fromTemplate = (t: RunTemplate, root: string): Draft => ({
  ...fromConfig(t.config, root),
  id: null,
  name: t.label,
  java: t.kind === 'springBoot' ? { ...EMPTY_JAVA } : null,
  python: t.kind === 'python' ? { ...EMPTY_PY } : null,
  detectedId: null,
});

/** Convierte un servicio autodetectado (lambda) en un borrador editable; el resto queda como comando libre. */
const fromDetected = (d: ServiceConfig, root: string): Draft => {
  const toks = (d.command.match(/"[^"]*"|\S+/g) ?? []).map((t) => t.replace(/^"|"$/g, ''));
  const file = toks.slice(1).find((t) => t.toLowerCase().endsWith('.py'));
  const isLambda = d.framework === 'aws-lambda' && !!file;
  const base: Draft = {
    key: newKey(), id: null, root, name: d.name, kind: d.kind === 'python' ? 'python' : 'shell', cwd: d.cwd, command: d.command, args: '',
    env: rowsFromEnv(d.env), envFile: d.envFile ?? '', port: d.port != null ? String(d.port) : '', showInServices: true,
    java: null, python: null, detectedId: d.id,
  };
  if (!isLambda) return base;
  const ip = toks[0] && /[\\/]/.test(toks[0]) ? (/^([/\\]|[a-zA-Z]:)/.test(toks[0]) ? toks[0] : `${d.cwd ? d.cwd + '/' : ''}${toks[0]}`.replace(/\\/g, '/')) : null;
  return { ...base, command: 'python', python: { ...EMPTY_PY, interpreter: ip, targetType: 'lambda', target: `${d.cwd ? d.cwd + '/' : ''}${file}` } };
};

const badRel = (p: string) => /^([/\\]|[a-zA-Z]:)/.test(p) || p.split(/[\\/]/).some((s) => s === '..');

function validate(d: Draft): string | null {
  if (!d.name.trim()) return 'El nombre es obligatorio';
  if (d.java) {
    if (!d.java.mainClass.trim()) return 'Elige la clase principal (Main class)';
  } else if (d.python) {
    if (!d.python.target.trim()) return d.python.targetType === 'module' ? 'Indica el módulo a ejecutar' : 'Indica el script o archivo de la lambda';
    if (d.python.targetType !== 'module' && badRel(d.python.target.trim())) return 'El script debe ser relativo al workspace (sin "..")';
    if (d.python.targetType === 'lambda' && !d.python.handler.trim()) return 'Indica el handler (p. ej. lambda_handler)';
  } else if (!d.command.trim()) return 'El comando es obligatorio';
  if (badRel(d.cwd.trim())) return 'El directorio debe ser relativo al workspace (sin "..")';
  if (d.envFile.trim() && badRel(d.envFile.trim())) return 'El archivo .env debe ser relativo (sin "..")';
  if (d.port.trim() !== '') {
    const n = Number(d.port);
    if (!Number.isInteger(n) || n < 1 || n > 65535) return 'Puerto inválido (1-65535)';
  }
  return null;
}

function Field({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <label className="block">
      <span className="mb-1 block text-ui text-muted">{label}</span>
      {children}
    </label>
  );
}

/** Formulario Spring Boot como el de IntelliJ: JDK, -cp módulo, clase main, perfiles, VM options y shorten command line. */
function JavaForm({ j, info, onChange, onModule }: { j: JavaRun; info: JavaInspect | undefined; onChange: (p: Partial<JavaRun>) => void; onModule: (dir: string) => void }) {
  const sdkOptions = [{ value: '', label: 'Predeterminado (JAVA_HOME / PATH)' }, ...(info?.sdks ?? []).map((s) => ({ value: s.home, label: s.label }))];
  if (j.javaHome && !sdkOptions.some((o) => o.value === j.javaHome)) sdkOptions.push({ value: j.javaHome, label: j.javaHome });
  const modOptions = [{ value: '', label: '(raíz del proyecto)' }, ...(info?.modules ?? []).filter((m) => m.dir !== '').map((m) => ({ value: m.dir, label: m.name }))];
  if (j.module && !modOptions.some((o) => o.value === j.module)) modOptions.push({ value: j.module, label: j.module });
  const mains = info?.modules.find((m) => m.dir === j.module)?.mains ?? [];
  return (
    <div className="space-y-3 rounded-lg border border-border p-3">
      <div className="grid grid-cols-2 gap-3">
        <div>
          <span className="mb-1 block text-ui text-muted">JDK</span>
          <Select<string> ariaLabel="JDK" value={j.javaHome ?? ''} options={sdkOptions} onChange={(v) => onChange({ javaHome: v || null })} />
        </div>
        <div>
          <span className="mb-1 block text-ui text-muted">-cp (módulo)</span>
          <Select<string> ariaLabel="Módulo" value={j.module} options={modOptions} onChange={onModule} />
        </div>
      </div>
      <Field label="Main class">
        <TextInput
          className="font-mono"
          list="cc-java-mains"
          value={j.mainClass}
          onChange={(e) => onChange({ mainClass: e.target.value })}
          placeholder="com.example.Application"
        />
        <datalist id="cc-java-mains">
          {mains.map((m) => (
            <option key={m} value={m} />
          ))}
        </datalist>
      </Field>
      <div className="grid grid-cols-2 gap-3">
        <Field label="Active profiles">
          <TextInput className="font-mono" value={j.activeProfiles} onChange={(e) => onChange({ activeProfiles: e.target.value })} placeholder="dev,local" />
        </Field>
        <Field label="VM options">
          <TextInput className="font-mono" value={j.vmOptions} onChange={(e) => onChange({ vmOptions: e.target.value })} placeholder="-Xmx512m -Dkey=value" />
        </Field>
      </div>
      <div>
        <span className="mb-1 block text-ui text-muted">Shorten command line</span>
        <Select<ShortenCommand> ariaLabel="Shorten command line" value={j.shorten} options={SHORTEN_OPTIONS} onChange={(v) => onChange({ shorten: v })} />
      </div>
      <label className="flex cursor-pointer items-center gap-2 text-ui-lg text-fg">
        <input type="checkbox" className="accent-accent" checked={j.includeProvided} onChange={(e) => onChange({ includeProvided: e.target.checked })} />
        Add dependencies with "provided" scope to classpath
      </label>
      <p className="text-[11px] text-muted">Al ejecutar se compila el módulo con Maven o Gradle (wrapper local primero) y se lanza java -cp … Main, igual que IntelliJ.</p>
    </div>
  );
}

/** Formulario Python estilo PyCharm: intérprete, script/módulo/lambda, handler, credenciales AWS y PYTHONPATH. */
function PythonForm({ p, info, root, name, onChange, onPick }: { p: PythonRun; info: PythonInspect | undefined; root: string; name: string | null; onChange: (x: Partial<PythonRun>) => void; onPick: () => void }) {
  const interpOptions = [{ value: '', label: 'Automático (.venv del proyecto o python del sistema)' }, ...(info?.interpreters ?? []).map((i) => ({ value: i.path, label: i.label }))];
  if (p.interpreter && !interpOptions.some((o) => o.value === p.interpreter)) interpOptions.push({ value: p.interpreter, label: p.interpreter });
  const isLambda = p.targetType === 'lambda';
  const editEvent = async () => {
    if (!name) return;
    try {
      const path = await runLambdaEvent(root, name);
      await useEditor.getState().openFile(path);
      useRunConfigStore.getState().closeEditor();
    } catch (e) {
      useUi.getState().pushToast(toMessage(e));
    }
  };
  return (
    <div className="space-y-3 rounded-lg border border-border p-3">
      <div>
        <span className="mb-1 block text-ui text-muted">Python interpreter</span>
        <div className="flex gap-1">
          <div className="min-w-0 flex-1">
            <Select<string> ariaLabel="Intérprete" value={p.interpreter ?? ''} options={interpOptions} onChange={(v) => onChange({ interpreter: v || null })} />
          </div>
          <IconButton
            label="Elegir intérprete (python.exe)"
            className="h-7 w-7 border border-border"
            onClick={() => {
              void open({ directory: false, multiple: false, title: 'Intérprete de Python' })
                .then((sel) => {
                  if (typeof sel === 'string') onChange({ interpreter: sel });
                })
                .catch((e) => useUi.getState().pushToast(toMessage(e)));
            }}
          >
            <FolderOpen size={14} />
          </IconButton>
        </div>
      </div>
      <div className="grid grid-cols-[170px_1fr] gap-3">
        <div>
          <span className="mb-1 block text-ui text-muted">Ejecutar</span>
          <Select<PyTargetType> ariaLabel="Tipo de destino" value={p.targetType} options={PY_TARGETS} onChange={(v) => onChange({ targetType: v })} />
        </div>
        <Field label={p.targetType === 'module' ? 'Module name' : p.targetType === 'lambda' ? 'Archivo de la lambda' : 'Script path'}>
          <div className="flex gap-1">
            <TextInput
              className="font-mono"
              value={p.target}
              onChange={(e) => onChange({ target: e.target.value })}
              placeholder={p.targetType === 'module' ? 'paquete.modulo' : 'servicio/lambda_function.py'}
            />
            {p.targetType !== 'module' && (
              <IconButton label="Elegir archivo" onClick={onPick} className="h-7 w-7 border border-border">
                <FolderOpen size={14} />
              </IconButton>
            )}
          </div>
        </Field>
      </div>
      {isLambda && (
        <div className="grid grid-cols-[1fr_auto] items-end gap-3">
          <Field label="Handler (función)">
            <TextInput className="font-mono" value={p.handler} onChange={(e) => onChange({ handler: e.target.value })} placeholder="lambda_handler" />
          </Field>
          <Button onClick={() => void editEvent()} disabled={!name} title={name ? 'Abre .caesar/lambda-events/' + name + '.json' : 'Guarda la configuración primero'}>
            Editar Event
          </Button>
        </div>
      )}
      <div className="grid grid-cols-2 gap-3">
        <Field label="AWS profile (AWS_PROFILE)">
          <TextInput className="font-mono" value={p.awsProfile} onChange={(e) => onChange({ awsProfile: e.target.value })} placeholder="default" />
        </Field>
        <Field label="AWS region">
          <TextInput className="font-mono" value={p.awsRegion} onChange={(e) => onChange({ awsRegion: e.target.value })} placeholder="eu-west-1" />
        </Field>
      </div>
      <div className="space-y-1">
        <label className="flex cursor-pointer items-center gap-2 text-ui-lg text-fg">
          <input type="checkbox" className="accent-accent" checked={p.addContentRoots} onChange={(e) => onChange({ addContentRoots: e.target.checked })} />
          Add content roots to PYTHONPATH
        </label>
        <label className="flex cursor-pointer items-center gap-2 text-ui-lg text-fg">
          <input type="checkbox" className="accent-accent" checked={p.addSourceRoots} onChange={(e) => onChange({ addSourceRoots: e.target.checked })} />
          Add source roots to PYTHONPATH
        </label>
      </div>
      {isLambda && <p className="text-[11px] text-muted">Se ejecuta con un runner local que simula el contexto de AWS Lambda. El evento se edita en .caesar/lambda-events.</p>}
    </div>
  );
}

export function RunConfigModal() {
  const root = useWorkspace((s) => s.root);
  const files = useRunConfigStore((s) => s.files);
  const roots = useWorkspace((s) => s.roots).filter((r) => r.exists);
  const multi = roots.length > 1;
  const templates = useRunConfigStore((s) => s.templates);
  const focusId = useRunConfigStore((s) => s.editor.focusId);
  const detectedSel = useRunConfigStore((s) => s.editor.detected);
  const detectedAll = useRunConfigStore((s) => s.detected);
  const save = useRunConfigStore((s) => s.save);
  const closeEditor = useRunConfigStore((s) => s.closeEditor);

  const [init] = useState(() => {
    const list = roots.flatMap((r) => (files[r.path]?.configs ?? []).map((c) => fromConfig(c, r.path)));
    const f = focusId ? splitSelId(focusId, root) : null;
    const ds = detectedSel ? splitSelId(detectedSel, root) : null;
    const det = ds ? detectedAll.find((c) => c.id === ds.id && c.root === ds.root) : undefined;
    if (det && ds?.root) {
      const d = fromDetected(det, ds.root);
      return { list: [...list, d], key: d.key };
    }
    return { list, key: (list.find((d) => f && d.id === f.id && d.root === f.root) ?? list[0])?.key ?? null };
  });
  const [drafts, setDrafts] = useState<Draft[]>(init.list);
  const [selKey, setSelKey] = useState<string | null>(init.key);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  const current = drafts.find((d) => d.key === selKey) ?? null;
  const envBase = (() => {
    const b = current?.root ?? root;
    if (!b || !current) return null;
    const dir = current.cwd.trim() || (current.python ? dirname(current.python.target) : "");
    return joinBase(b, dir);
  })();
  const [inspect, setInspect] = useState<Record<string, JavaInspect>>({});
  const [pyInspect, setPyInspect] = useState<Record<string, PythonInspect>>({});
  const needPy = current?.python ? current.root : null;
  useEffect(() => {
    if (!needPy || pyInspect[needPy]) return;
    runPythonInspect(needPy)
      .then((i) => setPyInspect((m) => ({ ...m, [needPy]: i })))
      .catch(() => undefined);
  }, [needPy, pyInspect]);
  const needInspect = current?.kind === 'springBoot' ? current.root : null;
  useEffect(() => {
    if (!needInspect || inspect[needInspect]) return;
    runJavaInspect(needInspect)
      .then((i) => setInspect((m) => ({ ...m, [needInspect]: i })))
      .catch(() => undefined);
  }, [needInspect, inspect]);
  const info = needInspect ? inspect[needInspect] : undefined;
  const patch = (p: Partial<Draft>) =>
    setDrafts((list) => list.map((d) => (d.key === selKey ? { ...d, ...p } : d)));
  const patchPy = (p: Partial<PythonRun>) =>
    setDrafts((list) => list.map((d) => (d.key === selKey && d.python ? { ...d, python: { ...d.python, ...p } } : d)));
  const pickScript = async () => {
    const base = current?.root ?? root;
    if (!base) return;
    try {
      const sel = await open({ directory: false, multiple: false, defaultPath: base, title: 'Archivo Python', filters: [{ name: 'Python', extensions: ['py'] }] });
      if (typeof sel !== 'string') return;
      if (!isSameOrInside(base, sel)) {
        setError('El archivo debe estar dentro del workspace');
        return;
      }
      setError(null);
      patchPy({ target: relativeTo(base, sel).replace(/\\/g, '/') });
    } catch (e) {
      useUi.getState().pushToast(toMessage(e));
    }
  };
  const patchJava = (p: Partial<JavaRun>) =>
    setDrafts((list) => list.map((d) => (d.key === selKey && d.java ? { ...d, java: { ...d.java, ...p } } : d)));
  // Al elegir módulo, propone su clase Spring (si aún no hay main) y el JDK más reciente si no hay ninguno.
  const pickModule = (dir: string) => {
    const mod = info?.modules.find((m) => m.dir === dir);
    patchJava({ module: dir, ...(mod && mod.mains.length > 0 && !mod.mains.includes(current?.java?.mainClass ?? '') ? { mainClass: mod.mains[0] } : {}) });
  };

  // Raíz por defecto de una config nueva: la del borrador seleccionado, si no la del archivo activo, si no la primaria.
  const defaultRoot = (): string => {
    if (current) return current.root;
    const ed = useEditor.getState();
    const active = ed.active && ed.tabs.some((t) => t.path === ed.active) ? ed.active : null;
    return (active && rootFor(roots, active)?.path) || root || roots[0]?.path || '';
  };

  const add = (d: Draft) => {
    setDrafts((list) => [...list, d]);
    setSelKey(d.key);
    setError(null);
  };

  const templateItems = useMemo<MenuItem[]>(
    () => templates.map((t) => ({ label: t.label, onSelect: () => add(fromTemplate(t, defaultRoot())) })),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [templates, current?.root],
  );

  const duplicate = () => {
    if (!current) return;
    add({ ...current, key: newKey(), id: null, name: `${current.name} (copia)`, env: current.env.map((r) => ({ ...r })) });
  };

  const remove = async () => {
    if (!current) return;
    const choice = await useUi.getState().ask('Eliminar configuración', `¿Eliminar "${current.name || 'sin nombre'}"? Se aplica al guardar.`, [
      { label: 'Cancelar', value: 'cancel' },
      { label: 'Eliminar', value: 'delete', variant: 'danger' },
    ]);
    if (choice !== 'delete') return;
    const i = drafts.findIndex((d) => d.key === current.key);
    const rest = drafts.filter((d) => d.key !== current.key);
    setDrafts(rest);
    setSelKey(rest[Math.min(i, rest.length - 1)]?.key ?? null);
    setError(null);
  };

  const changeKind = (kind: RunKind) => {
    if (!current) return;
    const prev = templates.find((t) => t.kind === current.kind)?.config;
    const next = templates.find((t) => t.kind === kind)?.config;
    const p: Partial<Draft> = {
      kind,
      java: kind === 'springBoot' && current.id === null ? { ...EMPTY_JAVA } : kind === 'springBoot' ? current.java : null,
      python: kind === 'python' ? (current.python ?? (current.id === null ? { ...EMPTY_PY } : null)) : null,
    };
    if (p.python && current.id === null && !current.python) p.command = 'python';
    // Config nueva: rellena command/args/puerto de la plantilla si no se han tocado.
    if (current.id === null && next) {
      const untouched = (!current.command.trim() && !current.args.trim()) || (prev && current.command === prev.command && current.args === prev.args);
      if (untouched) {
        p.command = next.command;
        p.args = next.args;
        if (current.port.trim() === '' || (prev?.port != null && current.port === String(prev.port))) {
          p.port = next.port != null ? String(next.port) : '';
        }
      }
      if (!current.name.trim() || current.name === KIND_LABELS[current.kind]) p.name = KIND_LABELS[kind];
    }
    patch(p);
  };

  const pickCwd = async () => {
    const base = current?.root ?? root;
    if (!base) return;
    try {
      const sel = await open({ directory: true, multiple: false, defaultPath: base, title: 'Directorio de trabajo' });
      if (typeof sel !== 'string') return;
      if (!isSameOrInside(base, sel)) {
        const msg = 'La carpeta debe estar dentro del workspace';
        setError(msg);
        useUi.getState().pushToast(msg);
        return;
      }
      setError(null);
      patch({ cwd: relativeTo(base, sel) });
    } catch (e) {
      useUi.getState().pushToast(toMessage(e));
    }
  };

  const submit = async () => {
    for (const d of drafts) {
      const err = validate(d);
      if (err) {
        setSelKey(d.key);
        setError(err);
        return;
      }
    }
    // Ids: los existentes se conservan; los nuevos se generan del nombre (slug, sin ':') y son únicos POR raíz.
    const byRoot = new Map<string, RunConfig[]>();
    for (const r of Object.keys(files)) if ((files[r]?.configs.length ?? 0) > 0) byRoot.set(r, []);
    for (const d of drafts) if (!byRoot.has(d.root)) byRoot.set(d.root, []);
    for (const [r, list] of byRoot) {
      const mine = drafts.filter((d) => d.root === r);
      const used = new Set(mine.filter((d) => d.id !== null).map((d) => d.id as string));
      for (const d of mine) {
        list.push({
          id: d.id ?? uniqueId((d.detectedId ?? d.name).replace(/^auto:/, ''), used, 'run'),
          name: d.name.trim(),
          kind: d.kind,
          cwd: d.cwd.trim().replace(/^\.?[/\\]+|[/\\]+$/g, ''),
          command: d.java ? 'java' : d.python ? 'python' : d.command.trim(),
          args: d.args,
          java: d.java ? { ...d.java, mainClass: d.java.mainClass.trim(), javaHome: d.java.javaHome || null } : null,
          python: d.python ? { ...d.python, target: d.python.target.trim(), handler: d.python.handler.trim(), interpreter: d.python.interpreter || null } : null,
          detectedId: d.detectedId,
          env: envFromRows(d.env),
          envFile: d.envFile.trim() || null,
          port: d.port.trim() === '' ? null : Number(d.port),
          showInServices: d.showInServices,
        });
      }
    }
    setSaving(true);
    let ok = true;
    for (const [r, configs] of byRoot) {
      ok = (await save(r, { ...(files[r] ?? { version: 1, fileRunners: {} }), configs })) && ok;
    }
    setSaving(false);
    if (ok) closeEditor();
  };

  return (
    <Modal title="Configuraciones de ejecución" onClose={closeEditor} width={780}>
      <div className="flex gap-3">
        <div className="flex w-52 shrink-0 flex-col gap-2">
          <div className="flex items-center gap-1">
            <Button
              className="flex-1"
              onClick={(e) => {
                const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
                setMenu({ x: r.left, y: r.bottom + 2 });
              }}
              aria-haspopup="menu"
            >
              <Plus size={13} /> Nuevo <ChevronDown size={11} className="text-muted" />
            </Button>
            <IconButton label="Duplicar" onClick={duplicate} disabled={!current} className="h-7 w-7 border border-border">
              <Copy size={13} />
            </IconButton>
            <IconButton label="Eliminar" onClick={() => void remove()} disabled={!current} className="h-7 w-7 border border-border">
              <Trash2 size={13} />
            </IconButton>
          </div>
          <ul role="listbox" aria-label="Configuraciones" className="min-h-[220px] flex-1 overflow-auto rounded border border-border">
            {drafts.map((d) => (
              <li
                key={d.key}
                role="option"
                aria-selected={d.key === selKey}
                onClick={() => {
                  setSelKey(d.key);
                  setError(null);
                }}
                className={`flex cursor-pointer items-center gap-2 px-2 py-1.5 text-ui-lg ${
                  d.key === selKey ? 'bg-hover text-accent' : 'text-fg hover:bg-hover'
                }`}
              >
                <TechIcon tech={techForRunKind(d.kind)} />
                <span className="min-w-0 flex-1 truncate">{d.name.trim() || 'Sin nombre'}</span>
                {multi && <span className="max-w-[40%] truncate font-mono text-[10px] text-faint">{roots.find((r) => r.path === d.root)?.name}</span>}
                {d.id === null && <span className="font-mono text-[10px] text-muted">nuevo</span>}
              </li>
            ))}
            {drafts.length === 0 && <li className="px-2 py-3 text-ui text-muted">Sin configuraciones. Crea una con Nuevo.</li>}
          </ul>
        </div>

        <form
          className="min-w-0 flex-1 space-y-3"
          onSubmit={(e) => {
            e.preventDefault();
            void submit();
          }}
        >
          {current ? (
            <>
              <div className="grid grid-cols-2 gap-3">
                <Field label="Nombre">
                  <TextInput value={current.name} onChange={(e) => patch({ name: e.target.value })} placeholder="API dev" />
                </Field>
                <div>
                  <span className="mb-1 block text-ui text-muted">Tipo</span>
                  <Select<RunKind> ariaLabel="Tipo" value={current.kind} options={KIND_OPTIONS} onChange={changeKind} />
                </div>
              </div>
              {multi && (
                <div>
                  <span className="mb-1 block text-ui text-muted">Proyecto (raíz)</span>
                  {current.id === null ? (
                    <Select<string>
                      ariaLabel="Proyecto"
                      value={current.root}
                      options={roots.map((r) => ({ value: r.path, label: r.name }))}
                      onChange={(r) => patch({ root: r, cwd: '' })}
                    />
                  ) : (
                    <div className="truncate rounded-lg border border-border px-2 py-1 text-ui-lg text-muted" title={current.root}>
                      {roots.find((r) => r.path === current.root)?.name ?? current.root}
                    </div>
                  )}
                </div>
              )}
              {current.java ? (
                <JavaForm j={current.java} info={info} onChange={patchJava} onModule={pickModule} />
              ) : current.python ? (
                <PythonForm
                  p={current.python}
                  info={pyInspect[current.root]}
                  root={current.root}
                  name={current.id}
                  onChange={patchPy}
                  onPick={() => void pickScript()}
                />
              ) : current.kind === 'python' ? (
                <button
                  type="button"
                  className="text-left text-ui text-accent hover:underline"
                  onClick={() => patch({ python: { ...EMPTY_PY }, command: 'python' })}
                >
                  Pasar a configuración tipo PyCharm (intérprete, script/módulo/lambda, AWS…)
                </button>
              ) : current.kind === 'springBoot' ? (
                <button
                  type="button"
                  className="text-left text-ui text-accent hover:underline"
                  onClick={() => patch({ java: { ...EMPTY_JAVA }, command: 'java' })}
                >
                  Pasar a configuración tipo IntelliJ (JDK, módulo, clase main, perfiles…)
                </button>
              ) : null}
              <Field label="Working Directory (relativo al proyecto)">
                <div className="flex gap-1">
                  <TextInput className="font-mono" value={current.cwd} onChange={(e) => patch({ cwd: e.target.value })} placeholder={current.python ? '(carpeta del script)' : '(raíz)'} />
                  <IconButton label="Elegir carpeta" onClick={() => void pickCwd()} className="h-7 w-7 border border-border">
                    <FolderOpen size={14} />
                  </IconButton>
                </div>
              </Field>
              <div className="grid grid-cols-2 gap-3">
                {!current.java && !current.python && (
                  <Field label="Comando / Entrypoint">
                    <PathField value={current.command} onChange={(command) => patch({ command })} base={envBase} title="Script a ejecutar" filters={SCRIPT_FILTERS} transform={commandForScript} placeholder="npm run dev" />
                  </Field>
                )}
                {!(current.python?.targetType === 'lambda') && (
                <Field label={current.java ? 'Program arguments' : current.python ? 'Parameters' : 'Argumentos'}>
                  <TextInput className="font-mono" value={current.args} onChange={(e) => patch({ args: e.target.value })} placeholder="--port 3000" />
                </Field>
                )}
              </div>
              <EnvEditor rows={current.env} onRows={(env) => patch({ env })} envFile={current.envFile} onEnvFile={(envFile) => patch({ envFile })} baseDir={envBase} />
              <div className="grid grid-cols-2 items-end gap-3">
                <Field label="Puerto esperado">
                  <TextInput
                    className="font-mono"
                    inputMode="numeric"
                    value={current.port}
                    onChange={(e) => patch({ port: e.target.value.replace(/[^0-9]/g, '') })}
                    placeholder="3000"
                  />
                </Field>
                <label className="flex h-7 cursor-pointer items-center gap-2 text-ui-lg text-fg">
                  <input
                    type="checkbox"
                    className="accent-accent"
                    checked={current.showInServices}
                    onChange={(e) => patch({ showInServices: e.target.checked })}
                  />
                  Mostrar en panel Services
                </label>
              </div>
            </>
          ) : (
            <p className="py-10 text-center text-ui text-muted">Selecciona una configuración o crea una nueva.</p>
          )}
          {error && <p className="text-ui text-stop-text">{error}</p>}
          <div className="flex items-center justify-between gap-2 pt-1">
            <span className="text-[11px] text-muted">Los cambios se aplican al pulsar Guardar.</span>
            <div className="flex gap-2">
              <Button onClick={closeEditor}>Cancelar</Button>
              <Button type="submit" variant="primary" disabled={saving}>
                Guardar
              </Button>
            </div>
          </div>
        </form>
      </div>
      {menu && <ContextMenu x={menu.x} y={menu.y} items={templateItems} onClose={() => setMenu(null)} />}
    </Modal>
  );
}
