import { describe, expect, it } from 'vitest';
import { envSearchDirs, findKeyInEnvText, looksLikeEnvKey } from './envLookup';

describe('envLookup', () => {
  it('reconoce nombres de variable de entorno', () => {
    expect(looksLikeEnvKey('AWS_REGION')).toBe(true);
    expect(looksLikeEnvKey('DYNAMODB_TABLE')).toBe(true);
    expect(looksLikeEnvKey('os')).toBe(false);
    expect(looksLikeEnvKey('getenv')).toBe(false);
    expect(looksLikeEnvKey('ID')).toBe(false);
  });

  it('encuentra la línea y la columna del valor en el .env', () => {
    const t = '# c\nAWS_REGION=eu-west-1\nexport AWS_PROFILE = dev\nAWS_REGION_X=1\r\n';
    expect(findKeyInEnvText(t, 'AWS_REGION')).toEqual({ line: 2, column: 11 });
    expect(findKeyInEnvText(t, 'AWS_PROFILE')).toEqual({ line: 3, column: 21 });
    expect(findKeyInEnvText(t, 'NOPE')).toBeNull();
  });

  it('sube desde la carpeta del fichero hasta la raíz', () => {
    const dirs = envSearchDirs('C:\\p\\terminales\\sub\\a.py', 'C:\\p');
    expect(dirs[0]).toBe('C:\\p\\terminales\\sub');
    expect(dirs[dirs.length - 1]).toBe('C:\\p');
  });
});
