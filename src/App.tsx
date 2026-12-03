import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import * as ipc from './api/tauriClient';
import { invalidateViewerMeshes } from './api/viewerMeshCache';
import { useCatalogRead, userMessage } from './api/useCatalogRead';
import { CatalogGrid, EmptyCatalog } from './components/CatalogGrid';
import { formatNumber, Icon, modelCountLabel } from './components/CatalogLabels';
import { SourceSidebar } from './components/SourceSidebar';
import { DropboxFolderPickerModal } from './components/DropboxFolderPickerModal';
import { InspectorPanel } from './components/InspectorPanel';
import { QuickLookModal } from './components/QuickLookModal';
import { isEmbeddedPreview, isImage, isMesh, isOnlineOnly } from './components/ViewerAsset';
import { TopCommandBar } from './components/TopCommandBar';
import type { FacetKey, FileCardDto, FolderTreeNode, IndexerProgressEvent, ModelCardDto, ScanStatusDto, SearchQuery, SourceFilter, ViewMode } from './types/catalog';

function pathTo(nodes: FolderTreeNode[], id: number | null): FolderTreeNode[] {
  if (id === null) return [];
  for (const node of nodes) {
    if (node.id === id) return [node];
    const trail = pathTo(node.children, id);
    if (trail.length) return [node, ...trail];
  }
  return [];
}

function useIndexer(refresh: (changedModels?: ReadonlySet<number>) => void) {
  const [status, setStatus] = useState<ScanStatusDto | null>(null);
  const [scanError, setScanError] = useState<string | null>(null);
  const generation = useRef(0);
  const syncStatus = useCallback(async () => {
    const request = ++generation.current;
    try { const next = await ipc.get_scan_status(); if (generation.current === request) setStatus(next); }
    catch (e) { if (generation.current === request) setScanError(userMessage(e)); }
  }, []);
  useEffect(() => {
    let alive = true;
    let batchTimer: number | undefined, progressTimer: number | undefined;
    let latest: IndexerProgressEvent | undefined;
    let changedModels = new Set<number>();
    const disposers: (() => void)[] = [];
    const flushProgress = () => {
      progressTimer = undefined;
      if (!alive || !latest) return;
      const p = latest;
      setStatus(prev => ({ isRunning: true, isPaused: p.isPaused ?? prev?.isPaused ?? false, activeSourceId: p.sourceId, pass: p.pass,
        phaseLabel: p.phaseLabel, processed: p.processed, total: p.total, currentItem: p.currentItem, recentErrors: prev?.recentErrors ?? [] }));
    };
    const subscriptions = [
      ipc.listenIndexer('indexer://progress', p => {
        if (!alive) return;
        ++generation.current; latest = p;
        if (progressTimer === undefined) progressTimer = window.setTimeout(flushProgress, 80);
      }),
      ipc.listenIndexer('indexer://batch_updated', batch => {
        if (!alive) return;
        invalidateViewerMeshes(batch.sourceId, new Set(batch.updatedModelIds));
        for (const id of batch.updatedModelIds) changedModels.add(id);
        if (batchTimer === undefined) batchTimer = window.setTimeout(() => {
          batchTimer = undefined; refresh(changedModels); changedModels = new Set();
        }, 300);
      }),
      ipc.listenIndexer('indexer://error', p => {
        if (!alive) return;
        setScanError(`${p.recoverable ? 'Avviso' : 'Errore'}: ${p.message}${p.path ? ` · ${p.path}` : ''}`);
      }),
      ipc.listenIndexer('indexer://completed', () => {
        if (!alive) return;
        window.clearTimeout(batchTimer); window.clearTimeout(progressTimer);
        batchTimer = progressTimer = undefined;
        changedModels = new Set(); refresh(); void syncStatus();
      }),
    ];
    void Promise.all(subscriptions.map(sub => sub.then(dispose => { if (alive) disposers.push(dispose); else dispose(); })))
      .then(() => { if (alive) { void syncStatus(); refresh(); } })
      .catch(e => { if (alive) setScanError(userMessage(e)); });
    return () => { alive = false; ++generation.current; window.clearTimeout(batchTimer); window.clearTimeout(progressTimer); disposers.forEach(fn => fn()); };
  }, [refresh, syncStatus]);
  const scan = async (sourceId?: number) => {
    setScanError(null);
    try { await ipc.start_index_scan(sourceId); await syncStatus(); refresh(); } catch (e) { setScanError(userMessage(e)); }
  };
  const control = async (action: () => Promise<void>) => {
    try { await action(); await syncStatus(); } catch (e) { setScanError(userMessage(e)); }
  };
  return { status, scanError, scan, cancel: () => control(ipc.cancel_index_scan),
    pause: () => control(ipc.pause_index_scan), resume: () => control(ipc.resume_index_scan) };
}

