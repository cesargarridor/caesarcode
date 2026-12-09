/** Filtros del selector de scripts ejecutables. */
export const SCRIPT_FILTERS = [
  { name: 'Scripts', extensions: ['py', 'js', 'mjs', 'cjs', 'ts', 'sh', 'bat', 'cmd', 'ps1', 'jar'] },
  { name: 'Todos', extensions: ['*'] },
];

const q = (p: string) => (/\s/.test(p) ? `"${p}"` : p);

/** Comando para ejecutar un script elegido con el selector (ruta ya relativa al directorio del servicio). */
export function commandForScript(rel: string): string {
  const ext = rel.slice(rel.lastIndexOf('.') + 1).toLowerCase();
  const p = q(rel);
  switch (ext) {
    case 'py':
      return `python ${p}`;
    case 'js':
    case 'mjs':
    case 'cjs':
      return `node ${p}`;
    case 'ts':
      return `npx tsx ${p}`;
    case 'ps1':
      return `powershell -File ${p}`;
    case 'sh':
      return `bash ${p}`;
    case 'jar':
      return `java -jar ${p}`;
    case 'bat':
    case 'cmd':
      return /^[.\\/]/.test(rel) ? p : `.\\${rel.replace(/\//g, '\\')}`;
    default:
      return p;
  }
}
