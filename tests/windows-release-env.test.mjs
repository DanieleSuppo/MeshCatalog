import assert from 'node:assert/strict';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { build } from 'vite';
import { test } from 'node:test';

const configFile = fileURLToPath(new URL('../vite.config.ts', import.meta.url));

test('release frontend excludes Vite dotenv and process values', async () => {
  const root = await mkdtemp(join(tmpdir(), 'meshcatalog-vite-release-'));
  const key = 'VITE_MESHCATALOG_SYNTHETIC_PROCESS';
  const previous = process.env[key];
  process.env[key] = 'fixture-process-value';
  try {
    await writeFile(join(root, '.env'), 'VITE_MESHCATALOG_SYNTHETIC_FILE=fixture-file-value\n');
    await writeFile(join(root, 'index.html'), '<script type="module" src="/main.js"></script>');
    await writeFile(join(root, 'main.js'), `globalThis.fixture = import.meta.env;`);
    const result = await build({ root, configFile, logLevel: 'silent', build: { write: false } });
    const bundle = result.output.filter(file => file.type === 'chunk').map(file => file.code).join('\n');
    assert.match(bundle, /globalThis\.fixture/);
    assert.doesNotMatch(bundle, /fixture-(file|process)-value/);
  } finally {
    if (previous === undefined) delete process.env[key];
    else process.env[key] = previous;
    await rm(root, { force: true, recursive: true });
  }
});
