import assert from 'node:assert/strict';
import { after, afterEach, before, beforeEach, test } from 'node:test';
import { act, createElement } from 'react';
import { JSDOM } from 'jsdom';
import { readFile } from 'node:fs/promises';
import { mockConvertFileSrc, mockIPC } from '@tauri-apps/api/mocks';
import { emit } from '@tauri-apps/api/event';
import { catalogFixture } from './fixtures/catalog.mjs';
import { createSsrTestServer } from './fixtures/viteSsr.mjs';

// US2: exercise the real App against the two SQLite read contracts.
const tags = [
  ['print_tech', 'resin', 'Resina'], ['print_tech', 'fdm', 'FDM'],
  ['category', 'miniature', 'Miniatura'], ['theme', 'fantasy', 'Fantasy'],
  ['support_state', 'presupported', 'Pre-supportato'], ['scale', '32mm', '32mm'],
  ['creator', 'artisan_guild', 'Artisan Guild'], ['print_tech', 'unknown', 'Sconosciuta'],
].map(([facet, slug, labelIt], id) => ({ facet, slug, labelIt, labelEn: labelIt, id: id + 1 }));

let dom, server, App, FolderCard, ModelOrFileCard, CatalogGrid, createRoot, root, queries;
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
  ({ FolderCard } = await server.ssrLoadModule('/src/components/FolderCard.tsx'));
  ({ CatalogGrid } = await server.ssrLoadModule('/src/components/CatalogGrid.tsx'));
  ({ ModelOrFileCard } = await server.ssrLoadModule('/src/components/ModelOrFileCard.tsx'));
  const style = document.createElement('style');
  style.textContent = await readFile(new URL('../src/styles/theme.css', import.meta.url), 'utf8');
  document.head.append(style);
  mockConvertFileSrc('windows');
});
after(async () => { await server?.close(); dom?.window.close(); });
beforeEach(() => { root = createRoot($('#root')); });
afterEach(async () => { await act(async () => root.unmount()); });
async function render(component, props) {
  await act(async () => root.render(createElement(component, props)));
}
async function mountFacetApp() {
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
  await render(App);
}

