import assert from 'node:assert/strict';
import { after, before, beforeEach, test } from 'node:test';
import { createSsrTestServer } from './fixtures/viteSsr.mjs';

let server, load, invalidate, guard, read;
const calls = [];
const file = (id, overrides) => ({ id, sourceId: 1, modelId: 20, storageState: 'local_resident', sizeBytes: 1024, mtimeUnix: 123, ...overrides });
const count = command => calls.filter(([name]) => name === command).length;
const confirmationSize = error => JSON.parse(error.details).sizeBytes;
const confirmationTriangles = error => JSON.parse(error.details).triangleCount;
const loads = () => count('load_mesh_bytes_for_viewer');
function msh1(triangles = 1) {
  const bytes = new ArrayBuffer(28 + triangles * 72);
  const view = new DataView(bytes);
  view.setUint32(0, 0x4d534831);
  for (const [offset, value] of [[4, 1], [8, triangles], [24, triangles * 3]]) view.setUint32(offset, value, true);
  return bytes;
}

before(async () => {
  globalThis.window = { __TAURI_INTERNALS__: { invoke: async (command, args) => {
    calls.push([command, args]);
    if (command === 'validate_viewer_cache') return guard(args);
    if (command === 'cancel_viewer_fetch') return;
    assert.equal(command, 'load_mesh_bytes_for_viewer');
    return read(args);
  } } };
  server = await createSsrTestServer();
  ({ loadViewerMesh: load, invalidateViewerMeshes: invalidate } = await server.ssrLoadModule('/src/api/viewerMeshCache.ts'));
});
beforeEach(() => {
  invalidate(1); invalidate(2); calls.length = 0;
  guard = ({ fileId }) => `revision:${fileId}`;
  read = () => msh1();
});
after(async () => { await server?.close(); delete globalThis.window; });

test('each reuse validates live metadata; catalog and opaque ZIP-parent changes replace parsed data', async () => {
  const f = file(1, { storageState: 'zip_entry', parentArchiveId: 9 });
  const mesh = await load(f);
  calls.length = 0;
  assert.equal(await load({ ...f }), mesh);
  assert.deepEqual(calls, [['validate_viewer_cache', { fileId: 1 }]]);
  guard = () => 'same ZIP size, different subsecond mtime';
  const newer = await load(f);
  assert.notEqual(newer, mesh);
  assert.equal(loads(), 1);
  assert.notEqual(await load({ ...f, sizeBytes: 1025 }), newer);
  assert.notEqual(await load({ ...f, sizeBytes: 1025, mtimeUnix: 124 }), newer);
  assert.equal(loads(), 3);
});

test('live guard failures evict hot meshes without reading any bytes; known cloud files never use IPC', async () => {
  const f = file(1);
  const mesh = await load(f);
  const resident = guard;
  for (const code of ['CLOUD_PLACEHOLDER_BLOCKED', 'FILE_NOT_FOUND', 'CORRUPT_MESH_OR_ASSET']) {
    calls.length = 0;
    guard = () => { throw { code, message: 'guard rejected' }; };
    await assert.rejects(load(f), e => e.code === code);
    assert.deepEqual(calls, [['validate_viewer_cache', { fileId: 1 }]]);
    guard = resident;
    assert.notEqual(await load(f), mesh);
    assert.equal(loads(), 1);
  }
  for (const state of ['cloud_placeholder']) {
    calls.length = 0;
    await assert.rejects(load(file(1, { storageState: state })), e => e.code === 'CLOUD_PLACEHOLDER_BLOCKED');
    assert.deepEqual(calls, []);
    await load(f);
    assert.equal(loads(), 1);
  }
});

