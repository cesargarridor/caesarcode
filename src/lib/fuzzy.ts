/** Coincidencia difusa por subsecuencia, con bonus por inicio de palabra y por caracteres contiguos. */
export interface FuzzyMatch {
  score: number;
  /** Índices (de `text`) de los caracteres que coinciden. */
  indices: number[];
}

const isSep = (c: string) => c === ' ' || c === ':' || c === '-' || c === '_' || c === '/' || c === '.' || c === '(';

/** `null` si `query` no es subsecuencia de `text` (sin distinguir mayúsculas ni acentos). */
export function fuzzyMatch(query: string, text: string): FuzzyMatch | null {
  const q = norm(query).replace(/\s+/g, '');
  if (!q) return { score: 0, indices: [] };
  const t = norm(text);
  const orig = text;
  const n = t.length;
  const m = q.length;
  if (m > n) return null;

  // Programación dinámica: mejor puntuación para casar q[0..j] terminando en t[i].
  const NEG = -1e9;
  const best: number[][] = [];
  const prev: number[][] = [];
  for (let j = 0; j < m; j++) {
    best.push(new Array<number>(n).fill(NEG));
    prev.push(new Array<number>(n).fill(-1));
  }
  const boundary = (i: number) => i === 0 || isSep(orig[i - 1]) || (orig[i] !== orig[i].toLowerCase() && orig[i - 1] === orig[i - 1].toLowerCase());
  for (let j = 0; j < m; j++) {
    let runMax = NEG; // mejor best[j-1][k] con k < i-1 (no contiguo)
    let runArg = -1;
    for (let i = 0; i < n; i++) {
      if (j > 0 && i >= 2 && best[j - 1][i - 2] > runMax) {
        runMax = best[j - 1][i - 2];
        runArg = i - 2;
      }
      if (t[i] !== q[j]) continue;
      let base = 1 + (boundary(i) ? 8 : 0) + (i === 0 ? 4 : 0);
      if (j === 0) {
        best[j][i] = base - Math.min(i, 10) * 0.3; // penaliza empezar tarde
        continue;
      }
      let cand = NEG;
      let arg = -1;
      if (i >= 1 && best[j - 1][i - 1] > NEG) {
        cand = best[j - 1][i - 1] + base + 6; // contiguo
        arg = i - 1;
      }
      if (runMax > NEG) {
        const gap = runMax + base - 0.2 * (i - runArg - 1);
        if (gap > cand) {
          cand = gap;
          arg = runArg;
        }
      }
      if (cand > NEG) {
        best[j][i] = cand;
        prev[j][i] = arg;
      }
    }
  }
  let end = -1;
  let top = NEG;
  for (let i = 0; i < n; i++) {
    if (best[m - 1][i] > top) {
      top = best[m - 1][i];
      end = i;
    }
  }
  if (end < 0) return null;
  const indices: number[] = new Array<number>(m);
  let i = end;
  for (let j = m - 1; j >= 0; j--) {
    indices[j] = i;
    i = prev[j][i];
  }
  // Textos más cortos puntúan algo más alto a igualdad de coincidencia.
  return { score: top - n * 0.05, indices };
}

function norm(s: string): string {
  return s.normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase();
}

/** Filtra y ordena por puntuación descendente (estable). */
export function fuzzyFilter<T>(query: string, items: readonly T[], text: (t: T) => string): { item: T; match: FuzzyMatch }[] {
  const out: { item: T; match: FuzzyMatch; i: number }[] = [];
  items.forEach((item, i) => {
    const match = fuzzyMatch(query, text(item));
    if (match) out.push({ item, match, i });
  });
  if (query.trim()) out.sort((a, b) => b.match.score - a.match.score || a.i - b.i);
  return out.map(({ item, match }) => ({ item, match }));
}
