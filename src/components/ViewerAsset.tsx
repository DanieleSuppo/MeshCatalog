import { Component, lazy, Suspense, useEffect, useState } from 'react';
import type { ReactNode } from 'react';
import { load_image_for_viewer, load_mesh_bytes_for_viewer, parseViewerMesh } from '../api/tauriClient';
import { userMessage } from '../api/useCatalogRead';
import type { FileCardDto, GeometryMetricsDto, IpcError, ThumbnailDto, ViewerMeshData } from '../types/catalog';
import { formatNumber } from './CatalogLabels';
import { ThumbnailPreview } from './ThumbnailPreview';

const ThreeViewport = lazy(() => import('./ThreeViewport'));
const meshExtensions = new Set(['stl', 'obj', 'ply', 'glb', '3mf']);

function mime(ext: string) {
  if (ext === 'jpg' || ext === 'jpeg') return 'image/jpeg';
  return ext === 'webp' || ext === 'png' ? `image/${ext}` : null;
}

export const isMesh = (file: FileCardDto) => meshExtensions.has(file.ext);
export const isImage = (file: FileCardDto) => mime(file.ext) !== null;
export const isOnlineOnly = (file: FileCardDto) => file.storageState === 'cloud_placeholder' || file.storageState === 'dropbox_remote';

export function Metrics({ value }: { value?: GeometryMetricsDto | null }) {
  if (!value) return null;
  return <p className="mesh-metrics">{formatNumber(value.triangleCount)} triangoli · {[value.bboxXMm, value.bboxYMm, value.bboxZMm].map(formatNumber).join(' × ')} mm</p>;
}

class ViewportBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  render() {
    return this.state.failed ? <p role="alert" className="notice">Visualizzazione 3D non disponibile su questo dispositivo.</p> : this.props.children;
  }
}

interface AssetProps { file: FileCardDto; preview?: ThumbnailDto | null }

function ViewerError({ error, preview }: { error: unknown; preview?: ThumbnailDto | null }) {
  const problem = error as Partial<IpcError> | null;
  return <>
    {problem?.code === 'CLOUD_PLACEHOLDER_BLOCKED' && <ThumbnailPreview thumb={preview} />}
    <p className="notice" role="alert">{userMessage(error)}</p>
  </>;
}

function MeshViewer({ file, preview }: AssetProps) {
  const [confirmLarge, setConfirmed] = useState(false);
  const [result, setResult] = useState<{ mesh: ViewerMeshData } | { error: unknown }>();
  useEffect(() => {
    let current = true;
    load_mesh_bytes_for_viewer(file.id, false, confirmLarge)
      .then(bytes => { if (current) setResult({ mesh: parseViewerMesh(bytes) }); })
      .catch(error => { if (current) setResult({ error }); });
    return () => { current = false; };
  }, [file.id, confirmLarge]);

  if (!result) return <p role="status" className="muted">Caricamento geometria…</p>;
  if ('error' in result) {
    const problem = result.error as Partial<IpcError> | null;
    if (problem?.code === 'CONFIRMATION_REQUIRED' && !confirmLarge) {
      let size = file.sizeBytes;
      let triangles: number | undefined;
      try {
        const details = JSON.parse(problem.details ?? '{}');
        if (Number.isFinite(details.sizeBytes)) size = details.sizeBytes;
        if (Number.isFinite(details.triangleCount)) triangles = details.triangleCount;
      } catch { /* Keep the catalog size if details are unavailable. */ }
      return <section className="notice" role="alert">
        <p>File pesante ({formatNumber(size / 1048576)} MiB{triangles === undefined ? '' : ` · ${formatNumber(triangles)} triangoli`}).</p>
        <button type="button" onClick={() => { setResult(undefined); setConfirmed(true); }}>Carica comunque</button>
      </section>;
    }
    return <ViewerError error={result.error} preview={preview} />;
  }
  return <>
    {!file.geometry && <Metrics value={result.mesh} />}
    <ViewportBoundary><Suspense fallback={<p role="status" className="muted">Apertura vista 3D…</p>}>
      <ThreeViewport mesh={result.mesh} />
    </Suspense></ViewportBoundary>
  </>;
}

function imageUrl(bytes: ArrayBuffer, type: string) {
  const data = new Uint8Array(bytes);
  const encoded: string[] = [];
  const chunk = 3 * 8192; // All non-final chunks end on a base64 group boundary.
  for (let i = 0; i < data.length; i += chunk) {
    encoded.push(window.btoa(String.fromCharCode(...data.subarray(i, i + chunk))));
  }
  return `data:${type};base64,${encoded.join('')}`;
}

function ImageViewer({ file, preview }: AssetProps) {
  const [failed, setFailed] = useState(false);
  const [result, setResult] = useState<{ src: string } | { error: unknown }>();
  useEffect(() => {
    let current = true;
    void load_image_for_viewer(file.id).then(bytes => {
      if (current) setResult({ src: imageUrl(bytes, mime(file.ext)!) });
    }).catch(error => { if (current) setResult({ error }); });
    return () => { current = false; };
  }, [file.id, file.ext]);
  if (!result) return <p role="status" className="muted">Caricamento immagine…</p>;
  if ('error' in result) return <ViewerError error={result.error} preview={preview} />;
  return failed ? <p className="notice" role="alert">Anteprima non disponibile.</p>
    : <img className="viewer-image" src={result.src} alt={file.filename} onError={() => setFailed(true)} />;
}

export function ViewerAsset({ file, preview }: AssetProps) {
  const thumb = preview ?? file.thumbnail;
  if (isOnlineOnly(file)) return <><ThumbnailPreview thumb={thumb} /><p className="notice">File Online-Only: nessun download avviato.</p></>;
  if (isImage(file)) return <ImageViewer key={file.id} file={file} preview={thumb} />;
  if (isMesh(file)) return <MeshViewer key={file.id} file={file} preview={thumb} />;
  return <p className="muted">Nessuna anteprima disponibile per questo formato.</p>;
}