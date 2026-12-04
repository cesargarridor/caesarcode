import { describe, expect, it } from 'vitest';
import { allExpandableIds, buildRows, rowId, type RowsInput } from './mavenRows';
import type { MavenModule } from './types';

const mod = (dir: string, over: Partial<MavenModule> = {}): MavenModule => ({
  dir, name: dir || 'root', groupId: 'g', version: '1', packaging: 'jar', children: [], profiles: [], plugins: [], dependencies: [], springBoot: false, wrapper: false, error: null, ...over,
});

const input = (over: Partial<RowsInput> = {}): RowsInput => ({
  roots: [{ path: '/r', name: 'r' }],
  projects: { '/r': [mod('svc', { profiles: [{ id: 'dev', activeByDefault: true }], plugins: [{ groupId: 'o', artifactId: 'spring-boot-maven-plugin', version: '', prefix: 'spring-boot', goals: ['spring-boot:run'] }], dependencies: [{ groupId: 'a', artifactId: 'b', version: '1', scope: 'test' }] })] },
  expanded: {},
  services: () => new Set(['svc']),
  profiles: {},
  deps: {},
  ...over,
});

describe('buildRows', () => {
  it('módulo colapsado: una fila', () => {
    const rows = buildRows(input());
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ kind: 'module', service: true, expanded: false });
  });

  it('módulo expandido: grupos en orden y lifecycle con 9 goals', () => {
    const exp = { [rowId('/r', 'svc')]: true, [rowId('/r', 'svc', 'lifecycle')]: true };
    const rows = buildRows(input({ expanded: exp }));
    expect(rows.map((r) => r.label).slice(0, 5)).toEqual(['svc', 'Profiles', 'Lifecycle', 'clean', 'validate']);
    expect(rows.filter((r) => r.kind === 'goal')).toHaveLength(9);
    expect(rows.at(-1)!.label).toBe('Dependencies');
  });

  it('perfiles, plugins y dependencias al desplegar todo', () => {
    const base = input();
    const exp = Object.fromEntries(allExpandableIds(base).map((i) => [i, true]));
    const rows = buildRows(input({ expanded: { ...exp, [rowId('/r', 'svc')]: true }, profiles: { '/r::svc': { dev: false } } }));
    expect(rows.find((r) => r.kind === 'profile')).toMatchObject({ label: 'dev', checked: false });
    expect(rows.find((r) => r.kind === 'pgoal')?.goal).toBe('spring-boot:run');
    expect(rows.find((r) => r.kind === 'dep')?.detail).toBe('1 · test');
    expect(rows.some((r) => r.kind === 'action')).toBe(true);
  });

  it('dependencias resueltas sustituyen a las del pom', () => {
    const exp = { [rowId('/r', 'svc')]: true, [rowId('/r', 'svc', 'deps')]: true };
    const rows = buildRows(input({ expanded: exp, deps: { '/r::svc': { status: 'ok', deps: [{ groupId: 'x', artifactId: 'y', version: '2', scope: 'compile' }, { groupId: 'x', artifactId: 'z', version: '2', scope: 'compile' }] } } }));
    expect(rows.filter((r) => r.kind === 'dep')).toHaveLength(2);
    expect(rows.some((r) => r.kind === 'action')).toBe(false);
  });

  it('varias raíces agrupan por raíz', () => {
    const rows = buildRows(input({ roots: [{ path: '/r', name: 'r' }, { path: '/s', name: 's' }], projects: { '/r': [mod('')], '/s': [mod('')] } }));
    expect(rows.map((r) => r.kind)).toEqual(['root', 'module', 'root', 'module']);
    expect(rows[1].depth).toBe(1);
  });
});
