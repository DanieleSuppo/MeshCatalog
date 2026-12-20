import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import { search_catalog } from '../api/tauriClient';
import { useCatalogRead } from '../api/useCatalogRead';
import type { FileCardDto, FolderCardDto, ModelCardDto, SearchQuery, SearchResultPage } from '../types/catalog';
import { formatNumber, Icon } from './CatalogLabels';
import { FolderCard } from './FolderCard';
import { ModelOrFileCard } from './ModelOrFileCard';

interface GridProps {
  query: SearchQuery;
  firstPage: SearchResultPage;
  revision: number;
  onOpen: (folder: FolderCardDto) => void;
  onInspect: (modelId: number | null, itemId: number, item: FileCardDto | ModelCardDto) => void;
  selectedItemId: number | null;
  orphanId?: number;
  onOrphanRead?: (file: FileCardDto) => void;
  // Affinity reuses this virtualized grid with its own total, heading, and page loader (same viewMode).
  loadPage?: (offset: number) => Promise<SearchResultPage['items']>;
  headingText?: string;
  totalOverride?: number;
  viewportLabel?: string;
  sectionKey?: string;
}

// Only unfiltered root browsing uses recursive totals without displaying items.
export function CatalogGrid({ query, firstPage, revision, onOpen, onInspect, selectedItemId, orphanId, onOrphanRead, loadPage, headingText, totalOverride, viewportLabel, sectionKey }: GridProps) {
  const viewport = useRef<HTMLDivElement>(null);
  const [columns, setColumns] = useState(1);
  useEffect(() => {
    const node = viewport.current!;
    const resize = () => setColumns(Math.max(1, Math.floor((node.clientWidth + 10) / 260)));
    resize();
    const observer = new ResizeObserver(resize);
    observer.observe(node);
    return () => observer.disconnect();
  }, []);

  const isFiltered = !!query.text || Object.values(query.facets).some(values => values.length > 0);
  const folders = headingText || isFiltered ? [] : firstPage.subfolders;
  const count = totalOverride ?? (!isFiltered && query.folderId === null ? 0 : query.viewMode === 'models' ? firstPage.totalModels : firstPage.totalFiles);
  const folderRows = Math.ceil(folders.length / columns);
  const itemHeader = folderRows ? folderRows + 1 : 0;
  const firstItemRow = itemHeader + 1;
  const rowCount = itemHeader + (count ? 1 + Math.ceil(count / columns) : headingText ? 1 : 0);
  const itemRowHeight = query.viewMode === 'models' ? 340 : 300;
  const rowHeight = (i: number) => i === 0 || i === itemHeader ? 42 : i < itemHeader ? 324 : itemRowHeight;
  const rows = useVirtualizer({ count: rowCount, getScrollElement: () => viewport.current, estimateSize: rowHeight, overscan: 2 });
  // Reset scroll only when the navigation or search criteria change.
  // Refresh (revision/firstPage) and pagination (offset pages) must keep the position.
  const criteriaKey = JSON.stringify([query.text, query.viewMode, query.sourceFilter, query.sourceId, query.folderId, query.facets, sectionKey ?? '']);
  useEffect(() => {
    viewport.current?.scrollTo?.({ top: 0 });
    // scrollTo may be unavailable in test DOM; scrollTop assignment is the observable contract.
    if (viewport.current) viewport.current.scrollTop = 0;
    rows.scrollToIndex(0, { align: 'start' });
  }, [criteriaKey, rows]);
  // Some row indices change kind (heading / folder / item) when the width or inventory changes.
  useEffect(() => rows.measure(), [rows, columns, itemHeader, itemRowHeight]);
  const visible = rows.getVirtualItems();
  const first = Math.max(0, (visible[0]?.index ?? 0) - firstItemRow) * columns;
  const last = Math.min(count - 1, ((visible.at(-1)?.index ?? 0) - firstItemRow + 1) * columns - 1);
  const startPage = Math.max(1, Math.floor(first / query.limit));
  const endPage = Math.floor(last / query.limit);
  type Items = SearchResultPage['items'];
  // A committed batch invalidates cached pages, not the scroll position.
  const cache = useMemo(() => new Map<number, { request: Promise<Items>; items?: Items }>(), [query, revision, loadPage]);
  const loadWindow = useCallback(async () => {
    // Keep only intersecting pages. Reuse the shared edge (including an in-flight read) when scrolling.
    for (const p of cache.keys()) if (p < startPage || p > endPage) cache.delete(p);
    await Promise.all(Array.from({ length: Math.max(0, endPage - startPage + 1) }, async (_, i) => {
      const p = startPage + i;
      let entry = cache.get(p);
      if (!entry) {
        entry = { request: loadPage ? loadPage(p * query.limit) : search_catalog({ ...query, offset: p * query.limit }).then(result => result.items) };
        cache.set(p, entry);
      }
      try { entry.items = await entry.request; }
      catch (error) { if (cache.get(p) === entry) cache.delete(p); throw error; }
    }));
  }, [query, startPage, endPage, cache, loadPage]);
  const window = useCatalogRead(loadWindow, 0);
  const pageAt = (i: number) => i < query.limit ? firstPage.items[i] : cache.get(Math.floor(i / query.limit))?.items?.[i % query.limit];
  // Reuse the first page and the loaded window (including affinity). A missing
  // slot is not evidence that the file or its thumbnail was removed.
  let orphan: FileCardDto | undefined;
  if (orphanId !== undefined) {
    const matches = (item: Items[number]): item is FileCardDto => 'modelId' in item && item.id === orphanId;
    orphan = firstPage.items.find(matches);
    for (const { items } of cache.values()) {
      if (orphan) break;
      orphan = items?.find(matches);
    }
  }
  useEffect(() => { if (orphan) onOrphanRead?.(orphan); }, [orphan, onOrphanRead]);

  return <>
    {window.error && <div role="alert" className="notice">{window.error} <button onClick={window.retry}>Riprova</button></div>}
    <div className="grid-viewport" ref={viewport} tabIndex={0} role="region" aria-label={viewportLabel ?? 'Risultati del catalogo'}>
      <div className="virtual-space" style={{ height: rows.getTotalSize() }}>
        {visible.map(({ index, start, key, size }) => {
          const folderHeader = folders.length > 0 && index === 0;
          const heading = folderHeader || index === itemHeader;
          const isFolder = index < itemHeader;
          const from = (index - (isFolder ? 1 : firstItemRow)) * columns;
          return <div key={key} className={`virtual-row${heading ? ' section-row' : ''}`} style={{ height: size, transform: `translateY(${start}px)`, gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))` }}>
            {heading ? <h2>{folderHeader ? (query.folderId === null ? 'Cartelle sorgente' : 'Sottocartelle') : headingText ?? (isFiltered ? 'Risultati della ricerca' : query.viewMode === 'models' ? 'Modelli / Pack' : 'Singoli file')} <span className="number">{formatNumber(folderHeader ? folders.length : count)}</span></h2>
              : isFolder ? folders.slice(from, from + columns).map(folder => <FolderCard key={folder.id} folder={folder} onOpen={onOpen} />)
              : Array.from({ length: Math.min(columns, count - from) }, (_, j) => {
                const item = pageAt(from + j);
                return item ? <ModelOrFileCard key={item.id} item={item} selected={selectedItemId === item.id} onInspect={id => onInspect(id, item.id, item)} />
                  : <div key={`pending-${j}`} className="catalog-card pending" aria-label="Caricamento elemento" />;
              })}
          </div>;
        })}
      </div>
    </div>
  </>;
}

export function EmptyCatalog({ title, children }: { title: string; children: React.ReactNode }) {
  return <section className="empty-catalog"><Icon name="folder" /><h2>{title}</h2>{children}</section>;
}
