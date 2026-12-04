import { describe, expect, it } from 'vitest';
import { collectLocalSymbols } from './localSymbols';

const SRC = `public class C {
  private final ClientsUsersService clientsUsersService;
  public ResponseEntity<ClientsUsersModel> get(String idUserPool, Map<String, List<Integer>> m) {
    int count = 0;
    clients
    return new ResponseEntity<ClientsUsersModel>(clientsUsersService.find(idUserPool));
  }
}`;

describe('collectLocalSymbols', () => {
  const at = SRC.indexOf('clients\n');
  const items = collectLocalSymbols(SRC, at, at + 'clients'.length);
  const byLabel = new Map(items.map((i) => [i.label, i]));
  it('encuentra campos, parámetros y locales como variables', () => {
    for (const n of ['clientsUsersService', 'idUserPool', 'count', 'm']) expect(byLabel.get(n)?.type).toBe('variable');
  });
  it('no sugiere la palabra que se está escribiendo ni palabras clave', () => {
    expect(byLabel.has('clients')).toBe(false);
    expect(byLabel.has('return')).toBe(false);
    expect(byLabel.has('public')).toBe(false);
  });
  it('los identificadores sueltos van detrás de las declaraciones', () => {
    expect(byLabel.get('find')!.boost!).toBeLessThan(byLabel.get('count')!.boost!);
  });
});
