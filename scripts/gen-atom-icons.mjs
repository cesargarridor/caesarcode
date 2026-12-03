// Copia el subconjunto de iconos "Atom Material Icons" (mallowigi/iconGenerator, MIT) que usa CaesarCode a
// src/assets/icons/atom/ y genera src/components/icons/atomMap.ts.
// Uso: node scripts/gen-atom-icons.mjs <ruta-a-iconGenerator>
// Resuelve cada icono con las mismas reglas (regex + prioridad) que el plugin de IntelliJ.
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const repo = process.argv[2];
if (!repo || !existsSync(join(repo, 'icon_associations.json'))) {
  console.error('Uso: node scripts/gen-atom-icons.mjs <ruta-a-iconGenerator>');
  process.exit(1);
}
const dst = join(root, 'src', 'assets', 'icons', 'atom');
const loadAssoc = (f) => JSON.parse(readFileSync(join(repo, f), 'utf8')).associations.associations.regex.map((x) => x.value);
const fileRules = loadAssoc('icon_associations.json');
const folderRules = loadAssoc('folder_associations.json');

/** Nombre de archivo de muestra por clave (FileIconName). */
const FILES = {
  pom: 'pom.xml', gradle: 'build.gradle', mvnw: 'mvnw', mvnwCmd: 'mvnw.cmd', helpMd: 'HELP.md', springApp: 'DemoApplication.java',
  java: 'Main.java', kotlin: 'Main.kt', jar: 'app.jar', properties: 'application.properties', springConfig: 'application.yml',
  pyproject: 'pyproject.toml', requirements: 'requirements.txt', pipfile: 'Pipfile', poetry: 'poetry.lock', uv: 'uv.lock',
  djangoManage: 'manage.py', python: 'main.py', notebook: 'a.ipynb',
  packageJson: 'package.json', tsconfig: 'tsconfig.json', vite: 'vite.config.ts', next: 'next.config.js',
  tailwind: 'tailwind.config.js', pnpm: 'pnpm-lock.yaml', yarn: 'yarn.lock', bun: 'bun.lockb',
  typescript: 'a.ts', react: 'a.jsx', reactTs: 'a.tsx', javascript: 'a.js', html: 'index.html', css: 'a.css',
  scss: 'a.scss', svg: 'a.svg',
  cargo: 'Cargo.toml', rust: 'main.rs', gomod: 'go.mod', go: 'main.go',
  docker: 'Dockerfile', dockerignore: '.dockerignore', git: '.gitignore', env: '.env', readme: 'README.md',
  license: 'LICENSE', makefile: 'Makefile', caesar: 'caesar.json', editorconfig: '.editorconfig',
  json: 'a.json', yaml: 'a.yaml', xml: 'a.xml', toml: 'a.toml', ini: 'a.ini', sql: 'a.sql', graphql: 'a.graphql',
  proto: 'a.proto', shell: 'a.sh', markdown: 'a.md', text: 'a.txt',
  c: 'a.c', cpp: 'a.cpp', h: 'a.h', csharp: 'a.cs', ruby: 'a.rb', php: 'a.php', swift: 'a.swift', vue: 'a.vue', dart: 'a.dart',
  image: 'a.png', lock: 'a.lock', testFile: 'a.test.ts',
};
/** Forzados cuando la regla no produce un icono propio. */
const FILE_FORCE = { jar: 'java', caesar: 'settings', env: 'settings', proto: 'text' };

/** Nombre de carpeta de muestra por clave (FolderIconName). */
const FOLDERS = {
  src: 'src', app: 'app', lib: 'lib', core: 'core', java: 'java', controllers: 'controller', services: 'services',
  models: 'models', entity: 'entity', repositories: 'repository', dto: 'dto', auth: 'auth', shared: 'shared', utils: 'utils',
  hooks: 'hooks', components: 'components', store: 'store', pages: 'pages', routes: 'routes', api: 'api',
  tests: 'test', collections: 'colecciones', caesar: '.caesar', mvn: '.mvn', github: '.github', vscode: '.vscode',
  config: 'config', resources: 'resources', assets: 'assets', public: 'public', infra: 'infra', docker: 'docker',
  k8s: 'k8s', terraform: 'terraform', scripts: 'scripts', migrations: 'migrations', prisma: 'prisma', docs: 'docs',
  target: 'target', nodeModules: 'node_modules', ide: '.idea', gitDir: '.git', build: 'dist', venv: '.venv',
  plain: null, sourceRoot: 'src', testRoot: 'test', resourcesRoot: 'resources', testResourcesRoot: 'test',
  generatedRoot: 'generated', excluded: 'target', module: 'src', package: null,
};

