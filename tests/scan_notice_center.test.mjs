import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';
import { JSDOM } from 'jsdom';
import { createElement, act } from 'react';
import { createRoot } from 'react-dom/client';
import { mockIPC } from '@tauri-apps/api/mocks';
import { emit } from '@tauri-apps/api/event';
import { createSsrTestServer } from './fixtures/viteSsr.mjs';
import { catalogFixture, idle, source } from './fixtures/catalog.mjs';

let server, dom, root, TopCommandBar, App;
const button = (text, parent = document) =>
  [...parent.querySelectorAll('button')].find(el => el.textContent.trim() === text);
const click = async el => { assert.ok(el); await act(async () => { el.click(); }); };
const render = async (component, props) => act(async () => root.render(createElement(component, props)));
const clear = async () => act(async () => root.render(null));
const wait = (ms) => new Promise(resolve => setTimeout(resolve, ms));
async function until(fn, message) {
  for (let i = 0; i < 120; i++) { const found = fn(); if (found) return found; await wait(15); }
  assert.fail(message);
}

const warn = { sourceId: 1, message: 'lento', path: 'a.zip', recoverable: true, noticeId: 1 };
const grave = { sourceId: 1, message: 'grave', path: 'b.zip', recoverable: false, noticeId: 2 };
const noticesStatus = { ...idle, lastNoticeId: 2, recentErrors: [warn, grave] };
const noop = () => {};

before(async () => {
  dom = new JSDOM('<div id="root"></div>', { pretendToBeVisual: true, url: 'http://localhost' });
  globalThis.window = dom.window;
  globalThis.document = window.document;
  globalThis.IS_REACT_ACT_ENVIRONMENT = true;
  globalThis.ResizeObserver = window.ResizeObserver = class { observe() {} unobserve() {} disconnect() {} };
  mockIPC((command, args) => handler(command, args), { shouldMockEvents: true });
  server = await createSsrTestServer();
  ({ TopCommandBar } = await server.ssrLoadModule('/src/components/TopCommandBar.tsx'));
  ({ App } = await server.ssrLoadModule('/src/App.tsx'));
  root = createRoot(document.querySelector('#root'));
});

// Assigned per test; defaults to the synthetic catalog fixture.
let handler = (command, args) => catalogFixture(command, args);

after(async () => {
  if (root) await act(async () => root.unmount());
  await server?.close();
  dom?.window.close();
  for (const name of ['window', 'document', 'ResizeObserver', 'IS_REACT_ACT_ENVIRONMENT']) delete globalThis[name];
});

test('drawer deduplicates by source, path and message in newest-first order across event streams', async () => {
  const latest = { ...warn, sourceId: 2, noticeId: 6 };
  const otherPath = { ...warn, path: 'z.zip', noticeId: 4 };
  await render(TopCommandBar, {
    liveErrors: [warn, otherPath],
    status: { ...idle, recentErrors: [otherPath, latest] },
    sources: [{ ...source, lastError: 'a.zip: lento\nz.zip: lento\nx.zip: altro' }, { ...source, id: 2, name: 'Cloud' }],
    onScanAll: noop, onCancelScan: noop,
  });
  try {
    await click(button('Mostra tutti (4)'));
    const rows = [...document.querySelectorAll('.scan-notice-row')];
    assert.match(rows[0].textContent, /Clouda\.zip/);
    assert.deepEqual(rows.slice(1).map(row => row.querySelector('.break-path').textContent), ['z.zip', 'a.zip', 'x.zip']);
  } finally { await clear(); }
});

test('a live pathless error with a colon is not duplicated by its persisted row', async () => {
  const message = 'Errore SQLite: disco pieno';
  await render(TopCommandBar, {
    status: { ...idle, recentErrors: [{ ...grave, message, path: null }] },
    sources: [{ ...source, lastError: message }],
    onScanAll: noop, onCancelScan: noop,
  });
  try {
    assert.equal(document.querySelector('.notice-text').textContent, message);
    assert.ok(!button('Mostra tutti (2)'));
  } finally { await clear(); }
});

