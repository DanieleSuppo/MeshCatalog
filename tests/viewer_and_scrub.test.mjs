import assert from 'node:assert/strict';
import { resolveObjectURL } from 'node:buffer';
import { after, before, test } from 'node:test';
import { JSDOM } from 'jsdom';
import { createSsrTestServer } from './fixtures/viteSsr.mjs';
import { Children, createElement, useLayoutEffect } from 'react';
import { createRoot } from 'react-dom/client';
import { mockConvertFileSrc, mockIPC } from '@tauri-apps/api/mocks';
import { emit } from '@tauri-apps/api/event';
import { catalogFixture } from './fixtures/catalog.mjs';

let dom, server, scanStatus;
let needsConfirmation = false;
let imageOnlineOnly = false;
let orphanThumbnailId = 43;
let reorderOrphan = false;
let meshBlocked = false;
let meshTooLarge = false;
let packOnlineOnly = false;
let zipEntryOnlineOnly = false;
let unsupportedMeshIds = new Set();
let imageErrors = new Map();
let pendingImageBytes;
let meshOverrides = {};
let contexts = 0;
let peakContexts = 0;
let disposed = 0, lost = 0, pendingBytes;
const viewportChunk = Promise.withResolvers();
// Exercise the actual viewport controls and cleanup; only the GPU boundary is replaced.
function TestCanvas({ children, gl }) {
  useLayoutEffect(() => { gl({}); }, []);
  const object = type => Children.toArray(children).find(node => node.type === type);
  return createElement('canvas', { 'data-test-viewport': true, 'data-rotation': object('mesh').props.rotation[0],
    'data-ground': object('gridHelper')?.props.position[1] });
}
const calls = [];
const thumb = { id: 42, origin: 'wgpu_render', frameCount: 4, width: 1024, height: 256, preferredFrame: 2 };
const $ = (selector) => document.querySelector(selector);
const button = (text, parent = document) => [...(parent?.querySelectorAll('button') ?? [])].find((el) => el.textContent.includes(text));
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function until(check, message) {
  for (let i = 0; i < 150; i++) {
    const value = check();
    if (value) return value;
    await wait(12);
  }
  assert.fail(message);
}

before(async () => {
  dom = new JSDOM('<div id="root"></div>', { pretendToBeVisual: true, url: 'http://localhost' });
  globalThis.window = dom.window;
  globalThis.document = window.document;
  globalThis.ResizeObserver = window.ResizeObserver = class { observe() {} unobserve() {} disconnect() {} };
  for (const [name, value] of Object.entries({ clientWidth: 680, clientHeight: 620 })) {
    Object.defineProperty(window.HTMLElement.prototype, name, { get: () => value });
  }
  mockIPC((command, args) => {
    calls.push([command, args]);
    if (command === 'get_scan_status' && scanStatus) return scanStatus;
    if (command === 'remove_source') return;
    if (command === 'cancel_viewer_fetch') return;
    if (command === 'validate_viewer_cache') {
      if (meshBlocked) throw { code: 'CLOUD_PLACEHOLDER_BLOCKED', message: 'Online-Only' };
      return `resident:${args.fileId}`;
    }
    if (command === 'load_mesh_bytes_for_viewer') {
      if (meshBlocked) throw { code: 'CLOUD_PLACEHOLDER_BLOCKED', message: 'Online-Only' };
      if (meshTooLarge) throw { code: 'MESH_TOO_LARGE_BLOCKED', message: 'Il file supera il limite del visualizzatore.' };
      if (unsupportedMeshIds.has(args.fileId)) throw { code: 'UNSUPPORTED_VIEWER_FORMAT', message: 'Formato non supportato dal visualizzatore.' };
      if (needsConfirmation && !args.confirmLarge) throw { code: 'CONFIRMATION_REQUIRED', message: 'File pesante', details: '{"sizeBytes":3221225472,"triangleCount":26000000,"reason":"large_size"}' };
      const buffer = new ArrayBuffer(100);
      const view = new DataView(buffer);
      view.setUint32(0, 0x4d534831);
      view.setUint32(4, 1, true);
      view.setUint32(8, 1, true);
      view.setFloat32(12, 2, true);
      view.setFloat32(16, 3, true);
      view.setFloat32(20, 4, true);
      view.setUint32(24, 3, true);
      return pendingBytes ? pendingBytes.promise.then(() => buffer) : buffer;
    }
    if (command === 'load_image_for_viewer') {
      if (imageErrors.has(args.fileId)) throw imageErrors.get(args.fileId);
      if (args.fileId === 97) return new Uint8Array([0xff, 0xd8, 0xff, 0xe0]).buffer;
      return pendingImageBytes ? pendingImageBytes.promise : new Uint8Array([137, 80, 78, 71]).buffer;
    }
    const result = catalogFixture(command, args);
    if (command === 'get_model_detail') {
      const mesh = result.files[1];
      mesh.geometry = { triangleCount: 42, bboxXMm: 2, bboxYMm: 3, bboxZMm: 4 };
      result.files.push({ ...mesh, id: 92, ext: 'lyt', filename: 'layout.lyt', relPath: 'layout.lyt', geometry: null, lytReferences: ['interno/disco.stl'] });
      for (const [i, ext] of ['obj', '3mf', 'glb', 'ply'].entries()) result.files.push({ ...mesh, id: 93 + i, ext, filename: `pezzo.${ext}`, relPath: `pezzo.${ext}` });
      result.files.push({ ...mesh, id: 97, ext: '3mf', filename: 'piastra_plate_1.gcode.3mf', relPath: 'piastra_plate_1.gcode.3mf', geometry: null });
      Object.assign(mesh, meshOverrides);
      result.fileCount = result.files.length;
      if (packOnlineOnly || zipEntryOnlineOnly) result.files.forEach(file => {
        file.storageState = zipEntryOnlineOnly === 'dropbox_remote' ? 'dropbox_remote' : 'cloud_placeholder';
      });
    }
    if (command === 'search_catalog' && result.items.length) {
      if (args.query.viewMode === 'models') result.items[0].heroThumbnail = thumb;
      else if (zipEntryOnlineOnly) {
        const filename = zipEntryOnlineOnly === 'dropbox_remote' ? 'remoto.stl' : 'pezzo.stl';
        Object.assign(result.items[0], { id: 91, modelId: 20, parentArchiveId: 89, filename, relPath: filename, ext: 'stl', storageState: zipEntryOnlineOnly === 'dropbox_remote' ? 'dropbox_remote' : 'cloud_placeholder', thumbnail: thumb });
      } else {
        const orphan = result.items.find(item => item.id === 99);
        if (orphan) Object.assign(orphan, { storageState: imageOnlineOnly ? 'cloud_placeholder' : 'local_resident', thumbnail: { ...thumb, id: orphanThumbnailId, frameCount: 1, width: 256 } });
        if (reorderOrphan) result.items.reverse();
      }
    }
    return result;
  }, { shouldMockEvents: true });
  mockConvertFileSrc('windows');
  globalThis.__viewportChunk = viewportChunk.promise;
  globalThis.__testCanvas = TestCanvas;
  globalThis.__testRenderer = class {
    constructor() { peakContexts = Math.max(peakContexts, ++contexts); }
    dispose() { disposed++; }
    forceContextLoss() { lost++; contexts--; }
  };
  server = await createSsrTestServer([{ name: 'test-viewport', enforce: 'pre', transform(source, id) {
      if (id.endsWith('/src/components/ThreeViewport.tsx')) return 'await globalThis.__viewportChunk;\n' + source
        .replace("import { Canvas } from '@react-three/fiber';", 'const Canvas = globalThis.__testCanvas;')
        // The mocked Canvas never mounts controls. Avoid loading Drei's CJS copy of Three alongside ESM.
        .replace("import { OrbitControls } from '@react-three/drei';", 'const OrbitControls = () => null;')
        .replace('new WebGLRenderer(', 'new globalThis.__testRenderer(');
  } }]);
  await server.ssrLoadModule('/src/main.tsx');
});

