# Modello dati 006 — fase 1

## Origini e proiezioni

| Entità | Identità e campi | Vincolo |
|---|---|---|
| Ambito | `sources.id`, tipo, nome, radice; `folders.id`, `source_id`, `parent_id`, `rel_path` | Sottoalbero e sorgente si intersecano; il nome della sorgente può fornire contesto, mai il percorso privato sopra la radice. |
| Scheda | `models.id`, `folder_id`, `canonical_uri`, `raw_name`, `display_title`, `container_kind`, `taxonomy_version`, `fingerprint` | Un modello, zero o più file. Nome originale consultabile; titolo M3 non vuoto. Nessuna modifica a raggruppamento, riferimenti grafici o impronta per fini di ricerca. |
| File | `files.id`, `model_id` facoltativo, `parent_archive_id`, `filename`, `rel_path`, `ext`, `storage_state`, nuova `search_version` | Percorso ZIP = percorso contenitore + percorso interno una sola volta. Senza modello nessuna eredità di tag. |
| Attributo | `tags.id`, coppia unica `(facet, slug)`, etichette IT/EN | Sei facce M3. Mantenere gli ID esistenti, `onepagerules` e nuovo `dragons_rest` in `creator`. |
| Assegnazione | `model_tags(model_id, tag_id)`, `origin`, `is_excluded`, `confidence`, `evidence_json` | Attiva solo se non esclusa; automatica con confidenza in [0,55; 1] e motivazione italiana con ruolo, segnale e versione. Correzione prioritaria per la coppia. |
| Registro | `fingerprint_overrides` e stato M3 delle correzioni in attesa | Conservare chiavi, precedenza temporale e semantica di cancellazione esistenti. Solo impronta verificata, mai nome o percorso come prova di spostamento. |

### Rappresentazioni in memoria

- **Segmento**: testo originale, posizione/profondità, intervalli riconosciuti, ruolo e token normalizzati. Separare tecnologia, autore, uscita/data, raccolta, soggetto del modello, scala, preparazione e parte. Trattare come soggetto la foglia significativa del modello, risalendo oltre code tecniche (es. `Wall/32mm/Hollow`); non promuovere raccolte o componenti al ruolo di soggetto. La struttura interna resta prova per le euristiche M3 (es. pareti, piastra, varianti), non per trasformare un kit in creatura da `DragonWing`.
- **Normalizzazione**: individuare cambi minuscola/maiuscola, fine acronimo, lettera/cifra e separatori prima del minuscolo; uniformare apostrofi e accenti italiani anche decomposti. Per concatenazioni senza cambio di caso usare scomposizioni complete con parole censite (es. `bluedragon`), conservando anche la forma unita. Nessun match da sottostringa casuale. Conservare scale, formati ed espressioni (`32mm`, `3mf`, `sci-fi`) e codici come unità, anche se esistono token separati. Un codice cercato per intero richiede l’unità esatta o la sua sequenza contigua equivalente (`AB007` non coincide con `AB008`, `AB0071` o `AB7`). Non trattare le parti di `OPR-12` come richiesta di autore.
- **Concetto**: frase più lunga riconosciuta, alternative dirette, eventuale coppia faccia/slug e relazione tematica distinta. Esempi: `{drago, draghi, dragon, dragons}`, `{mago, wizard}`, `{nano, dwarf, dwarves}`, `{goblin}` non includono Fantasy tra gli equivalenti. Preservare le frasi ampie M3 e i prefissi letterali per testo libero; nessun operatore MATCH proveniente dall’utente. Token quotati e parametri SQL; nomi colonna da enumerazione interna.
- **Autore**: riconoscere prima le espressioni complete `Dragon’s Rest`/`Dragon's Rest`, `One Page Rules`/`OnePageRules`. Per `OPR` nei dati richiedere contesto M3 (es. uscita datata o studio confermato), non il solo codice. Per modelli e file associati il concetto di autore noto richiede il tag attivo. Un autore ignoto resta testo. Escludere gli intervalli di autore riconosciuto anche da titolo derivato, percorsi ripetuti nei membri e nomi dei file prima di cercare il soggetto. Mantenere il residuo significativo; il nome originale completo con prefisso studio resta cercabile come autore + residuo.
- **Classificazione**: la prova specifica vicina prevale sul prior generico; motivare in Inspector. `Hollow` non imposta né positivo né negativo; distinguere indicazioni positive e negative esplicite prima di combinarle in `mixed`. Conservare il fallback `unknown` di tecnologia, non inventare valori sotto soglia.

### Indici derivati, non fonti canoniche

`rowid` corrisponde all’id della relativa entità. Non cambiare tokenizer, ID o colonne FTS5.

