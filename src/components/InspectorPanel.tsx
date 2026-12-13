import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import type { FileCardDto, ModelCardDto, ModelDetailDto } from '../types/catalog';
import { CloudBadge, cloudFileNotice, containers, formatBytes, formatNumber, Icon, storage } from './CatalogLabels';
import { ModelTags, type TagControls } from './ModelTags';
import { ThumbnailPreview } from './ThumbnailPreview';
import { isDropboxRemote, isEmbeddedPreview, isImage, isMesh, isOnlineOnly, Metrics, ViewerAsset } from './ViewerAsset';

function Files({ files, selected, onSelect }: { files: FileCardDto[]; selected?: number; onSelect: (id: number) => void }) {
  const list = useRef<HTMLDivElement>(null);
  const rows = useVirtualizer({ count: files.length, getScrollElement: () => list.current, estimateSize: () => 64, overscan: 2 });
  return <div className="inspector-files" ref={list} tabIndex={0} role="region" aria-label="Elenco dei file contenuti">
    <ol className="virtual-space" style={{ height: rows.getTotalSize() }}>{rows.getVirtualItems().map(row => {
      const file = files[row.index];
      const label = <><span className="break-path">{file.relPath}</span><small>{file.ext.toUpperCase()} · {formatBytes(file.sizeBytes)} · {storage[file.storageState]}</small></>;
      return <li key={file.id} ref={rows.measureElement} data-index={row.index} aria-posinset={row.index + 1} aria-setsize={files.length} style={{ transform: `translateY(${row.start}px)` }}>
        <button className="inspector-piece" type="button" aria-pressed={selected === file.id} onClick={() => onSelect(file.id)}>{label}</button>
      </li>;
    })}</ol>
  </div>;
}

interface InspectorProps extends TagControls {
  item?: FileCardDto | ModelCardDto;
  detail?: ModelDetailDto | null;
  file?: FileCardDto;
  error?: string;
  onRetry: () => void;
  onSelectFile: (id: number) => void;
  onClose: () => void;
  quickLook: boolean;
  onQuickLook: () => void;
  onDropboxAuthRequired?: () => void;
  onViewerFailure?: (file: FileCardDto, message: string) => void;
}