test('Dropbox remote starts directly up to limits; single large confirmation, then block and cancel', async () => {
  const direct = file(1, { storageState: 'dropbox_remote', sizeBytes: 200 * 1048576 });
  read = ({ allowRemoteFetch, confirmLarge }) => {
    assert.equal(allowRemoteFetch, true);
    assert.equal(confirmLarge, false);
    return msh1();
  };
  await load(direct);
  assert.deepEqual(calls.filter(([cmd]) => cmd === 'load_mesh_bytes_for_viewer').map(([, args]) => [args.allowRemoteFetch, args.confirmLarge]),
    [[true, false]]);
  assert.equal(await load({ ...direct }), await load(direct));

  invalidate(1);
  calls.length = 0;
  const large = file(1, { storageState: 'dropbox_remote', sizeBytes: 1610612736 });
  read = ({ allowRemoteFetch, confirmLarge }) => {
    assert.equal(allowRemoteFetch, true);
    if (!confirmLarge) throw { code: 'CONFIRMATION_REQUIRED', message: 'File pesante',
      details: JSON.stringify({ sizeBytes: 1610612736, triangleCount: 20000000, reason: 'large_size' }) };
    return msh1();
  };
  const prompt = await load(large).catch(e => e);
  assert.equal(prompt.code, 'CONFIRMATION_REQUIRED');
  assert.equal(confirmationSize(prompt), 1610612736);
  assert.equal(confirmationTriangles(prompt), 20000000);
  const mesh = await load(large, prompt);
  assert.deepEqual(calls.filter(([cmd]) => cmd === 'load_mesh_bytes_for_viewer').map(([, args]) => [args.allowRemoteFetch, args.confirmLarge]),
    [[true, false], [true, true]]);
  assert.equal(await load(large), mesh, 'warm reuse after a single confirmation');
  guard = () => 'new revision';
  await assert.rejects(load(large, prompt), e => e.code === 'CONFIRMATION_REQUIRED');
  guard = ({ fileId }) => `revision:${fileId}`;

  invalidate(1);
  calls.length = 0;
  read = () => { throw { code: 'MESH_TOO_LARGE_BLOCKED', message: 'Troppo grande' }; };
  await assert.rejects(load(large), e => e.code === 'MESH_TOO_LARGE_BLOCKED');

  invalidate(1);
  calls.length = 0;
  let releaseCancel;
  const gate = Promise.withResolvers();
  read = () => { gate.resolve(); return new Promise(resolve => { releaseCancel = () => resolve(msh1()); }); };
  const controller = new AbortController();
  const pending = load(direct, undefined, controller.signal).catch(e => e);
  await gate.promise;
  controller.abort();
  releaseCancel();
  const cancelled = await pending;
  assert.ok(cancelled instanceof Error, 'aborted read rejects');
  assert.ok(calls.some(([cmd, args]) => cmd === 'cancel_viewer_fetch' && args.fileId === 1), 'abort cancels the remote fetch');
});

test('aborting a resident mesh cancels its backend read and ignores the result', async () => {
  const started = Promise.withResolvers();
  const response = Promise.withResolvers();
  read = () => { started.resolve(); return response.promise; };
  const controller = new AbortController();
  const pending = load(file(1), undefined, controller.signal);
  await started.promise;
  controller.abort();
  response.resolve(msh1());
  await assert.rejects(pending);
  assert.ok(calls.some(([command, args]) => command === 'cancel_viewer_fetch' && args.fileId === 1));
});

test('missing live stamp evicts warm data and only allows fresh guarded reads', async () => {
  const f = file(1, { mtimeUnix: null });
  const warm = await load(f);
  guard = () => null;
  const first = await load(f);
  assert.notEqual(first, warm);
  assert.notEqual(await load(f), first);
  assert.equal(loads(), 3);
  guard = () => 'revision:1';
  assert.notEqual(await load(f), warm, 'stamp recovery does not revive the old entry');
  assert.equal(loads(), 4);

  guard = () => null;
  read = () => { throw { code: 'CLOUD_PLACEHOLDER_BLOCKED', message: 'became Online-Only' }; };
  await assert.rejects(load(f), e => e.code === 'CLOUD_PLACEHOLDER_BLOCKED');
  assert.equal(loads(), 5);
});

test('without a live stamp a confirmed read is fresh and never retained', async () => {
  const f = file(1, { mtimeUnix: null });
  guard = () => null;
  read = ({ confirmLarge }) => {
    if (!confirmLarge) throw { code: 'CONFIRMATION_REQUIRED' };
    return msh1();
  };
  const prompt = await load(f).catch(e => e);
  assert.equal(prompt.code, 'CONFIRMATION_REQUIRED');
  assert.equal(prompt.stamp, null);
  await assert.rejects(load({ ...f, uri: 'local://changed' }, prompt), e => e.code === 'CONFIRMATION_REQUIRED');
  await load(f, prompt);
  await assert.rejects(load(f), e => e.code === 'CONFIRMATION_REQUIRED');
  await assert.rejects(load(f, prompt), e => e.code === 'CONFIRMATION_REQUIRED');
});