const stem = (icon) => icon.split('/').pop().replace(/\.svg$/, '');
function matchRule(rules, name) {
  let best = null;
  for (const r of rules) {
    let re;
    try { re = new RegExp(r.pattern, 'i'); } catch { continue; }
    if (!re.test(name)) continue;
    if (!best || Number(r.priority) > Number(best.priority)) best = r;
  }
  return best;
}

const fileMap = {};
const need = { files: new Set(), folders: new Set(), foldersOpen: new Set() };
const has = (dir, s) => existsSync(join(repo, 'assets', 'icons', dir, `${s}.svg`));
for (const [key, sample] of Object.entries(FILES)) {
  const r = matchRule(fileRules.filter((x) => x.iconType === 'FILE'), sample);
  let s = r ? stem(r.icon) : 'file';
  if ((s === 'file' || !has('files', s)) && FILE_FORCE[key]) s = FILE_FORCE[key];
  fileMap[key] = has('files', s) ? s : 'file';
  need.files.add(fileMap[key]);
}
fileMap.generic = 'file'; need.files.add('file');
// Iconos de ecosistema (Services/Run) y de uso directo en la UI.
for (const s of ['spring', 'java', 'python', 'npm', 'typeScript', 'go', 'rust', 'docker', 'shell', 'settings', 'class', 'file', 'text']) {
  if (has('files', s)) need.files.add(s);
}

const folderMap = {};
for (const [key, sample] of Object.entries(FOLDERS)) {
  let s = 'base';
  if (sample) {
    const r = matchRule(folderRules, sample);
    if (r) s = stem(r.icon);
  }
  if (!has('folders', s)) s = 'base';
  folderMap[key] = s;
  need.folders.add(s);
  need.foldersOpen.add(has('foldersOpen', s) ? s : 'base');
}

rmSync(dst, { recursive: true, force: true });
const strip = (svg) => svg.replace(/<!--[\s\S]*?-->\s*/g, '').trim() + '\n';
for (const [dir, set] of Object.entries(need)) {
  mkdirSync(join(dst, dir), { recursive: true });
  for (const s of set) {
    const from = join(repo, 'assets', 'icons', dir, `${s}.svg`);
    if (!existsSync(from)) { console.error('Falta', from); process.exit(1); }
    writeFileSync(join(dst, dir, `${s}.svg`), strip(readFileSync(from, 'utf8')));
  }
}
copyFileSync(join(repo, 'LICENSE'), join(dst, 'LICENSE'));
const obj = (o) => Object.entries(o).map(([k, v]) => `  ${k}: '${v}',`).join('\n');
writeFileSync(join(root, 'src', 'components', 'icons', 'atomMap.ts'), `// GENERADO por scripts/gen-atom-icons.mjs (Atom Material Icons, MIT, Elior Boukhobza). No editar a mano.
import type { FileIconName, FolderIconName } from '../../lib/fileIconRegistry';

/** Archivo -> SVG en src/assets/icons/atom/files (sin extensión). */
export const ATOM_FILE: Record<FileIconName, string> = {
${obj(fileMap)}
};

/** Carpeta -> SVG en src/assets/icons/atom/folders y foldersOpen. */
export const ATOM_FOLDER: Record<FolderIconName, string> = {
${obj(folderMap)}
};

/** Carpetas que tienen variante abierta propia. */
export const ATOM_FOLDER_OPEN: ReadonlySet<string> = new Set([${[...need.foldersOpen].filter((s) => has('foldersOpen', s)).map((s) => `'${s}'`).join(', ')}]);
`);
console.log('archivos', need.files.size, 'carpetas', need.folders.size);
