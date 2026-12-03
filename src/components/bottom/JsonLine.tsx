import { Fragment } from 'react';

const TOKEN = /("(?:[^"\\]|\\.)*")(\s*:)?|\b(true|false|null)\b|(-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?)/g;

/** JSON indentado con colores del tema (claves en acento, cadenas en texto, números/literales atenuados). */
export function JsonLine({ pretty }: { pretty: string }) {
  const parts: JSX.Element[] = [];
  let last = 0;
  let i = 0;
  for (const m of pretty.matchAll(TOKEN)) {
    const idx = m.index ?? 0;
    if (idx > last) parts.push(<Fragment key={i++}>{pretty.slice(last, idx)}</Fragment>);
    if (m[1]) {
      parts.push(
        m[2] ? (
          <Fragment key={i++}>
            <span className="text-accent">{m[1]}</span>
            {m[2]}
          </Fragment>
        ) : (
          <span key={i++} className="text-run-text">
            {m[1]}
          </span>
        ),
      );
    } else {
      parts.push(
        <span key={i++} className="text-muted">
          {m[0]}
        </span>,
      );
    }
    last = idx + m[0].length;
  }
  if (last < pretty.length) parts.push(<Fragment key={i++}>{pretty.slice(last)}</Fragment>);
  return <>{parts}</>;
}
