import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { after, before, test } from 'node:test';
import { createSsrTestServer } from './fixtures/viteSsr.mjs';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { JSDOM } from 'jsdom';
import { mockIPC } from '@tauri-apps/api/mocks';
import { catalogFixture } from './fixtures/catalog.mjs';

let server;
let SourceSidebar;
let TopCommandBar;
let sourceErrorMessage;
let canonicalNoticeLine;
let splitNoticeLine;
let collectScanNotices;

before(async () => {
  server = await createSsrTestServer();
  ({ SourceSidebar, sourceErrorMessage } = await server.ssrLoadModule('/src/components/SourceSidebar.tsx'));
  ({ TopCommandBar } = await server.ssrLoadModule('/src/components/TopCommandBar.tsx'));
  ({ canonicalNoticeLine, splitNoticeLine, collectScanNotices } = await server.ssrLoadModule('/src/components/ScanNoticeCenter.tsx'));
});

after(async () => {
  await server?.close();
});

const source = {
  id: 1,
  kind: 'local_dir',
  name: 'Stampa3D',
  rootUri: 'file:///D:/Stampa3D',
  rootDisplayPath: 'D:\\Stampa3D',
  status: 'idle',
  lastError: null,
  lastScanAt: null,
  modelCount: 120,
  fileCount: 340,
};

const noop = () => {};
const idleStatus = { isRunning: false, isPaused: false, activeSourceId: null, pass: null, phaseLabel: null,
  processed: 0, total: 0, currentItem: null, recentErrors: [], lastNoticeId: 0 };

test('T022 sidebar renders add action, source status and counts', () => {
  const html = renderToStaticMarkup(
    SourceSidebar({ sources: [source], busySourceId: null, onAddFolder: noop, onScanSource: noop, onRemoveSource: noop }),
  );
  assert.match(html, /Aggiungi cartella/);
  assert.match(html, /Stampa3D/);
  assert.match(html, /idle/);
  assert.match(html, /120/);
  assert.match(html, /340/);
  assert.match(html, /Scansiona/);
  assert.match(html, /Rimuovi/);
  assert.match(html, /data-status="idle"/);
});

test('T022 sidebar keeps status summaries but no longer duplicates header notices', () => {
  const html = renderToStaticMarkup(
    SourceSidebar({
      sources: [{ ...source, status: 'error', lastError: 'Pack.zip: disco scollegato' }],
      busySourceId: null,
      onAddFolder: noop,
      onScanSource: noop,
      onRemoveSource: noop,
    }),
  );
  assert.match(html, /data-status="error"/);
  assert.doesNotMatch(html, /disco scollegato/);
  assert.doesNotMatch(html, /role="alert"/);
});

test('T022 sidebar maps overlap and invalid path codes to user-facing messages', () => {
  assert.match(sourceErrorMessage({ code: 'SOURCE_OVERLAP', message: 'overlap' }), /già registrata|sovrapp/i);
  assert.match(sourceErrorMessage({ code: 'INVALID_PATH', message: 'bad' }), /non valido|leggibile/i);
  assert.match(sourceErrorMessage({ code: 'SCAN_ALREADY_RUNNING', message: 'busy' }), /già in corso/i);
  assert.equal(sourceErrorMessage({ code: 'INTERNAL_ERROR', message: 'boom' }), 'boom');
});

test('T022 topbar renders scan-all action and idle pill', () => {
  const html = renderToStaticMarkup(
    createElement(TopCommandBar, {
      status: idleStatus,
      onScanAll: noop,
      onCancelScan: noop,
    }),
  );
  assert.match(html, /Scansiona tutto/);
  assert.match(html, /Pronto/);
});

