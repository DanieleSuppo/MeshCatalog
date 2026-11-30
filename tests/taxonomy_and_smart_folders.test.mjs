import assert from 'node:assert/strict';
import { after, afterEach, before, beforeEach, test } from 'node:test';
import { act, createElement } from 'react';
import { JSDOM } from 'jsdom';
import { mockIPC } from '@tauri-apps/api/mocks';
import { emit } from '@tauri-apps/api/event';
import { catalogFixture } from './fixtures/catalog.mjs';
import { createSsrTestServer } from './fixtures/viteSsr.mjs';

// US2: exercise the real App against the two SQLite read contracts.
const tags = [
  ['print_tech', 'resin', 'Resina'], ['print_tech', 'fdm', 'FDM'],
  ['category', 'miniature', 'Miniatura'], ['theme', 'fantasy', 'Fantasy'],
  ['support_state', 'presupported', 'Pre-supportato'], ['scale', '32mm', '32mm'],
  ['creator', 'artisan_guild', 'Artisan Guild'],
].map(([facet, slug, labelIt], id) => ({ facet, slug, labelIt, labelEn: labelIt, id: id + 1 }));

let dom, server, App, createRoot, root, queries;
const $ = (s) => document.querySelector(s);
const findButton = (parent, text) => [...parent.querySelectorAll('button')].find(el => el.textContent.includes(text));
function checkbox(name) {
  const label = [...document.querySelectorAll('#sources label')].find(el => el.textContent.startsWith(name));
  const input = label?.querySelector('input[type="checkbox"]');
  assert.ok(input, `Filtro accessibile mancante: ${name}`);
  return input;
}
async function click(el) { assert.ok(el); await act(async () => el.click()); }
const lastQuery = () => queries.filter(q => q.offset === 0).at(-1);
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));

before(async () => {
  dom = new JSDOM('<div id="root"></div>', { url: 'http://localhost', pretendToBeVisual: true });
  globalThis.window = dom.window; globalThis.document = window.document;
  globalThis.IS_REACT_ACT_ENVIRONMENT = true;
  globalThis.ResizeObserver = window.ResizeObserver = class { observe() {} unobserve() {} disconnect() {} };
  for (const [prop, value] of Object.entries({ clientWidth: 680, clientHeight: 620 })) {
    Object.defineProperty(window.HTMLElement.prototype, prop, { get: () => value });
  }
  ({ createRoot } = await import('react-dom/client'));
  server = await createSsrTestServer();
  ({ App } = await server.ssrLoadModule('/src/App.tsx'));
});
after(async () => { await server?.close(); dom?.window.close(); });
beforeEach(async () => {
  queries = [];
  mockIPC((cmd, args) => {
    if (cmd === 'list_taxonomy_tags') return tags;
    if (cmd !== 'search_catalog') return catalogFixture(cmd, args);
    const { query } = args;
    queries.push(query);
    const { print_tech = [], theme = [] } = query.facets;
    const filtered = Object.values(query.facets).some(slugs => slugs.length);
    // Reuse the fixture's recursive result page instead of its root browse page.
    const page = catalogFixture(cmd, { query: { ...query, text: filtered ? 'Astrolabio' : query.text } });
    const counts = {};
    for (const { facet, slug, labelIt } of tags) {
      const count = facet === 'print_tech' && theme.length ? (slug === 'fdm' ? 0 : 3)
        : facet === 'theme' && print_tech.length === 1 && print_tech[0] === 'fdm' ? 0 : 7;
      if (count || query.facets[facet]?.includes(slug)) (counts[facet] ??= []).push({ slug, labelIt, count });
    }
    if (print_tech.length === 1 && print_tech[0] === 'fdm' && theme.length) {
      return { ...page, totalModels: 0, totalFiles: 0, items: [], facetCounts: counts };
    }
    if (filtered && query.viewMode === 'files') {
      page.items = page.items.filter(file => file.modelId !== null);
      page.totalFiles = 1;
    }
    return { ...page, facetCounts: counts };
  }, { shouldMockEvents: true });
  root = createRoot($('#root'));
  await act(async () => root.render(createElement(App)));
});
afterEach(async () => { await act(async () => root.unmount()); });

