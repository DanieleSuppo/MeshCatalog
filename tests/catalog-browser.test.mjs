import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';
import { JSDOM } from 'jsdom';
import { createSsrTestServer } from './fixtures/viteSsr.mjs';
import { mockConvertFileSrc, mockIPC } from '@tauri-apps/api/mocks';
import { emit } from '@tauri-apps/api/event';
import { catalogFixture } from './fixtures/catalog.mjs';

let server, dom, deferred, failNextPage = false;
let affinityCalls = 0, affinityDeferred = null, directAppeared = false;
let deepOrphanThumb = 810;
const affinityRequests = () => calls.filter(([cmd, args]) => cmd === 'search_catalog' && args.requestAffinity);
const ordinaryCalls = () => calls.filter(([cmd, args]) => cmd === 'search_catalog' && !args.requestAffinity);
const calls = [];
const queries = () => calls.filter(([cmd]) => cmd === 'search_catalog').map(([, args]) => args.query);
const $ = (selector, parent = document) => parent.querySelector(selector);
const wait = (ms) => new Promise(resolve => setTimeout(resolve, ms));
async function until(fn, message) {
  for (let i = 0; i < 100; i++) { const found = fn(); if (found) return found; await wait(12); }
  assert.fail(message);
}
function button(parent, text) {
  const result = [...parent.querySelectorAll('button')].find(el => el.textContent.includes(text));
  assert.ok(result, `Missing button: ${text}`); return result;
}
function type(input, value) {
  Object.getOwnPropertyDescriptor(dom.window.HTMLInputElement.prototype, 'value').set.call(input, value);
  input.dispatchEvent(new dom.window.Event('input', { bubbles: true }));
}
before(async () => {
  dom = new JSDOM('<div id="root"></div>', { pretendToBeVisual: true, url: 'http://localhost' });
  globalThis.window = dom.window; globalThis.document = window.document;
  globalThis.ResizeObserver = window.ResizeObserver = class { observe() {} unobserve() {} disconnect() {} };
  for (const [prop, value] of Object.entries({ clientWidth: 680, clientHeight: 620 })) {
    Object.defineProperty(window.HTMLElement.prototype, prop, { get: () => value });
  }
  mockIPC((cmd, args) => {
    calls.push([cmd, args]);
    if (cmd === 'search_catalog') {
      if (args.requestAffinity) affinityCalls++;
      if (args.query.text === 'drago-errore' && args.requestAffinity) throw { code: 'DATABASE_ERROR', message: 'Affinità temporaneamente non disponibile' };
      if (args.query.text === 'drago-lento' && args.requestAffinity) return new Promise(resolve => { affinityDeferred = () => resolve(catalogFixture(cmd, args)); });
      if (args.query.text === 'errore' && !args.requestAffinity) throw { code: 'DATABASE_ERROR', message: 'Ricerca non disponibile' };
      if (directAppeared && args.query.text === 'drago') {
        const astro = catalogFixture('search_catalog', { query: { ...args.query, text: 'Astrolabio', folderId: 12, offset: 0, limit: 1 } });
        const item = args.query.viewMode === 'files' ? astro.items[0] : { ...astro.items[0], displayTitle: 'Diretto comparso' };
        return { totalModels: 1, totalFiles: 1, subfolders: [], items: [item], facetCounts: {}, queryTimeMs: 7.4 };
      }
    }
    if (cmd === 'search_catalog' && args.query.text === 'lento') return new Promise(resolve => { deferred = () => resolve({ ...catalogFixture(cmd, args), totalModels: 0, items: [] }); });
    if (cmd === 'search_catalog' && args.query.offset > 0 && failNextPage) {
      failNextPage = false; throw { code: 'DATABASE_ERROR', message: 'Pagina temporaneamente non disponibile' };
    }
    const result = catalogFixture(cmd, args);
    if (cmd === 'search_catalog' && args.requestAffinity && args.query.viewMode === 'files' && args.query.offset === 96) {
      const orphan = result.affinity.items[0];
      orphan.thumbnail = { id: deepOrphanThumb, origin: 'creator_image', frameCount: 1, width: 256, height: 256 };
      if (deepOrphanThumb !== 810) result.affinity.items.splice(0, 2, result.affinity.items[1], orphan);
    }
    return result;
  }, { shouldMockEvents: true });
  mockConvertFileSrc('windows');
  server = await createSsrTestServer();
  await server.ssrLoadModule('/src/main.tsx');
});
after(async () => { await server?.close(); dom?.window.close(); });

