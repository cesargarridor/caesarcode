import { describe, expect, it } from 'vitest';
import { commandForScript } from './scriptCommand';

describe('commandForScript', () => {
  it('elige el intérprete por extensión', () => {
    expect(commandForScript('lambda_function.py')).toBe('python lambda_function.py');
    expect(commandForScript('src/app.js')).toBe('node src/app.js');
    expect(commandForScript('run.sh')).toBe('bash run.sh');
    expect(commandForScript('app.jar')).toBe('java -jar app.jar');
  });
  it('entrecomilla rutas con espacios y antepone .\\ a los .bat', () => {
    expect(commandForScript('mi carpeta/x.py')).toBe('python "mi carpeta/x.py"');
    expect(commandForScript('build.bat')).toBe('.\\build.bat');
  });
});
