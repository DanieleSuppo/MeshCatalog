import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = path => readFileSync(new URL(`../src-tauri/${path}`, import.meta.url));

test('setup and installed PE share the multi-resolution MeshCatalog icon', () => {
  const { bundle } = JSON.parse(read('tauri.conf.json'));
  assert.equal(bundle.windows.nsis.installerIcon, 'icons/icon.ico');
  assert.ok(bundle.icon.includes('icons/icon.ico'));
  assert.ok(bundle.icon.includes('icons/icon.png'));
  const ico = read('icons/icon.ico');
  assert.equal(ico.readUInt32LE(0), 65536);
  const sizes = new Set();
  for (let i = 0; i < ico.readUInt16LE(4); i++) {
    const offset = 6 + 16 * i;
    assert.equal(ico[offset], ico[offset + 1]);
    const length = ico.readUInt32LE(offset + 8);
    assert.ok(length > 0 && ico.readUInt32LE(offset + 12) + length <= ico.length);
    sizes.add(ico[offset] || 256);
  }
  for (const size of [16, 32, 48, 256]) assert.ok(sizes.has(size), `missing ${size}px`);
  for (const name of ['meshcatalog-master', 'icon']) {
    const png = read(`icons/${name}.png`);
    assert.equal(png.toString('ascii', 1, 4), 'PNG');
    assert.equal(png.readUInt32BE(16), png.readUInt32BE(20));
    assert.ok(png.readUInt32BE(16) >= 256);
  }
});