after(async () => { await server?.close(); dom?.window.close(); delete globalThis.__testCanvas; delete globalThis.__testRenderer; delete globalThis.__viewportChunk; });

test('virtualized cards load ID-only images and scrub four views without viewer IPC', async () => {
  (await until(() => button('Atelier', $('main')), 'Open source folder')).click();
  const preview = await until(() => $('main .thumbnail[data-frames="4"]'), 'Render cached atlas');
  assert.match(preview.style.backgroundImage, /http:\/\/mcthumb\.localhost\/42/);
  assert.equal(preview.style.getPropertyValue('--preferred-frame'), '2');
  preview.getBoundingClientRect = () => ({ left: 100, width: 100 });
  for (const [x, frame] of [[105, '0'], [130, '1'], [155, '2'], [195, '3']]) {
    preview.dispatchEvent(new window.MouseEvent('pointermove', { clientX: x, bubbles: true }));
    assert.equal(preview.style.getPropertyValue('--scrub-frame'), frame);
  }
  preview.dispatchEvent(new window.MouseEvent('pointerout', { bubbles: true }));
  assert.equal(preview.style.getPropertyValue('--scrub-frame'), '');
  assert.equal(preview.style.getPropertyValue('--preferred-frame'), '2');
  assert.equal($('main canvas'), null);
  button('Singoli File').click();
  const standalone = await until(() => $('main article .thumbnail'), 'Render standalone thumbnail');
  assert.match(standalone.style.backgroundImage, /http:\/\/mcthumb\.localhost\/43/);
  assert.ok(!calls.some(([command]) => /thumb|load_.*_viewer/.test(command)));
});

test('2D cards ignore incoherent frames and reset an old scrub on DTO or item changes', async () => {
  const { ModelOrFileCard } = await server.ssrLoadModule('/src/components/ModelOrFileCard.tsx');
  const host = document.createElement('div');
  document.body.append(host);
  const root = createRoot(host);
  const canvas = window.HTMLCanvasElement.prototype.getContext;
  window.HTMLCanvasElement.prototype.getContext = () => assert.fail('2D card accessed pixels or WebGL');
  const preview = () => host.querySelector('.thumbnail');
  const render = (id, thumbnail) => root.render(createElement(ModelOrFileCard, { item: { id, modelId: 20,
    filename: 'Fixture.stl', relPath: 'Fixture.stl', ext: 'stl', sizeBytes: 15, storageState: 'local_resident', thumbnail,
    heroThumbnail: thumb }, selected: false, onInspect() {} }));
  const move = (node, type = 'mouse') => {
    node.getBoundingClientRect = () => ({ left: 0, width: 100 });
    const event = new window.MouseEvent('pointermove', { clientX: 80, bubbles: true });
    Object.defineProperty(event, 'pointerType', { value: type });
    node.dispatchEvent(event);
  };
  try {
    render(1, thumb);
    let node = await until(preview, 'Sprite rendered');
    move(node, 'touch');
    assert.equal(node.style.getPropertyValue('--scrub-frame'), '');
    move(node);
    assert.equal(node.style.getPropertyValue('--scrub-frame'), '3');
    render(1, { ...thumb, preferredFrame: 1 });
    node = await until(() => preview()?.style.getPropertyValue('--preferred-frame') === '1' && preview(), 'New DTO preference');
    assert.equal(node.style.getPropertyValue('--scrub-frame'), '');
    move(node);
    render(2, { ...thumb, preferredFrame: 1 });
    await until(() => preview() && !preview().style.getPropertyValue('--scrub-frame'), 'Virtual card reset');
    for (const [i, bad] of [undefined, null, 1.5, 4, -1, 2, 2].entries()) {
      const shape = i === 5 ? { frameCount: 1, width: 256 } : i === 6 ? { width: 256 } : {};
      const id = 100+i;
      render(2, { ...thumb, id, ...shape, preferredFrame: bad });
      const next = await until(() => preview()?.style.backgroundImage.includes(`/${id}`) && preview(), 'Fallback thumbnail');
      assert.equal(next.style.getPropertyValue('--preferred-frame'), '0');
    }
    render(2, null);
    await until(() => !preview(), 'File never uses the model thumbnail');
  } finally {
    root.unmount();
    host.remove();
    window.HTMLCanvasElement.prototype.getContext = canvas;
  }
});