export function App() {
  const [revision, setRevision] = useState(0);
  const [accountRevision, setAccountRevision] = useState(0);
  const refreshDropboxStatus = useCallback(() => setAccountRevision(v => v + 1), []);
  const [selection, select] = useState<{ modelId: number | null; itemId: number; item: FileCardDto | ModelCardDto; revision: number } | null>(null);
  const [pieceId, selectPiece] = useState<number>();
  const [quickLook, setQuickLook] = useState(false);
  const modelId = selection?.modelId ?? null;
  const loadDetail = useCallback(() => modelId === null ? Promise.resolve(null) : ipc.get_model_detail(modelId), [modelId]);
  const detail = useCatalogRead(loadDetail, selection?.revision ?? 0);
  const selectedItem = selection?.item;
  const itemFile = selectedItem && 'modelId' in selectedItem ? selectedItem : undefined;
  const modelCard = selectedItem && 'containerKind' in selectedItem ? selectedItem : undefined;
  const { files, pieces, defaultPiece } = useMemo(() => {
    const files = detail.value?.files ?? [];
    const pieces = files.filter(piece => isMesh(piece) || isImage(piece) || isEmbeddedPreview(piece));
    const defaultPiece = pieces.find(piece => isMesh(piece) && !isOnlineOnly(piece))
      ?? pieces.find(piece => !isOnlineOnly(piece)) ?? pieces[0] ?? files[0];
    return { files, pieces, defaultPiece };
  }, [detail.value]);
  const requestedFile = pieceId ?? itemFile?.id;
  const matchedFile = useMemo(() => requestedFile === undefined ? undefined : files.find(piece => piece.id === requestedFile), [files, requestedFile]);
  const selectedFile = matchedFile ?? itemFile ?? defaultPiece;
  useEffect(() => {
    if (!selectedItem) return;
    const keyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && quickLook) { event.preventDefault(); setQuickLook(false); return; }
      if (event.key !== ' ' || event.repeat || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || event.defaultPrevented) return;
      const target = event.target;
      if (!(target instanceof window.Element)) return;
      const inScope = quickLook ? target.closest('dialog.quick-look') : target === document.body || target.closest('main.catalog-main, #inspector');
      if (!inScope) return;
      const control = target.closest('button,a[href],input,textarea,select,summary,[role="button"],[contenteditable]');
      // Space on the selected grid card is the one exception to native control activation.
      if (control && !control.matches('.grid-viewport .item-card[aria-pressed="true"]')) return;
      event.preventDefault();
      setQuickLook(open => !open);
    };
    window.addEventListener('keydown', keyDown);
    return () => window.removeEventListener('keydown', keyDown);
  }, [selectedItem, quickLook]);
  const refresh = useCallback((changedModels?: ReadonlySet<number>) => {
    setRevision(v => v + 1);
    if (!changedModels) refreshDropboxStatus();
    select(s => s && (!changedModels || (s.modelId !== null && changedModels.has(s.modelId))) ? { ...s, revision: s.revision + 1 } : s);
  }, [refreshDropboxStatus]);
  const overrideTag: typeof ipc.override_model_tag = async (id, facet, slug, action) => {
    await ipc.override_model_tag(id, facet, slug, action);
    refresh(new Set([id]));
  };
  const indexer = useIndexer(refresh);
  const [activeSourceFilter, setFilter] = useState<SourceFilter>('all');
  const [activeSourceId, setSource] = useState<number | null>(null);
  const [activeFolderId, setFolder] = useState<number | null>(null);
  const [viewMode, setView] = useState<ViewMode>('models');
  const [searchText, setSearchText] = useState('');
  const [text, setText] = useState('');
  const [activeFacets, setFacets] = useState<Partial<Record<FacetKey, string[]>>>({});
  const hasActiveFacets = Object.keys(activeFacets).length > 0;
  const isFiltered = !!text || hasActiveFacets;
  const toggleFacet = (facet: FacetKey, slug: string) => setFacets(current => {
    const values = current[facet] ?? [];
    const next = { ...current };
    if (!values.includes(slug)) next[facet] = [...values, slug];
    else if (values.length > 1) next[facet] = values.filter(value => value !== slug);
    else delete next[facet];
    return next;
  });
  const clearFacets = () => setFacets({});
  const [navOpen, setNavOpen] = useState(false);
  const [busy, setBusy] = useState<number | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const opener = useRef<HTMLElement | null>(null);
  const sources = useCatalogRead(ipc.list_sources, revision);
  const account = useCatalogRead(ipc.get_dropbox_account_status, accountRevision);
  const settings = useCatalogRead(ipc.get_indexer_settings, 0);
  const [cloudRamSaved, setCloudRamSaved] = useState<boolean>();
  const [cloudRamBusy, setCloudRamBusy] = useState(false);
  const [cloudRamError, setCloudRamError] = useState<string>();
  const toggleCloudRam = async (enabled: boolean) => {
    setCloudRamBusy(true); setCloudRamError(undefined);
    try { setCloudRamSaved((await ipc.set_cloud_ram_render_enabled(enabled)).renderCloudStlInRam); }
    catch (error) { setCloudRamError(userMessage(error)); }
    finally { setCloudRamBusy(false); }
  };
  const [dropboxPicker, setDropboxPicker] = useState(false);
  const [dropboxBusy, setDropboxBusy] = useState(false);
  const [dropboxError, setDropboxError] = useState<string>();
  const dropboxAuthRequired = useCallback(() => { setDropboxPicker(false); refreshDropboxStatus(); }, [refreshDropboxStatus]);
  const updateDropboxAccount = async (connect: boolean) => {
    setDropboxBusy(true); setDropboxError(undefined);
    try {
      if (connect) {
        await ipc.connect_dropbox_oauth();
        if (!account.value?.needsReauth) setDropboxPicker(true);
      } else {
        await ipc.disconnect_dropbox_account();
        setDropboxPicker(false);
      }
      refresh();
    } catch (error) { setDropboxError(userMessage(error)); }
    finally { setDropboxBusy(false); }
  };
  const taxonomy = useCatalogRead(ipc.list_taxonomy_tags, 0);
  const loadTree = useCallback(() => ipc.get_folder_tree(activeSourceFilter), [activeSourceFilter]);
  const tree = useCatalogRead(loadTree, revision);
  const trail = useMemo(() => pathTo(tree.value ?? [], activeFolderId), [tree.value, activeFolderId]);
  const source = sources.value?.find(s => s.id === activeSourceId);
  const scope = trail.at(-1)?.name ?? source?.name ?? ({ local: 'Sorgenti locali', dropbox: 'Sorgenti Dropbox', all: 'Tutte le sorgenti' }[activeSourceFilter]);

  const navigate = (sourceId: number | null, folderId: number | null) => {
    setSource(sourceId); setFolder(folderId); select(null); setQuickLook(false); setNavOpen(false); heading.current?.focus({ preventScroll: true });
  };
  const changeFilter = (filter: SourceFilter) => { setFilter(filter); navigate(null, null); };
  useEffect(() => {
    if (activeSourceId === null || !tree.value || !sources.value) return;
    if (!source) { setSource(null); setFolder(null); select(null); setQuickLook(false); return; }
    // Pass 2 may absorb a provisional folder. Stay inside the source instead of showing a dead scope.
    if (!trail.length) {
      const rootId = tree.value.find(n => n.sourceId === activeSourceId)?.id ?? null;
      if (rootId !== activeFolderId) { setFolder(rootId); select(null); setQuickLook(false); }
    }
  }, [activeSourceId, activeFolderId, tree.value, sources.value, source, trail]);
  useEffect(() => {
    const timer = window.setTimeout(() => setText(searchText.trim()), 45);
    return () => window.clearTimeout(timer);
  }, [searchText]);
  const query: SearchQuery = useMemo(() => ({ text, viewMode, sourceFilter: activeSourceFilter, sourceId: activeSourceId,
    folderId: activeFolderId, offset: 0, limit: 96, facets: activeFacets }), [text, viewMode, activeSourceFilter, activeSourceId, activeFolderId, activeFacets]);
  const load = useCallback(() => ipc.search_catalog(query), [query]);
  const catalog = useCatalogRead(load, revision);
  const page = catalog.value;
  const addFolder = async () => {
    setActionError(null);
    try {
      const picked = await ipc.pick_local_folder();
      if (picked !== null) { const id = await ipc.add_local_source(picked); refresh(); await indexer.scan(id); }
    } catch (e) { setActionError(userMessage(e)); setNavOpen(true); }
  };
  const removeSource = async (id: number) => {
    setBusy(id); setActionError(null);
    try {
      await ipc.remove_source(id);
      invalidateViewerMeshes(id);
      select(s => s?.item.sourceId === id ? null : s);
      refresh();
    } catch (e) { setActionError(userMessage(e)); } finally { setBusy(null); }
  };
  const inspect = (modelId: number | null, itemId: number, item: FileCardDto | ModelCardDto) => {
    opener.current = document.activeElement as HTMLElement;
    select({ modelId, itemId, item, revision: 0 }); selectPiece(undefined); setQuickLook(false);
  };
  const closeInspector = () => { select(null); setQuickLook(false); (opener.current?.isConnected ? opener.current : heading.current)?.focus(); };
  const firstRun = sources.value?.length === 0;
  const hasContent = page && (page.subfolders.length > 0 || page.items.length > 0);
  return <div className="studio-shell" data-nav-open={navOpen}>
    <TopCommandBar status={indexer.status} scanError={indexer.scanError} onScanAll={() => void indexer.scan()} onCancelScan={indexer.cancel}
      onPauseScan={indexer.pause} onResumeScan={indexer.resume}
      viewMode={viewMode} onView={mode => { setView(mode); select(null); setQuickLook(false); }} searchText={searchText} onSearch={value => { setSearchText(value); select(null); setQuickLook(false); }}
      queryTimeMs={page?.queryTimeMs} hasSources={!!sources.value?.length} navOpen={navOpen} onToggleNav={() => setNavOpen(open => !open)}
      cloudRamEnabled={cloudRamSaved ?? settings.value?.renderCloudStlInRam} cloudRamBusy={cloudRamBusy || !settings.value}
      cloudRamError={cloudRamError ?? settings.error} onToggleCloudRam={enabled => void toggleCloudRam(enabled)}
      onRetryCloudRam={settings.error ? settings.retry : undefined} />
    <SourceSidebar sources={sources.value ?? []} tree={tree.value ?? []} activeFolderId={activeFolderId} activeSourceId={activeSourceId} activePath={trail}
      filter={activeSourceFilter} onFilter={changeFilter} onNavigate={navigate} actionError={actionError || sources.error || tree.error || null}
      busySourceId={busy ?? (indexer.status?.activeSourceId ?? null)} onAddFolder={addFolder} onRemoveSource={removeSource} onScanSource={indexer.scan}
      taxonomyTags={taxonomy.value} facetCounts={page?.facetCounts} activeFacets={activeFacets} onToggleFacet={toggleFacet} onClearFacets={clearFacets}
      taxonomyError={taxonomy.error} onRetryTaxonomy={taxonomy.retry}
      dropboxStatus={account.value} dropboxBusy={dropboxBusy} dropboxError={dropboxError ?? account.error}
      onConnectDropbox={() => void updateDropboxAccount(true)} onDisconnectDropbox={() => void updateDropboxAccount(false)}
      onAddDropboxFolder={() => setDropboxPicker(true)}
      loading={!sources.value && !sources.error} onRetry={sources.error || tree.error ? () => refresh() : undefined} />
    <main className="catalog-main">
      <div className="catalog-heading">
        <nav className="breadcrumbs" aria-label="Percorso del catalogo"><button onClick={() => changeFilter(activeSourceFilter)}>Catalogo</button>{trail.slice(0, -1).map(n => <span key={n.id}><Icon name="arrow" /><button onClick={() => navigate(n.sourceId, n.id)}>{n.name}</button></span>)}</nav>
        <h1 ref={heading} tabIndex={-1}>{scope}</h1>
        <p role="status">{page ? `${modelCountLabel(page.totalModels)} · ${formatNumber(page.totalFiles)} file${hasActiveFacets ? ' con i filtri attivi' : text ? ' nella ricerca' : ''}` : catalog.error ? 'Conteggi non disponibili' : 'Lettura del catalogo…'}</p>
      </div>
      {catalog.error && <div className="notice" role="alert">{catalog.error} <button onClick={catalog.retry}>Riprova</button></div>}
      {hasContent ? <CatalogGrid query={query} firstPage={page} revision={revision} selectedItemId={selection?.itemId ?? null} onOpen={f => navigate(f.sourceId, f.id)} onInspect={inspect} />
        : page && !catalog.error ? <EmptyCatalog title={isFiltered ? 'Nessun risultato' : firstRun ? 'Il catalogo è vuoto' : 'Nessun elemento indicizzato'}>
          <p>{hasActiveFacets ? 'Prova a rimuovere un filtro per ampliare i risultati.' : text ? 'Prova un altro titolo, percorso o formato.' : firstRun ? 'Aggiungi la prima cartella dei modelli. I file originali restano sul disco, in sola lettura.' : 'Avvia una scansione o scegli un’altra cartella.'}</p>
          {isFiltered ? <button onClick={() => { setSearchText(''); setText(''); clearFacets(); heading.current?.focus(); }}>
            {text && hasActiveFacets ? 'Cancella ricerca e filtri' : text ? 'Cancella ricerca' : 'Azzera filtri'}
          </button> : firstRun ? <button onClick={addFolder}>Aggiungi cartella</button> : null}
        </EmptyCatalog> : null}
    </main>
    <InspectorPanel key={selectedItem ? `${itemFile ? 'file' : 'model'}:${selectedItem.id}` : 'empty'} item={selectedItem}
      detail={detail.value} file={selectedFile} error={detail.error} onRetry={detail.retry} onSelectFile={selectPiece}
      taxonomyTags={taxonomy.value} taxonomyError={taxonomy.error} onRetryTaxonomy={taxonomy.retry} onOverrideTag={overrideTag}
      onClose={closeInspector} quickLook={quickLook} onQuickLook={() => setQuickLook(true)} onDropboxAuthRequired={refreshDropboxStatus} />
    {dropboxPicker && <DropboxFolderPickerModal onClose={() => setDropboxPicker(false)} onAuthRequired={dropboxAuthRequired}
      onAdded={id => { setDropboxPicker(false); setFilter('dropbox'); navigate(id, null); refresh(); void indexer.scan(id); }} />}
    {quickLook && selectedItem && <QuickLookModal title={detail.value?.displayTitle ?? modelCard?.displayTitle ?? itemFile?.filename ?? 'QuickLook'}
      file={selectedFile} pieces={pieces} preview={detail.value?.heroThumbnail ?? modelCard?.heroThumbnail} error={detail.error}
      onSelect={selectPiece} onClose={() => setQuickLook(false)} onDropboxAuthRequired={refreshDropboxStatus} />}
  </div>;
}
