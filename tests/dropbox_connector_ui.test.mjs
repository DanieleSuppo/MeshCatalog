import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';
import { JSDOM } from 'jsdom';
import { createElement, act } from 'react';
import { createRoot } from 'react-dom/client';
import { mockConvertFileSrc, mockIPC } from '@tauri-apps/api/mocks';
import { createSsrTestServer } from './fixtures/viteSsr.mjs';
import { catalogFixture, source } from './fixtures/catalog.mjs';

let server, dom, root, App, InspectorPanel, ViewerAsset, ModelOrFileCard;
let handler;
const calls = [];
const button = (text, parent = document) => [...parent.querySelectorAll('button')].find(el => el.textContent.trim() === text);
const click = async el => { assert.ok(el); await act(async () => { el.click(); }); };
const render = async (component, props) => act(async () => root.render(createElement(component, props)));
const clear = async () => act(async () => root.render(null));
const thumbnail = { id: 142, width: 256, height: 256, frameCount: 1, origin: 'dropbox_thumb' };
const file = { id: 88, sourceId: 2, folderId: 3, modelId: null, storageState: 'dropbox_remote',
  parentArchiveId: null, parentArchiveName: null, sizeBytes: 1234567, mtimeUnix: null, thumbnail,
  filename: 'cover.png', relPath: 'cover.png', ext: 'png', uri: 'dropbox:///Remote/cover.png', geometry: null };

before(async () => {
  dom = new JSDOM('<div id="root"></div>', { pretendToBeVisual: true, url: 'http://localhost' });
  globalThis.window = dom.window;
  globalThis.document = window.document;
  globalThis.IS_REACT_ACT_ENVIRONMENT = true;
  globalThis.ResizeObserver = window.ResizeObserver = class { observe() {} unobserve() {} disconnect() {} };
  mockIPC((command, args) => { calls.push([command, args]); return handler(command, args); }, { shouldMockEvents: true });
  mockConvertFileSrc('windows');
  server = await createSsrTestServer();
  ({ App } = await server.ssrLoadModule('/src/App.tsx'));
  ({ ViewerAsset } = await server.ssrLoadModule('/src/components/ViewerAsset.tsx'));
  ({ InspectorPanel } = await server.ssrLoadModule('/src/components/InspectorPanel.tsx'));
  ({ ModelOrFileCard } = await server.ssrLoadModule('/src/components/ModelOrFileCard.tsx'));
  root = createRoot(document.querySelector('#root'));
});
after(async () => {
  if (root) await act(async () => root.unmount());
  await server?.close();
  dom?.window.close();
  for (const name of ['window', 'document', 'ResizeObserver', 'IS_REACT_ACT_ENVIRONMENT']) delete globalThis[name];
});

test('Dropbox scope, reauthorization, lazy picker levels, overlap, and disconnect use real App wiring', async () => {
  let status = { connected: false, needsReauth: true, accountId: 'test', accountEmail: null };
  const cloud = { ...source, id: 2, kind: 'dropbox', name: 'Cloud Demo', rootDisplayPath: '/Demo', rootUri: 'dropbox:///Demo' };
  handler = (command, args) => {
    switch (command) {
      case 'get_dropbox_account_status': return status;
      case 'list_sources': return [source, cloud];
      case 'connect_dropbox_oauth': status = { ...status, connected: true, needsReauth: false, accountEmail: 'demo@example.test' }; return { accountEmail: status.accountEmail };
      case 'disconnect_dropbox_account': status = { ...status, connected: false, accountEmail: null }; return;
      case 'browse_dropbox_folders': return args.parentPath === '/stampa' ? [] : [{ name: 'Stampa', pathDisplay: '/Stampa', pathNormalized: '/stampa' }];
      case 'add_dropbox_source':
        if (args.remotePath === '/Stampa') throw { code: 'SOURCE_OVERLAP', message: 'Sovrapposizione' };
        assert.equal(args.remotePath, ''); return 3;
      default: return catalogFixture(command, args);
    }
  };
  await render(App);
  for (const label of ['Tutte le sorgenti', 'Locali', 'Dropbox']) assert.ok(button(label, document.querySelector('.scope-nav')));
  await click(button('Dropbox', document.querySelector('.scope-nav')));
  assert.equal(document.querySelector('h1').textContent, 'Sorgenti Dropbox');
  assert.doesNotMatch(document.querySelector('.tree-nav').textContent, /Atelier/);
  assert.ok(calls.some(([command, args]) => command === 'search_catalog' && args.query.sourceFilter === 'dropbox'));
  assert.equal(calls.filter(([cmd]) => cmd === 'browse_dropbox_folders').length, 0);
  await click(button('Riautorizza Dropbox'));
  assert.match(document.querySelector('.dropbox-account').textContent, /demo@example.test/);
  if (!document.querySelector('.dropbox-folder-picker')) await click(button('Aggiungi cartella Dropbox'));
  const picker = document.querySelector('.dropbox-folder-picker');
  await click(button('Stampa', picker));
  assert.deepEqual(calls.filter(([cmd]) => cmd === 'browse_dropbox_folders').map(([, args]) => args.parentPath ?? ''), ['', '/stampa']);
  await click(button('Aggiungi questa cartella', picker));
  assert.equal(calls.find(([cmd]) => cmd === 'add_dropbox_source')[1].remotePath, '/Stampa');
  assert.match(picker.querySelector('[role=alert]').textContent, /sovrapp|inclus|registrat/i);
  await click(button('Intero spazio Dropbox', picker));
  assert.equal(document.querySelector('.dropbox-folder-picker'), null);
  assert.ok(calls.some(([cmd, args]) => cmd === 'start_index_scan' && args.sourceId === 3));
  await click(button('Disconnetti Dropbox'));
  assert.ok(button('Connetti Dropbox'));
  await clear();
});

