/** «M» de Maven (trazo, hereda `currentColor`) para la barra de herramientas. */
export function MavenIcon({ size = 16, className = '' }: { size?: number; className?: string }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" className={className} aria-hidden focusable="false">
      <path d="M4 19V5l8 9 8-9v14" />
    </svg>
  );
}
