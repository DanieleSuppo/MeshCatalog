import { Component, lazy, Suspense, useEffect, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { load_image_for_viewer } from '../api/tauriClient';
import { cancelViewerTransfer, clearViewerProgress, confirmationDetails, loadViewerMesh, subscribeViewerProgress, viewerFileKey, waitForViewerCancel, type MeshConfirmation } from '../api/viewerMeshCache';
import { userMessage } from '../api/useCatalogRead';
import type { FileCardDto, GeometryMetricsDto, IpcError, ThumbnailDto, ViewerMeshData, ViewerProgressEvent } from '../types/catalog';
import { cloudFileNotice, formatBytes, formatMegabytes, formatNumber } from './CatalogLabels';
import { ThumbnailPreview } from './ThumbnailPreview';

const ThreeViewport = lazy(() => import('./ThreeViewport'));
const meshExtensions = new Set(['stl', 'obj', 'ply', 'glb', '3mf']);
const SLICED_CAPTION = 'Piastra G-code affettata · solo anteprima 2D (geometria 3D non presente nel file).';
const LYCHEE_CAPTION = 'Scena Lychee Slicer · solo anteprima 2D.';

export const isSliced3mf = (file: FileCardDto) => file.ext === '3mf' && /\.gcode\.3mf$/i.test(file.filename);
export const isEmbeddedPreview = (file: FileCardDto) => isSliced3mf(file) || file.ext === 'lys';
export const isMesh = (file: FileCardDto) => meshExtensions.has(file.ext) && !isSliced3mf(file);
export const isImage = (file: FileCardDto) => ['jpg', 'jpeg', 'png', 'webp'].includes(file.ext);
export const isOnlineOnly = (file: FileCardDto) => file.storageState === 'cloud_placeholder';
export const isDropboxRemote = (file: FileCardDto) => file.storageState === 'dropbox_remote';

export function Metrics({ value }: { value?: GeometryMetricsDto | null }) {
  if (!value) return null;
  return <p className="mesh-metrics">{formatNumber(value.triangleCount)} triangoli · {[value.bboxXMm, value.bboxYMm, value.bboxZMm].map(formatNumber).join(' × ')} mm</p>;
}

class ViewportBoundary extends Component<{ children: ReactNode; fallback: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  render() {
    return this.state.failed ? this.props.fallback : this.props.children;
  }
}

interface AssetProps { file: FileCardDto; preview?: ThumbnailDto | null; onDropboxAuthRequired?: () => void;
  onTerminalFailure?: (file: FileCardDto, message: string) => void; }

function formatProgressDetail(progress: ViewerProgressEvent) {
  const pct = `${formatNumber(progress.percent)}%`;
  switch (progress.stage) {
    case 'download':
      return `Scaricamento Dropbox · ${formatBytes(progress.loadedBytes)} / ${formatBytes(progress.totalBytes)} · ${pct}`;
    case 'extract':
      return `Estrazione archivio · ${formatBytes(progress.loadedBytes)} / ${formatBytes(progress.totalBytes)} · ${pct}`;
    case 'read':
      return `Lettura file · ${formatBytes(progress.loadedBytes)} / ${formatBytes(progress.totalBytes)} · ${pct}`;
    case 'parse': {
      const tris = progress.parsedTriangles ?? 0;
      const total = progress.totalTriangles;
      return total
        ? `Analisi geometria 3D · ${formatNumber(tris)} / ${formatNumber(total)} triangoli · ${pct}`
        : `Analisi geometria 3D · ${formatNumber(tris)} triangoli · ${pct}`;
    }
    case 'prepare':
      return `Preparazione vista 3D · ${pct}`;
  }
}

function ViewerLoading({ file, preview, label }: AssetProps & { label: string }) {
  const [progress, setProgress] = useState<ViewerProgressEvent>();
  useEffect(() => subscribeViewerProgress(file.id, setProgress), [file.id]);
  return <div className="viewer-loading" role="status">
    <ThumbnailPreview thumb={preview} />
    <div className="viewer-loading-label"><span className="viewer-spinner" aria-hidden="true" />
      <span>{label}</span><small>{formatBytes(file.sizeBytes)}</small>
      <progress className="viewer-progress" aria-label="Avanzamento caricamento" max={100} {...(progress ? { value: progress.percent } : {})} />
      {progress && <small className="viewer-progress-detail">{formatProgressDetail(progress)}</small>}
    </div>
  </div>;
}

function ViewerFailure({ file, preview, error, onDropboxAuthRequired, onTerminalFailure, retry, retryLabel }: AssetProps & {
  error: unknown; retry?: () => void; retryLabel?: string;
}) {
  const [dismissed, setDismissed] = useState(false);
  const message = userMessage(error);
  const auth = (error as Partial<IpcError> | null)?.code === 'DROPBOX_AUTH_REQUIRED';
  const reported = useRef(false);
  useEffect(() => {
    if (reported.current) return;
    reported.current = true;
    if (auth) onDropboxAuthRequired?.();
    onTerminalFailure?.(file, message);
  }, [auth, file, message, onDropboxAuthRequired, onTerminalFailure]);
  return <>
    <ThumbnailPreview thumb={preview} />
    {!onTerminalFailure && !dismissed && <p className="notice" role="alert">{message}
      <button type="button" onClick={() => setDismissed(true)}>Chiudi avviso</button>
    </p>}
    {(dismissed || onTerminalFailure) && retry && <button type="button" onClick={retry}>{retryLabel ?? 'Riprova'}</button>}
  </>;
}

function MeshViewer({ file, preview, onDropboxAuthRequired, onTerminalFailure }: AssetProps) {
  const [consent, setConsent] = useState<MeshConfirmation>();
  const [cancelled, setCancelled] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [result, setResult] = useState<{ mesh: ViewerMeshData } | { error: unknown }>();
  const remote = isDropboxRemote(file);
  useEffect(() => {
    if (cancelled) return;
    const controller = new AbortController();
    loadViewerMesh(file, consent, controller.signal)
      .then(mesh => { if (!controller.signal.aborted) setResult({ mesh }); })
      .catch(error => { if (!controller.signal.aborted) setResult({ error }); });
    return () => controller.abort();
    // The parent keys this component by content identity, not by detail response object.
  }, [consent, cancelled, attempt]);

  const abort = () => { setResult(undefined); setConsent(undefined); setCancelled(true); };
  if (cancelled) return <><ThumbnailPreview thumb={preview} />
    <button type="button" onClick={() => setCancelled(false)}>Riprova vista 3D</button></>;
  if (!result) return <><ViewerLoading file={file} preview={preview} label="Caricamento geometria…" />
    <button type="button" onClick={abort}>{remote ? 'Annulla download' : 'Annulla caricamento'}</button></>;
  if ('error' in result) {
    const problem = result.error as MeshConfirmation | null;
    if (problem?.code === 'CONFIRMATION_REQUIRED') {
      const { sizeBytes, triangleCount } = confirmationDetails(problem, file.sizeBytes);
      return <section className="notice remote-fetch-confirmation" role="alert">
        <ThumbnailPreview thumb={preview} />
        <p>{`File pesante (${formatBytes(sizeBytes)}${triangleCount === undefined ? '' : ` · ${formatNumber(triangleCount)} triangoli`}).`}</p>
        <div className="remote-fetch-actions">
          <button type="button" onClick={() => {
            setResult(undefined);
            setConsent(problem);
          }}>Carica comunque</button>
          <button type="button" onClick={abort}>Annulla</button>
        </div>
      </section>;
    }
    if (problem?.code === 'UNSUPPORTED_VIEWER_FORMAT' && file.ext === '3mf') {
      return <ImageViewer file={file} preview={preview} caption={SLICED_CAPTION} onDropboxAuthRequired={onDropboxAuthRequired} onTerminalFailure={onTerminalFailure} />;
    }
    return <ViewerFailure file={file} preview={preview} error={result.error}
      onDropboxAuthRequired={onDropboxAuthRequired} onTerminalFailure={onTerminalFailure} retryLabel="Riprova vista 3D"
      retry={() => { setResult(undefined); setConsent(undefined); setAttempt(n => n + 1); }} />;
  }
  return <>
    {!file.geometry && <Metrics value={result.mesh} />}
    <ViewportBoundary fallback={<ViewerFailure file={file} preview={preview} onTerminalFailure={onTerminalFailure}
      error={{ message: 'Visualizzazione 3D non disponibile su questo dispositivo.' }} />}><Suspense fallback={<ViewerLoading file={file} preview={preview} label="Apertura vista 3D…" />}>
      <ThreeViewport mesh={result.mesh} defaultZUp={file.ext === 'stl' || file.ext === '3mf' || file.ext === 'ply'} />
    </Suspense></ViewportBoundary>
  </>;
}

function imageUrl(bytes: ArrayBuffer) {
  const data = new Uint8Array(bytes);
  // Rust validates the image as JPEG, WebP or PNG. A 3MF filename cannot tell us which.
  const type = data[0] === 0xff && data[1] === 0xd8 ? 'image/jpeg'
    : String.fromCharCode(...data.subarray(8, 12)) === 'WEBP' ? 'image/webp' : 'image/png';
  return URL.createObjectURL(new Blob([bytes], { type }));
}

function ImageViewer({ file, preview, caption, onDropboxAuthRequired, onTerminalFailure }: AssetProps & { caption?: string }) {
  const remote = isDropboxRemote(file);
  const [confirmed, setConfirmed] = useState(false);
  const [cancelled, setCancelled] = useState(false);
  const [sizeBytes, setSizeBytes] = useState(file.sizeBytes);
  const [imageState, setImageState] = useState<'loading' | 'ready' | 'failed'>('loading');
  const [attempt, setAttempt] = useState(0);
  const [result, setResult] = useState<{ src: string } | { error: unknown }>();
  useEffect(() => {
    if (cancelled || (remote && !confirmed)) return;
    let current = true;
    let fetching = false;
    let src: string | undefined;
    const load = async () => {
      const pendingCancel = waitForViewerCancel(file.id);
      if (pendingCancel) await pendingCancel;
      if (!current) return;
      fetching = true;
      try {
        const bytes = await load_image_for_viewer(file.id, remote, sizeBytes);
        if (current) {
          src = imageUrl(bytes);
          setResult({ src });
        }
      } catch (error) {
        if (!current) return;
        const problem = error as Partial<IpcError> | null;
        if (remote && problem?.code === 'CONFIRMATION_REQUIRED') {
          const details = confirmationDetails(problem, sizeBytes);
          if (details.reason === 'remote_fetch' && details.sizeBytes !== sizeBytes) {
            setSizeBytes(details.sizeBytes); setConfirmed(false); return;
          }
        }
        setResult({ error });
      }
      finally { fetching = false; if (current) clearViewerProgress(file.id); }
    };
    void load();
    return () => {
      current = false;
      if (fetching) cancelViewerTransfer(file.id);
      if (src) URL.revokeObjectURL(src);
    };
  }, [file.id, file.ext, remote, confirmed, cancelled, sizeBytes, attempt]);
  const reset = () => {
    clearViewerProgress(file.id);
    setConfirmed(false);
    setResult(undefined);
    setImageState('loading');
    setAttempt(n => n + 1);
  };
  if (cancelled) return <><ThumbnailPreview thumb={preview} />
    {caption && <p className="muted">{caption}</p>}
    <button type="button" onClick={() => setCancelled(false)}>Riprova alta risoluzione</button>
  </>;
  if (remote && !confirmed) return <><ThumbnailPreview thumb={preview} />
    {caption && <p className="muted">{caption}</p>}
    <div className="remote-fetch-actions"><button type="button" onClick={() => setConfirmed(true)}>Carica alta risoluzione ({formatMegabytes(sizeBytes)})</button></div></>;
  const retryImage = {
    retry: () => { reset(); setConfirmed(remote); },
    retryLabel: remote ? `Carica alta risoluzione (${formatMegabytes(sizeBytes)})` : 'Riprova alta risoluzione',
  };
  if (result && 'error' in result) {
    const problem = result.error as Partial<IpcError> | null;
    if (caption && problem?.code === 'UNSUPPORTED_VIEWER_FORMAT') {
      return <><ThumbnailPreview thumb={preview} /><p className="muted">{caption}</p></>;
    }
    if (problem?.code === 'CONFIRMATION_REQUIRED') return <ThumbnailPreview thumb={preview} />;
    return <ViewerFailure file={file} preview={preview} error={result.error} onDropboxAuthRequired={onDropboxAuthRequired}
      onTerminalFailure={onTerminalFailure} {...retryImage} />;
  }
  if (imageState === 'failed') return <ViewerFailure file={file} preview={preview} onTerminalFailure={onTerminalFailure}
    error={{ message: 'Anteprima non disponibile.' }} {...retryImage} />;
  return <>
    {imageState === 'loading' && <ViewerLoading file={file} preview={preview} label="Caricamento immagine…" />}
    {!result && <button type="button" onClick={() => {
      reset();
      if (!remote) setCancelled(true);
    }}>{remote ? 'Annulla download' : 'Annulla caricamento'}</button>}
    {result && <img className="viewer-image" hidden={imageState !== 'ready'} src={result.src} alt={file.filename}
      onLoad={() => setImageState('ready')} onError={() => setImageState('failed')} />}
    {imageState === 'ready' && caption && <p className="muted">{caption}</p>}
  </>;
}

export function ViewerAsset({ file, preview, onDropboxAuthRequired, onTerminalFailure }: AssetProps) {
  const thumb = isDropboxRemote(file) ? file.thumbnail ?? preview : preview ?? file.thumbnail;
  if (isOnlineOnly(file)) return <><ThumbnailPreview thumb={thumb} /><p className="notice">{cloudFileNotice(file.storageState)}</p></>;
  const props = { file, preview: thumb, onDropboxAuthRequired, onTerminalFailure };
  if (isImage(file)) return <ImageViewer key={viewerFileKey(file)} {...props} />;
  if (isEmbeddedPreview(file)) {
    return <ImageViewer key={viewerFileKey(file)} {...props} caption={file.ext === 'lys' ? LYCHEE_CAPTION : SLICED_CAPTION} />;
  }
  if (isMesh(file)) return <MeshViewer key={viewerFileKey(file)} {...props} />;
  return <><ThumbnailPreview thumb={thumb} /><p className="muted">Nessuna anteprima disponibile per questo formato.</p></>;
}