test('new operation errors and later scan events each take the compact row', async () => {
  const props = { status: noticesStatus, sources: [source], onScanAll: noop, onCancelScan: noop };
  await render(TopCommandBar, props);
  try {
    await render(TopCommandBar, { ...props, catalogError: 'Nuovo errore' });
    assert.equal(document.querySelector('.notice-text').textContent, 'Nuovo errore');
    await render(TopCommandBar, { ...props, catalogError: 'Nuovo errore', liveErrors: [{ ...warn, noticeId: 3 }] });
    assert.equal(document.querySelector('.notice-text').textContent, 'lento');
  } finally { await clear(); }
});

test('drawer opens, closes, exposes per-notice close and retry actions', async () => {
  const dismissed = [];
  let dismissedAll = 0;
  let retried = 0;
  await render(TopCommandBar, {
    status: noticesStatus,
    sources: [source],
    catalogError: 'Lettura fallita',
    onRetryCatalog: () => { retried++; },
    onDismissNotice: (target) => dismissed.push(target),
    onDismissAll: () => { dismissedAll++; },
    onScanAll: noop, onCancelScan: noop,
  });
  const center = () => document.querySelector('.scan-notice-center');
  assert.ok(center());
  // Newest (unrecoverable) notice previews in the single row.
  assert.match(center().querySelector('.scan-notice-row').textContent, /grave/);
  assert.match(center().querySelector('.notice-badge').textContent, /Errore/);
  assert.equal(button('Mostra tutti (3)', center()).getAttribute('aria-expanded'), 'false');
  await click(button('Mostra tutti (3)'));
  assert.equal(button('Comprimi (3)').getAttribute('aria-expanded'), 'true');
  const drawer = center().querySelector('.scan-notice-drawer');
  assert.ok(drawer);
  assert.match(drawer.textContent, /lento/);
  assert.match(drawer.textContent, /Lettura fallita/);
  const closes = drawer.querySelectorAll('[aria-label="Chiudi avviso"]');
  assert.equal(closes.length, 2);
  await click(closes[0]);
  assert.deepEqual(dismissed, [{ sourceId: 1, message: 'a.zip: lento' }]);
  await click(button('Riprova', drawer));
  assert.equal(retried, 1);
  await click(button('Chiudi tutti'));
  assert.equal(dismissedAll, 1);
  await click(button('Comprimi (3)'));
  assert.equal(center().querySelector('.scan-notice-drawer'), null);
  await clear();
});