for (const version of ['42.7.13', null]) {
  test(`T006 app ${version ? 'shows the Tauri version' : 'keeps the catalog usable without version metadata'}`, async () => {
    const dom = new JSDOM('<div id="root"></div>', { pretendToBeVisual: true, url: 'http://localhost' });
    const ResizeObserver = class { observe() {} unobserve() {} disconnect() {} };
    dom.window.ResizeObserver = ResizeObserver;
    const globals = { window: dom.window, document: dom.window.document, ResizeObserver, IS_REACT_ACT_ENVIRONMENT: true };
    Object.assign(globalThis, globals);
    let versionRequests = 0;
    mockIPC((command, args) => {
      if (command === 'plugin:app|version') {
        versionRequests += 1;
        if (version === null) throw new Error('Metadata unavailable');
        return version;
      }
      return catalogFixture(command, args);
    }, { shouldMockEvents: true });
    const root = createRoot(document.querySelector('#root'));
    try {
      const { App } = await server.ssrLoadModule('/src/App.tsx');
      await act(async () => root.render(createElement(App)));
      assert.equal(versionRequests, 1);
      const header = document.querySelector('.command-area');
      assert.equal(header.querySelector('input[type="search"]').disabled, false);
      assert.equal(header.querySelector('[role="alert"]'), null);
      if (version === null) assert.doesNotMatch(header.textContent, /\bv\d+\.\d+\.\d+\b/);
      else assert.ok(header.textContent.includes(version));
    } finally {
      await act(async () => root.unmount());
      dom.window.close();
      for (const name of Object.keys(globals)) delete globalThis[name];
    }
  });
}

test('T006 version permission is scoped to the app version command', async () => {
  const { permissions } = JSON.parse(await readFile('src-tauri/capabilities/default.json', 'utf8'));
  assert.ok(permissions.includes('core:app:allow-version'));
  assert.ok(!permissions.some(permission => ['core:default', 'core:app:default'].includes(permission)));
});

test('T022 topbar renders running progress pill with cancel', () => {
  const html = renderToStaticMarkup(
    createElement(TopCommandBar, {
      status: { ...idleStatus, isRunning: true, isPaused: false, activeSourceId: 1, pass: 1, phaseLabel: 'Inventario cartelle', processed: 40, total: 100, currentItem: 'D:\\Stampa3D' },
      onScanAll: noop,
      onCancelScan: noop,
      onPauseScan: noop,
      onResumeScan: noop,
    }),
  );
  assert.match(html, /Passata 1/);
  assert.match(html, /Pausa/);
  assert.match(html, /Inventario cartelle/);
  assert.match(html, /40/);
  assert.match(html, /Annulla/);
  assert.match(html, /role="progressbar"/);
});

test('T022 notice center deduplicates live, recent and persisted rows with newest first', () => {
  const status = { ...idleStatus, lastNoticeId: 7,
    recentErrors: [{ sourceId: 1, message: 'Header illeggibile', path: 'Pack.zip', recoverable: true, noticeId: 7 }] };
  const sources = [{ ...source, lastError: 'Pack.zip: Header illeggibile\nAltri avvisi: 2' }];
  assert.deepEqual(collectScanNotices({ live: [], recent: status.recentErrors, sources }).map(n => n.message),
    ['Header illeggibile', 'Altri avvisi: 2']);
  const html = renderToStaticMarkup(
    createElement(TopCommandBar, { status, sources, onScanAll: noop, onCancelScan: noop }),
  );
  assert.equal(html.match(/>Header illeggibile</g)?.length, 1);
  assert.match(html, /Avviso/);
  assert.match(html, /Stampa3D/);
  assert.match(html, /Mostra tutti \(2\)/);
  assert.match(html, /aria-expanded="false"/);
});

test('T022 notice center splits Windows paths and renders zero notices in zero pixels', () => {
  assert.deepEqual(splitNoticeLine('C:\\Atelier\\Pack.zip: Archivio cifrato'), { path: 'C:\\Atelier\\Pack.zip', message: 'Archivio cifrato' });
  assert.deepEqual(splitNoticeLine('sola riga'), { path: null, message: 'sola riga' });
  assert.equal(canonicalNoticeLine('bad%\nmesh', 'box.zip/part.stl'), 'box.zip/part.stl: bad%25%0Amesh');
  const notices = collectScanNotices({ live: [], recent: [],
    sources: [{ ...source, lastError: 'C:\\Atelier\\Pack.zip: Archivio cifrato' }] });
  assert.deepEqual(notices.map(n => [n.path, n.message, n.canonical]),
    [['C:\\Atelier\\Pack.zip', 'Archivio cifrato', 'C:\\Atelier\\Pack.zip: Archivio cifrato']]);
  const html = renderToStaticMarkup(
    createElement(TopCommandBar, { status: idleStatus, sources: [{ ...source, lastError: 'C:\\Atelier\\Pack.zip: Archivio cifrato' }], onScanAll: noop, onCancelScan: noop }),
  );
  assert.match(html, /C:\\Atelier\\Pack\.zip/);
  assert.match(html, /class="break-path"/);
  assert.match(html, /Chiudi avviso/);
  const empty = renderToStaticMarkup(createElement(TopCommandBar, { status: idleStatus, onScanAll: noop, onCancelScan: noop }));
  assert.doesNotMatch(empty, /scan-notice-center/);
});