test('folder hero, mosaic and keyboard sample start on the same saved view', async () => {
  const { FolderCard } = await server.ssrLoadModule('/src/components/FolderCard.tsx');
  const host = document.createElement('div');
  document.body.append(host);
  const root = createRoot(host);
  const second = { ...thumb, id: 45, preferredFrame: 1 };
  const folder = { id: 7, name: 'Pack', recursiveModelCount: 2, recursiveFileCount: 3, nestedFolderCount: 0,
    sampleTitles: [], heroThumbnail: thumb, mosaicThumbnails: [thumb], scrubItems: [
      { modelId: 1, displayTitle: 'Prima', thumbnail: thumb }, { modelId: 2, displayTitle: 'Seconda', thumbnail: second },
    ], originKind: 'mixed', hasCloudPlaceholder: true, resinModelCount: 1, fdmModelCount: 0 };
  const frame = selector => host.querySelector(selector)?.style.getPropertyValue('--preferred-frame');
  try {
    root.render(createElement(FolderCard, { folder, onOpen() {} }));
    const card = await until(() => host.querySelector('button'), 'Folder card');
    assert.equal(frame('.folder-hero .thumbnail'), '2');
    assert.equal(frame('.folder-mosaic .thumbnail'), '2');
    assert.ok(card.textContent.includes('Online-Only'));
    assert.ok(key(card, 'ArrowRight').defaultPrevented);
    await until(() => frame('.folder-scrub-preview .thumbnail') === '2', 'First sample retains its angle');
    const bento = host.querySelector('.folder-bento');
    bento.getBoundingClientRect = () => ({ left: 0, width: 100 });
    bento.dispatchEvent(new window.MouseEvent('pointermove', { clientX: 80, bubbles: true }));
    await until(() => frame('.folder-scrub-preview .thumbnail') === '1', 'Pointer chooses the other model, not an angle');
    assert.ok(key(card, 'Escape').defaultPrevented);
    await until(() => !host.querySelector('.folder-scrub-preview'), 'Escape restores hero');
    assert.equal(frame('.folder-hero .thumbnail'), '2');
  } finally { root.unmount(); host.remove(); }
});

test('phase three can pause, resume and stop', async () => {
  const progress = { sourceId: 1, pass: 3, phaseLabel: 'Rendering', processed: 2, total: 10, currentItem: 'Mesh', isPaused: false };
  scanStatus = { ...progress, isRunning: true, activeSourceId: 1, recentErrors: [] };
  await emit('indexer://progress', progress);
  const pause = await until(() => $('[aria-label="Metti in pausa la scansione"]'), 'Show Pause');
  assert.match($('.scan-label').textContent, /Passata 3/);
  pause.click();
  await until(() => calls.some(([command]) => command === 'pause_index_scan'), 'Send pause IPC');
  scanStatus = { ...scanStatus, isPaused: true };
  await emit('indexer://progress', { ...progress, isPaused: true });
  (await until(() => $('[aria-label="Riprendi scansione"]'), 'Show Resume')).click();
  await until(() => calls.some(([command]) => command === 'resume_index_scan'), 'Send resume IPC');
  (await until(() => $('[aria-label="Annulla scansione"]'), 'Show Stop')).click();
  await until(() => calls.some(([command]) => command === 'cancel_index_scan'), 'Send cancel IPC');
});

function spaceOnSelectedCard() {
  const card = $('main .item-card[aria-pressed="true"]');
  card.focus();
  assert.equal(key(card, ' ').defaultPrevented, true);
}

function key(target, value) {
  const event = new window.KeyboardEvent('keydown', { key: value, bubbles: true, cancelable: true });
  target.dispatchEvent(event);
  return event;
}

