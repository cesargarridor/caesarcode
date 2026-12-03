import { describe, expect, it } from 'vitest';
import { dynamoDeepLink, findDynamoTables } from './dynamoTables';

describe('findDynamoTables', () => {
  it('yaml y properties', () => {
    const y = 'app:\n  dynamo:\n    tableName: users-dev\n    other: x\n  orders-table-name: "orders"\n  t: ${TBL:fallback}\n  user-table-name: ${TBL}\n';
    expect(findDynamoTables('application.yml', y)).toEqual([
      { line: 3, table: 'users-dev' },
      { line: 5, table: 'orders' },
    ]);
    expect(findDynamoTables('a.properties', 'app.table-name=pedidos')).toEqual([{ line: 1, table: 'pedidos' }]);
  });
  it('bean con @DynamoDbTable, constante o nombre de clase', () => {
    const a = '@DynamoDbBean\n@DynamoDbTable("tbl_a")\npublic class A {}';
    const b = '@DynamoDbBean\npublic class B {\n  public static final String TABLE_NAME = "tbl_b";\n}';
    const c = '@DynamoDbBean\npublic class Cliente { }';
    expect(findDynamoTables('A.java', a)).toEqual([{ line: 1, table: 'tbl_a' }]);
    expect(findDynamoTables('B.java', b)).toEqual([{ line: 1, table: 'tbl_b' }]);
    expect(findDynamoTables('C.java', c)).toEqual([{ line: 1, table: 'Cliente' }]);
  });
  it('otros archivos y enlace', () => {
    expect(findDynamoTables('x.ts', 'tableName: a')).toEqual([]);
    expect(dynamoDeepLink('a b')).toBe('caesardb://table/a%20b');
  });
});
