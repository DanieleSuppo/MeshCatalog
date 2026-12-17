# Piano di implementazione: ricerca per rilevanza e tassonomia bilingue

**Branch**: `006-search-taxonomy-v2` | **Data**: 2026-12-16 | **Specifica**: [spec.md](spec.md) | **Mandato**: [spec_prompt.md](spec_prompt.md)

## Sintesi

Separare le prove di soggetto dai tag generali già durante la scrittura degli indici. Usare gli stessi ruoli e le stesse equivalenze IT/EN per classificazione, ricerca e aggiornamento dei cataloghi esistenti. Ordinare nel core prima del limite e mantenere la navigazione M3 senza testo. FR-010 cambia intenzionalmente i conteggi delle facce: M3 conta modelli distinti anche in File, mentre 006 conta file distinti in File e modelli distinti in Modelli. Resta invariata la disgiunzione. Decisione B: solo se la vista non ha diretti e l’utente lo richiede, caricare le affinità in una sezione distinta. Nessuna modifica a famiglie, raggruppamento, copertine o viewer.

## Contesto tecnico

- **Tipo e piattaforma**: desktop locale Windows 10/11 x64, Tauri v2. Rust edition 2021 nel core, TypeScript 5.9, React 19, Vite 6, Node LTS ≥22.12.0. WSL2 per core e frontend, MSVC nativo per app e verifiche Win32.
- **Dipendenze**: `rusqlite` 0.40 bundled, FTS5, `serde`/JSON, `regex`, `@tanstack/react-virtual` esistenti; nessuna nuova dipendenza o servizio.
- **Stato**: SQLite WAL e cache `.webp` solo in `%LOCALAPPDATA%\MeshCatalog`. Regole 3 → 4, schema 11 → 12 per aggiornare in modo riprendibile anche i file privi di scheda. Nessun nuovo indice esterno.
- **Scala e budget**: collezioni locali e Dropbox di circa 700 GB; confronto sintetico su ≥10.000 modelli, ≥20 richieste annotate, due viste, tre fasi; ≥95% sotto 100 ms per vista dopo aggiornamento e reindicizzazione, obiettivo <16 ms/frame. Non usare dati storici come soglie.
- **Prove**: test Rust unitari e di integrazione, Node `--test`/jsdom e build, gate Windows e misure WebView2. Il [quickstart](quickstart.md) distingue verifica funzionale, confronto e tracciamento di I/O.

## Constitution Check — prima della fase 0

Riferimento: [Costituzione 2.0.0](../../.specify/memory/constitution.md), [AGENTS.md §5.1](../../AGENTS.md). Gate di ingresso: specifica 006 e risposta B registrate.

| Principio | Esito | Vincolo applicato al perimetro |
|---|---|---|
| I | PASS | Le correzioni riguardano il catalogo locale, mai gli originali o le cartelle utente. |
| II | PASS | Nessun nuovo accesso a sorgenti o API; protezione fail-closed dalla radice all’elemento e autorizzazioni viewer M4 invariate. |
| III | PASS | Solo SQLite e miniature locali nella navigazione 2D; nessun parsing di mesh o WebGL nelle schede. |
| IV | PASS | Regole bilingui distribuite col codice, vocaboli censiti e sole correzioni puntuali persistenti. |
| V | PASS | Stack aperto esistente; separazione dei gate WSL2 e Windows su NTFS non sincronizzato. |

## Struttura del progetto

### Documentazione del verticale

`specs/006-search-taxonomy-v2/`: [analisi delle decisioni](research.md), [modello e transizioni](data-model.md), [contratto IPC/UI](contracts/search-catalog.md), [collaudo](quickstart.md) e questo piano. `tasks.md` appartiene allo step successivo.

### Codice interessato nella futura implementazione

