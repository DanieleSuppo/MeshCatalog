import { Component, lazy, Suspense, useEffect, useState } from 'react';
import type { ReactNode } from 'react';
import { load_image_for_viewer } from '../api/tauriClient';
import { loadViewerMesh, viewerFileKey, type MeshConfirmation } from '../api/viewerMeshCache';
import { userMessage } from '../api/useCatalogRead';
import type { FileCardDto, GeometryMetricsDto, IpcError, ThumbnailDto, ViewerMeshData } from '../types/catalog';
import { cloudFileNotice, formatBytes, formatNumber } from './CatalogLabels';
import { ThumbnailPreview } from './ThumbnailPreview';

const ThreeViewport = lazy(() => import('./ThreeViewport'));
const meshExtensions = new Set(['stl', 'obj', 'ply', 'glb', '3mf']);
const SLICED_CAPTION = 'Piastra G-code affettata · solo anteprima 2D (geometria 3D non presente nel file).';
const LYCHEE_CAPTION = 'Scena Lychee Slicer · solo anteprima 2D.';

function mime(ext: string) {
  if (ext === 'jpg' || ext === 'jpeg') return 'image/jpeg';
  if (ext === '3mf' || ext === 'lys') return 'image/png';
  return ext === 'webp' || ext === 'png' ? `image/${ext}` : null;
}

export const isSliced3mf = (file: FileCardDto) => file.ext === '3mf' && /\.gcode\.3mf$/i.test(file.filename);
export const isEmbeddedPreview = (file: FileCardDto) => isSliced3mf(file) || file.ext === 'lys';
export const isMesh = (file: FileCardDto) => meshExtensions.has(file.ext) && !isSliced3mf(file);
export const isImage = (file: FileCardDto) => ['jpg', 'jpeg', 'png', 'webp'].includes(file.ext);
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

function ViewerLoading({ file, preview, label }: AssetProps & { label: string }) {
  return <div className="viewer-loading" role="status">
    <ThumbnailPreview thumb={preview} />
    <div className="viewer-loading-label"><span className="viewer-spinner" aria-hidden="true" />
      <span>{label}</span><small>{formatBytes(file.sizeBytes)}</small>
    </div>
  </div>;
}

function ViewerError({ error, preview }: { error: unknown; preview?: ThumbnailDto | null }) {
  const problem = error as Partial<IpcError> | null;
  return <>
    {problem?.code === 'CLOUD_PLACEHOLDER_BLOCKED' && <ThumbnailPreview thumb={preview} />}
    <p className="notice" role="alert">{userMessage(error)}</p>
  </>;
}

function MeshViewer({ file, preview }: AssetProps) {
  const [confirmation, setConfirmation] = useState<MeshConfirmation>();
  const [result, setResult] = useState<{ mesh: ViewerMeshData } | { error: unknown }>();
  useEffect(() => {
    let current = true;
    setResult(undefined);
    loadViewerMesh(file, confirmation)
      .then(mesh => { if (current) setResult({ mesh }); })
      .catch(error => { if (current) setResult({ error }); });
    return () => { current = false; };
    // The parent keys this component by content identity, not by detail response object.
  }, [confirmation]);

  if (!result) return <ViewerLoading file={file} preview={preview} label="Caricamento geometria…" />;
  if ('error' in result) {
    const problem = result.error as MeshConfirmation | null;
    if (problem?.code === 'CONFIRMATION_REQUIRED') {
      let size = file.sizeBytes;
      let triangles: number | undefined;
      try {
        const details = JSON.parse(problem.details ?? '{}');
        if (Number.isFinite(details.sizeBytes)) size = details.sizeBytes;
        if (Number.isFinite(details.triangleCount)) triangles = details.triangleCount;
      } catch { /* Keep the catalog size if details are unavailable. */ }
      return <section className="notice" role="alert">
        <p>File pesante ({formatNumber(size / 1048576)} MiB{triangles === undefined ? '' : ` · ${formatNumber(triangles)} triangoli`}).</p>
        <button type="button" onClick={() => { setResult(undefined); setConfirmation(problem); }}>Carica comunque</button>
      </section>;
    }
    if (problem?.code === 'UNSUPPORTED_VIEWER_FORMAT' && file.ext === '3mf') {
      return <ImageViewer file={file} preview={preview} caption={SLICED_CAPTION} />;
    }
    return <ViewerError error={result.error} preview={preview} />;
  }
  return <>
    {!file.geometry && <Metrics value={result.mesh} />}
    <ViewportBoundary><Suspense fallback={<ViewerLoading file={file} preview={preview} label="Apertura vista 3D…" />}>
      <ThreeViewport mesh={result.mesh} defaultZUp={file.ext === 'stl' || file.ext === '3mf' || file.ext === 'ply'} />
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

function ImageViewer({ file, preview, caption }: AssetProps & { caption?: string }) {
  const [imageState, setImageState] = useState<'loading' | 'ready' | 'failed'>('loading');
  const [result, setResult] = useState<{ src: string } | { error: unknown }>();
  useEffect(() => {
    let current = true;
    void load_image_for_viewer(file.id).then(bytes => {
      if (current) setResult({ src: imageUrl(bytes, mime(file.ext)!) });
    }).catch(error => { if (current) setResult({ error }); });
    return () => { current = false; };
  }, [file.id, file.ext]);
  if (result && 'error' in result) {
    const problem = result.error as Partial<IpcError> | null;
    if (caption && problem?.code === 'UNSUPPORTED_VIEWER_FORMAT') {
      return <><ThumbnailPreview thumb={preview} /><p className="muted">{caption}</p></>;
    }
    return <ViewerError error={result.error} preview={preview} />;
  }
  if (imageState === 'failed') return <p className="notice" role="alert">Anteprima non disponibile.</p>;
  return <>
    {imageState === 'loading' && <ViewerLoading file={file} preview={preview} label="Caricamento immagine…" />}
    {result && <img className="viewer-image" hidden={imageState !== 'ready'} src={result.src} alt={file.filename}
      onLoad={() => setImageState('ready')} onError={() => setImageState('failed')} />}
    {imageState === 'ready' && caption && <p className="muted">{caption}</p>}
  </>;
}

export function ViewerAsset({ file, preview }: AssetProps) {
  const thumb = preview ?? file.thumbnail;
  if (isOnlineOnly(file)) return <><ThumbnailPreview thumb={thumb} /><p className="notice">{cloudFileNotice(file.storageState)}</p></>;
  if (isImage(file)) return <ImageViewer key={viewerFileKey(file)} file={file} preview={thumb} />;
  if (isEmbeddedPreview(file)) {
    return <ImageViewer key={viewerFileKey(file)} file={file} preview={thumb} caption={file.ext === 'lys' ? LYCHEE_CAPTION : SLICED_CAPTION} />;
  }
  if (isMesh(file)) return <MeshViewer key={viewerFileKey(file)} file={file} preview={thumb} />;
  return <><ThumbnailPreview thumb={thumb} /><p className="muted">Nessuna anteprima disponibile per questo formato.</p></>;
}