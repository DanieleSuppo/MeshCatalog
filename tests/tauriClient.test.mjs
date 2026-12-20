import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';
import { catalogFixture } from './fixtures/catalog.mjs';
import { createSsrTestServer } from './fixtures/viteSsr.mjs';

let server;
let client;
const calls = [];
let callback;

before(async () => {
  globalThis.window = {
    __TAURI_INTERNALS__: {
      invoke: async (command, args) => {
        calls.push([command, args]);
        if (command === 'plugin:event|listen') return 42;
        if (command === 'list_sources') return [{ id: 1 }];
        if (command === 'dismiss_scan_notices') return;
        if (['list_taxonomy_tags', 'override_model_tag', 'get_dropbox_account_status', 'connect_dropbox_oauth',
          'disconnect_dropbox_account', 'browse_dropbox_folders', 'add_dropbox_source', 'get_indexer_settings',
          'set_cloud_ram_render_enabled', 'cancel_viewer_fetch'].includes(command)) return catalogFixture(command, args);
      },
      transformCallback: (handler) => {
        callback = handler;
        return 7;
      },
    },
    __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener() {} },
  };
  server = await createSsrTestServer();
  client = await server.ssrLoadModule('/src/api/tauriClient.ts');
});

after(async () => {
  await server?.close();
  delete globalThis.window;
});

test('catalog commands use the Tauri names and camelCase parameters', async () => {
  const query = { text: '', viewMode: 'models', sourceFilter: 'all', folderId: null, facets: {}, limit: 10, offset: 0 };
  assert.deepEqual(await client.list_sources(), [{ id: 1 }]);
  await client.add_local_source('D:/Pack');
  await client.add_local_source('D:/Pack', 'Pack');
  await client.remove_source(1);
  await client.pick_local_folder();
  await client.start_index_scan();
  await client.start_index_scan(1);
  await client.cancel_index_scan();
  await client.cancel_index_scan(1);
  await client.get_scan_status();
  await client.get_folder_tree('local');
  await client.search_catalog(query);
  await client.search_catalog(query, false);
  await client.search_catalog(query, true);
  await client.get_model_detail(2);

  assert.deepEqual(calls.splice(0), [
    ['list_sources', {}], ['add_local_source', { path: 'D:/Pack' }],
    ['add_local_source', { path: 'D:/Pack', name: 'Pack' }], ['remove_source', { sourceId: 1 }],
    ['pick_local_folder', {}], ['start_index_scan', {}], ['start_index_scan', { sourceId: 1 }],
    ['cancel_index_scan', {}], ['cancel_index_scan', { sourceId: 1 }], ['get_scan_status', {}],
    ['get_folder_tree', { sourceFilter: 'local' }], ['search_catalog', { query }], ['search_catalog', { query }],
    ['search_catalog', { query, requestAffinity: true }], ['get_model_detail', { modelId: 2 }],
  ]);
});

test('taxonomy commands preserve the controlled tag payload and camelCase parameters', async () => {
  assert.deepEqual(await client.list_taxonomy_tags(), [
    { id: 1, facet: 'print_tech', slug: 'resin', labelIt: 'Resina', labelEn: 'Resin' },
  ]);
  for (const action of ['add', 'exclude']) {
    assert.equal(await client.override_model_tag(20, 'print_tech', 'resin', action), undefined);
  }
  assert.deepEqual(calls.splice(0), [
    ['list_taxonomy_tags', {}],
    ['override_model_tag', { modelId: 20, facet: 'print_tech', slug: 'resin', action: 'add' }],
    ['override_model_tag', { modelId: 20, facet: 'print_tech', slug: 'resin', action: 'exclude' }],
  ]);
});

test('invalid tag errors have an Italian user message', async () => {
  const { userMessage } = await server.ssrLoadModule('/src/api/useCatalogRead.ts');
  assert.equal(userMessage({ code: 'INVALID_TAG', message: 'Unexpected tag' }), 'Tag non valido. Seleziona un valore del catalogo.');
});

test('Dropbox wrappers preserve command names, optional parameters, and DTO results', async () => {
  assert.deepEqual(await client.get_dropbox_account_status(), { connected: false, accountId: null, accountEmail: null, needsReauth: false });
  assert.deepEqual(await client.connect_dropbox_oauth(), { accountEmail: 'demo@example.test' });
  assert.deepEqual(await client.browse_dropbox_folders(), [{ name: 'Stampa3D', pathDisplay: '/Stampa3D', pathNormalized: '/stampa3d' }]);
  assert.deepEqual(await client.browse_dropbox_folders('/stampa3d'), []);
  assert.equal(await client.add_dropbox_source(''), 2);
  assert.equal(await client.add_dropbox_source('/stampa3d', 'Cloud'), 2);
  assert.deepEqual(await client.get_indexer_settings(), { renderCloudStlInRam: false });
  assert.deepEqual(await client.set_cloud_ram_render_enabled(true), { renderCloudStlInRam: true });
  await client.disconnect_dropbox_account();
  await client.cancel_viewer_fetch(5);
  assert.deepEqual(calls.splice(0), [
    ['get_dropbox_account_status', {}], ['connect_dropbox_oauth', {}], ['browse_dropbox_folders', {}],
    ['browse_dropbox_folders', { parentPath: '/stampa3d' }], ['add_dropbox_source', { remotePath: '' }],
    ['add_dropbox_source', { remotePath: '/stampa3d', name: 'Cloud' }], ['get_indexer_settings', {}],
    ['set_cloud_ram_render_enabled', { enabled: true }], ['disconnect_dropbox_account', {}],
    ['cancel_viewer_fetch', { fileId: 5 }],
  ]);
});