test('T022 notice center marks unrecoverable errors with role=alert', () => {
  const warning = renderToStaticMarkup(createElement(TopCommandBar, {
    status: { ...idleStatus, recentErrors: [{ sourceId: 1, message: 'lento', recoverable: true }] },
    onScanAll: noop, onCancelScan: noop,
  }));
  assert.doesNotMatch(warning, /role="alert"/);
  const failure = renderToStaticMarkup(createElement(TopCommandBar, {
    status: { ...idleStatus, recentErrors: [{ sourceId: 1, message: 'disco assente', recoverable: false }] },
    onScanAll: noop, onCancelScan: noop,
  }));
  assert.match(failure, /role="alert"/);
  assert.match(failure, /Errore/);
});

test('T022 components keep project tokens and stay WebGL-free', async () => {
  for (const file of ['src/components/SourceSidebar.tsx', 'src/components/TopCommandBar.tsx', 'src/components/ScanNoticeCenter.tsx', 'src/App.tsx']) {
    const code = await readFile(file, 'utf8');
    assert.doesNotMatch(code, /three|webgl|@react-three/i);
    assert.doesNotMatch(code, /#[0-9a-fA-F]{3,8}/);
  }
  const css = await readFile('src/styles/theme.css', 'utf8');
  for (const token of ['--studio-background', '--studio-surface', '--studio-border', '--notice-background', '--notice-border', '--danger']) {
    assert.ok(css.includes(token), `missing token ${token}`);
  }
  assert.ok(/\.scan-notice-drawer[^}]*max-height:\s*12rem/.test(css), 'drawer scrolls within 12rem');
});

test('tree names allow two-line clamp and panel resizers update widths via keyboard and reset', async () => {
  const html = renderToStaticMarkup(
    SourceSidebar({
      sources: [source],
      tree: [{ id: 10, sourceId: 1, parentId: null, relPath: '', name: 'Collezione_Molto_Lunga_Che_Prima_Era_Troncata',
        recursiveModelCount: 12, recursiveFileCount: 30, nestedFolderCount: 0, children: [] }],
      activeFolderId: null,
      activeSourceId: null,
      activePath: [],
      filter: 'all',
      onFilter: noop,
      onNavigate: noop,
      busySourceId: null,
      onAddFolder: noop,
      onScanSource: noop,
      onRemoveSource: noop,
    }),
  );
  assert.match(html, /class="tree-name clamp-2"/);

  const dom = new JSDOM('<div id="root"></div>', { pretendToBeVisual: true, url: 'http://localhost' });
  const ResizeObserver = class { observe() {} unobserve() {} disconnect() {} };
  dom.window.ResizeObserver = ResizeObserver;
  const globals = { window: dom.window, document: dom.window.document, ResizeObserver, IS_REACT_ACT_ENVIRONMENT: true };
  Object.assign(globalThis, globals);
  mockIPC((command, args) => catalogFixture(command, args), { shouldMockEvents: true });
  const root = createRoot(document.querySelector('#root'));
  try {
    const { App } = await server.ssrLoadModule('/src/App.tsx');
    await act(async () => root.render(createElement(App)));
    const shell = document.querySelector('.studio-shell');
    const railSep = document.querySelector('.panel-resizer[data-side="rail"]');
    const inspSep = document.querySelector('.panel-resizer[data-side="inspector"]');
    assert.ok(railSep && inspSep);
    const before = Number(railSep.getAttribute('aria-valuenow'));
    await act(async () => {
      railSep.dispatchEvent(new dom.window.KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
    });
    assert.equal(shell.style.getPropertyValue('--rail-user'), `${before + 16}px`);
    assert.match(dom.window.localStorage.getItem('meshcatalog.panelWidths') ?? '', new RegExp(`"rail":${before + 16}`));
    await act(async () => {
      railSep.dispatchEvent(new dom.window.MouseEvent('dblclick', { bubbles: true }));
    });
    assert.equal(shell.style.getPropertyValue('--rail-user'), '');
  } finally {
    await act(async () => root.unmount());
    dom.window.close();
    for (const name of Object.keys(globals)) delete globalThis[name];
  }
});