| Percorso | Responsabilità |
|---|---|
| `src-tauri/crates/meshcatalog-core/src/taxonomy/` | Dizionario compilato `rules_v1.json`, versione e riconoscimento creator in `mod.rs`, segmentazione condivisa, `classifier.rs`, `query_parser.rs`. |
| `src-tauri/crates/meshcatalog-core/src/scanner/title.rs` | Preservare pulizia editoriale e fallback, separandoli dai nuovi token di ricerca. Non cambiare `grouping.rs`. |
| `src-tauri/crates/meshcatalog-core/migrations/`, `src-tauri/crates/meshcatalog-core/src/db/` | Migrazione 012 e registro; `writer.rs` e `writer/dropbox.rs` per proiezioni, aggiornamento e riaggancio; `queries.rs` per `Selection`, ranking e conteggi. |
| `src-tauri/crates/meshcatalog-core/src/pipeline/graphics.rs`, `src-tauri/src/scanner_service.rs` | Riutilizzare `run_pending_taxonomy` e scoperta all’avvio, correggere avanzamento anche senza modelli. Nessuna nuova passata grafica. |
| `src-tauri/crates/meshcatalog-core/src/contracts.rs`, `src-tauri/src/commands.rs`, `src/types/catalog.ts`, `src/api/tauriClient.ts` | Estensione opzionale del comando esistente, lettura fuori dal thread UI, compatibilità wire. |
| `src/App.tsx`, `src/components/CatalogGrid.tsx` | Stato vuoto, opt-in, sezione distinta e pagine virtualizzate; mantenere filtri e Inspector esistenti. |
| `src-tauri/crates/meshcatalog-core/tests/`, `src-tauri/src/scanner_service.rs`, `tests/` | Fixture riproducibili, prove di migrazione/ricerca/performance, avvio nativo e comportamento React. |

## Fase 0 — decisioni verificate

La [ricerca](research.md) individua due fonti dei falsi positivi: espansione inversa nei documenti dei tag e ripetizione del percorso completo nelle prove di componente. Rimuoverne una sola non basta. Gli indici esistenti distinguono già le colonne necessarie. La riclassificazione corrente non copre le immagini sfuse e la UI carica gli offset separatamente: entrambi i percorsi rientrano nel disegno.

## Fase 1 — disegno e verificabilità

Congelare corpus e baseline prima delle modifiche funzionali. Stabilire prima le proiezioni comuni, quindi collegare writer e query alle stesse rappresentazioni. Testare separatamente le storie senza dipendere da dati personali.

| Storia | Requisiti | Esito tecnico verificabile |
|---|---|---|
| US1 P1 | FR-001, FR-002, FR-003, FR-004 | Concetti specifici separati da temi, frasi e codici conservati; prove per colonna e ordinamento globale. Il comando opzionale e la UI separano le affinità. SC-001, SC-002. |
| US2 P1 | FR-006, FR-007, FR-008 | Ruoli di percorso e classificazione motivata, autore canonico, conflitti locali e supporti. Controlli incrociati sui negativi US1. SC-002. |
| US3 P2 | FR-005, FR-009, FR-010 | Identità distinte, snapshot unico, due totali e facce disgiuntive. Stessa sequenza paginata e criteri persistenti tra viste. SC-003, SC-005. |
| US4 P2 | FR-011, FR-012 | Migrazione additiva, worker in batch riprendibili, parità dei due indici dopo scansione, override immediati e persistenti per impronta. SC-004, ripetizione SC-001 e SC-005. |
| Trasversale | FR-013, FR-014 | Verificare immutabilità di sorgenti, membri e copertine e assenza di accessi, rete o 3D in aggiornamento e 2D. SC-006. |

## Constitution Check — dopo la fase 1

| Principio | Esito | Riscontro nel disegno |
|---|---|---|
| I | PASS | Migrazione e proiezioni limitate al DB applicativo; spostamenti di prova solo esterni su fixture. Nessun sidecar. |
| II | PASS | Il worker usa soli metadati SQLite anche per segnaposto. Nelle scansioni restano guard Win32 su radice, antenati ed elemento, blocco offline/recall, reparse non sicuri o incerti, niente Shell. Invariati Range remoto, toggle Passata 3, soglie, conferma e annullamento del viewer esplicito. |
| III | PASS | Lettori WAL, MATCH per colonne e paginazione lato core, virtualizzazione e cache locale. Nessuna anteprima remota o scena 3D su selezione/affinità. Budget misurati separatamente. |
| IV | PASS | Dizionario versionato, soglia M3 e motivazioni; `user_override`, `is_excluded` e `fingerprint_overrides` preservati per BLAKE3 e `content_hash`. Nessun configuratore, tagging libero o classificatore visivo. |
| V | PASS | Nessun costo o libreria aggiunta. Quickstart con fmt, clippy, test, build, review e gate nativo Windows fuori Dropbox. |

Nessuna deroga. Il gate riguarda il disegno; la prova dei criteri SC resta alla fase di implementazione. Prossimo step: `/speckit-tasks`, poi analisi e stop prima del codice.
