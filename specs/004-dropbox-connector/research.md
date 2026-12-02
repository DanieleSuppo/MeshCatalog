# Research & Architectural Decisions: Connettore Diretto Dropbox "Zero-Explosion" (`004-dropbox-connector`)

**Branch**: `004-dropbox-connector` | **Date**: 2026-12-02 | **Spec**: [spec.md](./spec.md)  
**Baseline Codebase**: `main` (`migrations.rs` a `user_version = 7` con `007_unresolved_model_overrides.sql` no-op; `TAXONOMY_RULES_VERSION = 3`)

Questo documento risolve tutte le decisioni architetturali della Milestone M4 ancorandole al codebase Rust/TypeScript consolidato in M1–M3 e agli invarianti della [Costituzione](../../.specify/memory/constitution.md) (`v1.0.1`).

---

## Decision 1: Dipendenze Cargo Permissive (`MIT OR Apache-2.0`) & Astraibilità Offline in WSL2

- **Decisione:** Aggiungere a `src-tauri/crates/meshcatalog-core/Cargo.toml` esclusivamente crate già presenti o compatibili con licenze permissive `MIT OR Apache-2.0`, senza `openssl-sys` e senza dipendenze proprietarie:
  - `reqwest = { version = "0.13", default-features = false, features = ["rustls", "json", "blocking"] }` (`MIT OR Apache-2.0`; nota: `reqwest 0.13.5` è già presente in `src-tauri/Cargo.lock` e usa la feature `rustls` — equivalente di `rustls-tls` in `reqwest 0.12` — evitando qualsiasi dipendenza C/OpenSSL su WSL2 e Windows MSVC; se su un ambiente Windows privo di NASM occorresse evitare `aws-lc-sys`, è ammesso il profilo equivalente `rustls-no-provider` con `rustls` + `ring`, entrambi `MIT`/`ISC`/`Apache-2.0`).
  - `sha2 = "0.10"` (`MIT OR Apache-2.0`, già presente nel lockfile `0.10.9`) per il calcolo del PKCE `code_challenge` (`S256`) e utilità di digest.
  - `url = "2.5"` (`MIT OR Apache-2.0`, già presente nel lockfile `2.5.9`) per costruzione e parsing sicuro degli URI di autorizzazione/callback OAuth e normalizzazione endpoint.
  - Estensione `windows-sys` (`MIT OR Apache-2.0`, già `0.61.2` in `[target.'cfg(windows)'.dependencies]`): aggiungere `"Win32_Security_Cryptography"` e `"Win32_Foundation"` per `CryptProtectData` / `CryptUnprotectData` + `LocalFree` (DPAPI Windows).
  - In `src-tauri/Cargo.toml` (`meshcatalog-app`): aggiungere `open = "5"` (`MIT`) per aprire il browser di sistema durante il flusso OAuth PKCE desktop senza form password nell'app, rigenerando `src-tauri/Cargo.lock` prima dei check `--locked`.
  - **Frontend (`package.json`):** nessuna nuova dipendenza npm richiesta (`React 19`, `@tanstack/react-virtual`, `@react-three/fiber`, `@react-three/drei`, `three` restano invariati).
- **Rationale & Testabilità Offline WSL2:**
  - Tutte le interazioni esterne in `meshcatalog-core::dropbox` passano dietro tre trait pure-Rust sincroni/thread-safe:
    1. `DropboxClient`: incapsula scambio/refresh/revoca token OAuth, `get_current_account`, `list_folder`, `list_folder/continue`, `get_temporary_link`, `get_thumbnail_batch` e download streaming limitato in RAM con `CancellationToken`.
    2. `RemoteRangeReader`: incapsula `content_len() -> u64` e `read_range(start, end_inclusive) -> Result<Vec<u8>, RangeReadError>`.
    3. `SecretStore`: incapsula `load()`, `save(&DropboxSession)`, `clear()`.
  - Le implementazioni di produzione (`ReqwestDropboxClient`, `HttpRangeReader`, `DpapiSecretStore`) convivono con implementazioni deterministiche *in-memory/mock* (`MockDropboxClient`, `InMemoryRangeReader` con contatori esatti `bytes_transferred()` e `request_count()`, `InMemorySecretStore`) così da verificare al 100% offline in WSL2 tramite `cargo test --locked -p meshcatalog-core` l'intero flusso OAuth PKCE, sync incrementale, lettura chirurgica `Range`, fallback errori, throttling `429`, riconciliazione impronte, Passata 3 in RAM e loader viewer on-demand senza rete né credenziali reali.