test('browse, search, inspect and switch views during a scan, without opening user files', async () => {
  const input = await until(() => $('input[type="search"]'), 'The app must mount the catalog search');
  await until(() => $('main')?.textContent.includes('Quadrante'), 'Root folders show representative titles');
  assert.equal(queries()[0].viewMode, 'models');
  assert.equal(queries()[0].folderId, null);
  assert.ok(!document.querySelector('canvas,img'));
  button($('main'), 'Atelier').click();
  await until(() => $('main').textContent.includes('Strumenti') && $('main').textContent.includes('Astrolabio 0'), 'Mixed folders and direct models');
  assert.ok(queries().some(q => q.folderId === 10 && q.sourceId === 1));
  button($('main'), 'Strumenti').click();
  await until(() => queries().at(-1)?.folderId === 12 && $('main').textContent.includes('Astrolabio 0'), 'Scope nested folder');
  button($('main'), 'Astrolabio 0').click();
  await until(() => document.body.textContent.includes('interno/disco.stl'), 'Inspector shows archive contents');
  assert.ok(document.body.textContent.includes('local://D:/Atelier/Strumenti/Astro_0.zip'));
  assert.ok(calls.some(([cmd, args]) => cmd === 'get_model_detail' && args.modelId === 20));
  const detailsBefore = calls.filter(([cmd]) => cmd === 'get_model_detail').length;
  const pagesBefore = queries().length;
  await emit('indexer://batch_updated', { sourceId: 1, updatedFolderIds: [12], updatedModelIds: [999] });
  await until(() => queries().length > pagesBefore, 'Catalog refresh follows a committed batch');
  assert.equal(calls.filter(([cmd]) => cmd === 'get_model_detail').length, detailsBefore, 'Unrelated batches must not reload the complete selected archive');
  assert.equal(document.activeElement, $('#inspector h2'));
  document.activeElement.dispatchEvent(new window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
  await until(() => !$('#inspector').textContent.includes('interno/disco.stl'), 'Escape dismisses Inspector');
  await emit('indexer://progress', { sourceId: 1, pass: 2, phaseLabel: 'Analisi ZIP', processed: 4, total: 30, currentItem: 'parte.zip' });
  await emit('indexer://error', { sourceId: 1, recoverable: true, message: 'Archivio incompleto', path: 'parte.zip' });
  await until(() => document.body.textContent.includes('Archivio incompleto') && $('[aria-label="Annulla scansione"]'), 'Recoverable warnings and progress');
  $('[aria-label="Annulla scansione"]').click();
  await until(() => calls.some(([cmd]) => cmd === 'cancel_index_scan'), 'Cancel without blocking navigation');
  type(input, 'lento'); await until(() => deferred, 'Start slow query');
  type(input, 'Astrolabio'); await until(() => queries().at(-1)?.text === 'Astrolabio', 'Search scoped subtree');
  deferred(); await wait(20);
  assert.ok($('main').textContent.includes('Astrolabio 0'), 'Ignore out-of-order search response');
  button(document, 'Singoli File').click();
  await until(() => $('main').textContent.includes('Strumenti/Astrolabio.png'), 'Standalone image visible with contextual path');
  assert.ok(queries().some(q => q.text === 'Astrolabio' && q.folderId === 12 && q.viewMode === 'files'));
  assert.equal(input.value, 'Astrolabio');
  assert.ok($('main').textContent.includes('Cloud / Online-Only'));
  assert.ok(![...$('main').querySelectorAll('button:not(:disabled)')].some(el => el.textContent.includes('Astrolabio.png')));
  const detailCalls = calls.filter(([cmd]) => cmd === 'get_model_detail').length;
  $('main article').click(); await wait(20);
  assert.equal(calls.filter(([cmd]) => cmd === 'get_model_detail').length, detailCalls, 'Standalone image never requests model details');
  assert.ok(!calls.some(([cmd, args]) => cmd === 'get_model_detail' && args.modelId == null));
  const count = queries().length;
  await emit('indexer://batch_updated', { sourceId: 1, updatedFolderIds: [], updatedModelIds: [] });
  await until(() => queries().length > count, 'Refresh visible SQLite query after a committed orphan-only batch');
  assert.equal(queries().at(-1).viewMode, 'files');
  assert.equal(queries().at(-1).text, 'Astrolabio');
  await emit('indexer://completed', { sourceId: 1, errorsCount: 1, cancelled: false, durationMs: 100, modelsIndexed: 5, filesIndexed: 8 });
  button(document, 'Modelli / Pack').click();
  await until(() => $('main').textContent.includes('Astrolabio 0'), 'Restore model view');
  const scroll = $('[aria-label="Risultati del catalogo"]');
  assert.ok(scroll); failNextPage = true; scroll.scrollTop = 27000; scroll.dispatchEvent(new window.Event('scroll'));
  await until(() => queries().some(q => q.offset > 0), 'Scroll fetches later SQLite pages');
  await until(() => $('main').textContent.includes('Pagina temporaneamente non disponibile'), 'Page failure can be retried');
  button($('main'), 'Riprova').click();
  const deep = queries().at(-1);
  await until(() => [...scroll.querySelectorAll('.card-title')].some(el => {
    const index = Number(el.textContent.match(/^Astrolabio (\d+)$/)?.[1]);
    return index >= deep.offset && index < deep.offset + deep.limit;
  }), 'Deep window renders records from the retried page');
  const deepQueries = () => queries().filter(q => q.offset === deep.offset && q.text === deep.text).length;
  const beforeBoundary = deepQueries();
  // Approach the next page with the previous page still visible in the overscan window.
  const renderedRows = [...scroll.querySelectorAll('.virtual-row')];
  const rowHeight = renderedRows[0].getBoundingClientRect().height || Number.parseFloat(renderedRows[0].style.height);
  const columns = renderedRows.at(-1).children.length;
  scroll.scrollTop = (deep.offset + deep.limit) / columns * rowHeight - 200;
  scroll.dispatchEvent(new window.Event('scroll'));
  await until(() => queries().some(q => q.offset === deep.offset + deep.limit), 'Prefetch next visible page');
  assert.equal(deepQueries(), beforeBoundary, 'Overlapping windows reuse the already visible page');
  assert.ok(queries().every(q => q.limit > 0 && q.limit < 500));
  assert.ok($('main').querySelectorAll('button').length < 100, 'DOM bounded independently of 50,010 hits');
  button(document, 'Scansiona tutto').click();
  await until(() => calls.some(([cmd, args]) => cmd === 'start_index_scan' && !args?.sourceId), 'Scan all without source argument');
  button($('#sources'), 'Locali').click();
  await until(() => queries().at(-1)?.sourceFilter === 'local' && queries().at(-1)?.folderId === null, 'Local filter clears folder scope');
  button($('#sources'), 'Tutte le sorgenti').click();
  await until(() => queries().at(-1)?.sourceFilter === 'all' && queries().at(-1)?.sourceId === null, 'All sources clears source scope');
  const toggle = $('#sources button[aria-expanded]');
  if (toggle.getAttribute('aria-expanded') === 'true') { toggle.click(); await wait(20); }
  assert.equal(toggle.getAttribute('aria-expanded'), 'false');
  assert.ok(!$('#sources').textContent.includes('Strumenti'));
  toggle.click(); await until(() => $('#sources').textContent.includes('Strumenti'), 'Expanding a source reveals its children');
  button($('#sources'), 'Strumenti').click();
  await until(() => $('#sources button[aria-current="location"]')?.textContent.includes('Strumenti'), 'Tree highlights selected folder');
});

test('affinity is explicit-only, separate, paginated, and retired when a direct result appears', async () => {
  const input = $('input[type="search"]');
  type(input, '');
  await until(() => queries().at(-1)?.text === '', 'Clear previous search text');
  const resetMark = queries().length;
  button($('main'), 'Catalogo').click();
  await until(() => queries().slice(resetMark).some(q => q.folderId === null && q.text === ''), 'Reset scope before affinity scenario');
  const affinityBefore = affinityRequests().length;
  type(input, 'drago');
  const show = await until(() => [...document.querySelectorAll('button')].find(el => el.textContent.includes('Mostra affinità tematiche')), 'Affinity opt-in button appears only on explicit zero-direct state');
  assert.match($('main').textContent, /Nessun risultato/);
  assert.equal(affinityRequests().length, affinityBefore, 'No affinity prefetch before user action');
  assert.ok(ordinaryCalls().every(([, args]) => !('requestAffinity' in args)), 'Ordinary searches keep the { query } payload');
  assert.equal(show.tagName, 'BUTTON');
  show.focus();
  assert.equal(document.activeElement, show, 'Opt-in is keyboard reachable as a native button');
  show.click(); // Native button activation (Enter/Space) path in jsdom.
  await until(() => $('main').textContent.includes('Affinità tematiche') && $('main').textContent.includes('Cavaliere affinita 0'), 'Separate affinity section renders its own items');
  assert.ok($('main').textContent.includes('0 modelli'), 'Direct totals stay authoritative in the heading');
  const first = affinityRequests().at(-1);
  assert.equal(first[1].requestAffinity, true);
  assert.deepEqual([first[1].query.text, first[1].query.viewMode, first[1].query.offset], ['drago', 'models', 96 - 96, 0].slice(0, 3));
  const affinityScroll = $('[aria-label="Affinità tematiche"]');
  assert.ok(affinityScroll, 'Affinity section is its own labelled virtualized region');
  const affinityRowH = Number.parseFloat(affinityScroll.querySelectorAll('.virtual-row')[1]?.style.height || '340');
  affinityScroll.scrollTop = 48 * affinityRowH + 100; affinityScroll.dispatchEvent(new window.Event('scroll'));
  await until(() => affinityRequests().some(([, args]) => args.query.offset === 96 && args.query.viewMode === 'models'), 'Affinity pagination propagates view mode at offset 96');
  await until(() => affinityScroll.textContent.includes('Cavaliere affinita 96'), 'Second affinity page renders from the affinity branch only');
  assert.ok(!calls.some(([cmd, args]) => cmd === 'search_catalog' && args.query.offset === 96 && !args.requestAffinity && args.query.text === 'drago'), 'Direct branch is never read for affinity pages');
  assert.ok(!document.querySelector('main canvas'), 'Affinity browsing mounts no 3D viewer');

  // Criteria change resets the opt-in; an empty affinity section stays explicit and empty.
  type(input, 'drago-vuoto');
  const showEmpty = await until(() => [...document.querySelectorAll('button')].find(el => el.textContent.includes('Mostra affinità tematiche')), 'Opt-in returns after criteria change');
  assert.ok(!$('main').textContent.includes('Cavaliere affinita'), 'Affinity section cleared on criteria change');
  showEmpty.click();
  await until(() => $('main').textContent.includes('Affinità tematiche') && $('main').textContent.includes('Nessuna affinità tematica'), 'Empty affinity section is shown explicitly');

  // A late affinity response for old criteria must not resurrect the section.
  type(input, 'drago-lento');
  const showSlow = await until(() => [...document.querySelectorAll('button')].find(el => el.textContent.includes('Mostra affinità tematiche')), 'Slow affinity opt-in');
  showSlow.click();
  await until(() => affinityDeferred, 'Slow affinity request in flight');
  type(input, 'Astrolabio');
  await until(() => $('main').textContent.includes('Astrolabio 0'), 'New direct criteria render while affinity is pending');
  affinityDeferred(); affinityDeferred = null; await wait(40);
  assert.ok(!$('main').textContent.includes('Affinità tematiche'), 'Late affinity response is discarded');

  // After a committed batch a direct hit retires the section.
  type(input, 'drago');
  const showAgain = await until(() => [...document.querySelectorAll('button')].find(el => el.textContent.includes('Mostra affinità tematiche')), 'Affinity opt-in before batch');
  showAgain.click();
  await until(() => $('main').textContent.includes('Cavaliere affinita 0'), 'Affinity visible before batch');
  directAppeared = true;
  await emit('indexer://batch_updated', { sourceId: 1, updatedFolderIds: [12], updatedModelIds: [20] });
  await until(() => $('main').textContent.includes('Diretto comparso'), 'Direct result revalidated after batch');
  await wait(40);
  assert.ok(!$('main').textContent.includes('Affinità tematiche'), 'Affinity section retired when a direct result appears');
  directAppeared = false;

  // Affinity failure is distinct from direct zero and keeps direct controls.
  type(input, 'drago-errore');
  const showError = await until(() => [...document.querySelectorAll('button')].find(el => el.textContent.includes('Mostra affinità tematiche')), 'Affinity error opt-in');
  showError.click();
  await until(() => $('main').textContent.includes('Affinità temporaneamente non disponibili') || $('main').textContent.includes('Affinità temporaneamente non disponibile'), 'Affinity error is surfaced');
  assert.ok($('main').textContent.includes('Nessun risultato'), 'Direct empty state preserved on affinity error');

  // A direct failure is never presented as zero-direct affinity eligibility.
  type(input, 'errore');
  await until(() => $('main').textContent.includes('Conteggi non disponibili'), 'Direct error state');
  assert.ok(![...document.querySelectorAll('button')].some(el => el.textContent.includes('Mostra affinità tematiche')), 'No affinity button on direct error');
});

test('orphan Inspector follows the refreshed affinity window by ID', async () => {
  button(document, 'Singoli File').click();
  type($('input[type="search"]'), 'drago');
  (await until(() => [...document.querySelectorAll('button')].find(el => el.textContent.includes('Mostra affinità tematiche')), 'Explicit affinity request')).click();
  const scroll = await until(() => $('[aria-label="Affinità tematiche"]'), 'Affinity viewport');
  scroll.scrollTop = 48 * 300 + 100;
  scroll.dispatchEvent(new window.Event('scroll'));
  const card = await until(() => [...scroll.querySelectorAll('.item-card')].find(el => el.textContent.includes('Affinita_96.png')), 'Orphan on second affinity page');
  card.click();
  const showsThumb = id => $('#inspector .thumbnail')?.style.backgroundImage.includes(`/${id}`);
  await until(() => showsThumb(810), 'Initial selected orphan preview');
  const before = calls.length;
  deepOrphanThumb = 811;
  await emit('indexer://batch_updated', { sourceId: 1, updatedFolderIds: [], updatedModelIds: [], previewOnly: true });
  await until(() => showsThumb(811), 'Refreshed page updates the orphan after reorder');
  const searches = calls.slice(before).filter(([cmd]) => cmd === 'search_catalog');
  assert.ok(searches.some(([, args]) => args.requestAffinity && args.query.offset === 96));
  assert.ok(searches.every(([, { query }]) => query.limit === 96 && [0, 96].includes(query.offset)));
});
