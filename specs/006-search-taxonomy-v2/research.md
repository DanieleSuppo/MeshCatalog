# Ricerca tecnica 006 — fase 0

Base verificata: `e393be2`, [specifica e decisione B](spec.md), [M3](../003-taxonomy-smart-folders/spec.md), [prodotto §5](../../docs/01-PRODUCT-SPEC.md), [architettura](../../docs/02-ARCHITECTURE.md), [tassonomia](../../docs/03-TAXONOMY-ENGINE.md), [UI/IPC](../../docs/04-UI-UX-AND-IPC.md) e [roadmap](../../docs/05-ROADMAP.md). I percorsi Rust brevi partono da `src-tauri/crates/meshcatalog-core/src/`.

## 1. Separare indicizzazione, inferenza ed espansione

**Riscontro.** `taxonomy/rules_v1.json` include `draghi` nelle frasi Fantasy e soggetti nei sinonimi. `db/writer.rs::active_tag_tokens` copia anche quei sinonimi in ogni documento con il tag. `db/queries.rs::Selection::add_group` unisce MATCH e tag attivi. Cambiare soltanto il parser lascerebbe ricercabile il rumore storico.

**Decisione.** Partizionare nel dizionario compilato equivalenze specifiche, espressioni ampie M3 e relazione direzionale soggetto → tema. Solo etichette, slug ed equivalenti propri dei tag attivi in `tags_it_en`. Ricerca specifica su colonne testuali con ruoli ammessi, mai sui tag ampi. Espansione ampia in lettura, non simmetrica; un’esclusione disabilita la via semantica per quel valore, non cancella un nome originale. Nessuna settima faccia. Incrementare `TAXONOMY_RULES_VERSION` da 3 a 4.

**Alternativa scartata.** Abbassare il punteggio dei falsi positivi ne lascerebbe invariati totali, filtri e pagine; eliminare ogni sinonimo romperebbe le frasi M3.

## 2. Segmentazione e indizi locali

**Riscontro.** `taxonomy/query_parser.rs` passa a minuscolo prima di tokenizzare; `taxonomy/mod.rs::creator_path` riconosce già alias contestuali e date. In `classifier.rs` sia `semantic` sul segmento intero sia il secondo passaggio sul percorso dei file possono reinserire il nome dello studio. `support` legge gli alias, tra cui `hollow`. `scanner/title.rs` lo tratta anche come rumore tecnico: funzione distinta. `load_folder_previews` usa il titolo come spareggio.

**Decisione.** Un solo analizzatore per query, proiezioni FTS e segnali, prima del case folding. Assegnare ruoli a intervalli, non all’intera stringa. Conservare il riconoscimento contestuale, isolare autore e uscita prima di dedurre soggetto; estendere il vocabolario a Dragon’s Rest. La pulizia editoriale già esistente non deve cambiare per effetto degli alias aggiunti: separare il riconoscimento semantico dalla decisione di togliere prefissi dai titoli esistenti, anche in scansione. Non usare il titolo di ripiego come nuova prova indipendente. Rimuovere `hollow` dalle sole prove di supporto. Mantenere soglia, motivazioni e segnali strutturali M3.

**Alternative scartate.** Sottostringhe arbitrarie confondono codici e parole; normalizzare solo il titolo rompe codici, ZIP e immagini sfuse; cambiare titoli a scopo di ranking può cambiare le copertine.

## 3. Proiezioni e recupero incrementale

**Riscontro.** Schema 11: FTS5 `unicode61 remove_diacritics 2` ha già colonne per titolo, percorso, membri e tag, più `files_fts`. `sync_model_fts` confronta `file_tokens` per rilevare cambiamenti; il riaggancio di modelli in `db/writer.rs` rilegge i dati da `files_fts`. Le entry ZIP hanno percorso interno e un genitore. Il lavoro pendente in `sources_with_pending_taxonomy` e `apply_taxonomy_batch` considera solo modelli; una sorgente di sole immagini sfuse non verrebbe mai aggiornata.

**Decisione.** Riutilizzare entrambe le FTS, con proiezioni derivate dai record originali. Per i modelli, aggiornare i file collegati nella stessa transazione di riclassificazione. Per le immagini senza modello aggiungere con migrazione 012 una versione su `files` per riconoscere il lavoro residuo senza consultare il contenuto FTS; scriverla anche sui file collegati. Estendere il worker esistente, non avviare scansioni. Gestire la riassociazione usando i dati canonici e non i token proiettati. Verificare anche la suite installer, che oggi asserisce schema 11.

**Alternative scartate.** Un rebuild bloccante all’apertura non rispetta FR-011; una nuova coppia di indici duplicherebbe lo stato; un solo marcatore sui modelli non copre gli orfani. Non riutilizzare campi di stato della scansione per il progresso semantico.

## 4. Ordinamento e costo

**Riscontro.** `Selection::count_and_items` ordina due volte per nome e id, prima del limite e dopo i join. I rami File distinguono già corrispondenze ereditate e proprie. La transazione di lettura comprende entrambi i totali e i conteggi disgiuntivi.

**Decisione.** Distinguere le prove con MATCH vincolati per colonna e tag attivi. Calcolare la classe migliore per concetto e identità, poi la peggiore classe necessaria alla congiunzione; ordinare prima di paginare. Tenere il percorso senza testo e i conteggi privi del costo di ordinamento. Controllare i piani SQL e le suite `fts5_perf_50k_tests` e `m3_bilingual_search_and_facets_tests`, inclusi prefissi su estensioni, ambiti ricorsivi e query comuni.

**Alternative scartate.** BM25 globale non garantisce le precedenze; riordinare la pagina in React non ordina l’intero insieme. Non serializzare tutti i risultati via IPC.

## 5. Richiesta distinta e misura reale

**Decisione.** Estendere `search_catalog` con un argomento opzionale esterno a `SearchQuery` e una risposta additiva per le affinità, come da [contratto](contracts/search-catalog.md). Il core verifica di nuovo lo zero nella vista richiesta. `App.tsx` conserva il risultato diretto, `CatalogGrid.tsx` riusa la paginazione virtualizzata con cache separata. Il tempo visibile comprende IPC, rendering e l’eventuale attesa dopo la conferma (`App.tsx` differisce oggi il testo di 45 ms); `queryTimeMs` è solo diagnostico.

**Alternative scartate.** Nessun fallback automatico o prefetched; nessuna duplicazione del dizionario nel frontend. La misura SQLite da sola non dimostra SC-005. Non usare lo snapshot storico come baseline.

Nessuna ambiguità di prodotto rimasta aperta. Prestazioni e assenza di regressioni sono prove da eseguire dopo l’implementazione, non risultati di questa fase.
