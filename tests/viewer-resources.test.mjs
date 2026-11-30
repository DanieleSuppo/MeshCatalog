import assert from 'node:assert/strict';
import test from 'node:test';
import { JSDOM } from 'jsdom';
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { BufferGeometry, MeshStandardMaterial } from 'three';
import { createServer } from 'vite';

test('viewport disposes its geometry and material on mesh replacement and unmount', async (t) => {
  const dom = new JSDOM('<div id="root"></div>');
  globalThis.window = dom.window;
  globalThis.document = window.document;
  globalThis.IS_REACT_ACT_ENVIRONMENT = true;
  let root = createRoot(document.getElementById('root'));
  let server;
  t.after(async () => {
    try {
      if (root) await act(() => root.unmount());
    } finally {
      try { await server?.close(); } finally {
        dom.window.close();
        delete globalThis.window;
        delete globalThis.document;
        delete globalThis.IS_REACT_ACT_ENVIRONMENT;
      }
    }
  });
  server = await createServer({
    server: { middlewareMode: true, ws: false }, appType: 'custom',
    optimizeDeps: { noDiscovery: true },
    plugins: [{ name: 'no-gpu-canvas', enforce: 'pre', transform(source, id) {
      if (id.endsWith('/src/components/ThreeViewport.tsx')) {
        return source.replace("import { Canvas } from '@react-three/fiber';", 'const Canvas = () => null;');
      }
    } }],
  });
  const { default: ThreeViewport } = await server.ssrLoadModule('/src/components/ThreeViewport.tsx');
  const geometryDispose = t.mock.method(BufferGeometry.prototype, 'dispose');
  const materialDispose = t.mock.method(MeshStandardMaterial.prototype, 'dispose');
  const positions = new Float32Array([-0.5, -0.5, 0, 0.5, -0.5, 0, -0.5, 0.5, 0]);
  const normals = new Float32Array([0, 0, 1, 0, 0, 1, 0, 0, 1]);
  const mesh = { positions, normals, vertexCount: 3, triangleCount: 1, bboxXMm: 1, bboxYMm: 1, bboxZMm: 0 };
  // Flush React's scheduled work while the JSDOM globals are still installed.
  const render = (mesh) => act(() => root.render(createElement(ThreeViewport, { mesh })));
  await render(mesh);
  assert.equal(geometryDispose.mock.callCount(), 0);
  assert.equal(materialDispose.mock.callCount(), 0);
  await render({ ...mesh, positions: positions.slice() });
  assert.equal(geometryDispose.mock.callCount(), 1);
  assert.equal(geometryDispose.mock.calls[0].this.getAttribute('position').array, positions);
  assert.equal(materialDispose.mock.callCount(), 1);
  await act(() => root.unmount());
  root = undefined;
  assert.equal(geometryDispose.mock.callCount(), 2);
  assert.equal(materialDispose.mock.callCount(), 2);
});
