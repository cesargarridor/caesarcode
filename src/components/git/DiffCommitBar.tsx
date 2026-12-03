import { useState } from 'react';
import { useGit } from '../../store/git';
import { Button } from '../ui/Button';

/** Barra de commit rápido al pie del diff: mensaje, Commit y Commit & Push. */
export function DiffCommitBar() {
  const status = useGit((s) => s.status);
  const busy = useGit((s) => s.busy);
  const [msg, setMsg] = useState('');
  const staged = status?.staged.length ?? 0;
  const conflicts = status?.conflicted.length ?? 0;
  const can = !busy && msg.trim().length > 0 && staged > 0 && conflicts === 0;

  const submit = async (push: boolean) => {
    if (!can) return;
    const g = useGit.getState();
    const ok = push ? await g.commitAndPush(msg.trim(), false, false) : await g.commit(msg.trim(), false, false);
    if (ok) setMsg('');
  };

  return (
    <div className="flex h-10 shrink-0 items-center gap-2 border-t border-[var(--cc-divider)] bg-panel px-3">
      <input
        value={msg}
        onChange={(e) => setMsg(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
            e.preventDefault();
            void submit(e.metaKey || e.ctrlKey ? true : false);
          }
        }}
        placeholder={staged ? `Mensaje del commit (${staged} en stage)` : 'Haz stage de cambios para hacer commit'}
        spellCheck={false}
        className="h-7 min-w-0 flex-1 rounded-lg border border-border-strong bg-elevated px-2.5 text-ui-lg text-fg outline-none placeholder:text-muted focus:border-accent/60"
      />
      <span className={`shrink-0 font-mono text-[10.5px] ${msg.length > 72 ? 'text-stop-text' : 'text-faint'}`}>{msg.length}</span>
      <Button disabled={!can} onClick={() => void submit(true)} title="Commit y push (⌘/Ctrl+Enter)">Commit & Push</Button>
      <Button variant="primary" disabled={!can} onClick={() => void submit(false)} title="Commit (Enter)">Commit</Button>
    </div>
  );
}
