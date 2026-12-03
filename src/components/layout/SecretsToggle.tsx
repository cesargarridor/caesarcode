import { Eye, EyeOff } from 'lucide-react';
import { usePrivacy } from '../../store/privacy';

/** Botón Eye/EyeOff de la StatusBar: oculta (difumina) los secretos de .env/.yml/.properties en el editor. */
export function SecretsToggle() {
  const hidden = usePrivacy((s) => s.hideSecrets);
  const toggle = usePrivacy((s) => s.toggle);
  const Icon = hidden ? EyeOff : Eye;
  return (
    <button
      type="button"
      onClick={toggle}
      aria-pressed={hidden}
      title={hidden ? 'Secretos ocultos. Clic para mostrarlos (o pasa el ratón por encima)' : 'Ocultar secretos en .env, .yml y .properties'}
      className={`flex shrink-0 items-center rounded px-1.5 py-0.5 outline-none hover:bg-hover focus-visible:ring-1 focus-visible:ring-accent ${hidden ? 'text-accent' : 'text-muted'}`}
    >
      <Icon size={12} />
    </button>
  );
}