test('Escape with focus inside the drawer collapses it without reaching the window', async () => {
  let windowEscapes = 0;
  const onEscape = () => { windowEscapes++; };
  window.addEventListener('keydown', onEscape);
  try {
    await render(TopCommandBar, { status: noticesStatus, sources: [source], onScanAll: noop, onCancelScan: noop });
    await click(button('Mostra tutti (2)'));
    const drawer = document.querySelector('.scan-notice-drawer');
    assert.ok(drawer);
    const focused = drawer.querySelector('button');
    focused.focus();
    await act(async () => {
      focused.dispatchEvent(new window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    });
    assert.equal(document.querySelector('.scan-notice-drawer'), null);
    assert.equal(windowEscapes, 0);
  } finally {
    window.removeEventListener('keydown', onEscape);
  }
  await clear();
});

test('single dismiss persists via IPC, masks stale refreshes and late duplicates, yet shows genuinely new identical events', async () => {
  const dismissCalls = [];
  let persistedError = 'Pack.zip: Header illeggibile';
  let recent = [{ sourceId: 1, message: 'Header illeggibile', path: 'Pack.zip', recoverable: true, noticeId: 7 }];
  const lastNoticeId = 7;
  handler = (command, args) => {
    if (command === 'dismiss_scan_notices') {
      dismissCalls.push(args);
      const { sourceId = null, message = null } = args;
      if (sourceId == null && message == null) { persistedError = null; recent = []; }
      else if (message != null) {
        persistedError = (persistedError ?? '').split('\n').filter(line => line !== message).join('\n') || null;
        recent = recent.filter(event => !(event.sourceId === sourceId && `${event.path}: ${event.message}` === message));
      }
      return;
    }
    if (command === 'list_sources') return [{ ...source, status: persistedError ? 'error' : 'idle', lastError: persistedError }];
    if (command === 'get_scan_status') return { ...idle, recentErrors: recent, lastNoticeId };
    return catalogFixture(command, args);
  };
  await render(App);
  const center = () => document.querySelector('.scan-notice-center');
  await until(() => center()?.textContent.includes('Header illeggibile'), 'The persisted notice is unified in the header');
  await click(center().querySelector('[aria-label="Chiudi avviso"]'));
  assert.deepEqual(dismissCalls, [{ sourceId: 1, message: 'Pack.zip: Header illeggibile' }]);
  await until(() => !center()?.textContent.includes('Header illeggibile'), 'Dismissed notice disappears');
  await act(async () => { await emit('indexer://error', { sourceId: 1, message: 'Header illeggibile', path: 'Pack.zip', recoverable: true, noticeId: 7 }); });
  persistedError = 'Pack.zip: Header illeggibile';
  await act(async () => { await emit('indexer://completed', {}); });
  assert.ok(!center()?.textContent.includes('Header illeggibile'), 'Late duplicate delivery and stale rows stay masked');
  await act(async () => { await emit('indexer://error', { sourceId: 1, message: 'Header illeggibile', path: 'Pack.zip', recoverable: true, noticeId: 8 }); });
  await until(() => center()?.textContent.includes('Header illeggibile'), 'A genuinely new identical event resurfaces');
  await clear();
  handler = (command, args) => catalogFixture(command, args);
});

test('clear-all discards in-flight snapshots and late events without swallowing post-dismiss occurrences', async () => {
  const old = { ...warn, noticeId: 7 };
  let staleRead, staleStatus, finishDismiss, stale = false, dismissed = false;
  handler = (command, args) => {
    if (command === 'list_sources') {
      if (stale) return new Promise(resolve => { staleRead = resolve; });
      return [{ ...source, lastError: dismissed ? null : 'a.zip: lento' }];
    }
    if (command === 'get_scan_status') {
      if (stale) return new Promise(resolve => { staleStatus = resolve; });
      return { ...idle, lastNoticeId: dismissed ? 7 : 1, recentErrors: [] };
    }
    if (command === 'dismiss_scan_notices') return new Promise(resolve => { finishDismiss = resolve; });
    return catalogFixture(command, args);
  };
  try {
    await render(App);
    await act(async () => { await emit('indexer://error', { ...grave, noticeId: null }); });
    stale = true;
    await act(async () => { await emit('indexer://completed', {}); });
    await until(() => staleRead && staleStatus, 'Both stale reads are in flight');
    await click(button('Chiudi tutti'));
    assert.ok(finishDismiss);
    await act(async () => { await emit('indexer://error', { ...grave, noticeId: 8 }); });
    await act(async () => {
      stale = false;
      dismissed = true;
      finishDismiss();
    });
    await act(async () => {
      staleRead([{ ...source, lastError: 'a.zip: lento' }]);
      staleStatus({ ...idle, lastNoticeId: 7, recentErrors: [old] });
      await emit('indexer://error', old);
    });
    assert.deepEqual([...document.querySelectorAll('.scan-notice-row .notice-text')].map(row => row.textContent), ['grave']);
    assert.equal(button('Mostra tutti (2)'), undefined);
  } finally { await clear(); handler = catalogFixture; }
});

test('Dropbox auth is actionable, dismissible in session and reappears only for a new event', async () => {
  // Display text actually persisted/emitted by IpcError::DropboxAuthRequired.
  const marker = 'Riautorizza Dropbox per accedere ai file remoti.';
  const auth = { sourceId: 2, message: marker, path: null, recoverable: true, noticeId: 4 };
  const dismissCalls = [];
  const cloud = { ...source, id: 2, kind: 'dropbox', name: 'Cloud', rootUri: 'dropbox:///', rootDisplayPath: '/Cloud',
    status: 'unavailable', lastError: marker };
  handler = (command, args) => {
    if (command === 'dismiss_scan_notices') {
      dismissCalls.push(args);
      return;
    }
    if (command === 'list_sources') return [source, cloud];
    if (command === 'get_scan_status') return { ...idle, recentErrors: [], lastNoticeId: dismissCalls.length > 1 ? 5 : 4 };
    if (command === 'get_dropbox_account_status') return { connected: true, accountId: 'x', accountEmail: 'demo@example.test', needsReauth: true };
    return catalogFixture(command, args);
  };
  try {
    await render(App);
    const center = () => document.querySelector('.scan-notice-center');
    await until(center, 'The persisted reauth warning is visible');
    assert.ok(button('Riautorizza Dropbox', center()), 'The real marker has a reauthorization action');
    await click(center().querySelector('[aria-label="Chiudi avviso"]'));
    assert.deepEqual(dismissCalls, [{ sourceId: 2, message: marker }]);
    assert.equal(center(), null, 'A refreshed durable marker stays dismissed in the header');
    assert.match(document.querySelector('#sources').textContent, /Autorizzazione Dropbox necessaria/);
    await act(async () => { await emit('indexer://error', auth); });
    assert.equal(center(), null, 'Late delivery at the backend watermark stays dismissed');
    await act(async () => { await emit('indexer://error', { ...auth, noticeId: 5 }); });
    assert.ok(button('Riautorizza Dropbox', center()), 'A new auth event reopens the notice');
    await act(async () => { await emit('indexer://error', { ...grave, noticeId: null }); });
    await click(button('Chiudi tutti'));
    assert.deepEqual(dismissCalls.at(-1), {});
    assert.equal(center(), null);
  } finally { await clear(); handler = catalogFixture; }
});

test('settings retry and source retry publish identical new failures and recover independently', async () => {
  const attempts = { get_indexer_settings: 0, list_sources: 0 };
  let sourcesAvailable = false;
  handler = (command, args) => {
    if (command === 'get_indexer_settings' && ++attempts[command] < 3) throw { message: `Errore ${command}` };
    if (command === 'list_sources') {
      attempts[command]++;
      if (!sourcesAvailable) throw { message: `Errore ${command}` };
    }
    return catalogFixture(command, args);
  };
  try {
    await render(App);
    const center = () => document.querySelector('.scan-notice-center');
    const row = command => [...center().querySelectorAll('.scan-notice-row')].find(el => el.textContent.includes(`Errore ${command}`));
    assert.match(document.querySelector('#sources').textContent, /Sorgenti non disponibili/);
    assert.doesNotMatch(document.querySelector('#sources').textContent, /Nessuna sorgente registrata/);
    await click(button('Mostra tutti (2)'));
    await click(button('Riprova', row('get_indexer_settings')));
    assert.equal(attempts.get_indexer_settings, 2);
    assert.ok(row('get_indexer_settings'));
    await click(button('Riprova', row('get_indexer_settings')));
    assert.equal(attempts.get_indexer_settings, 3);
    await click(row('list_sources').querySelector('[aria-label="Chiudi avviso"]'));
    assert.equal(center(), null);
    await act(async () => { await emit('indexer://completed', {}); });
    assert.ok(row('list_sources'), 'An identical failure from a new read is visible');
    sourcesAvailable = true;
    const before = attempts.list_sources;
    await click(button('Riprova', row('list_sources')));
    assert.equal(attempts.list_sources, before + 1);
    assert.doesNotMatch(document.querySelector('#sources').textContent, /Sorgenti non disponibili/);
    assert.equal(center(), null);
  } finally { await clear(); handler = catalogFixture; }
});

test('dismiss IPC failures surface a dismiss error without losing the notice', async () => {
  handler = (command, args) => {
    if (command === 'dismiss_scan_notices') throw { code: 'DATABASE_ERROR', message: 'Scrittura avvisi fallita' };
    if (command === 'list_sources') return [{ ...source, status: 'error', lastError: 'Pack.zip: Header illeggibile' }];
    if (command === 'get_scan_status') return { ...idle, recentErrors: [], lastNoticeId: 1 };
    return catalogFixture(command, args);
  };
  await render(App);
  const center = () => document.querySelector('.scan-notice-center');
  await until(() => center()?.textContent.includes('Header illeggibile'), 'The notice is visible before dismissal');
  await click(center().querySelector('[aria-label="Chiudi avviso"]'));
  await until(() => center()?.textContent.includes('Scrittura avvisi fallita'), 'IPC dismiss failures are reported');
  assert.match(center().textContent, /Header illeggibile/);
  await clear();
  handler = (command, args) => catalogFixture(command, args);
});
