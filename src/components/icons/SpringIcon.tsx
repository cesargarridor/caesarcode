/** Logotipo de Spring (hoja verde) en SVG propio: legible a 14–18 px en cualquier paquete de iconos. */
export function SpringIcon({ className = 'h-4 w-4', title }: { className?: string; title?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={`shrink-0 ${className}`} role={title ? 'img' : undefined} aria-hidden={title ? undefined : true} focusable="false">
      {title && <title>{title}</title>}
      <circle cx="12" cy="12" r="11" fill="#6db33f" />
      <path
        d="M19 4.8C12.6 4.6 5.8 7.9 5.8 14.2c0 1.6.6 3 1.7 4.1 1.1-1 2.6-1.5 4.3-1.5 3.7 0 6.6-2.9 6.9-7.2.1-1.7.3-3.6.3-4.8z"
        fill="#fff"
      />
      <path d="M6.6 19.4c1.2-2 3.4-3.4 6.3-3.9" stroke="#fff" strokeWidth="1.8" strokeLinecap="round" fill="none" />
    </svg>
  );
}