- **Alternative considerate:**
  - *Dipendenza `native-tls` / `openssl-sys`:* scartata per attrito cross-compilazione/linker su WSL2 e preferenza per stack TLS pure-Rust `rustls`.
  - *SDK non ufficiali di terze parti per Dropbox (`dropbox-sdk`):* scartati perché aggiungono dipendenze HTTP/async rigide, spesso prive di supporto `HTTP Range` diretto sui `temporary_link` e difficili da mockare per verificare i byte trasferiti.

---

## Decision 2: Autenticazione OAuth 2.0 PKCE Desktop, Account Singolo & Custodia Locale DPAPI

- **Decisione:** Implementare il flusso **OAuth 2.0 Authorization Code with PKCE (`S256`)** nativo desktop senza client secret e senza server intermedi:
  1. **PKCE & CSRF:** Generazione di `code_verifier` CSPRNG (64 byte base64url unpadded), `code_challenge = BASE64URL_NO_PAD(SHA256(code_verifier))` (`code_challenge_method=S256`) e token `state` CSPRNG (32 byte hex/base64url).
  2. **Loopback Listener a Porta Fissa:** Registrare esattamente `http://localhost:53682/callback` nel Developer Console. Usare lo stesso URI nella richiesta di autorizzazione e nello scambio token. Il listener si lega solo a `127.0.0.1:53682` prima di aprire il browser. Se la porta è occupata, non avvia il browser e non tenta altre porte o interfacce. Timeout di attesa `180 s` e annullamento esplicito. La [guida OAuth ufficiale Dropbox](https://www.dropbox.com/developers/reference/oauth-guide) richiede corrispondenza esatta dell’URI registrato; l’[esempio ufficiale del SDK .NET](https://github.com/dropbox/dropbox-sdk-dotnet/tree/main/dropbox-sdk-dotnet/Examples/SimpleBlogDemo) registra HTTP su `localhost` con porta fissa. Il test locale non sostituisce il login reale T038.
  3. **Browser di Sistema:** Apertura dell'URL `https://www.dropbox.com/oauth2/authorize` con `response_type=code`, `token_access_type=offline`, `scope=account_info.read files.metadata.read files.content.read`. Nessun input password nell'app e nessuna WebView per il login Dropbox.
  4. **Validazione Callback & Scambio Token:** Verifica esatta di percorso `/callback` e corrispondenza costante di `state`; risposta HTTP `200 OK` HTML sintetica in italiano (*"Autorizzazione completata. Puoi chiudere questa scheda e tornare a MeshCatalog."*). Scambio `POST https://api.dropboxapi.com/oauth2/token` (`grant_type=authorization_code`, `code`, `code_verifier`, `redirect_uri`, `client_id`) + `POST https://api.dropboxapi.com/2/users/get_current_account` per leggere `account_id` e `email`.
  5. **Configurazione `client_id`:** Letto da costante build-time `option_env!("MESHCATALOG_DROPBOX_CLIENT_ID")` con fallback al valore pubblico desktop configurato nel build di rilascio o override runtime `MESHCATALOG_DROPBOX_CLIENT_ID` per dev/test. Se assente o vuoto, `connect_dropbox_oauth` restituisce `IpcError::DropboxAuthFailed` con messaggio chiaro senza panico.
- **Account Singolo Condiviso & Radici Multiple Non Sovrapposte (Clarify Q1 & Q5):**
  - Un solo account Dropbox (`account_id`) attivo alla volta. Se esiste già un `account_id` diverso collegato a sorgenti Dropbox presenti, la connessione di un account differente viene bloccata invitando a scollegare prima l'account corrente; la riautorizzazione dello **stesso** `account_id` aggiorna i token e ripristina lo stato delle sorgenti esistenti senza perdere il catalogo.
  - Dopo l'autorizzazione, la UI apre il selettore interattivo gerarchico (`browse_dropbox_folders(parent_path)`) che interroga `POST /2/files/list_folder` con `recursive: false`, restituendo solo le sottocartelle immediate del livello richiesto (oltre all'opzione rapida *"Intero spazio Dropbox"* `""`) senza pre-indicizzare rami non selezionati.
  - `add_dropbox_source(remote_path, name)` normalizza il percorso remoto (`""` o `"/"` $\rightarrow$ `root_uri = "dropbox://root"`, altrimenti `dropbox:///<percorso_normalizzato>` senza slash finale) e applica la verifica di non sovrapposizione a livello di segmento case-insensitive su tutte le righe `sources WHERE kind = 'dropbox'`, restituendo `IpcError::SourceOverlap` (`SOURCE_OVERLAP`) per radici duplicate, antenate o discendenti.