test('Dropbox errors have actionable Italian messages', async () => {
  const { userMessage } = await server.ssrLoadModule('/src/api/useCatalogRead.ts');
  for (const [code, message] of Object.entries({
    DROPBOX_AUTH_REQUIRED: /Riautorizza Dropbox/,
    DROPBOX_AUTH_FAILED: /Controlla l.account e riprova/,
    DROPBOX_RATE_LIMITED: /Attendi e riprova/,
    DROPBOX_NETWORK_ERROR: /Controlla la connessione/,
    REMOTE_RANGE_UNSUPPORTED: /non è stato scaricato/,
  })) {
    assert.match(userMessage({ code, message: 'Unexpected Dropbox error' }), message);
  }
});

test('scan notice dismissal returns void and sends the canonical selector', async () => {
  assert.equal(await client.dismiss_scan_notices(), undefined);
  await client.dismiss_scan_notices(1);
  await client.dismiss_scan_notices(1, 'Pack.zip: header illeggibile');
  await client.dismiss_scan_notices(undefined, 'Altri avvisi: 2');
  assert.deepEqual(calls.splice(0), [
    ['dismiss_scan_notices', {}],
    ['dismiss_scan_notices', { sourceId: 1 }],
    ['dismiss_scan_notices', { sourceId: 1, message: 'Pack.zip: header illeggibile' }],
    ['dismiss_scan_notices', { message: 'Altri avvisi: 2' }],
  ]);
});

test('viewer and queue commands use camelCase parameters', async () => {
  await client.pause_index_scan();
  await client.resume_index_scan(2);
  await client.load_mesh_bytes_for_viewer(4, false, true);
  await client.load_image_for_viewer(5);
  await client.load_image_for_viewer(5, false);
  await client.load_image_for_viewer(5, true);
  assert.deepEqual(calls.splice(0), [
    ['pause_index_scan', {}], ['resume_index_scan', { sourceId: 2 }],
    ['load_mesh_bytes_for_viewer', { fileId: 4, allowRemoteFetch: false, confirmLarge: true }],
    ['load_image_for_viewer', { fileId: 5 }],
    ['load_image_for_viewer', { fileId: 5 }],
    ['load_image_for_viewer', { fileId: 5, allowRemoteFetch: true }],
  ]);
});

test('MSH1 parser reads bounded buffers and rejects inconsistent framing', () => {
  const bytes = new ArrayBuffer(28 + 3 * 24);
  const view = new DataView(bytes);
  view.setUint32(0, 0x4d534831);
  view.setUint32(4, 1, true);
  view.setUint32(8, 1, true);
  view.setFloat32(12, 2.5, true);
  view.setFloat32(16, 3.5, true);
  view.setFloat32(20, 4.5, true);
  view.setUint32(24, 3, true);
  view.setFloat32(28, -1.25, true);
  view.setFloat32(64, 1, true);
  const mesh = client.parseViewerMesh(bytes);
  assert.deepEqual([mesh.triangleCount, mesh.vertexCount, mesh.bboxXMm, mesh.bboxYMm, mesh.bboxZMm], [1, 3, 2.5, 3.5, 4.5]);
  assert.equal(mesh.positions.length, 9);
  assert.equal(mesh.positions[0], -1.25);
  assert.equal(mesh.normals[0], 1);
  assert.throws(() => client.parseViewerMesh(bytes.slice(0, 99)));
  view.setUint32(24, 6, true);
  assert.throws(() => client.parseViewerMesh(bytes));
});

test('indexer listener forwards payload and returns the unsubscribe function', async () => {
  const payload = { sourceId: 1, updatedFolderIds: [2], updatedModelIds: [3] };
  const received = [];
  const unlisten = await client.listenIndexer('indexer://batch_updated', (data) => received.push(data));
  const previewOnly = { sourceId: 1, updatedFolderIds: [], updatedModelIds: [], previewOnly: true };
  for (const batch of [payload, previewOnly]) callback({ event: 'indexer://batch_updated', id: 42, payload: batch });
  assert.deepEqual(received, [payload, previewOnly]);
  await unlisten();
  assert.deepEqual(calls.splice(0), [
    ['plugin:event|listen', { event: 'indexer://batch_updated', target: { kind: 'Any' }, handler: 7 }],
    ['plugin:event|unlisten', { event: 'indexer://batch_updated', eventId: 42 }],
  ]);
});

test('viewer progress listener forwards viewer://progress payload and unsubscribes', async () => {
  const payload = { fileId: 9, stage: 'parse', loadedBytes: 1024, totalBytes: 1024, parsedTriangles: 65536, totalTriangles: 131072, percent: 62 };
  const received = [];
  const unlisten = await client.listenViewerProgress((data) => received.push(data));
  callback({ event: 'viewer://progress', id: 42, payload });
  assert.deepEqual(received, [payload]);
  await unlisten();
  assert.deepEqual(calls.splice(0), [
    ['plugin:event|listen', { event: 'viewer://progress', target: { kind: 'Any' }, handler: 7 }],
    ['plugin:event|unlisten', { event: 'viewer://progress', eventId: 42 }],
  ]);
});