| Campo | Contenuto cercabile |
|---|---|
| `models_fts.title` | Soggetto, titolo e forme del nome grezzo pertinenti, inclusi codici. Non reintrodurre un autore o una raccolta attraverso un titolo di ripiego. |
| `models_fts.path_tokens` | Contesto residuo del modello, comprese raccolte, date e studi ignoti. |
| `models_fts.file_tokens` | Nomi dei componenti ed estensioni, non l’intera catena degli antenati. Aggregazione deterministica per percorso e id; separare membri perché le frasi non attraversino due file. |
| `models_fts.tags_it_en` | Soli tag attivi e relativi equivalenti propri; nessuna enumerazione inversa dei possibili soggetti. |
| `files_fts.filename`, `ext`, `rel_path` | Forme del nome proprio e formato, contesto del solo file distinto dal nome. Per gli associati il contesto comune si eredita dal modello. Mai nomi fratelli. Solo per `model_id IS NULL`, conservare in `rel_path` la prova testuale dello studio riconosciuto nel nome o nel percorso come token riservato per autore, distinto dal testo libero. Cercarlo solo per il concetto di autore corrispondente, mai per soggetto o prefisso libero. |

Usare lo stesso proiettore nei percorsi di scrittura locale, Dropbox, ZIP, spostamento e ripristino. Il confronto di `sync_model_fts` deve continuare a rilevare cambi di appartenenza o percorso anche se la proiezione normalizzata coincide: invalidare la versione alla mutazione dei metadati originali, non affidarsi solo al confronto FTS. Dopo un riaggancio rileggere `files` e il padre archivio, non `files_fts`, per evitare doppie normalizzazioni.

## Stato della riclassificazione

1. Migrazione additiva `012` registrata in `db/migrations.rs`: `files.search_version INTEGER NOT NULL DEFAULT 0`. Nessun rebuild, cancellazione o lettura delle sorgenti all’apertura. Aggiornare le aspettative di schema 11 → 12 in `foundation_db` e `installer_state_tests` mantenendo un caso reale di upgrade da 11. Migrazione nella transazione esistente: errore → rollback; non forzare downgrade del database con un vecchio binario.
2. Regole v4. Lavoro pendente per sorgente = modelli con `taxonomy_version < 4` e file senza modello con `search_version < 4`. Un file associato viene elaborato con la sua scheda; ogni mutazione che lo renda obsoleto invalida anche il modello. Alla dissociazione rigenerare il documento sfuso o azzerarne la versione. Nuovo inserimento e modifica aggiornano subito FTS e versione insieme. Usare la costante delle regole, non un secondo contatore indipendente.
3. Estendere scoperta, conteggio e selezione dei batch ordinati per id anche a sorgenti di soli orfani. In `run_taxonomy` avanzare per unità realmente elaborate, non solo per `updated_model_ids.len()`; non inventare id modello. Rispettare pausa, annullamento e ripresa M3. In transazione writer rileggere gli input, aggiornare solo gli automatici obsoleti, riapplicare precedenze, sincronizzare entrambi gli indici e poi segnare la versione. Per un orfano solo FTS file e versione. Aggiornare i riepiloghi necessari senza cambiare selezione delle copertine. Commit prima di `indexer://batch_updated`; errore → rollback del batch e lavoro ancora pendente. Nessuna scansione o richiesta di anteprime come prerequisito.
4. Lettori WAL disponibili sui batch già confermati; durante la transizione possono coesistere versioni diverse tra schede, non mezzi aggiornamenti della stessa scheda. A convergenza nessun lavoro residuo, seconda apertura idempotente. Alla scansione ordinaria verificare la stessa proiezione finale, inclusi spostamenti, rimozioni e riassociazioni.
5. `override_model_tag` valida valori censiti e aggiorna in transazione tag, indice e riepiloghi. Conservare aggiunta ed esclusione sulla scheda presente; esportare appena verificata l’impronta aggregata BLAKE3 o derivata da Dropbox `content_hash`, ripristinare per identità verificata anche su ZIP. Nessuna lettura per ottenere anticipatamente l’impronta; se la scheda scompare prima, nessun trasferimento per omonimia.

## Risultato e annotazione

La corrispondenza è effimera: `(vista, id, concetto, classe di prova)`, ridotta a una riga per identità prima di contare e paginare come nel [contratto](contracts/search-catalog.md). Il corpus di collaudo ha chiavi logiche stabili indipendenti dai rowid, richiesta completa, positivi ed esclusioni per vista, precedenze e conteggi attesi. Non è stato applicativo né una tabella del catalogo.