test('denied and offline Dropbox connection leave local browsing available and allow a safe retry', async () => {
  const disconnected = catalogFixture('get_dropbox_account_status');
  const email = 'retry@example.test';
  const secret = 'fixture-sensitive-detail';
  let status = disconnected;
  let attempts = 0;
  calls.length = 0;
  handler = (command, args) => {
    if (command === 'get_dropbox_account_status') return status;
    if (command === 'connect_dropbox_oauth') {
      const code = ['DROPBOX_AUTH_FAILED', 'DROPBOX_NETWORK_ERROR'][attempts++];
      if (code) throw { code, message: secret, details: secret };
      status = { connected: true, needsReauth: false, accountId: 'retry', accountEmail: email };
      return { accountEmail: email };
    }
    return catalogFixture(command, args);
  };
  await render(App);
  const accountPanel = document.querySelector('.dropbox-account');
  for (const message of [/Autorizzazione Dropbox non riuscita.*riprova/i, /Dropbox non raggiungibile.*riprova/i]) {
    await click(button('Connetti Dropbox'));
    assert.match(document.querySelector('.command-area [role=alert]').textContent, message);
    assert.doesNotMatch(document.body.textContent, new RegExp(secret));
    assert.equal(button('Connetti Dropbox').disabled, false);
    assert.equal(document.querySelector('.dropbox-folder-picker'), null);
    await click(button('Locali', document.querySelector('.scope-nav')));
    assert.match(document.querySelector('.tree-nav').textContent, /Atelier/);
    assert.equal(calls.findLast(([command]) => command === 'search_catalog')[1].query.sourceFilter, 'local');
  }
  assert.ok(!calls.some(([command]) => command === 'browse_dropbox_folders' || command === 'start_index_scan'));
  await click(button('Connetti Dropbox'));
  assert.equal(attempts, 3);
  assert.match(accountPanel.textContent, /retry@example\.test/);
  assert.equal(document.querySelector('.command-area [role=alert]'), null);
  await clear();
});

test('cloud RAM switch starts off, uses saved settings, and reports write failure', async () => {
  const settings = Promise.withResolvers();
  const write = Promise.withResolvers();
  const changes = [];
  let rejectDisable = true;
  handler = (command, args) => {
    if (command === 'get_indexer_settings') return settings.promise;
    if (command === 'set_cloud_ram_render_enabled') {
      changes.push(args);
      if (args.enabled) return write.promise;
      if (rejectDisable) throw { code: 'INTERNAL_ERROR', message: 'Impossibile salvare' };
      return { renderCloudStlInRam: false };
    }
    return catalogFixture(command, args);
  };
  await render(App);
  const toggle = document.querySelector('[role=switch]');
  assert.equal(toggle.textContent, 'Genera render 3D in RAM per modelli Cloud privi di foto');
  assert.equal(toggle.getAttribute('aria-checked'), 'false');
  assert.equal(toggle.disabled, true);
  await act(async () => settings.resolve({ renderCloudStlInRam: false }));
  await click(toggle);
  assert.equal(toggle.disabled, true);
  assert.equal(toggle.getAttribute('aria-checked'), 'false');
  await act(async () => write.resolve({ renderCloudStlInRam: true }));
  assert.equal(toggle.getAttribute('aria-checked'), 'true');
  await click(toggle);
  assert.deepEqual(changes, [{ enabled: true }, { enabled: false }]);
  assert.equal(toggle.getAttribute('aria-checked'), 'true');
  assert.ok(document.querySelector('.command-area [role=alert]'));
  rejectDisable = false;
  await click(toggle);
  assert.deepEqual(changes.at(-1), { enabled: false });
  assert.equal(toggle.getAttribute('aria-checked'), 'false');
  assert.equal(document.querySelector('.command-area [role=alert]'), null);
  await clear();
});