test('Inspector starts in 2D, confirms a heavy mesh and yields the only viewport to QuickLook', async () => {
  needsConfirmation = true;
  button('Modelli / Pack').click();
  (await until(() => button('Astrolabio 0', $('main')), 'Select model')).click();
  const activate = await until(() => button('Carica vista 3D', $('#inspector')), 'Inspector shows 2D first');
  assert.equal(contexts, 0);
  assert.match($('#inspector .mesh-metrics').textContent, /42 triangoli · 2 × 3 × 4 mm/);
  assert.equal(document.activeElement, $('#inspector-title'), 'A real card click transfers focus to the Inspector');
  assert.equal(key(document.activeElement, ' ').defaultPrevented, true);
  await until(() => button('Carica comunque', $('dialog')), 'Space from the focused Inspector heading opens QuickLook');
  key($('dialog'), 'Escape');
  await until(() => !$('dialog'), 'Return to Inspector');
  for (const [tag, attr] of [['textarea'], ['select'], ['input'], ['summary'], ['a', 'href'], ['div', 'contenteditable'], ['span', 'role']]) {
    const control = document.createElement(tag);
    if (attr) control.setAttribute(attr, attr === 'role' ? 'button' : '');
    $('#inspector').append(control);
    assert.equal(key(control, ' ').defaultPrevented, false, tag);
    control.remove();
  }
  assert.equal(key($('input[type=search]'), ' ').defaultPrevented, false);
  for (const control of [activate, button('Modelli / Pack'), button('layout.lyt', $('#inspector')), button('Astrolabio 1', $('main'))]) {
    control.focus();
    assert.equal(key(control, ' ').defaultPrevented, false, control.textContent);
  }
  const link = document.createElement('a');
  link.href = '#';
  $('main').append(link);
  assert.equal(key(link, ' ').defaultPrevented, false);
  link.remove();
  assert.equal($('dialog'), null);
  (await until(() => button('layout.lyt', $('#inspector')), 'Show selectable pack pieces')).click();
  await until(() => $('#inspector .detail-summary ul li')?.textContent === 'interno/disco.stl', 'Display Lychee references');
  button('interno/disco.stl', $('#inspector')).click();
  await until(() => activate.isConnected || button('Carica vista 3D', $('#inspector')), 'Switch back to mesh');
  button('Carica vista 3D', $('#inspector')).click();
  pendingBytes = Promise.withResolvers();
  const confirm = await until(() => button('Carica comunque', $('#inspector')), 'Ask for explicit confirmation');
  assert.match(confirm.closest('section')?.textContent ?? '', /3 GiB/);
  assert.match(confirm.closest('section')?.textContent ?? '', /26.*triangoli/i);
  confirm.click();
  const loading = await until(() => $('#inspector .viewer-loading[role=status]'), 'Geometry loading panel');
  assert.match(loading.textContent, /Caricamento geometria…1 KiB/);
  assert.ok(button('Annulla caricamento', $('#inspector')), 'Resident mesh stays cancellable after consent');
  assert.equal(loading.querySelector('.viewer-spinner').getAttribute('aria-hidden'), 'true');
  assert.match(loading.querySelector('.thumbnail').style.backgroundImage, /mcthumb\.localhost\/42/);
  pendingBytes.resolve(); pendingBytes = undefined;
  await until(() => $('#inspector .viewer-loading')?.textContent.includes('Apertura vista 3D…1 KiB'), 'Stable panel while loading the viewport chunk');
  viewportChunk.resolve();
  await until(() => $('#inspector canvas[data-test-viewport]'), 'Mount Inspector viewport');
  assert.ok(calls.some(([name, args]) => name === 'load_mesh_bytes_for_viewer' && args.confirmLarge === true));
  const reads = () => calls.filter(([name]) => name === 'load_mesh_bytes_for_viewer').length;
  const beforeTransfer = reads();
  needsConfirmation = false;
  button('Apri QuickLook', $('#inspector')).click();
  await until(() => $('dialog canvas[data-test-viewport]'), 'Mount QuickLook viewport without a second prompt');
  assert.equal(reads(), beforeTransfer, 'Inspector to QuickLook reuses parsed data after a single confirmation');
  assert.equal($('#inspector canvas'), null);
  assert.equal(peakContexts, 1);
  const close = $('dialog button[aria-label="Chiudi QuickLook"]');
  assert.equal(document.activeElement, close);
  assert.equal(key(close, ' ').defaultPrevented, false);
  key($('dialog'), 'Escape');
  await until(() => !$('dialog'), 'Escape closes QuickLook');
  button('Carica vista 3D', $('#inspector')).click();
  await until(() => $('#inspector canvas[data-test-viewport]'), 'Reuses the single confirmation without prompting again');
  (await until(() => button('Astrolabio 1', $('main')), 'Select another model')).click();
  await until(() => button('Carica vista 3D', $('#inspector')), 'Switch returns to 2D');
  assert.equal(contexts, 0);
  assert.equal(lost, disposed);
  assert.ok(lost >= 3);
});

test('QuickLook keeps the cached pack hero when a piece is Online-Only', async () => {
  meshBlocked = true;
  (await until(() => button('Astrolabio 0', $('main')), 'Select a model with a cached hero')).click();
  await until(() => $('#inspector .mesh-metrics'), 'Load pack detail');
  spaceOnSelectedCard();
  await until(() => $('dialog [role=alert]')?.textContent.includes('Online-Only'), 'Display backend guard rejection');
  assert.match($('dialog .thumbnail')?.style.backgroundImage ?? '', /mcthumb\.localhost\/42/);
  assert.equal(contexts, 0);
  key($('dialog'), 'Escape');
  await until(() => !$('dialog'), 'Close QuickLook');

  packOnlineOnly = true;
  meshBlocked = false;
  await emit('indexer://batch_updated', { sourceId: 1, updatedFolderIds: [], updatedModelIds: [20] });
  await until(() => $('#inspector .notice')?.textContent.includes('Online-Only'), 'Refresh storage state');
  const before = calls.filter(([name]) => name === 'load_mesh_bytes_for_viewer').length;
  spaceOnSelectedCard();
  await until(() => $('dialog .notice')?.textContent.includes('Online-Only'), 'Show known placeholder notice');
  assert.match($('dialog .thumbnail')?.style.backgroundImage ?? '', /mcthumb\.localhost\/42/);
  assert.equal(calls.filter(([name]) => name === 'load_mesh_bytes_for_viewer').length, before);
  assert.equal(contexts, 0);
  key($('dialog'), 'Escape');
  await until(() => !$('dialog'), 'Close QuickLook');
  packOnlineOnly = false;
});

