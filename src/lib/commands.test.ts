import { describe, expect, it } from 'vitest';
import { mavenCommandLine } from './commands';

describe('mavenCommandLine', () => {
  it('usa mvn si no hay wrapper', () => {
    expect(mavenCommandLine('test', false, true)).toBe('mvn test');
  });
  it('usa mvnw.cmd en Windows y ./mvnw en el resto', () => {
    expect(mavenCommandLine('clean install -DskipTests', true, true)).toBe('mvnw.cmd clean install -DskipTests');
    expect(mavenCommandLine('clean install', true, false)).toBe('./mvnw clean install');
  });
});
