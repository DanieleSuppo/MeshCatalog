import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';
import { JSDOM } from 'jsdom';
import { createServer } from 'vite';
import { mockConvertFileSrc, mockIPC } from '@tauri-apps/api/mocks';
import { emit } from '@tauri-apps/api/event';
import { catalogFixture } from './fixtures/catalog.mjs';

let dom, server, scanStatus;
let needsConfirmation = false;
let imageOnlineOnly = false;
let meshBlocked = false;
let packOnlineOnly = false;
let zipEntryOnlineOnly = false;
let contexts = 0;
let peakContexts = 0;
const lifecycle = { mount() { peakContexts = Math.max(peakContexts, ++contexts); }, unmount() { contexts--; } };
const calls = [];
const thumb = { id: 42, origin: 'wgpu_render', frameCount: 4, width: 1024, height: 256 };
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
    if (command === 'load_mesh_bytes_for_viewer') {
      if (meshBlocked) throw { code: 'CLOUD_PLACEHOLDER_BLOCKED', message: 'Online-Only' };
      if (needsConfirmation && !args.confirmLarge) throw { code: 'CONFIRMATION_REQUIRED', message: 'File pesante', details: '{"sizeBytes":105000000,"reason":"large_size"}' };
      const buffer = new ArrayBuffer(100);
      const view = new DataView(buffer);
      view.setUint32(0, 0x4d534831);
      view.setUint32(4, 1, true);
      view.setUint32(8, 1, true);
      view.setFloat32(12, 2, true);
      view.setFloat32(16, 3, true);
      view.setUint32(24, 3, true);
      return buffer;
    }
    if (command === 'load_image_for_viewer') return new Uint8Array([137, 80, 78, 71]).buffer;
    const result = catalogFixture(command, args);
    if (command === 'get_model_detail') {
      const mesh = result.files[1];
      mesh.geometry = { triangleCount: 42, bboxXMm: 2, bboxYMm: 3, bboxZMm: 4 };
      result.files.push({ ...mesh, id: 92, ext: 'lyt', filename: 'layout.lyt', relPath: 'layout.lyt', geometry: null, lytReferences: ['interno/disco.stl'] });
      result.fileCount = result.files.length;
      if (packOnlineOnly || zipEntryOnlineOnly) mesh.storageState = 'cloud_placeholder';
    }
    if (command === 'search_catalog' && result.items.length) {
      if (args.query.viewMode === 'models') result.items[0].heroThumbnail = thumb;
      else if (zipEntryOnlineOnly) {
        Object.assign(result.items[0], { id: 91, modelId: 20, parentArchiveId: 89, filename: 'pezzo.stl', relPath: 'pezzo.stl', ext: 'stl', storageState: 'cloud_placeholder', thumbnail: thumb });
      } else Object.assign(result.items[0], { storageState: imageOnlineOnly ? 'cloud_placeholder' : 'local_resident', thumbnail: { ...thumb, id: 43, frameCount: 1, width: 256 } });
    }
    return result;
  }, { shouldMockEvents: true });
  mockConvertFileSrc('windows');
  globalThis.__testViewerLifecycle = lifecycle;
  server = await createServer({
    server: { middlewareMode: true, ws: false }, appType: 'custom',
    plugins: [{ name: 'test-viewport', enforce: 'pre', transform(_, id) {
      if (id.endsWith('/src/components/ThreeViewport.tsx')) return `
        import React, { useLayoutEffect } from 'react';
        export default function ThreeViewport() {
          useLayoutEffect(() => { globalThis.__testViewerLifecycle.mount(); return () => globalThis.__testViewerLifecycle.unmount(); }, []);
          return React.createElement('canvas', { 'data-test-viewport': true });
        }`;
    } }],
  });
  await server.ssrLoadModule('/src/main.tsx');
});

after(async () => { await server?.close(); dom?.window.close(); delete globalThis.__testViewerLifecycle; });

test('virtualized cards load ID-only images and scrub four views without viewer IPC', async () => {
  (await until(() => button('Atelier', $('main')), 'Open source folder')).click();
  const preview = await until(() => $('main .thumbnail[data-frames="4"]'), 'Render cached atlas');
  assert.match(preview.style.backgroundImage, /http:\/\/mcthumb\.localhost\/42/);
  preview.getBoundingClientRect = () => ({ left: 100, width: 100 });
  for (const [x, frame] of [[105, '0'], [130, '1'], [155, '2'], [195, '3']]) {
    preview.dispatchEvent(new window.MouseEvent('pointermove', { clientX: x, bubbles: true }));
    assert.equal(preview.style.getPropertyValue('--scrub-frame'), frame);
  }
  preview.dispatchEvent(new window.MouseEvent('pointerout', { bubbles: true }));
  assert.equal(preview.style.getPropertyValue('--scrub-frame'), '0');
  assert.equal($('main canvas'), null);
  button('Singoli File').click();
  const standalone = await until(() => $('main article .thumbnail'), 'Render standalone thumbnail');
  assert.match(standalone.style.backgroundImage, /http:\/\/mcthumb\.localhost\/43/);
  assert.ok(!calls.some(([command]) => /thumb|load_.*_viewer/.test(command)));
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
  for (const tag of ['textarea', 'select', 'div']) {
    const editable = document.createElement(tag);
    if (tag === 'div') editable.setAttribute('contenteditable', 'true');
    document.body.append(editable);
    assert.equal(key(editable, ' ').defaultPrevented, false, tag);
    editable.remove();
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
  (await until(() => button('Carica comunque', $('#inspector')), 'Ask for explicit confirmation')).click();
  await until(() => $('#inspector canvas[data-test-viewport]'), 'Mount Inspector viewport');
  assert.ok(calls.some(([name, args]) => name === 'load_mesh_bytes_for_viewer' && args.confirmLarge === true));
  needsConfirmation = false;
  spaceOnSelectedCard();
  await until(() => $('dialog canvas[data-test-viewport]'), 'Mount QuickLook viewport');
  assert.equal($('#inspector canvas'), null);
  assert.equal(peakContexts, 1);
  const close = $('dialog button[aria-label="Chiudi QuickLook"]');
  assert.equal(document.activeElement, close);
  assert.equal(key(close, ' ').defaultPrevented, false);
  key($('dialog'), 'Escape');
  await until(() => !$('dialog'), 'Escape closes QuickLook');
  button('Carica vista 3D', $('#inspector')).click();
  await until(() => $('#inspector canvas[data-test-viewport]'), 'Reactivate Inspector viewport');
  (await until(() => button('Astrolabio 1', $('main')), 'Select another model')).click();
  await until(() => button('Carica vista 3D', $('#inspector')), 'Switch returns to 2D');
  assert.equal(contexts, 0);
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

test('Space opens standalone 2D with no model detail IPC and never loads Online-Only bytes', async () => {
  button('Singoli File').click();
  const standalone = await until(() => $('main article'), 'Standalone image file');
  const detailsBefore = calls.filter(([name]) => name === 'get_model_detail').length;
  standalone.click();
  await until(() => $('#inspector[data-selected="true"]'), 'Select standalone file');
  spaceOnSelectedCard();
  const image = await until(() => $('dialog img'), 'Shows the original 2D image');
  assert.match(image.getAttribute('src'), /^data:image\/png;base64,/);
  assert.equal(contexts, 0);
  assert.equal(calls.filter(([name]) => name === 'get_model_detail').length, detailsBefore);
  key($('dialog'), ' ');
  await until(() => !$('dialog'), 'Space closes QuickLook');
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