test('format defaults, native bounds and toggles survive a cached round trip without rereading pieces', async () => {
  (await until(() => button('Astrolabio 1', $('main')), 'Select a local pack')).click();
  await until(() => $('#inspector .mesh-metrics'), 'Read pack detail');
  assert.equal(key($('main .grid-viewport'), ' ').defaultPrevented, true);
  const canvas = () => $('dialog canvas');
  const axis = () => button('Asse Z↑', $('dialog'));
  const selectPiece = id => {
    const select = $('dialog select');
    select.value = String(id);
    select.dispatchEvent(new window.Event('change', { bubbles: true }));
  };
  const reads = () => calls.filter(([name]) => name === 'load_mesh_bytes_for_viewer').length;
  for (const [id, zUp] of [[91, true], [93, false], [94, true], [95, false], [96, true]]) {
    if (id !== 91) selectPiece(id);
    await until(() => axis()?.getAttribute('aria-pressed') === String(zUp) && canvas()?.dataset.ground === (zUp ? '-2' : '-1.5'), `Default orientation of piece ${id}`);
    assert.equal(Number(canvas().dataset.rotation), zUp ? -Math.PI / 2 : 0);
    assert.match($('dialog .mesh-metrics').textContent, /2 × 3 × 4 mm/);
    assert.equal(button('Wireframe', $('dialog')), undefined);
  }
  const before = reads();
  axis().click();
  await until(() => canvas()?.dataset.rotation === '0' && canvas().dataset.ground === '-1.5', 'Manual Y-up uses native Y height');
  const guards = () => calls.filter(([name, args]) => name === 'validate_viewer_cache' && args.fileId === 93).length;
  const beforeObj = guards();
  selectPiece(93);
  await until(() => guards() > beforeObj && canvas() && axis().getAttribute('aria-pressed') === 'false', 'Cached OBJ');
  selectPiece(96);
  await until(() => canvas()?.dataset.ground === '-2' && axis().getAttribute('aria-pressed') === 'true', 'Reopening PLY resets custom orientation');
  assert.equal(reads(), before);
  key($('dialog'), 'Escape');
  await until(() => !$('dialog'), 'Close QuickLook');
});

test('Online-Only archive member gets a grid badge and blocks QuickLook before viewer IPC', async () => {
  zipEntryOnlineOnly = true;
  button('Singoli File').click();
  const piece = await until(() => button('pezzo.stl', $('main')), 'Show archive member');
  assert.match(piece.querySelector('.cloud-badge')?.textContent ?? '', /Online-Only/);
  assert.match(piece.querySelector('.thumbnail')?.style.backgroundImage ?? '', /mcthumb\.localhost\/42/);
  const loads = () => calls.filter(([name]) => /^load_.*_viewer$/.test(name)).length;
  const before = loads();
  piece.click();
  await until(() => $('#inspector .notice')?.textContent.includes('Online-Only'), 'Show Inspector block');
  spaceOnSelectedCard();
  await until(() => $('dialog .notice')?.textContent.includes('Online-Only'), 'Show QuickLook block');
  assert.equal(loads(), before);
  key($('dialog'), 'Escape');
  await until(() => !$('dialog'), 'Close QuickLook');
  zipEntryOnlineOnly = false;
  await emit('indexer://batch_updated', { sourceId: 1, updatedFolderIds: [], updatedModelIds: [] });
});

test('Dropbox remote starts a cancellable direct download; grid selection stays download-free', async () => {
  zipEntryOnlineOnly = 'dropbox_remote';
  try {
    (await until(() => button('Singoli File'), 'Render view controls')).click();
    await emit('indexer://batch_updated', { sourceId: 1, updatedFolderIds: [], updatedModelIds: [] });
    await until(() => {
      const folder = button('Atelier', $('main'));
      if (!folder) return button('remoto.stl', $('main'));
      folder.click();
      return true;
    }, 'Enter source or show remote piece');
    const piece = await until(() => button('remoto.stl', $('main')), 'Show remote piece');
    assert.equal(piece.querySelector('.cloud-badge')?.textContent, 'Cloud');
    const before = calls.length;
    piece.click();
    await until(() => button('Carica vista 3D', $('#inspector')), 'Enable remote Inspector viewer');
    assert.equal($('#inspector .cloud-badge')?.textContent, 'Cloud');
    const downloads = () => calls.slice(before).filter(([name]) => name === 'load_mesh_bytes_for_viewer');
    assert.equal(downloads().length, 0, '2D grid selection triggers zero downloads');
    pendingBytes = Promise.withResolvers();
    button('Carica vista 3D', $('#inspector')).click();
    const loading = await until(() => $('#inspector .viewer-loading[role=status]'), 'Remote fetch spinner');
    assert.match(loading.textContent, /Caricamento geometria/);
    assert.match(loading.textContent, /KiB|MiB|GiB/);
    assert.ok(loading.querySelector('progress.viewer-progress'));
    await emit('viewer://progress', { fileId: 91, stage: 'download', loadedBytes: 512 * 1024, totalBytes: 1024 * 1024, percent: 36 });
    const dlDetail = await until(() => loading.querySelector('.viewer-progress-detail'), 'Download progress detail');
    assert.match(dlDetail.textContent, /Scaricamento Dropbox.*36%/);
    assert.equal(loading.querySelector('progress.viewer-progress')?.getAttribute('value'), '36');
    await emit('viewer://progress', { fileId: 91, stage: 'parse', loadedBytes: 1024 * 1024, totalBytes: 1024 * 1024, parsedTriangles: 500000, totalTriangles: 1000000, percent: 83 });
    const parseDetail = await until(() => {
      const text = loading.querySelector('.viewer-progress-detail')?.textContent ?? '';
      return /Analisi geometria 3D.*83%/.test(text) ? text : null;
    }, 'Parse progress detail');
    assert.match(parseDetail, /Analisi geometria 3D.*500\.000 \/ 1\.000\.000 triangoli.*83%/);
    assert.equal(loading.querySelector('progress.viewer-progress')?.getAttribute('value'), '83');
    (await until(() => button('Annulla download', $('#inspector')), 'Cancellable remote fetch')).click();
    await until(() => button('Riprova vista 3D', $('#inspector')), 'Cancel restores 2D retry');
    assert.ok(calls.slice(before).some(([name, args]) => name === 'cancel_viewer_fetch' && args.fileId === 91), 'Cancel aborts the transfer');
    pendingBytes.resolve(); pendingBytes = undefined;
    button('Riprova vista 3D', $('#inspector')).click();
    await until(() => $('#inspector canvas[data-test-viewport]'), 'Retry downloads directly without a prompt');
    assert.ok(downloads().some(([, args]) => args.allowRemoteFetch === true && args.confirmLarge !== true));
    assert.equal($('#inspector [role=alert]'), null, 'No inline error on success');
    button('Modelli / Pack').click();
    (await until(() => button('Astrolabio 1', $('main')), 'Select another model')).click();
    await until(() => button('Carica vista 3D', $('#inspector')), 'Switch returns to 2D');
  } finally {
    pendingBytes?.resolve(); pendingBytes = undefined;
    zipEntryOnlineOnly = false;
    await emit('indexer://batch_updated', { sourceId: 1, updatedFolderIds: [], updatedModelIds: [] });
  }
});

