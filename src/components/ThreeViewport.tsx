import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { ComponentRef } from 'react';
import { Canvas } from '@react-three/fiber';
import { OrbitControls } from '@react-three/drei';
import { BufferAttribute, BufferGeometry, MeshStandardMaterial, WebGLRenderer } from 'three';
import type { ViewerMeshData } from '../types/catalog';

export function createMeshResources(mesh: ViewerMeshData) {
  const geometry = new BufferGeometry();
  geometry.setAttribute('position', new BufferAttribute(mesh.positions, 3));
  geometry.setAttribute('normal', new BufferAttribute(mesh.normals, 3));
  geometry.computeBoundingSphere();
  const material = new MeshStandardMaterial({ color: '#b8bdc4', roughness: .85, metalness: 0 });
  return { geometry, material, dispose: () => { geometry.dispose(); material.dispose(); } };
}

export default function ThreeViewport({ mesh, defaultZUp = false }: { mesh: ViewerMeshData; defaultZUp?: boolean }) {
  const [zUp, setZUp] = useState(defaultZUp);
  const [grid, setGrid] = useState(true);
  const [axes, setAxes] = useState(false);
  const controls = useRef<ComponentRef<typeof OrbitControls>>(null);
  const renderer = useRef<WebGLRenderer | null>(null);
  const resources = useMemo(() => createMeshResources(mesh), [mesh]);
  useLayoutEffect(() => () => resources.dispose(), [resources]);
  // Release immediately when switching surfaces, before another view creates a context.
  useLayoutEffect(() => () => { renderer.current?.dispose(); renderer.current?.forceContextLoss(); renderer.current = null; }, []);
  const size = Math.max(1, Math.hypot(mesh.bboxXMm, mesh.bboxYMm, mesh.bboxZMm));
  const ground = -(zUp ? mesh.bboxZMm : mesh.bboxYMm) / 2;
  return <section className="three-viewport" aria-label="Visualizzatore 3D">
    <div className="viewer-tools" role="group" aria-label="Controlli 3D">
      <button type="button" aria-pressed={zUp} onClick={() => setZUp(v => !v)}>Asse Z↑</button>
      <button type="button" aria-pressed={grid} onClick={() => setGrid(v => !v)}>Griglia</button>
      <button type="button" aria-pressed={axes} onClick={() => setAxes(v => !v)}>Assi</button>
      <button type="button" onClick={() => controls.current?.reset()}>Reimposta vista</button>
    </div>
    <div className="viewport-canvas">
      <Canvas frameloop="demand" dpr={[1, 1.5]} camera={{ position: [size, size * .65, size], fov: 40, near: size / 1000, far: size * 100 }}
        gl={options => {
          const instance = new WebGLRenderer({ ...options, antialias: true });
          renderer.current = instance;
          return instance;
        }}>
        <color attach="background" args={['#1b1f24']} />
        <ambientLight intensity={1.3} />
        <directionalLight position={[size, size, size]} intensity={2.2} />
        <directionalLight position={[-size, 0, -size]} intensity={1.2} />
        <mesh rotation={[zUp ? -Math.PI / 2 : 0, 0, 0]}>
          <primitive object={resources.geometry} attach="geometry" />
          <primitive object={resources.material} attach="material" />
        </mesh>
        {grid && <gridHelper position={[0, ground, 0]} args={[size * 2, 20, '#424b56', '#272c33']} />}
        {axes && <axesHelper args={[size * .6]} />}
        <OrbitControls ref={controls} makeDefault />
      </Canvas>
    </div>
  </section>;
}
