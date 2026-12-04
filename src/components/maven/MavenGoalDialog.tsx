import { useMemo, useState } from 'react';
import { Modal } from '../ui/Modal';
import { Button } from '../ui/Button';
import { TextInput } from '../ui/TextInput';
import { commandPreview, invalidToken, moduleKey, profileArgs, splitGoalInput } from '../../lib/maven';
import { useMaven } from '../../store/maven';

interface Props {
  root: string;
  dir: string;
  initialGoals?: string;
  onClose: () => void;
}

/** «Run Maven Goal…»: campo libre + perfiles, Skip tests y Offline (como el diálogo de IntelliJ). */
export function MavenGoalDialog({ root, dir, initialGoals, onClose }: Props) {
  const m = useMaven();
  const mod = m.projects[root]?.find((x) => x.dir === dir);
  const k = moduleKey(root, dir);
  const recent = m.recent[k] ?? [];
  const [goals, setGoals] = useState(initialGoals ?? recent[0] ?? 'clean install');
  const [skipTests, setSkip] = useState(m.skipTests);
  const [offline, setOffline] = useState(m.offline);
  const [overrides, setOverrides] = useState<Record<string, boolean>>(m.profiles[k] ?? {});

  const bad = invalidToken(goals);
  const profiles = useMemo(() => profileArgs(mod?.profiles ?? [], overrides), [mod, overrides]);
  const preview = commandPreview({ module: dir, goals: [goals], profiles, skipTests, offline }, mod?.wrapper ? './mvnw' : 'mvn');
  const submit = () => {
    if (bad !== null) return;
    for (const p of mod?.profiles ?? []) m.setProfile(root, dir, p.id, overrides[p.id] ?? p.activeByDefault);
    void m.run(root, dir, [goals], { skipTests, offline });
    onClose();
  };

  return (
    <Modal title={`Run Maven Goal — ${mod?.name ?? (dir || 'root')}`} onClose={onClose} width={520}>
      <form
        className="flex flex-col gap-3"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <label className="flex flex-col gap-1 text-ui text-muted">
          Goals y argumentos
          <TextInput value={goals} onChange={(e) => setGoals(e.target.value)} placeholder="clean install -DskipTests" aria-invalid={bad !== null} aria-describedby="mvn-goal-err" className="font-mono" />
          <span id="mvn-goal-err" className={`min-h-[16px] text-[11px] ${bad ? 'text-stop-text' : 'text-muted'}`}>
            {bad === '' ? 'Indica al menos un goal o fase.' : bad ? `Carácter no permitido en «${bad}» (sin comillas ni & | ; < > $).` : 'Separa con espacios: fases, plugin:goal y -Dpropiedad=valor.'}
          </span>
        </label>
        {recent.length > 0 && (
          <div className="flex flex-wrap items-center gap-1.5" aria-label="Recientes">
            <span className="text-ui text-muted">Recientes</span>
            {recent.slice(0, 6).map((g) => (
              <button key={g} type="button" onClick={() => setGoals(g)} className="rounded-full border border-border-strong px-2 py-0.5 font-mono text-[11px] text-muted outline-none hover:bg-hover hover:text-fg focus-visible:ring-1 focus-visible:ring-accent">
                {g}
              </button>
            ))}
          </div>
        )}
        {(mod?.profiles.length ?? 0) > 0 && (
          <fieldset className="flex flex-wrap items-center gap-x-4 gap-y-1">
            <legend className="sr-only">Perfiles</legend>
            <span className="text-ui text-muted">Perfiles (-P)</span>
            {mod!.profiles.map((p) => (
              <label key={p.id} className="flex items-center gap-1.5 text-ui-lg text-fg">
                <input type="checkbox" checked={overrides[p.id] ?? p.activeByDefault} onChange={(e) => setOverrides((o) => ({ ...o, [p.id]: e.target.checked }))} className="accent-[rgb(var(--cc-accent))]" />
                {p.id}
              </label>
            ))}
          </fieldset>
        )}
        <div className="flex gap-4">
          <label className="flex items-center gap-1.5 text-ui-lg text-fg">
            <input type="checkbox" checked={skipTests} onChange={(e) => setSkip(e.target.checked)} className="accent-[rgb(var(--cc-accent))]" />
            Skip tests
          </label>
          <label className="flex items-center gap-1.5 text-ui-lg text-fg">
            <input type="checkbox" checked={offline} onChange={(e) => setOffline(e.target.checked)} className="accent-[rgb(var(--cc-accent))]" />
            Offline
          </label>
        </div>
        <pre className="overflow-x-auto rounded-lg border border-border bg-base px-2.5 py-1.5 font-mono text-[11px] text-muted" aria-label="Comando">
          {splitGoalInput(goals).length ? preview : '—'}
        </pre>
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancelar</Button>
          <Button type="submit" variant="primary" disabled={bad !== null}>
            Run
          </Button>
        </div>
      </form>
    </Modal>
  );
}
