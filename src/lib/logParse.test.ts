import { describe, expect, it } from 'vitest';
import { detectPortInUse, parseJsonLine, parseStackFrame, pickBySuffix } from './logParse';

describe('parseStackFrame', () => {
  it('lee un frame Java', () => {
    const t = '\tat com.acme.demo.UserService.find(UserService.java:42)';
    const f = parseStackFrame(t)!;
    expect(f.pathSuffix).toBe('com/acme/demo/UserService.java');
    expect(f.line).toBe(42);
    expect(t.slice(f.start, f.end)).toBe('(UserService.java:42)');
  });
  it('clases internas y Kotlin', () => {
    expect(parseStackFrame('  at com.a.Outer$Inner.run(Outer.java:7)')!.pathSuffix).toBe('com/a/Outer.java');
    expect(parseStackFrame('at com.a.Foo.bar(Foo.kt:3)')!.file).toBe('Foo.kt');
  });
  it('ignora frames sin fuente y texto normal', () => {
    expect(parseStackFrame('at java.base/java.lang.Thread.run(Native Method)')).toBeNull();
    expect(parseStackFrame('Started App in 3s')).toBeNull();
  });
});

describe('pickBySuffix', () => {
  it('filtra por sufijo de ruta', () => {
    const paths = ['C:/w/x/other/UserService.java', 'C:\\w\\x\\com\\acme\\UserService.java'];
    expect(pickBySuffix(paths, 'com/acme/UserService.java')).toBe(paths[1]);
    expect(pickBySuffix(paths, 'com/zzz/UserService.java')).toBeNull();
  });
});

describe('parseJsonLine', () => {
  it('indenta JSON válido', () => {
    expect(parseJsonLine('{"a":1}')).toBe('{\n  "a": 1\n}');
    expect(parseJsonLine('[1,2]')).not.toBeNull();
  });
  it('rechaza lo demás', () => {
    expect(parseJsonLine('hola')).toBeNull();
    expect(parseJsonLine('{roto')).toBeNull();
    expect(parseJsonLine('[INFO] x')).toBeNull();
    expect(parseJsonLine('{"a":"' + 'x'.repeat(70000) + '"}')).toBeNull();
  });
});

describe('detectPortInUse', () => {
  it('Spring', () => {
    expect(detectPortInUse('Web server failed to start. Port 8080 was already in use.')).toBe(8080);
  });
  it('Java/Node', () => {
    expect(detectPortInUse('java.net.BindException: Address already in use: bind :9090')).toBe(9090);
    expect(detectPortInUse('Error: listen EADDRINUSE: address already in use :::3000')).toBe(3000);
  });
  it('sin coincidencia', () => {
    expect(detectPortInUse('todo bien')).toBeNull();
  });
});