export function InspectorPanel({ item, detail, file, error, onRetry, onSelectFile, onClose, quickLook, onQuickLook, onDropboxAuthRequired, onViewerFailure, ...tagControls }: InspectorProps) {
  const heading = useRef<HTMLHeadingElement>(null);
  const stage = useRef<HTMLDivElement>(null);
  const [show3d, setShow3d] = useState(false);
  useEffect(() => { if (item) heading.current?.focus({ preventScroll: true }); }, [item]);
  useEffect(() => { if (quickLook) setShow3d(false); }, [quickLook]);
  const model = item && 'containerKind' in item ? item : undefined;
  const standalone = item && 'modelId' in item && item.modelId === null;
  const hero = detail?.heroThumbnail ?? model?.heroThumbnail;
  const remoteImage = !!file && isDropboxRemote(file) && (isImage(file) || isEmbeddedPreview(file));
  const thumb = standalone || remoteImage ? file?.thumbnail ?? hero : hero ?? file?.thumbnail;
  const name = detail?.displayTitle ?? model?.displayTitle ?? file?.filename;
  const placeholder = !!detail?.hasCloudPlaceholder || file?.storageState === 'cloud_placeholder';
  const active3d = show3d && !quickLook && file && isMesh(file) && !isOnlineOnly(file);
  const activeImage = !quickLook && file && (remoteImage || (standalone && !thumb && isImage(file) && !isOnlineOnly(file)));
  const reportableFailure = onViewerFailure
    ? (failed: FileCardDto, message: string) => { setShow3d(false); onViewerFailure(failed, message); } : undefined;
  useLayoutEffect(() => {
    const node = stage.current, pane = node?.parentElement;
    if (!active3d || !node || !pane) return;
    node.focus({ preventScroll: true });
    const viewport = node.getBoundingClientRect(), bounds = pane.getBoundingClientRect();
    if (viewport.bottom > bounds.bottom || viewport.top < bounds.top) pane.scrollTop += viewport.top - bounds.top;
  }, [active3d]);
  return <aside id="inspector" className="inspector" data-selected={!!item} aria-labelledby="inspector-title" onKeyDown={e => {
    if (e.key === 'Escape' && item && !quickLook) onClose();
  }}>
    <div className="panel-head"><h2 id="inspector-title" ref={heading} tabIndex={-1}>Inspector</h2>
      {item && <button type="button" className="icon-button" aria-label="Chiudi Inspector" onClick={onClose}><Icon name="close" /></button>}</div>
    {!item && <div className="inspector-empty"><Icon name="info" /><h3>Nessuna selezione</h3><p>Seleziona un modello per leggerne i dettagli e l’elenco dei file.</p></div>}
    {item && <>
      <div className="detail-summary">
        <span className="format-badge">{(detail?.primaryExt ?? model?.primaryExt ?? file?.ext)?.toUpperCase() || 'PACK'}</span>
        <h3>{name}</h3>
        {error && <div className="notice" role="alert">{error} <button type="button" onClick={onRetry}>Riprova</button></div>}
        {!detail && !standalone && !error && <p role="status" className="muted">Caricamento dettagli…</p>}
        {!active3d && !activeImage && <ThumbnailPreview thumb={thumb} />}
        {(placeholder || file?.storageState === 'dropbox_remote') && <CloudBadge placeholder={placeholder} />}
        {file && isOnlineOnly(file) && <p className="notice">{cloudFileNotice(file.storageState)}</p>}
        {file && <Metrics value={file.geometry} />}
        {file?.lytReferences?.length ? <section><h4>Riferimenti Lychee</h4><ul>{file.lytReferences.map((path, i) => <li key={i}>{path}</li>)}</ul></section> : null}
        <div className="inspector-switch" role="group" aria-label="Vista Inspector">
          {file && isMesh(file) && !isOnlineOnly(file) && <>
            <button type="button" aria-pressed={!active3d} onClick={() => setShow3d(false)}>Anteprima 2D</button>
            <button type="button" aria-pressed={!!active3d} onClick={() => setShow3d(true)}>Carica vista 3D</button>
          </>}
          <button type="button" aria-haspopup="dialog" aria-keyshortcuts="Space" onClick={onQuickLook}>Apri QuickLook</button>
        </div>
        {file && (active3d || activeImage) &&
          <div ref={stage} tabIndex={-1} role="region" aria-label="Anteprima del file"><ViewerAsset file={file} preview={thumb} onDropboxAuthRequired={onDropboxAuthRequired} onTerminalFailure={reportableFailure} /></div>}
        {detail && !standalone && <ModelTags detail={detail} {...tagControls} />}
        {(detail || file) && <dl>
          <div><dt>Nome originale</dt><dd>{detail?.rawName ?? file?.filename}</dd></div>
          <div><dt>Percorso canonico</dt><dd>{detail?.canonicalUri ?? file?.uri}</dd></div>
          {detail && <div><dt>Contenitore</dt><dd>{containers[detail.containerKind]}</dd></div>}
          <div><dt>Dimensione</dt><dd>{formatBytes(detail?.totalBytes ?? file?.sizeBytes ?? 0)}</dd></div>
        </dl>}
      </div>
      {detail && <><h3 className="file-heading">File nel modello <span className="number">{formatNumber(detail.fileCount)}</span></h3>
        {detail.files.length ? <Files files={detail.files} selected={file?.id} onSelect={onSelectFile} /> : <p className="panel-inset muted">Nessun file indicizzato.</p>}</>}
    </>}
  </aside>;
}
