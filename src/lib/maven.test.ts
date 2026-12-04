import { describe, expect, it } from 'vitest';
import { buildModuleTree, commandPreview, invalidToken, profileArgs, pushRecent, relativeDir, splitGoalInput } from './maven';
import type { MavenModule } from './types';

const mod = (dir: string, children: string[] = [], springBoot = false): MavenModule => ({
  dir, name: dir || 'root', groupId: '', version: '', packaging: 'jar', children, profiles: [], plugins: [], dependencies: [], springBoot, wrapper: false, error: null,
});

describe('maven helpers', () => {
  it('valida tokens', () => {
    expect(invalidToken('clean install -DskipTests')).toBeNull();
    expect(invalidToken('spring-boot:run -Dspring-boot.run.profiles=dev')).toBeNull();
    expect(invalidToken('')).toBe('');
    expect(invalidToken('clean && calc')).toBe('&&');
    expect(invalidToken('a;b')).toBe('a;b');
    expect(splitGoalInput('  clean   install ')).toEqual(['clean', 'install']);
  });

  it('calcula -P según el estado por defecto', () => {
    const ps = [{ id: 'dev', activeByDefault: true }, { id: 'prod', activeByDefault: false }, { id: 'it', activeByDefault: false }];
    expect(profileArgs(ps, {})).toEqual([]);
    expect(profileArgs(ps, { prod: true, dev: false })).toEqual(['!dev', 'prod']);
    expect(profileArgs(ps, { dev: true, it: false })).toEqual([]);
  });

  it('vista previa del comando', () => {
    expect(commandPreview({ module: 'a', goals: ['clean install'], profiles: ['p'], skipTests: true, offline: true })).toBe('mvn -B -o -DskipTests -P p clean install');
  });

  it('historial sin duplicados', () => {
    expect(pushRecent(['b', 'a'], ' a ')).toEqual(['a', 'b']);
    expect(pushRecent(['x'], '  ')).toEqual(['x']);
    expect(pushRecent(Array.from({ length: 8 }, (_, i) => `g${i}`), 'new')).toHaveLength(8);
  });

  it('árbol de módulos con servicios primero', () => {
    const mods = [mod('', ['api', 'svc']), mod('api'), mod('svc', [], true), mod('other', [], true)];
    const tree = buildModuleTree(mods, (m) => m.springBoot);
    expect(tree.map((n) => n.module.dir)).toEqual(['other', '']);
    expect(tree[1].children.map((n) => n.module.dir)).toEqual(['api', 'svc']);
  });

  it('ruta relativa de servicios', () => {
    expect(relativeDir('/demo', '/demo/Cliente')).toBe('Cliente');
    expect(relativeDir('C:\\w\\p', 'C:/w/p/a/b')).toBe('a/b');
    expect(relativeDir('/demo', 'x')).toBe('x');
    expect(relativeDir('/demo', '/demo')).toBe('');
  });
});