- **Custodia Locale DPAPI & Ciclo di Disconnessione (Principio I + Clarify Q1):**
  - `DropboxSession` (JSON con `account_id`, `account_email`, `access_token`, `refresh_token`, `expires_at_unix`) viene cifrato su Windows tramite **DPAPI** (`CryptProtectData` con flag `CRYPTPROTECT_UI_FORBIDDEN`, entropia applicativa opzionale legata all'utente Windows corrente) e salvato atomicamente tramite `tempfile::NamedTempFile` in `%LOCALAPPDATA%\MeshCatalog\dropbox-session.dpapi` (validato da `storage_guard`).
  - La rimozione di una **singola** sorgente Dropbox elimina solo i suoi record SQLite (`files_fts`, `models_fts`, `sources` in cascade) e conserva la sessione condivisa finché restano altre sorgenti Dropbox.
  - La disconnessione esplicita (`disconnect_dropbox_account`) **oppure** la rimozione dell'**ultima** sorgente Dropbox rimasta esegue la revoca best-effort (`POST https://api.dropboxapi.com/2/auth/token/revoke`, tollerante se offline) ed elimina `%LOCALAPPDATA%\MeshCatalog\dropbox-session.dpapi`. Nel caso di `disconnect_dropbox_account` con sorgenti ancora presenti, i dati già indicizzati e le miniature in cache restano consultabili in sola lettura (`SC-006`) e le sorgenti Dropbox vengono marcate `unavailable` con errore recuperabile.
- **Alternative considerate:**
  - *Salvataggio token in chiaro in `config.json` o `catalog.db`:* scartato per sicurezza insufficiente delle credenziali utente.
  - *Backend OAuth intermediario remoto:* vietato dal vincolo architetturale desktop 100% locale.

---

## Decision 3: Sync Incrementale `list_folder` + Rate-Limit + Raggruppamento Unificato

- **Decisione:**
  - **Passata 1 Dropbox:**
    - Prima scansione (`sources.cursor_token IS NULL`): `POST /2/files/list_folder` con `path` pari a `""` (per `dropbox://root`) oppure al percorso remoto normalizzato, `recursive: true`, `include_deleted: true`, `limit: 2000`, paginando con `POST /2/files/list_folder/continue` finché `has_more == false`.
    - Scansioni successive (`sources.cursor_token IS NOT NULL`): `POST /2/files/list_folder/continue` con il cursore salvato. Riceve solo `.tag = "folder" | "file" | "deleted"`. Se Dropbox risponde `409` (`reset` / cursore scaduto), esegue reset pulito (`cursor_token = NULL`) e riesegue `list_folder` completo senza perdere `fingerprint_overrides` o miniature già in cache ancora referenziate.
  - **Allineamento Percorsi, Esclusioni e Raggruppamento:**
    - I percorsi restituiti da Dropbox (`path_display` / `path_lower`) vengono convertiti in `rel_path` relativo alla radice sorgente usando esattamente `exclusions::is_excluded` e `exclusions::supported_extension`.
    - Per la Passata 1 incrementale, il delta viene prima applicato alle tabelle `folders` e `files` (aggiornando `content_hash` e `dropbox_rev` sui file presenti/modificati e differendo la rimozione delle voci `deleted` alla fase di riconciliazione finale così da preservare `historical_hashes`), poi l'inventario completo post-delta delle righe vive `parent_archive_id IS NULL` della sorgente viene raggruppato con il medesimo `scanner::grouping::group` e `writer::write_groups` / `finish_scan` (`WalkCoverage` completo) delle sorgenti locali, garantendo identica logica di `folder_pack`, `zip_archive`, `single_file` e assorbimento sottocartelle tecniche e preservando `zip_entry`/`thumb_id` degli archivi spostati a `content_hash` invariato.
    - Il nuovo `cursor_token` viene persistito in `sources` **solo al termine** della transazione Passata 1 + grouping andata a buon fine, così un'interruzione o cancellazione non salta mai delta non ancora acquisiti.
  - **Resilienza Rete, Refresh Automatico e Backoff `429`:**
    - Un `TokenCoordinator` protetto da `Mutex` serializza il refresh su `401 expired_access_token` (o scadenza entro 60s), evitando tempeste di refresh paralleli. Se il refresh fallisce con `invalid_grant`, emette errore non fatale recuperabile (`DROPBOX_AUTH_REQUIRED`) e marca la sorgente `unavailable` preservando l'intero catalogo indicizzato.
    - Su HTTP `429 Too Many Requests` o `503 Service Unavailable`, rispetta `Retry-After` (o backoff esponenziale jittered `1s -> 2s -> 4s -> 8s`, max 4 tentativi interrompibili da `CancellationToken` / `PauseGate`). Oltre i tentativi massimi, registra errore recuperabile `DROPBOX_RATE_LIMITED` / `DROPBOX_NETWORK_ERROR` mantenendo commesso tutto l'avanzamento precedente.

---

## Decision 4: Ispezione Chirurgica `HTTP Range` (`206 Partial Content`) per `.zip` e `.3mf` Remoti

- **Decisione:** Progettare in `meshcatalog-core::archive::remote_zip` un lettore chirurgico per archivi `.zip` e `.3mf` su `temporary_link` Dropbox (`POST /2/files/get_temporary_link`), verificato tramite `zip 8.6.0` e testato con `InMemoryRangeReader`:
  1. **Garanzia `206 Partial Content`:** `HttpRangeReader` invia `Range: bytes=<start>-<end_inclusive>` e **rifiuta** risposte `200 OK` integrali qualora la finestra richiesta sia strettamente minore della dimensione del file (`content_len`), registrando `RemoteRangeUnsupported` anziché scaricare accidentalmente archivi da multi-GB.
  2. **Step A — Lettura EOCD & Central Directory in <= 3 richieste `Range`:**
     - Legge gli ultimi `min(65_536 + 22 + 20, file_size)` (incluso il locator Zip64 anche con commento EOCD massimo) byte del file remoto per individuare il record EOCD (`0x06054b50`) e, se presente, il locator Zip64 (`0x07064b50`) + Zip64 EOCD (`0x06064b50`) per conoscere esattamente `(cd_offset, cd_size)`.
     - Se `cd_offset..cd_offset+cd_size` non è già interamente contenuto nella finestra di coda, esegue **una** richiesta `Range` esatta per la sola Central Directory (impostando un limite difensivo massimo es. `64 MiB` per prevenire zip bomb di metadati).
     - **Nota tecnica critica verificata su `zip 8.6.0`:** in `zip::ZipArchive`, `by_index_raw()` effettua un seek sul Local File Header (`header_start`) per ogni voce (`find_content()`). Chiamarlo su un `RemoteRangeReader` genererebbe `N` richieste HTTP aggiuntive per `N` file interni! Pertanto `remote_zip` utilizza un adapter `SparseWindowReader` in memoria contenente le sole finestre `[cd_window, tail_window]` abbinato al parsing diretto dei record della Central Directory (`PK\x01\x02`, o leggendo `ZipArchive::new` per validazione + iterazione diretta dei record CD nel buffer già scaricato), ottenendo l'intero catalogo interno (`path`, `ext`, `size`, `compressed_size`, `offset`, `method`, flag cifratura) in **<= 3 richieste HTTP Range totali** indipendentemente dal numero di file nell'archivio (`SC-002`: `< 2%` su archivi `>= 500 MB`).
     - Il tetto per le revisioni da almeno `500 MB` è `floor((N−1)/50)` byte: riservare gli intervalli mancanti prima del Range e non ritentare richieste che possono aver letto un body. I limiti `64 MiB` / `50 MiB` sono limiti di sicurezza, non budget garantiti. La migrazione `009` conserva il tentativo per revisione anche quando la voce esce dall'inventario. `010` conserva ogni addebito pre-I/O, anche per risposte interrotte: Passata 3 usa lo stesso residuo di Passata 2, anche dopo un riavvio. Le riserve già presenti prima di `010` valgono come esaurite.
  3. **Step B — Estrazione Chirurgica in RAM di Singole Voci (Copertine, Piastre `.3mf`, `.lys`, `.lyt`, `.stl` on-demand):**
     - Sfrutta `zip_entry_offset`, `zip_entry_csize` e `zip_entry_method` già salvati in `files`:
     - Esegue **una** richiesta `Range` mirata su `[zip_entry_offset .. zip_entry_offset + 30 + max_header_padding + zip_entry_csize]` (con eventuale estensione di un solo chunk se `extra_field_len` locale supera il padding iniziale di 512 byte), legge il Local File Header (`PK\x03\x04`) in memoria per individuare l'inizio esatto del payload e decomprime in RAM (`Store = 0` o `Deflate = 8` via `flate2`/`zip` stream limitato da `read_bounded`), senza mai toccare il disco utente e rispettando i limiti massimi (`50 MiB` immagini, `32 MiB` `.lys`/`.lyt`, `100 MiB` Passata 3 / `.3mf`, `500 MiB` viewer on-demand).
     - Se l'archivio è cifrato/corrotto o `Range` non supportato, l'errore viene registrato in `indexer://error` / `sources.last_error` e `files.index_pass` avanza senza bloccare la restante scansione; il modello resta comunque ricercabile per percorso e nome.

---

## Decision 5: Miniature Cloud, `get_thumbnail_batch`, `render_cloud_stl_in_ram` & Allineamento Hero

- **Decisione:**
  1. **Immagini sfuse Dropbox (`jpg`/`jpeg`/`png`/`webp` con `storage_state = 'dropbox_remote'`):**
     - Passata 2 **non** scarica gli originali ad alta risoluzione.
     - Raggruppa le immagini valide (`!ignored_name(&filename)`) in lotti da massimo **25** voci per chiamata `POST /2/files/get_thumbnail_batch` (`format: "png"` o `"jpeg"`, `size: "w256h256"`, `mode: "fitone_bestfit"`).
     - Valida dimensioni/proporzioni (scarta `< 48×48` o banner `ratio > 4.5` / `< 0.22`), ridimensiona/centra su canvas `256×256` `.webp` nella sola cache applicativa (`%LOCALAPPDATA%\MeshCatalog\cache\thumbs\`) con `origin = 'dropbox_thumb'`.
  2. **Immagini dentro `.zip` remoti, `.3mf` remoti (`Metadata/plate_*.png`), `.lys` remoti e `.lyt` remoti:**
     - `.zip` remoto: filtra gli entry immagine validi (`!ignored_name`, `size <= 50 MiB`), estrae in RAM tramite `HTTP Range` (Step B) e salva `.webp` (`origin = 'creator_image'`).
     - `.3mf` remoto: ispeziona la Central Directory via `HTTP Range` per cercare `Metadata/plate_*.png`, estrae il solo PNG via `Range` (`origin = '3mf_plate'`), forzando il ricalcolo tassonomico se nuovo plate su `.3mf` (`taxonomy_version = 0`).
     - `.lys` remoto (`<= 32 MiB`): verifica prima via `Range` di coda se è un contenitore ZIP con `preview.png` (estraendo solo quello), altrimenti scarica in RAM il `.lys` (fino a `32 MiB`) applicando `lychee_preview` (`origin = 'lys_preview'`).
     - `.lyt` remoto (`<= 32 MiB`): scarica in RAM (o estrae via `Range` da `.zip`), estrae i riferimenti `.stl`/`.obj`/`.3mf` in `file_references` e libera subito la RAM senza scaricare i file referenziati.
  3. **Allineamento critico su `main` (`db/writer.rs`):**
     - Aggiornare `refresh_hero` e `load_folder_previews` affinché `'dropbox_thumb'` abbia priorità `1` alla pari di `'creator_image'` (invece di finire in `ELSE 5` sotto `wgpu_render`) e applichi il filtro difensivo `ignored_name` come `'creator_image'`.
  4. **Passata 3 Dropbox & Interruttore `render_cloud_stl_in_ram`:**
     - Persistito in `%LOCALAPPDATA%\MeshCatalog\config.json` (`renderCloudStlInRam: false` per default) e specchiato in un `AtomicBool` dentro `ScannerService` per stop istantaneo mid-scan.
     - Quando `false`: Passata 3 non avvia alcun download di file 3D remoti (`0 byte`).
     - Quando `true`: elabora **solo** i modelli Dropbox privi di `hero_thumb_id` dopo Passata 2 (`model_uncovered == true`), includendo sia `dropbox_remote` sfusi sia `zip_entry` con padre `dropbox_remote`. Per ciascun modello ordina le mesh candidate entro `100 MiB` evitando micro-pezzi di servizio quando disponibili parti principali, scarica/estrae in RAM volatile **al massimo 1** file mesh rappresentativo, calcola metriche e renderizza lo sprite a 4 viste `.webp` via `wgpu`, rilascia subito la RAM (`0 byte` su disco utente), e interrompe le restanti parti del modello. Se l'utente disattiva l'interruttore durante l'esecuzione, nessuna nuova mesh remota viene scaricata; se lo attiva su sorgenti Dropbox già indicizzate, `set_cloud_ram_render_enabled(true)` accoda subito il worker background Passata 3 sulle sorgenti Dropbox con modelli scoperti.

---

## Decision 6: Storage State, Tassonomia (`TAXONOMY_RULES_VERSION = 3`), Impronte & UI Unificata On-Demand

- **Decisione:**
  1. **Fix critico `effective_storage` (`db/assets.rs`):**
     - `zip_entry` sotto `local_resident` $\rightarrow$ `"zip_entry"`;
     - `zip_entry` sotto `dropbox_remote` $\rightarrow$ `"dropbox_remote"`;
     - `zip_entry` sotto `cloud_placeholder` (o padre assente) $\rightarrow$ `"cloud_placeholder"`.
     - Questo assicura che i file dentro `.zip` locali *Online-Only* restino bloccati da `CLOUD_PLACEHOLDER_BLOCKED`, mentre i file dentro `.zip` su sorgente diretta Dropbox vengano riconosciuti dalla UI e dal viewer come asset Dropbox estraibili via `Range` previa conferma esplicita.
  2. **Fix critico `apply_taxonomy` (`db/writer.rs`):**
     - Includere `f.storage_state = 'dropbox_remote'` e `(f.storage_state = 'zip_entry' AND p.storage_state = 'dropbox_remote')` nella query dei file interni di `apply_taxonomy` così il Segnale 2 (`.lys`/`.lyt`, `presupported`/`unsupported` $\rightarrow$ `mixed`, `.3mf` con plate, vocabolario parti) opera a pieno regime anche sui modelli e sugli `.zip` Dropbox ispezionati a distanza (`FR-008`, `SC-004`).
  3. **Impronta Cloud Namespaced (`dropbox:<hex>`) — Clarify Q2 Opzione A:**
     - `files.content_hash` memorizza il `content_hash` nativo Dropbox (già disponibile in Passata 1 senza download).
     - `models.fingerprint` per sorgenti Dropbox viene prefissato con `"dropbox:"` (es. `dropbox:<64-hex>` per `single_file`/`zip_archive`, `dropbox:<blake3_hex_aggregato>` per `folder_pack`), isolando completamente lo spazio delle impronte Dropbox da quello locale `BLAKE3` (nessuna fusione implicita con cartelle locali *Online-Only* sincronizzate) e abilitando il ripristino intra-sorgente e l'aggancio differito in `fingerprint_overrides` (`FR-009`).
  4. **Badge Unificati & Conferma Esplicita On-Demand (`FR-010`..`FR-014`, Clarify Q3):**
     - Aggiungere `sourceKind: SourceKind` (`#[serde(default)]` = `local_dir`) a `ModelCardDto` e `ModelDetailDto` così la UI distingue inequivocabilmente `Locale`, `Cloud` (Dropbox) e `Cloud / Online-Only` (segnaposto locale).
     - `SourceSidebar.tsx` abilita tutti e 3 i filtri ambito (`Tutte le sorgenti`, `Locali`, `Dropbox`), espone stato account + `Aggiungi cartella Dropbox` (con modale picker) + `Disconnetti Dropbox`.
     - `ViewerAsset.tsx` + `viewerMeshCache.ts` + `commands.rs`:
       - `cloud_placeholder` resta bloccato sempre (`CLOUD_PLACEHOLDER_BLOCKED`, **0 byte**).
       - `dropbox_remote` mesh richiede conferma esplicita (`CONFIRMATION_REQUIRED` con `reason: "remote_fetch"` e `sizeBytes` esatti in MB) prima di scaricare in RAM volatile (`allowRemoteFetch = true`), mantenendo il buffer MSH1 nella cache di sessione `viewerMeshCache.ts` (`<= 256 MiB`) finché la sessione è aperta o il file non cambia, con annullamento immediato alla chiusura di Inspector/QuickLook (`cancel_viewer_fetch`).
       - `dropbox_remote` non-mesh (immagini, `.lys`, `.3mf` affettati) mostra subito la miniatura cache locale (**0 byte** cloud) con azione esplicita per scaricare in RAM l'originale ad alta risoluzione (`load_image_for_viewer(fileId, allowRemoteFetch)`).
