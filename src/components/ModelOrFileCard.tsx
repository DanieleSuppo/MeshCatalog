import type { FileCardDto, ModelCardDto } from '../types/catalog';
import { CloudBadge, containers, formatBytes, formatNumber, storage } from './CatalogLabels';
import { ThumbnailPreview } from './ThumbnailPreview';

function SemanticChips({ tags }: Pick<ModelCardDto, 'tags'>) {
  const chips = (['print_tech', 'support_state', 'scale'] as const).flatMap(facet => tags
    .filter(tag => tag.facet === facet && !(facet === 'print_tech' && tag.slug === 'unknown'))
    .sort((a, b) => b.confidence - a.confidence || a.slug.localeCompare(b.slug)).slice(0, 1));
  return chips.length ? <span className="semantic-chips">{chips.map(tag =>
    <span key={tag.facet} className="semantic-chip" data-facet={tag.facet}>{tag.labelIt}</span>)}</span> : null;
}

export function ModelOrFileCard({ item, selected, onInspect }: {
  item: FileCardDto | ModelCardDto; selected: boolean; onInspect: (id: number | null) => void;
}) {
  const model = 'containerKind' in item;
  const id = model ? item.id : item.modelId;
  const title = model ? item.displayTitle : item.filename;
  const path = model ? item.relativePath : item.relPath;
  const ext = model ? item.primaryExt : item.ext;
  const placeholder = model ? item.hasCloudPlaceholder : item.storageState === 'cloud_placeholder';
  const cloud = placeholder || (model ? item.sourceKind === 'dropbox' : item.storageState === 'dropbox_remote');
  const thumbnail = model ? item.heroThumbnail : item.thumbnail;
  const content = <>
    {thumbnail && <span className="item-preview"><ThumbnailPreview thumb={thumbnail} context={`${model ? 'model' : 'file'}:${item.id}`} scrub /></span>}
    <span className="card-line"><span className="format-badge">{ext?.toUpperCase() || 'PACK'}</span><span className="kind-label">{model ? containers[item.containerKind] : placeholder ? 'File' : storage[item.storageState]}</span></span>
    <strong className="card-title clamp-2" title={title}>{title}</strong>
    <span className="card-path clamp-2" title={path}>{path || 'Radice sorgente'}</span>
    {model && <SemanticChips tags={item.tags} />}
    <span className="card-foot"><span>{model ? `${formatNumber(item.fileCount)} file · ` : ''}{formatBytes(model ? item.totalBytes : item.sizeBytes)}</span>{cloud ? <CloudBadge placeholder={placeholder} /> : <span className="origin-badge" data-origin="local">Locale</span>}</span>
  </>;
  return id === null ? <article className="catalog-card item-card" role="button" tabIndex={0} aria-label={title}
    aria-controls="inspector" aria-pressed={selected} onClick={() => onInspect(null)}
    onKeyDown={event => { if (event.key === 'Enter' || (event.key === ' ' && !selected)) { event.preventDefault(); onInspect(null); } }}>{content}</article>
    : <button type="button" className="catalog-card item-card" aria-controls="inspector" aria-pressed={selected} onClick={() => onInspect(id)}>{content}</button>;
}
