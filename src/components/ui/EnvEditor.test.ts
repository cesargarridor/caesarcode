import { describe, expect, it } from 'vitest';
import { envToText, rowsFromText } from './EnvEditor';

describe('env como texto (formato IntelliJ)', () => {
  it('ida y vuelta', () => {
    const rows = [{ k: 'A', v: '1' }, { k: 'AWS_JAVA_V1_DISABLE_DEPRECATION_ANNOUNCEMENT', v: 'true' }, { k: 'P', v: 'C:/x/y' }];
    expect(envToText(rows)).toBe('A=1;AWS_JAVA_V1_DISABLE_DEPRECATION_ANNOUNCEMENT=true;P=C:/x/y');
    expect(rowsFromText(envToText(rows))).toEqual(rows);
  });
  it('tolera vacíos, espacios y valores con =', () => {
    expect(rowsFromText(' A = 1 ;;B=x=y;sin_igual;=v')).toEqual([{ k: 'A', v: ' 1 ' }, { k: 'B', v: 'x=y' }]);
  });
});