test('QuickLook keeps the thumbnail with a locally dismissible 3D error', async () => {
  meshTooLarge = true;
  try {
    button('Modelli / Pack').click();
    (await until(() => button('Astrolabio 0', $('main')), 'Select pack')).click();
    await until(() => $('#inspector .mesh-metrics'), 'Load pack detail');
    spaceOnSelectedCard();
    const alert = await until(() => $('dialog [role=alert]'), 'QuickLook shows the block inline');
    assert.match(alert.textContent, /limite di sicurezza/i);
    assert.match($('dialog .thumbnail')?.style.backgroundImage ?? '', /mcthumb\.localhost\/42/);
    (await until(() => button('Chiudi avviso', $('dialog')), 'Dismiss locally')).click();
    await until(() => button('Riprova vista 3D', $('dialog')), 'Retry stays in the dialog');
    assert.equal($('.scan-notice-center'), null, 'QuickLook never routes to the global center');
    key($('dialog'), 'Escape');
    await until(() => !$('dialog'), 'Close QuickLook');
  } finally {
    meshTooLarge = false;
  }
});

test('Inspector routes 3D terminal failures to the notice center and restores 2D', async () => {
  meshTooLarge = true;
  meshOverrides = { relPath: 'disco.stl', uri: 'dropbox:///3D/02 - Resina/disco.stl' };
  try {
    button('Modelli / Pack').click();
    (await until(() => button('Astrolabio 0', $('main')), 'Select pack')).click();
    (await until(() => button('Carica vista 3D', $('#inspector')), 'Open 3D')).click();
    const center = await until(() => $('.scan-notice-center'), 'Failure reaches the notice center');
    assert.match(center.textContent, /limite di sicurezza/i);
    assert.ok(center.textContent.includes('02 - Resina/disco.stl'), 'Notice identifies the containing directory');
    assert.ok(center.textContent.includes('Atelier'), 'Notice carries the source name');
    assert.ok(button('Carica vista 3D', $('#inspector')), 'Inspector restores the 2D toggle');
    assert.equal($('#inspector canvas'), null);
    assert.equal($('#inspector [role=alert]'), null, 'No inline error in the Inspector');
    assert.match($('#inspector .thumbnail')?.style.backgroundImage ?? '', /mcthumb\.localhost\/42/);
    center.querySelector('[aria-label="Chiudi avviso"]').click();
    await until(() => !$('.scan-notice-center'), 'Single failure dismisses via ×');
    button('Carica vista 3D', $('#inspector')).click();
    await until(() => $('.scan-notice-center'), 'New failure returns after dismissal');
    assert.ok(button('Chiudi tutti', $('.scan-notice-center')), 'Chiudi tutti is available');
    (await until(() => button('Chiudi tutti', $('.scan-notice-center')), 'Dismiss all')).click();
    await until(() => !$('.scan-notice-center'), 'Chiudi tutti clears viewer failures');
    (await until(() => button('Astrolabio 1', $('main')), 'Select another model')).click();
  } finally {
    meshTooLarge = false;
    meshOverrides = {};
  }
});

