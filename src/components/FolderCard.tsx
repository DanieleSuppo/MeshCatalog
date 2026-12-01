import { useId, useState, type KeyboardEvent, type PointerEvent } from 'react';
import type { FolderCardDto } from '../types/catalog';
import { CloudBadge, formatNumber, Icon, modelCountLabel } from './CatalogLabels';
import { ThumbnailPreview } from './ThumbnailPreview';

const origins = { local: 'SSD', cloud: 'Cloud', mixed: 'Misto' };

export function FolderCard({ folder, onOpen }: { folder: FolderCardDto; onOpen: (folder: FolderCardDto) => void }) {
  const id = useId();
  const [cursor, setCursor] = useState<{ index: number; keyboard: boolean } | null>(null);
  const count = Math.min(folder.scrubItems.length, 12);
  const item = cursor && folder.scrubItems[cursor.index];
  const hero = folder.heroThumbnail;

  function scrub(event: PointerEvent<HTMLSpanElement>) {
    if (event.pointerType === 'touch' || !count) return;
    const { left, width } = event.currentTarget.getBoundingClientRect();
    if (!width) return;
    const index = Math.max(0, Math.min(count - 1, Math.floor((event.clientX - left) / width * count)));
    if (cursor?.index !== index || cursor.keyboard) setCursor({ index, keyboard: false });
  }

  function previewKey(event: KeyboardEvent<HTMLButtonElement>) {
    if (!count || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    if (event.key === 'Escape' && item) {
      event.preventDefault();
      setCursor(null);
    } else if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
      event.preventDefault();
      const step = event.key === 'ArrowLeft' ? -1 : 1;
      const from = item && cursor ? cursor.index : step === 1 ? -1 : 0;
      setCursor({ index: (from + step + count) % count, keyboard: true });
    }
  }

  return <button type="button" className="catalog-card folder-card" onClick={() => onOpen(folder)}
    aria-label={`Apri cartella ${folder.name}`} aria-describedby={`${id}-summary${hero ? '' : ` ${id}-samples`}${count ? ` ${id}-keys` : ''}`}
    aria-keyshortcuts={count ? 'ArrowLeft ArrowRight Escape' : undefined} onKeyDown={previewKey} onBlur={() => setCursor(null)}>
    <span className="card-line"><Icon name="folder" /><strong className="truncate" title={folder.name}>{folder.name}</strong><Icon name="arrow" /></span>
    <span className="folder-bento" onPointerMove={count ? scrub : undefined}
      onPointerLeave={event => { if (event.pointerType !== 'touch') setCursor(null); }}>
      {hero ? <>
        <span className="folder-hero"><ThumbnailPreview thumb={hero} /></span>
        {folder.mosaicThumbnails.length > 0 && <span className="folder-mosaic">
          {folder.mosaicThumbnails.slice(0, 3).map(thumb => <span key={thumb.id}><ThumbnailPreview thumb={thumb} /></span>)}
        </span>}
      </> : <span id={`${id}-samples`} className="sample-titles">
        {folder.sampleTitles.length ? folder.sampleTitles.slice(0, 4).map((title, i) => <span key={i} className="truncate" title={title}>{title}</span>) : 'Nessuna anteprima in cache'}
      </span>}
      {count > 0 && <span id={`${id}-keys`} className="folder-key-hint" hidden={!!item}>Usa le frecce per le anteprime</span>}
      {item && cursor && <span className="folder-scrub-preview">
        <ThumbnailPreview thumb={item.thumbnail} />
        <span className="folder-scrub-title truncate" title={item.displayTitle}>{item.displayTitle}</span>
        <progress aria-hidden="true" className="folder-scrub-meter" max={count} value={cursor.index + 1} />
      </span>}
    </span>
    {count > 0 && <span className="folder-announcement" aria-live="polite" aria-atomic="true">{cursor?.keyboard && item?.displayTitle}</span>}
    <span className="folder-summary" id={`${id}-summary`}>
      <span className="card-counts">{modelCountLabel(folder.recursiveModelCount)} · {formatNumber(folder.recursiveFileCount)} file</span>
      <span className="folder-badges">
        <span className="folder-badge" data-origin={folder.originKind}>{origins[folder.originKind]}</span>
        {folder.resinModelCount > 0 && <span className="folder-badge" data-tech="resin">Resina {formatNumber(folder.resinModelCount)}</span>}
        {folder.fdmModelCount > 0 && <span className="folder-badge" data-tech="fdm">FDM {formatNumber(folder.fdmModelCount)}</span>}
      </span>
      <span className="card-foot"><span>{formatNumber(folder.nestedFolderCount)} {folder.nestedFolderCount === 1 ? 'sottocartella' : 'sottocartelle'}</span>{(folder.hasCloudPlaceholder || folder.originKind !== 'local') && <CloudBadge placeholder={folder.hasCloudPlaceholder} />}</span>
    </span>
  </button>;
}
