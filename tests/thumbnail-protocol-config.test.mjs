import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const { app } = JSON.parse(readFileSync(new URL('../src-tauri/tauri.conf.json', import.meta.url), 'utf8'));

test('Tauri permits ID-only thumbnail URLs without granting filesystem asset access', () => {
  assert.equal(app.security?.assetProtocol?.enable, false);
  assert.deepEqual(app.security.assetProtocol.scope ?? [], []);
  const images = app.security.csp.split(';').map((directive) => directive.trim())
    .find((directive) => directive.startsWith('img-src '));
  assert.equal(images, "img-src 'self' mcthumb: http://mcthumb.localhost https://mcthumb.localhost data: blob:");
});