test('US2: six named groups, disjunctive counts, multi-select and reset at the catalog root', async () => {
  assert.match($('#sources').textContent, /FILTRI AUTOMATICI/);
  assert.deepEqual([...document.querySelectorAll('#sources legend')].map(el => el.textContent),
    ['Tecnologia di stampa', 'Categoria', 'Tema', 'Stato supporti', 'Scala', 'Creator']);
  for (const tag of tags) assert.equal(checkbox(tag.labelIt).checked, false);
  assert.ok($('.folder-card')); assert.equal($('.item-card'), null);
  await click(checkbox('Resina'));
  assert.deepEqual(lastQuery().facets, { print_tech: ['resin'] });
  assert.equal(lastQuery().text, ''); assert.equal(lastQuery().folderId, null);
  assert.equal($('.folder-card'), null); assert.match($('.item-card').textContent, /Astrolabio 0/);
  assert.match($('main [role="status"]').textContent, /filtr|ricerca/i);
  await click($('.item-card'));
  const fdm = checkbox('FDM'); fdm.focus(); await click(fdm);
  assert.equal(document.activeElement, fdm);
  assert.equal($('.item-card').getAttribute('aria-pressed'), 'true', 'Refining results preserves the inspected model');
  await click(checkbox('Fantasy'));
  assert.deepEqual(lastQuery().facets, { print_tech: ['resin', 'fdm'], theme: ['fantasy'] });
  assert.match(checkbox('Resina').labels[0].textContent, /3/);
  assert.match(checkbox('FDM').labels[0].textContent, /0/);
  assert.equal(checkbox('FDM').checked, true); assert.equal(checkbox('FDM').disabled, false);
  await click(checkbox('FDM'));
  assert.deepEqual(lastQuery().facets, { print_tech: ['resin'], theme: ['fantasy'] });
  await click(findButton($('#sources'), 'Azzera'));
  assert.deepEqual(lastQuery().facets, {});
  assert.ok($('.folder-card')); assert.equal($('.item-card'), null);
});

test('US2: switching views preserves text, source kind, source, folder and selected facets', async () => {
  await click(findButton($('#sources'), 'Locali'));
  await click(findButton($('main'), 'Atelier'));
  const input = $('input[type="search"]');
  await act(async () => {
    Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value').set.call(input, 'pupazzetti fantasy');
    input.dispatchEvent(new window.Event('input', { bubbles: true }));
  });
  await act(() => wait(65));
  await click(checkbox('Resina')); await click(checkbox('Miniatura'));
  for (const [label, mode, title] of [['Singoli File', 'files', 'Astro_0.zip'], ['Modelli / Pack', 'models', 'Astrolabio 0']]) {
    await click(findButton($('.view-switch'), label));
    assert.deepEqual(lastQuery(), { text: 'pupazzetti fantasy', folderId: 10, sourceId: 1, sourceFilter: 'local',
      viewMode: mode, facets: { print_tech: ['resin'], category: ['miniature'] }, limit: 96, offset: 0 });
    assert.equal(input.value, 'pupazzetti fantasy'); assert.equal($('.card-title').textContent, title);
    assert.equal(checkbox('Resina').checked && checkbox('Miniatura').checked, true);
  }
  await click(findButton($('#sources'), 'Azzera'));
  assert.equal(input.value, 'pupazzetti fantasy'); assert.equal(lastQuery().folderId, 10);
});

test('US2: a facet-only empty result offers a reset within the current folder', async () => {
  await click(findButton($('main'), 'Atelier'));
  assert.ok($('.folder-card'));
  await click(checkbox('Resina'));
  assert.equal($('.folder-card'), null); assert.ok($('.item-card'));
  await click(checkbox('FDM')); await click(checkbox('Fantasy'));
  await click(checkbox('Resina')); // Only FDM + Fantasy remains; neither selected zero-count option disappears.
  assert.match($('.empty-catalog').textContent, /Nessun risultato/);
  assert.doesNotMatch($('.empty-catalog').textContent, /scansione/i);
  await click(findButton($('.empty-catalog'), 'filtri'));
  assert.equal(lastQuery().folderId, 10); assert.deepEqual(lastQuery().facets, {});
  assert.ok($('.folder-card'));
});

test('US2: index revisions retain filtered scroll; a changed facet resets it', async () => {
  await click(checkbox('Resina'));
  const viewport = $('.grid-viewport');
  await act(async () => { viewport.scrollTop = 27000; viewport.dispatchEvent(new window.Event('scroll')); });
  assert.ok(queries.some(q => q.offset > 0 && q.facets.print_tech.includes('resin')));
  const before = queries.length;
  await act(async () => {
    await emit('indexer://batch_updated', { sourceId: 1, updatedFolderIds: [], updatedModelIds: [21] });
    await wait(325);
  });
  assert.ok(queries.slice(before).some(q => q.offset > 0));
  assert.equal($('.grid-viewport').scrollTop, 27000);
  await click(checkbox('Miniatura'));
  assert.equal($('.grid-viewport').scrollTop, 0); assert.match($('.card-title').textContent, /Astrolabio 0/);
});
