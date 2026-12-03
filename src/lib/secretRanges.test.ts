import { describe, expect, it } from 'vitest';
import { secretExt, secretRanges } from './secretRanges';

const cut = (t: string, ext: 'env' | 'properties' | 'yaml') => secretRanges(t, ext).map((r) => t.slice(r.from, r.to));

describe('secretExt', () => {
  it('reconoce archivos', () => {
    expect(secretExt('C:\\p\\.env')).toBe('env');
    expect(secretExt('/p/.env.local')).toBe('env');
    expect(secretExt('/p/application.yml')).toBe('yaml');
    expect(secretExt('/p/a.properties')).toBe('properties');
    expect(secretExt('/p/a.ts')).toBeNull();
  });
});

describe('secretRanges', () => {
  it('env', () => {
    const t = 'APP=x\nDB_PASSWORD=abc123\nexport API_KEY="k k"\n# TOKEN=no\nAWS_SECRET_ACCESS_KEY = zzz\r\n';
    expect(cut(t, 'env')).toEqual(['abc123', '"k k"', 'zzz']);
  });
  it('properties', () => {
    const t = 'spring.datasource.password=s3\nclient.secret: abc\nname=Juan\n! token=x';
    expect(cut(t, 'properties')).toEqual(['s3', 'abc']);
  });
  it('yaml', () => {
    const t = 'db:\n  password: hunter2 # nota\n  user: root\n  credentials:\n    token: "t"\nkey: |\n  x\napiKey: v';
    expect(cut(t, 'yaml')).toEqual(['hunter2', '"t"', 'v']);
  });
  it('sin coincidencias', () => {
    expect(secretRanges('a=1\nb=2', 'env')).toEqual([]);
  });
});