test('Space opens standalone 2D with no model detail IPC and never loads Online-Only bytes', async () => {
  button('Singoli File').click();
  const standalone = await until(() => $('main article'), 'Standalone image file');
  const detailsBefore = calls.filter(([name]) => name === 'get_model_detail').length;
  standalone.click();
  await until(() => $('#inspector[data-selected="true"]'), 'Select standalone file');
  const refreshStart = calls.length;
  reorderOrphan = true;
  orphanThumbnailId = 431;
  await emit('indexer://batch_updated', { sourceId: 1, updatedFolderIds: [], updatedModelIds: [] });
  await until(() => $('#inspector .thumbnail')?.style.backgroundImage.includes('/431'), 'Ordinary batch updates the orphan after it moves to another slot');
  reorderOrphan = false;
  orphanThumbnailId = 432;
  await emit('indexer://batch_updated', { sourceId: 1, updatedFolderIds: [], updatedModelIds: [], previewOnly: true });
  await until(() => $('#inspector .thumbnail')?.style.backgroundImage.includes('/432'), 'Preview-only batch updates the same selected orphan');
  orphanThumbnailId = 433;
  await emit('indexer://completed', { sourceId: 1 });
  await until(() => $('#inspector .thumbnail')?.style.backgroundImage.includes('/433'), 'Completion alone updates the orphan');
  assert.ok(calls.slice(refreshStart).filter(([name]) => name === 'search_catalog').every(([, { query }]) => query.limit === 96 && query.offset === 0));
  assert.equal(key(document.body, ' ').defaultPrevented, true);
  const image = await until(() => $('dialog img'), 'Loads the original 2D image');
  const src = image.getAttribute('src');
  assert.equal(resolveObjectURL(src)?.type, 'image/png');
  assert.equal(image.hidden, true);
  assert.match($('dialog .viewer-loading[role=status]').textContent, /Caricamento immagine…1 KiB/);
  image.dispatchEvent(new window.Event('load'));
  await until(() => !image.hidden && !$('dialog .viewer-loading'), 'Decoded image replaces the loading panel');
  assert.equal(contexts, 0);
  assert.equal(calls.filter(([name]) => name === 'get_model_detail').length, detailsBefore);
  key($('dialog'), ' ');
  await until(() => !$('dialog'), 'Space closes QuickLook');
  assert.equal(resolveObjectURL(src), undefined, 'Closing releases the original bytes');
  const loadsBefore = calls.filter(([name]) => name.startsWith('load_')).length;
  imageOnlineOnly = true;
  await emit('indexer://batch_updated', { sourceId: 1, updatedFolderIds: [], updatedModelIds: [] });
  const cloud = await until(() => $('main article .cloud-badge'), 'Cloud update visible');
  cloud.closest('article').click();
  await until(() => $('#inspector .notice')?.textContent.includes('Online-Only'), 'Select placeholder');
  spaceOnSelectedCard();
  await until(() => $('dialog')?.textContent.includes('Online-Only'), 'Shows a blocked notice');
  assert.equal(calls.filter(([name]) => name.startsWith('load_')).length, loadsBefore);
  assert.equal(contexts, 0);
  key($('dialog'), 'Escape');
  await until(() => !$('dialog'), 'Close QuickLook');
});

test('resident image cancellation stops until explicit retry, and closing cancels the retry', async () => {
  imageOnlineOnly = false;
  await emit('indexer://batch_updated', { sourceId: 1, updatedFolderIds: [], updatedModelIds: [] });
  const card = await until(() => $('main article:not(:has(.cloud-badge))'), 'Resident image card');
  card.click();
  await until(() => $('#inspector[data-selected="true"]'), 'Select resident image');
  const before = calls.length;
  const first = pendingImageBytes = Promise.withResolvers();
  const reads = () => calls.slice(before).filter(([name]) => name === 'load_image_for_viewer');
  const cancels = () => calls.slice(before).filter(([name, args]) => name === 'cancel_viewer_fetch' && args.fileId === reads()[0]?.[1].fileId);
  try {
    key(document.body, ' ');
    await until(() => reads().length === 1, 'Open resident image');
    const cancel = await until(() => button('Annulla caricamento', $('dialog')), 'Resident image cancel button');
    cancel.click();
    await until(() => cancels().length === 1, 'Cancel resident image IPC');
    first.resolve(new Uint8Array([137, 80, 78, 71]).buffer);
    const retry = await until(() => button('Riprova alta risoluzione', $('dialog')), 'Explicit retry');
    assert.equal(reads().length, 1, 'Cancellation does not restart the local read');
    assert.equal($('dialog img'), null, 'Late bytes are ignored');
    pendingImageBytes = Promise.withResolvers();
    retry.click();
    await until(() => reads().length === 2, 'Retry resident image');
    key($('dialog'), 'Escape');
    await until(() => !$('dialog'), 'Close during retry');
    await until(() => cancels().length === 2, 'Closing cancels the pending resident image IPC');
  } finally {
    first.resolve(new ArrayBuffer(0));
    pendingImageBytes?.resolve(new ArrayBuffer(0));
    pendingImageBytes = undefined;
    if ($('dialog')) key($('dialog'), 'Escape');
  }
});

test('Space on unselected image card selects without QuickLook or double toggle', async () => {
  imageOnlineOnly = false;
  button('Modelli / Pack').click();
  await emit('indexer://batch_updated', { sourceId: 1, updatedFolderIds: [], updatedModelIds: [] });
  button('Singoli File').click();
  const card = await until(() => [...document.querySelectorAll('main article')]
    .find(a => !a.querySelector('.cloud-badge') && a.getAttribute('aria-pressed') === 'false'), 'Fresh unselected local card');
  assert.equal(card.getAttribute('aria-pressed'), 'false');
  const detailsBefore = calls.filter(([name]) => name === 'get_model_detail').length;
  card.focus();
  assert.equal(key(card, ' ').defaultPrevented, true);
  await until(() => $('#inspector[data-selected="true"]'), 'Space selects the card');
  assert.equal($('dialog'), null);
  assert.equal(calls.filter(([name]) => name === 'get_model_detail').length, detailsBefore);
  spaceOnSelectedCard();
  await until(() => $('dialog'), 'Selected Space opens QuickLook once');
  await until(() => $('dialog img'), 'Selected Space shows image');
  await wait(60);
  assert.ok($('dialog'), 'No double toggle');
  key($('dialog'), 'Escape');
  await until(() => !$('dialog'), 'Escape closes QuickLook');
});

