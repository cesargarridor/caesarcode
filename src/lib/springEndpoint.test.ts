import { describe, expect, it } from 'vitest';
import { buildUrl, parseServerConfig, parseSpringEndpoints } from './springEndpoint';

const JAVA = `package x;
@RestController
@RequestMapping("/api/users")
public class UserController {
  @GetMapping
  public List<User> all() { return null; }

  @GetMapping("/{id}")
  public User one() { return null; }

  @PostMapping(value = "/new", consumes = "application/json")
  public void create() {}

  @DeleteMapping(path = {"/{id}", "/x"})
  public void del() {}

  // @PutMapping("/comentado")
  @RequestMapping(value = "/old", method = RequestMethod.PATCH)
  public void old() {}
}`;

describe('parseSpringEndpoints', () => {
  it('combina prefijo de clase y método', () => {
    const e = parseSpringEndpoints(JAVA);
    expect(e.map((x) => `${x.method} ${x.path}`)).toEqual([
      'GET /api/users', 'GET /api/users/{id}', 'POST /api/users/new', 'DELETE /api/users/{id}', 'PATCH /api/users/old',
    ]);
    expect(e[0].line).toBe(5);
  });
  it('sin prefijo de clase', () => {
    expect(parseSpringEndpoints('@PutMapping("ping")\nvoid a(){}')).toEqual([{ line: 1, method: 'PUT', path: '/ping' }]);
  });
});

describe('parseServerConfig', () => {
  it('yaml anidado', () => {
    expect(parseServerConfig('server:\n  port: 8081\n  servlet:\n    context-path: /app\n', 'yml')).toEqual({ port: 8081, contextPath: '/app' });
  });
  it('yaml con placeholder y plano', () => {
    expect(parseServerConfig('server.port: ${PORT:9000}', 'yaml')).toEqual({ port: 9000 });
  });
  it('properties', () => {
    expect(parseServerConfig('server.port=7070\nserver.servlet.context-path=/c', 'properties')).toEqual({ port: 7070, contextPath: '/c' });
  });
  it('sin config', () => {
    expect(parseServerConfig('spring:\n  name: x', 'yml')).toEqual({});
  });
});

describe('buildUrl', () => {
  it('compone', () => {
    expect(buildUrl(8080, '/app', '/api/x')).toBe('http://localhost:8080/app/api/x');
    expect(buildUrl(8080, undefined, '/')).toBe('http://localhost:8080');
  });
});