test('US2: six named groups, disjunctive counts, multi-select and reset at the catalog root', async () => {
  await mountFacetApp();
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
  await mountFacetApp();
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
  await mountFacetApp();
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
  await mountFacetApp();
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

// US3: folder previews consume hydrated DTOs and the thumbnail protocol only.
const thumb = id => ({ id, origin: id % 2 ? 'wgpu_render' : 'creator_image',
  frameCount: id % 2 ? 4 : 1, width: id % 2 ? 1024 : 256, height: 256 });
const folder = {
  ...catalogFixture('get_folder_tree')[0], recursiveModelCount: 23, recursiveFileCount: 81,
  resinModelCount: 17, fdmModelCount: 5, heroThumbnail: thumb(1), mosaicThumbnails: [2, 3, 4].map(thumb),
  scrubItems: Array.from({ length: 13 }, (_, i) => ({ modelId: 400 + i, displayTitle: `Modello ${i + 1}`, thumbnail: thumb(101 + i) })),
};
function assertThumb(el, id) {
  assert.ok(el, `Missing thumbnail ${id}`);
  assert.equal(el.style.backgroundImage, `url("http://mcthumb.localhost/${id}")`);
  assert.equal(el.dataset.frames, id % 2 ? '4' : '1');
  if (id % 2) {
    const style = window.getComputedStyle(el);
    assert.equal(style.backgroundSize, '400% 100%');
    assert.equal(el.style.getPropertyValue('--preferred-frame'), '0');
    assert.equal(el.style.getPropertyValue('--scrub-frame'), '');
  }
}
async function pointer(target, event, clientX, pointerType = 'mouse') {
  const move = new window.MouseEvent(event, { clientX, bubbles: true });
  Object.defineProperty(move, 'pointerType', { value: pointerType });
  await act(async () => target.dispatchEvent(move));
}

test('US3: zero through four previews use only the available slots, with a textual fallback', async () => {
  for (const count of [0, 1, 2, 3, 4, 5]) {
    const previews = Array.from({ length: count }, (_, i) => thumb(i + 1));
    await render(FolderCard, { folder: { ...folder, heroThumbnail: previews[0] ?? null, mosaicThumbnails: previews.slice(1), scrubItems: [] } });
    const thumbnails = [...document.querySelectorAll('.folder-card .thumbnail')];
    assert.equal(thumbnails.length, Math.min(count, 4));
    const layout = window.getComputedStyle($('.folder-bento'));
    assert.equal(layout.display, 'grid');
    const tracks = layout.gridTemplateColumns.replace(/\([^)]*\)/g, '').trim().split(/\s+/);
    assert.equal(tracks.length, count > 1 ? 2 : 1);
    assert.ok(!$('.folder-card img, .folder-card canvas'));
    if (!count) {
      assert.equal($('.folder-hero, .folder-mosaic'), null);
      for (const sample of folder.sampleTitles) assert.ok($('.folder-card').textContent.includes(sample));
    } else {
      assertThumb($('.folder-hero .thumbnail'), 1);
      assert.equal(document.querySelectorAll('.folder-mosaic > *').length, thumbnails.length - 1);
      thumbnails.forEach((el, i) => assertThumb(el, i + 1));
    }
    assert.equal($('.folder-scrub-title'), null);
  }
  await render(FolderCard, { folder: { ...folder, heroThumbnail: null, mosaicThumbnails: [], scrubItems: [], sampleTitles: [] } });
  assert.match($('.folder-card').textContent, /Nessuna anteprima/);
  await pointer($('.folder-bento'), 'pointermove', 100);
  assert.equal($('.folder-scrub-preview, .folder-key-hint, .folder-card img, .folder-card canvas'), null);
});

test('US3: each badge describes the recursive counts and the actual origin', async () => {
  for (const [originKind, label] of [['local', 'SSD'], ['cloud', 'Cloud'], ['mixed', 'Misto']]) {
    await render(FolderCard, { folder: { ...folder, originKind } });
    assert.match($('.card-counts').textContent, /23 modelli · 81 file/);
    const badges = [...document.querySelectorAll('.folder-badge')].map(el => el.textContent);
    assert.deepEqual(badges.sort(), ['Resina 17', 'FDM 5', label].sort());
  }
});

test('US3: folder origin appears once; Online-Only means actual placeholders', async () => {
  for (const [originKind, label] of [['local', 'SSD'], ['cloud', 'Cloud'], ['mixed', 'Misto']]) {
    for (const hasCloudPlaceholder of [false, true]) {
      await render(FolderCard, { folder: { ...folder, originKind, hasCloudPlaceholder } });
      assert.equal($('.folder-badge[data-origin]').textContent, label);
      assert.equal($('.card-foot .cloud-badge')?.textContent ?? null, hasCloudPlaceholder ? 'Online-Only' : null);
    }
  }
});

test('model cards summarize known technology, support and scale in stable order without edit controls', async () => {
  const model = catalogFixture('get_model_detail', { modelId: 20 });
  const active = [tags[2], tags[6], tags[5], tags[4], tags[0], tags[3],
    { ...tags[5], slug: '75mm', labelIt: '75mm' }].map(tag => ({ ...tag, confidence: 0.8 }));
  for (const values of [active, [...active].reverse()]) {
    await render(ModelOrFileCard, { item: { ...model, tags: values }, selected: false });
    assert.deepEqual([...document.querySelectorAll('.item-card .semantic-chip')].map(el => el.textContent), ['Resina', 'Pre-supportato', '32mm']);
    assert.equal($('.item-card :is(button, input, select, [tabindex], canvas)'), null);
  }
  await render(ModelOrFileCard, { item: { ...model, tags: [tags.at(-1), tags[4]] } });
  assert.deepEqual([...document.querySelectorAll('.semantic-chip')].map(el => el.textContent), ['Pre-supportato']);
  for (const file of catalogFixture('search_catalog', { query: { folderId: 12, viewMode: 'files', limit: 2, offset: 0 } }).items) {
    await render(ModelOrFileCard, { item: file });
    assert.equal($('.item-card .semantic-chip'), null);
  }
});

test('US3: horizontal scrub selects at most twelve cached models, ignores touch and restores the mosaic', async t => {
  const contexts = t.mock.method(window.HTMLCanvasElement.prototype, 'getContext', () => null);
  await render(FolderCard, { folder });
  const preview = $('.folder-bento');
  assert.ok(preview, 'Missing folder preview surface');
  preview.getBoundingClientRect = () => ({ left: 80, width: 240 });
  await pointer(preview, 'pointermove', 310, 'touch');
  assert.equal($('.folder-scrub-title'), null);
  for (let index = 0; index < 12; index++) {
    await pointer(preview, 'pointermove', 81 + index * 20);
    assert.equal($('.folder-scrub-title')?.textContent, `Modello ${index + 1}`);
    assertThumb($('.folder-scrub-preview .thumbnail'), 101 + index);
  }
  await pointer(preview, 'pointermove', 320);
  await pointer(preview, 'pointermove', 80, 'touch');
  assert.equal($('.folder-scrub-title').textContent, 'Modello 12');
  await pointer(preview, 'pointerout', 321);
  assert.equal($('.folder-scrub-title, .folder-scrub-preview'), null);
  [...preview.querySelectorAll('.thumbnail')].forEach((el, i) => assertThumb(el, i + 1));
  assert.equal(preview.querySelectorAll('.thumbnail').length, 4);
  await render(FolderCard, { folder: { ...folder, scrubItems: folder.scrubItems.slice(0, 2) } });
  for (const [x, title] of [[79, 'Modello 1'], [199, 'Modello 1'], [200, 'Modello 2']]) {
    await pointer(preview, 'pointermove', x, 'pen');
    assert.equal($('.folder-scrub-title').textContent, title);
  }
  assert.equal($('canvas'), null); assert.equal(contexts.mock.callCount(), 0);
});

test('US3: keyboard preview keeps one named folder button and never replaces its open action', async () => {
  let opened;
  await render(FolderCard, { folder, onOpen: value => { opened = value; } });
  const button = $('button.folder-card');
  button.focus();
  const key = key => act(async () => button.dispatchEvent(new window.KeyboardEvent('keydown', { key, bubbles: true, cancelable: true })));
  assert.equal(button.getAttribute('aria-label'), 'Apri cartella Atelier');
  assert.match(button.getAttribute('aria-keyshortcuts'), /ArrowLeft ArrowRight/);
  await key('ArrowRight'); assert.equal($('.folder-scrub-title')?.textContent, 'Modello 1');
  await key('ArrowLeft'); assert.equal($('.folder-scrub-title').textContent, 'Modello 12');
  await key('Escape'); assert.equal($('.folder-scrub-title'), null);
  await key('ArrowLeft'); await act(async () => button.blur()); assert.equal($('.folder-scrub-title'), null);
  await click(button); assert.equal(opened, folder);
});

test('US3: a 10,001-folder inventory mounts only visible rows and overscan when scrolling', async () => {
  const subfolders = Array.from({ length: 10001 }, (_, i) => ({ ...folder, id: i + 1, name: `Cartella ${i}` }));
  await render(CatalogGrid, { query: { text: '', viewMode: 'models', sourceFilter: 'all', folderId: null, facets: {}, limit: 96, offset: 0 },
    firstPage: { subfolders, totalModels: 0, totalFiles: 0, items: [], facetCounts: {}, queryTimeMs: 1 }, revision: 0, selectedItemId: null });
  const viewport = $('.grid-viewport');
  assert.ok(viewport.textContent.includes('Cartella 0'));
  await act(async () => { viewport.scrollTop = 400000; viewport.dispatchEvent(new window.Event('scroll')); });
  assert.match(viewport.textContent, /Cartella \d{4}/); assert.ok(!viewport.textContent.includes('Cartella 0'));
  const cards = viewport.querySelectorAll('.folder-card').length;
  assert.ok(cards > 0 && cards < 20); assert.equal(viewport.querySelectorAll('.thumbnail').length, cards * 4);
  assert.equal(viewport.querySelector('canvas'), null);
});

// US4: model detail, the filtered result and disjunctive counts are separate IPC reads.
const evidence = 'Ereditato dalla cartella Resina';
const vocabulary = [...tags, { id: 81, facet: 'creator', slug: 'studio_quadrante', labelIt: 'Studio Quadrante', labelEn: 'Studio Quadrante' }];
async function mountOverrideApp(beforeWrite) {
  const calls = [];
  let active = [{ ...tags[0], origin: 'auto', confidence: 0.8, motivationIt: evidence }];
  mockIPC(async (cmd, args) => {
    calls.push([cmd, args]);
    if (cmd === 'list_taxonomy_tags') return vocabulary;
    if (cmd === 'override_model_tag') {
      await beforeWrite?.();
      const { modelId, facet, slug, action } = args;
      const tag = vocabulary.find(tag => tag.facet === facet && tag.slug === slug);
      assert.equal(modelId, 20); assert.ok(tag);
      active = active.filter(t => t.facet !== facet || t.slug !== slug);
      if (action === 'add') active.push({ ...tag, origin: 'user_override', confidence: 1, motivationIt: 'Aggiunto manualmente dall’utente' });
      return;
    }
    const result = catalogFixture(cmd, args);
    if (cmd === 'get_model_detail') return { ...result, tags: active };
    if (cmd !== 'search_catalog') return result;
    const fits = !args.query.facets.print_tech?.length || active.some(tag => tag.slug === 'resin');
    const facetCounts = {};
    for (const tag of vocabulary) (facetCounts[tag.facet] ??= []).push({ slug: tag.slug, labelIt: tag.labelIt,
      count: Number((fits || tag.facet === 'print_tech') && active.some(t => t.id === tag.id)) });
    if (args.query.viewMode === 'files') return { ...result, facetCounts };
    const detail = catalogFixture('get_model_detail', { modelId: 20 });
    return { ...result, subfolders: args.query.facets.print_tech?.length ? [] : result.subfolders,
      items: fits ? [detail] : [], totalModels: Number(fits), facetCounts };
  }, { shouldMockEvents: true });
  await render(App);
  await click(findButton($('main'), 'Atelier'));
  await click($('.item-card'));
  return calls;
}
const exclude = label => $(`#inspector button[aria-label="Escludi ${label}"]`);
const picker = () => $('#inspector select[aria-label="Aggiungi tag"]');
async function addTag(label) {
  const select = picker();
  const option = [...select.options].find(option => option.text === label);
  assert.ok(option, `Valore controllato mancante: ${label}`);
  await act(async () => { select.value = option.value; select.dispatchEvent(new window.Event('change', { bubbles: true })); });
}

test('US4: the pill explains its tag on pointer hover and keyboard focus; Escape dismisses the explanation first', async () => {
  await mountOverrideApp();
  const button = exclude('Resina');
  assert.ok(button, 'Missing named exclusion control');
  const pill = button.closest('.tag-pill');
  const tooltip = () => document.getElementById(button.getAttribute('aria-describedby'));
  const visible = () => !!tooltip() && !tooltip().hidden && window.getComputedStyle(tooltip()).visibility !== 'hidden';
  assert.equal(visible(), false);
  await pointer(pill, 'pointerover', 50); assert.equal(visible(), true);
  assert.equal(tooltip().getAttribute('role'), 'tooltip'); assert.equal(tooltip().textContent, evidence);
  await pointer(pill, 'pointerout', 50); assert.equal(visible(), false);
  await act(async () => button.focus()); assert.equal(visible(), true);
  await act(async () => button.dispatchEvent(new window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true })));
  assert.equal(visible(), false); assert.equal(document.activeElement, button); assert.equal($('#inspector').dataset.selected, 'true');
});

