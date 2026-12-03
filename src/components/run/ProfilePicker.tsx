import { useEffect } from 'react';
import { Cloud, Leaf } from 'lucide-react';
import { useProfiles } from '../../store/profiles';
import { useWorkspace } from '../../store/workspace';

interface ChipProps {
  icon: React.ReactNode;
  title: string;
  value: string | null;
  options: string[];
  onChange: (v: string | null) => void;
}

function Chip({ icon, title, value, options, onChange }: ChipProps) {
  return (
    <label
      title={`${title}: ${value ?? 'ninguno'}`}
      className={`relative inline-flex h-6 items-center gap-1 rounded-md bg-elevated px-1.5 text-[11px] transition-colors hover:bg-hover focus-within:ring-1 focus-within:ring-accent ${
        value ? 'text-accent' : 'text-muted'
      }`}
    >
      {icon}
      <span className="max-w-[64px] truncate">{value ?? title}</span>
      <select
        aria-label={title}
        value={value ?? ''}
        onChange={(e) => onChange(e.target.value || null)}
        className="absolute inset-0 cursor-pointer opacity-0"
      >
        <option value="">Ninguno</option>
        {options.map((o) => (
          <option key={o} value={o}>
            {o}
          </option>
        ))}
      </select>
    </label>
  );
}

/** Dos chips compactos: perfil Spring (SPRING_PROFILES_ACTIVE) y perfil AWS (AWS_PROFILE). */
export function ProfilePicker() {
  const root = useWorkspace((s) => s.root);
  const info = useProfiles((s) => s.info);
  const spring = useProfiles((s) => s.spring);
  const aws = useProfiles((s) => s.aws);

  useEffect(() => {
    void useProfiles.getState().load(root);
  }, [root]);

  if (!root || (info.spring.length === 0 && info.aws.length === 0)) return null;
  return (
    <div className="flex items-center gap-1">
      {info.spring.length > 0 && (
        <Chip
          icon={<Leaf size={11} />}
          title="Spring"
          value={spring}
          options={info.spring}
          onChange={(v) => useProfiles.getState().setSpring(v)}
        />
      )}
      {info.aws.length > 0 && (
        <Chip
          icon={<Cloud size={11} />}
          title="AWS"
          value={aws}
          options={info.aws}
          onChange={(v) => useProfiles.getState().setAws(v)}
        />
      )}
    </div>
  );
}