test('LRU retains at most six meshes and refreshes hit order', async () => {
  for (let id = 1; id <= 6; id++) await load(file(id));
  await load(file(1)); await load(file(7));
  await load(file(1));
  assert.equal(loads(), 7);
  await load(file(2));
  assert.equal(loads(), 8);
});

test('actual MSH1 backing bytes cap retention at 256 MiB; single oversized entries bypass the cache', async () => {
  // Sparse, zero-filled buffers: no geometry copying or GPU allocation in this boundary test.
  const budget = 256 * 1024 * 1024;
  read = () => msh1(Math.floor(budget / 2 / 72)); // Header tips two entries over budget.
  await load(file(1)); await load(file(2)); await load(file(2));
  assert.equal(loads(), 2);
  await load(file(1));
  assert.equal(loads(), 3);
  read = () => msh1(Math.ceil(budget / 72));
  await load(file(3)); await load(file(3));
  assert.equal(loads(), 5);
});

test('coalesces overlapping byte reads; invalidation revokes pending guards and byte transfers', async () => {
  const f = file(1);
  const started = Promise.withResolvers(), finish = Promise.withResolvers();
  read = () => { started.resolve(); return finish.promise; };
  const a = load(f), b = load(f);
  await started.promise;
  finish.resolve(msh1());
  assert.equal(await a, await b);
  assert.equal(loads(), 1);

  const checking = Promise.withResolvers();
  guard = () => checking.promise;
  const oldHit = load(f);
  invalidate(1, new Set([20]));
  guard = () => 'replacement'; read = () => msh1();
  const replacement = await load(f);
  checking.resolve('replacement');
  await assert.rejects(oldHit, /cambiato/);
  assert.equal(await load(f), replacement);

  const reading = Promise.withResolvers(), late = Promise.withResolvers();
  read = () => { reading.resolve(); return late.promise; };
  const oldFill = load(file(2));
  await reading.promise;
  invalidate(1); // Source removed while bytes were in flight.
  read = () => msh1();
  const fresh = await load(file(2));
  late.resolve(msh1());
  await assert.rejects(oldFill, /cambiato/);
  assert.equal(await load(file(2)), fresh);
});

test('never attaches a newer stamp to bytes read before a live file change', async () => {
  let rev = 0;
  guard = () => `revision:${rev++}`;
  await assert.rejects(load(file(1)), /cambiato/);
  guard = () => 'revision:1';
  await load(file(1));
  assert.equal(loads(), 2);
});

test('batch invalidation respects source/model IDs; missing IDs invalidate the source', async () => {
  const a = file(1), b = file(2, { modelId: 21 }), c = file(3, { sourceId: 2 });
  const [ma, mb, mc] = await Promise.all([load(a), load(b), load(c)]);
  invalidate(1, new Set([20]));
  assert.notEqual(await load(a), ma);
  assert.equal(await load(b), mb);
  assert.equal(await load(c), mc);
  invalidate(1, new Set());
  assert.notEqual(await load(b), mb);
  assert.equal(await load(c), mc);
});

test('large-mesh consent cannot authorize a different revision or an unconfirmed concurrent caller', async () => {
  read = ({ confirmLarge }) => {
    if (!confirmLarge) throw { code: 'CONFIRMATION_REQUIRED', message: 'File pesante', details: '{"sizeBytes":110000000}' };
    return msh1();
  };
  const f = file(1);
  const prompt = await load(f).catch(e => e);
  assert.equal(prompt.code, 'CONFIRMATION_REQUIRED');
  const confirmed = load(f, prompt);
  await assert.rejects(load(f), e => e.code === 'CONFIRMATION_REQUIRED');
  await confirmed;
  guard = () => 'new revision';
  await assert.rejects(load(f, prompt), e => e.code === 'CONFIRMATION_REQUIRED' && e.stamp !== prompt.stamp);
  assert.equal(calls.filter(([name]) => name === 'load_mesh_bytes_for_viewer').at(-1)[1].confirmLarge, false);
});