test('US4: exclude and controlled add refresh the detail, filtered grid and facet counts without a scan event', async () => {
  const calls = await mountOverrideApp();
  await click(checkbox('Resina'));
  const select = picker();
  assert.ok(select, 'Missing controlled tag picker');
  assert.equal($('#inspector input, #inspector textarea, #inspector [contenteditable]'), null);
  assert.deepEqual([...select.querySelectorAll('optgroup')].map(g => g.label), ['Tecnologia di stampa', 'Categoria', 'Tema', 'Stato supporti', 'Scala', 'Creator']);
  assert.deepEqual([...select.querySelectorAll('optgroup option')].map(o => o.text).sort(), vocabulary.slice(1).map(t => t.labelIt).sort());
  assert.equal($('.card-title').textContent, 'Astrolabio 0');
  await click(exclude('Resina'));
  assert.equal(exclude('Resina'), null); assert.ok(!$('.item-card')); assert.match($('.empty-catalog').textContent, /Nessun risultato/);
  assert.match(checkbox('Resina').labels[0].textContent, /0/);
  await addTag('Resina');
  assert.ok(exclude('Resina')); assert.equal($('.card-title').textContent, 'Astrolabio 0');
  assert.match(checkbox('Resina').labels[0].textContent, /1/);
  await addTag('Studio Quadrante');
  assert.ok(exclude('Studio Quadrante')); assert.match(checkbox('Studio Quadrante').labels[0].textContent, /1/);
  assert.equal([...select.options].some(o => o.text === 'Studio Quadrante'), false);
  assert.deepEqual(calls.filter(([cmd]) => cmd === 'override_model_tag').map(([, args]) => args), [
    { modelId: 20, facet: 'print_tech', slug: 'resin', action: 'exclude' },
    { modelId: 20, facet: 'print_tech', slug: 'resin', action: 'add' },
    { modelId: 20, facet: 'creator', slug: 'studio_quadrante', action: 'add' },
  ]);
});