test('remote image shows local thumbnail without IPC and cancels an explicitly authorized original', async () => {
  calls.length = 0;
  const stalled = Promise.withResolvers();
  handler = (command, args) => {
    if (command === 'cancel_viewer_fetch') return;
    assert.equal(command, 'load_image_for_viewer');
    assert.deepEqual(args, { fileId: file.id, allowRemoteFetch: true, expectedSizeBytes: file.sizeBytes });
    return stalled.promise;
  };
  const noOp = () => {};
  for (const modelId of [null, 90]) {
    const selected = { ...file, modelId, parentArchiveId: modelId === null ? null : 81 };
    await render(InspectorPanel, { file: selected, item: selected, onRetry: noOp, onSelectFile: noOp, onClose: noOp, onQuickLook: noOp });
    assert.match(document.querySelector('#inspector .thumbnail').style.backgroundImage, /142/);
    assert.match(document.querySelector('#inspector').textContent, /1,234567 MB/);
    assert.deepEqual(calls, []);
    await clear();
  }
  await render(ViewerAsset, { file });
  assert.deepEqual(calls, []);
  await click(button('Carica alta risoluzione (1,234567 MB)'));
  assert.equal(calls[0][0], 'load_image_for_viewer');
  await clear();
  assert.deepEqual(calls[1], ['cancel_viewer_fetch', { fileId: file.id }]);
  await act(async () => stalled.resolve(new Uint8Array([137, 80, 78, 71]).buffer));
});

test('Inspector retains the thumbnail and reports failed high-resolution loads, including standalone files', async () => {
  const failures = [];
  handler = () => { throw { code: 'DROPBOX_NETWORK_ERROR', message: 'Offline' }; };
  for (const modelId of [null, 90]) {
    const selected = { ...file, modelId };
    await render(InspectorPanel, { file: selected, item: selected, onViewerFailure: (item, message) => failures.push([item.relPath, message]) });
    await click(button('Carica alta risoluzione (1,234567 MB)'));
    assert.equal(document.querySelectorAll('#inspector [role=alert]').length, 0);
    assert.ok(document.querySelector('#inspector .thumbnail'));
    assert.ok(button('Carica alta risoluzione (1,234567 MB)'));
    assert.equal(failures.at(-1)?.[0], selected.relPath);
    await clear();
  }
  assert.equal(failures.length, 2);
});

test('a revised remote image size requires a fresh click before fetching', async () => {
  calls.length = 0;
  handler = (command, args) => {
    assert.equal(command, 'load_image_for_viewer');
    if (args.expectedSizeBytes !== 2_500_000) throw {
      code: 'CONFIRMATION_REQUIRED', message: 'File aggiornato', details: '{"sizeBytes":2500000,"reason":"remote_fetch"}',
    };
    return new Uint8Array([137, 80, 78, 71]).buffer;
  };
  await render(ViewerAsset, { file });
  await click(button('Carica alta risoluzione (1,234567 MB)'));
  assert.equal(calls.length, 1);
  await click(button('Carica alta risoluzione (2,5 MB)'));
  assert.equal(calls.length, 2);
  assert.equal(calls[1][1].expectedSizeBytes, 2_500_000);
  await clear();
});

test('remote viewer notifies the account panel when Dropbox requires reauthorization', async () => {
  handler = () => { throw { code: 'DROPBOX_AUTH_REQUIRED', message: 'Sessione scaduta' }; };
  let reauth = 0;
  await render(ViewerAsset, { file, onDropboxAuthRequired() { reauth++; } });
  await click(button('Carica alta risoluzione (1,234567 MB)'));
  assert.match(document.querySelector('[role=alert]').textContent, /Riautorizza Dropbox/);
  assert.equal(reauth, 1);
  await clear();
});

test('origin badges distinguish local, Dropbox and NTFS placeholder without mounting a viewport', async () => {
  const model = catalogFixture('get_model_detail', { modelId: 20 });
  await render(ModelOrFileCard, { item: { ...model, sourceKind: 'dropbox' }, selected: false, onInspect() {} });
  assert.equal(document.querySelector('.origin-badge')?.textContent, 'Cloud');
  for (const [storageState, label] of [['dropbox_remote', 'Cloud'], ['cloud_placeholder', 'Cloud / Online-Only'], ['local_resident', 'Locale']]) {
    await render(ModelOrFileCard, { item: { ...file, storageState }, selected: false, onInspect() {} });
    assert.equal(document.querySelector('.origin-badge')?.textContent, label);
    assert.equal(document.querySelector('canvas'), null);
  }
  await clear();
});