test('detail refresh preserves the live viewport until the asset identity changes', async () => {
  button('Modelli / Pack').click();
  (await until(() => button('Astrolabio 0', $('main')), 'Select pack for refresh')).click();
  (await until(() => button('interno/disco.stl', $('.inspector-files')), 'Pin the inspected piece')).click();
  (await until(() => button('Carica vista 3D', $('#inspector')), 'Open Inspector preview')).click();
  const canvas = () => $('#inspector canvas[data-test-viewport]');
  let viewport = await until(canvas, 'Mount viewport before refresh');
  const phase = () => button('Asse Z↑', $('#inspector'));
  phase().click();
  await until(() => phase().getAttribute('aria-pressed') === 'false', 'Customize viewport');
  const guards = () => calls.filter(([name]) => name === 'validate_viewer_cache').length;
  const refresh = () => emit('indexer://batch_updated', { sourceId: 1, updatedFolderIds: [], updatedModelIds: [20] });
  const before = guards();
  meshOverrides = { geometry: { triangleCount: 123, bboxXMm: 2, bboxYMm: 3, bboxZMm: 4 } };
  await refresh();
  await until(() => $('#inspector .mesh-metrics')?.textContent.includes('123 triangoli'), 'Show updated geometry metadata');
  assert.equal(canvas(), viewport);
  assert.equal(phase().getAttribute('aria-pressed'), 'false');
  assert.equal(guards(), before);

  for (const change of [
    { mtimeUnix: 500 }, { relPath: 'spostato/pezzo.stl' }, { sourceId: 2 },
    { storageState: 'local_resident', parentArchiveId: null },
  ]) {
    Object.assign(meshOverrides, change);
    await refresh();
    const previous = viewport;
    viewport = await until(() => canvas() && canvas() !== previous && canvas(), 'Reload changed asset');
    assert.equal(phase().getAttribute('aria-pressed'), 'true');
  }
  const beforeCloud = guards();
  meshOverrides.storageState = 'cloud_placeholder';
  await refresh();
  await until(() => $('#inspector .notice')?.textContent.includes('Online-Only'), 'Block new placeholder');
  assert.equal(canvas(), null);
  assert.equal(guards(), beforeCloud);
  meshOverrides = {};
  await refresh();
  await until(canvas, 'Reload a resident asset again');
  (await until(() => button('Astrolabio 1', $('main')), 'Select another pack')).click();
  await until(() => !canvas(), 'Close the viewport');
});

test('indexer events and confirmed source removal revoke warm viewer entries', async () => {
  const { loadViewerMesh } = await server.ssrLoadModule('/src/api/viewerMeshCache.ts');
  const file = catalogFixture('get_model_detail', { modelId: 20 }).files[1];
  const warm = await loadViewerMesh(file);
  const batch = (updatedModelIds, previewOnly = undefined) => emit('indexer://batch_updated', { sourceId: file.sourceId, updatedFolderIds: [], updatedModelIds, previewOnly });
  await batch([file.modelId], true);
  assert.equal(await loadViewerMesh(file), warm, 'Changing an atlas never invalidates parsed geometry');
  await batch([], true);
  assert.equal(await loadViewerMesh(file), warm, 'An orphan-only update does not invalidate the source mesh cache');
  await batch([999]);
  assert.equal(await loadViewerMesh(file), warm);
  await batch([file.modelId]);
  const refreshed = await loadViewerMesh(file);
  assert.notEqual(refreshed, warm);
  await batch([]);
  const beforeRemoval = await loadViewerMesh(file);
  assert.notEqual(beforeRemoval, refreshed);
  scanStatus = undefined;
  await emit('indexer://completed', { sourceId: 1, cancelled: false, durationMs: 1, modelsIndexed: 0, filesIndexed: 0, errorsCount: 0 });
  (await until(() => $('#sources button[aria-label="Rimuovi Atelier"]:not(:disabled)'), 'Source controls enabled')).click();
  (await until(() => button('Conferma rimozione', $('#sources')), 'Confirm source removal')).click();
  await until(() => calls.some(([name]) => name === 'remove_source') && $('#inspector[data-selected="false"]'), 'Remove source');
  // Reuse the same synthetic ID as if the source had been re-added.
  assert.notEqual(await loadViewerMesh(file), beforeRemoval);
});

test('sliced .gcode.3mf hides 3D controls and opens 2D plate preview in QuickLook without an error alert', async () => {
  button('Modelli / Pack').click();
  (await until(() => button('Astrolabio 0', $('main')), 'Select pack with sliced 3mf')).click();
  await until(() => button('Carica vista 3D', $('#inspector')), 'Default piece prefers actual 3D mesh over sliced 3mf');
  (await until(() => button('piastra_plate_1.gcode.3mf', $('.inspector-files')), 'Select sliced .gcode.3mf')).click();
  await until(() => button('Apri QuickLook', $('#inspector')) && !button('Carica vista 3D', $('#inspector')), 'Inspector hides 3D button for sliced .gcode.3mf');
  button('Apri QuickLook', $('#inspector')).click();
  const image = await until(() => $('dialog img.viewer-image'), 'QuickLook loads 2D plate preview');
  assert.equal(resolveObjectURL(image.getAttribute('src'))?.type, 'image/jpeg');
  image.dispatchEvent(new window.Event('load'));
  await until(() => !image.hidden && $('dialog p.muted')?.textContent.includes('Piastra G-code affettata'), 'Shows neutral 2D plate caption');
  assert.equal($('dialog [role="alert"]'), null);

  unsupportedMeshIds.add(94);
  imageErrors.set(94, { code: 'UNSUPPORTED_VIEWER_FORMAT', message: 'Formato non supportato dal visualizzatore.' });
  const select = $('dialog select');
  select.value = '94';
  select.dispatchEvent(new window.Event('change', { bubbles: true }));
  await until(() => $('dialog p.muted')?.textContent.includes('Piastra G-code affettata') && $('dialog .thumbnail'), 'Structural sliced 3mf without embedded plate falls back without orange alert');
  assert.equal($('dialog [role="alert"]'), null);
  unsupportedMeshIds.clear();
  imageErrors.clear();
  key($('dialog'), 'Escape');
  await until(() => !$('dialog'), 'Escape closes QuickLook');
});