test('US4: a pending write cannot be repeated; an IPC rejection keeps tags intact and permits retry', async () => {
  let reject;
  const pending = new Promise((_, fail) => { reject = fail; });
  let first = true;
  const calls = await mountOverrideApp(() => { if (first) { first = false; return pending; } });
  const readCount = () => calls.filter(([cmd]) => cmd === 'search_catalog' || cmd === 'get_model_detail').length;
  const before = readCount();
  await click(exclude('Resina')); await click(exclude('Resina'));
  assert.equal(calls.filter(([cmd]) => cmd === 'override_model_tag').length, 1);
  await act(async () => reject({ code: 'INVALID_TAG', message: 'internal slug mismatch' }));
  assert.match($('#inspector [role="alert"]').textContent, /Tag non valido/); assert.ok(exclude('Resina'));
  assert.equal(readCount(), before);
  await click(exclude('Resina'));
  assert.equal($('#inspector [role="alert"]'), null); assert.equal(exclude('Resina'), null);
});

test('US4: the focused picker stays focusable while saving, without accepting a second choice', async () => {
  let finish;
  const pending = new Promise(resolve => { finish = resolve; });
  const calls = await mountOverrideApp(() => pending);
  const select = picker();
  await act(async () => select.focus());
  await addTag('Artisan Guild');
  assert.equal(select.disabled, false, 'Disabling a focused native select drops keyboard focus in WebView2');
  assert.equal([...select.querySelectorAll('optgroup option')].every(option => option.disabled), true);
  await addTag('Studio Quadrante');
  await act(async () => finish());
  assert.equal(calls.filter(([cmd]) => cmd === 'override_model_tag').length, 1);
  assert.ok(exclude('Artisan Guild')); assert.equal(document.activeElement, select);
});

test('US4: file selection uses the parent model; standalone images expose no tag section or controls', async () => {
  const calls = await mountOverrideApp();
  await click(findButton($('.view-switch'), 'Singoli File'));
  await click(findButton($('main'), 'Astro_0.zip'));
  assert.ok(exclude('Resina')); await addTag('Studio Quadrante');
  assert.deepEqual(calls.find(([cmd]) => cmd === 'override_model_tag')[1], { modelId: 20, facet: 'creator', slug: 'studio_quadrante', action: 'add' });
  const before = calls.filter(([cmd]) => cmd === 'get_model_detail').length;
  await click($('article[aria-label="Astrolabio.png"]'));
  assert.match($('#inspector').textContent, /Astrolabio.png/);
  assert.equal($('#inspector .tag-pill, #inspector .tag-add, #inspector select, #inspector [role="tooltip"]'), null);
  assert.doesNotMatch($('#inspector').textContent, /Tag del modello/i);
  assert.equal(calls.filter(([cmd]) => cmd === 'get_model_detail').length, before);
});
