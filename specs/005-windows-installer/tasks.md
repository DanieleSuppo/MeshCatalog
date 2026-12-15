# Attività — Installer Windows MeshCatalog v1.0

**Branch:** `005-windows-installer` · **Target:** `x86_64-pc-windows-msvc` · **Stato:** in corso

Fonti: [specifica](spec.md), [piano](plan.md), [ricerca R1–R6](research.md), [modello dati](data-model.md), [contratto Windows](contracts/release-windows.md), [quickstart](quickstart.md), [Costituzione v2.0.0](../../.specify/memory/constitution.md). I percorsi nei task partono dalla root del repository. `[P]` indica lavoro in parallelo su file o ambienti distinti, **dopo** i prerequisiti indicati.

**Test prima del codice.** Scrivere i test e le procedure di accettazione di ogni storia prima del relativo codice. Per il comportamento nuovo, registrare il fallimento atteso (RED) dove eseguibile; poi verificare il successo (GREEN). Per invarianti già presenti, registrare l'esito di regressione iniziale, senza fabbricare un fallimento. Per NSIS, WebView2, Win32 e GPU, predisporre prima oracoli, fixture e casi negativi: le prove effettive sono native e seguono il gate WSL2/review. Un controllo statico non sostituisce la prova sul PC.

## Fase 1 — Setup

- [X] T001 Verificare branch `005-windows-installer` e puntatore `.specify/feature.json`; usare `package-lock.json` e `src-tauri/Cargo.lock` per fissare Node LTS `>=22.12.0`, CLI Tauri 2.12.6, runtime 2.12.7 e toolchain MSVC x64. Separare WSL2, host di build Windows su NTFS locale fuori Dropbox e test sullo stesso PC, come in `specs/005-windows-installer/quickstart.md`.
- [X] T002 Predisporre registro singolo host e fixture residente in `quickstart.md`, riusare i placeholder esistenti senza aprirli. (FR-008, SC-006)

## Fase 2 — Fondamenta bloccanti

- [X] T003 [P] Ispezionare il template NSIS upstream fissato alla CLI 2.12.6 o il sorgente generato. Registrare in `specs/005-windows-installer/research.md` chiavi, ordine delle fasi, rami sostituzione/rimozione e download; confrontare con `src-tauri/tauri.conf.json` e `specs/005-windows-installer/contracts/release-windows.md`. Identificare i vincoli non esprimibili con config/hook prima di scegliere un template dedicato. (FR-001, FR-006, FR-007)
- [X] T004 [P] Fissare i confini da preservare leggendo `src-tauri/src/lib.rs`, `src-tauri/crates/meshcatalog-core/src/db/migrations.rs` e `src-tauri/crates/meshcatalog-core/src/dropbox/secret_store.rs`. Usare `%LOCALAPPDATA%\MeshCatalog\catalog.db` con `user_version=11`, WAL/SHM quando presenti, `config.json`, `cache\thumbs\`, dati webview e eventuale `dropbox-session.dpapi`. Stesso utente tra installazione e riapertura. Nessun campo aggiunto e nessuna nuova root; preservare i dati senza chiedere ricostruzione e senza registrare token. Setup senza accesso a DB o sorgenti; nuovo DB segue le migrazioni esistenti, DB a 11 resta a 11. (FR-005, FR-006)

## Fase 3 — US1: installare, avviare e conservare lo stato (P1, MVP interno)

**Verifica indipendente:** sul PC personale, Start e dati preservati dopo ogni operazione.

### Test prima del codice

- [X] T005 [P] [US1] Preparare A–D in `quickstart.md`, inclusi confronto integrale prima di ogni avvio, recupero e verifiche statiche senza rimuovere WebView2.
- [X] T006 [P] [US1] Aggiungere in `tests/t022_sidebar_topbar.test.mjs` il test della versione fornita da Tauri nella barra esistente; verificare che una versione sintetica diversa sia mostrata senza costante React. Verificare anche la presenza di `core:app:allow-version` in `src-tauri/capabilities/default.json`, senza autorizzare l’intero gruppo. Coprire il caso metadati non disponibili senza impedire l'uso del catalogo. (FR-002)
- [X] T007 [P] [US1] Predisporre in `src-tauri/crates/meshcatalog-core/tests/installer_state_tests.rs` una regressione su fixture a schema 11: chiudere e riaprire DB e config; ritrovare voce, override e impostazione non predefinita senza scansione, riconfigurazione o migrazione. Non usare uguaglianza byte del WAL come oracolo. (FR-006; SC-001)

### Implementazione

- [X] T008 [US1] Allineare `1.0.0` in `package.json`, `package-lock.json`, `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock` e `src-tauri/tauri.conf.json` senza aggiornare dipendenze o versione core. Conservare product name e identifier `MeshCatalog` e fissare il nome eseguibile stabile tra installazioni. (FR-001, FR-002, FR-006)
- [X] T009 [US1] Configurare `src-tauri/tauri.conf.json` per un solo bundle NSIS x64, scope `currentUser`, collegamento Start `MeshCatalog`, CRT statico senza download VC, senza updater o MSI. Impostare `downloadBootstrapper` con `silent: true` provvisorio (confermare dopo T003 solo se errore e riprova restano visibili), senza `minimumWebview2Version`. Versione PE/visualizzata, product name e identifier `MeshCatalog`, scope utente, destinazione fissa `%LOCALAPPDATA%\Programs\MeshCatalog`, collegamento Start e registrazione NSIS. (FR-001, FR-002, FR-006, FR-007)
- [X] T010 [US1] Rendere effettivo il contratto con config in `src-tauri/tauri.conf.json` e, solo se necessario in base a T003, hook `src-tauri/windows/installer-hooks.nsh` o template upstream fissato `src-tauri/windows/installer.nsi` con delta minimo e notice. Validare percorso canonico, scope, registrazione e reparse prima di scrivere/rimuovere; non accettare root arbitrarie. Aggiornare in-place senza disinstallare; disinstallare solo binari, collegamento e registrazione propri, senza opzione pulizia dati o rimozione WebView2. Se l'app è attiva, farla chiudere normalmente. Nessuna promessa di rollback atomico dopo l'inizio della copia. (FR-001, FR-006, FR-007)
- [X] T011 [US1] Nel percorso NSIS di T010, controllare WebView2 Evergreen valido a livello utente/macchina prima della rete e delle scritture della nuova app. Solo se assente, scaricare ed eseguire il bootstrapper Microsoft e rilevare di nuovo. Download/installer/rilevazione falliti: messaggio WebView2, stop senza nuova registrazione operativa e senza intaccare copia precedente o dati; rilancio dello stesso setup possibile. Annullamento, file in uso ed errore copia non devono dichiarare successo. Riferimento: `src-tauri/tauri.conf.json` e, se introdotti, `src-tauri/windows/installer-hooks.nsh` o `src-tauri/windows/installer.nsi`. (FR-001, FR-007)
- [X] T012 [US1] Aggiungere solo `core:app:allow-version` ai permessi esistenti in `src-tauri/capabilities/default.json`. Leggere `getVersion()` in `src/App.tsx` e mostrarne il valore in `src/components/TopCommandBar.tsx`, senza nuovo IPC. Eseguire T006/T007 e verificare staticamente T005 sul ramo NSIS scelto; le prove native restano T031–T033. (FR-002, FR-006)

## Fase 4 — US2: collegare Dropbox dalla release installata (P1)

**Verifica indipendente:** usare Dropbox dalla copia installata senza configurazione di sviluppo.

### Test prima del codice

- [X] T013 [P] [US2] In `src-tauri/crates/meshcatalog-core/src/dropbox/oauth.rs` e `src-tauri/crates/meshcatalog-core/tests/release_dropbox_config_tests.rs`, scrivere casi offline con soli valori sintetici: ID release compilato e non vuoto, ID assente/bianco, env runtime e file CWD/parent ignorati in release, fallback confinato allo sviluppo, cambio App Key recepito dal rebuild. Testare la selezione del profilo con input sintetici `debug`, `release` e sconosciuto, e i due rami del resolver senza dipendere dal profilo del test. Non leggere un `.env` reale. (FR-004, FR-005)
- [X] T014 [P] [US2] In `src-tauri/crates/meshcatalog-core/src/dropbox/tests.rs` e `tests/dropbox_connector_ui.test.mjs`, verificare con mock `DropboxClient`/`SecretStore` e IPC stub che consenso/PKCE e refresh usino la stessa App Key, e che negazione/offline da scollegato non salvino sessione né mostrino dati sensibili. Verificare retry, stato scollegato e fruibilità locale. (FR-004, FR-005, FR-007)
- [X] T015 [P] [US2] Testare in `src-tauri/tests/windows_release_preflight.tests.ps1` con stub: processo prioritario, fallback root senza esecuzione, assenza/bianco, CLI fallita e output obsoleto.
- [X] T016 [US2] Dopo T005, predisporre in `specs/005-windows-installer/quickstart.md` gli oracoli F/G e audit pre-OAuth: zero setup manuale, consenso e retry, solo App Key pubblica incorporata in release al build, zero credenziali distribuite, DPAPI solo locale dopo consenso, placeholder Win32 e contatori distinti per scansione, 2D e viewer. Non usare file reali come fixture di segreti. (FR-004–FR-007; SC-003–SC-005)

### Implementazione

- [X] T017 [US2] Dopo T013, modificare `src-tauri/crates/meshcatalog-core/build.rs` e `src-tauri/crates/meshcatalog-core/src/dropbox/oauth.rs`: in `build.rs` abilitare il fallback solo con `PROFILE=debug` tramite un cfg Rust dedicato, dichiarato con `cargo:rustc-check-cfg`; usare lo stesso esito nel resolver runtime. In ogni altro caso la release usa solo `MESHCATALOG_DROPBOX_CLIENT_ID` compilato da env di processo, senza lookup runtime/CWD/parent o fallback `.env` in compilazione. Tracciare le variabili che cambiano output per non riusare un ID precedente da Cargo. Mantenere fallback dev nel solo percorso di sviluppo e build/test core senza credenziali. (FR-004, FR-005)
- [X] T018 [US2] Dopo T014/T017, verificare e riusare lo stesso resolver per connessione e refresh in `src-tauri/src/scanner_service.rs` e `src-tauri/src/lib.rs`; cambiare il wiring solo se necessario. Conservare redirect loopback `http://localhost:53682/callback` e scope attuali (`account_info.read files.metadata.read files.content.read`), PKCE S256/state, IPC, ruoli di `src-tauri/crates/meshcatalog-core/src/dropbox/reqwest_client.rs` e `src-tauri/crates/meshcatalog-core/src/dropbox/secret_store.rs`. Dati di sessione separati, prodotti dopo consenso, mai input del build/installer. Riuso DPAPI locale per la sessione. (FR-004, FR-005, FR-007)
- [X] T019 [US2] Creare `src-tauri/scripts/build-windows-release.ps1` per build locked NSIS x64 dalla root in un comando, senza accettare output vecchi. Il driver PowerShell usa `MESHCATALOG_DROPBOX_CLIENT_ID` di processo o, solo se assente, legge la stessa chiave dal `.env` della root senza eseguirlo. Rifiuta valori vuoti. Solo il valore pubblico arriva alla compilazione; niente lookup runtime nella release.
- [X] T020 [US2] Dopo T014/T018, riusare il percorso di errore/ripresa in `src/App.tsx` e `src/components/SourceSidebar.tsx`; correggere solo regressioni dimostrate da T014. Nessun pannello Client ID, nuovo IPC o cambio alla catalogazione. Rieseguire `tests/dropbox_connector_ui.test.mjs`, T013 e i mock core; il preflight PowerShell e OAuth reale restano nei gate nativi. (FR-004, FR-007)

## Fase 5 — US3: riconoscere MeshCatalog in Windows (P2)

**Verifica indipendente:** tre superfici sul PC personale.

### Test prima del codice

- [X] T021 [US3] Definire in `quickstart.md` il confronto setup/Start/taskbar con il master, inclusa cache Windows.
- [X] T022 [P] [US3] Aggiungere in `tests/windows-branding-config.test.mjs` un controllo portabile: bundle e `installerIcon` puntano alle risorse MeshCatalog previste, ICO con taglie multiple e file realmente presenti. Questo controllo non attesta le tre superfici native. (FR-003)

### Implementazione

- [X] T023 [US3] Dopo T021/T022, approvare e tracciare il master originale in `src-tauri/icons/meshcatalog-master.png`; verificare paternità e diritti, poi generare ICO multirisoluzione e PNG con `npm run tauri -- icon src-tauri/icons/meshcatalog-master.png` e aggiornare `src-tauri/icons/icon.ico` e `src-tauri/icons/icon.png`. (FR-003)
- [X] T024 [US3] Dopo T010/T011/T023, collegare bundle, PE/finestra e `installerIcon` in `src-tauri/tauri.conf.json`; mantenere il collegamento Start sul PE con l'icona approvata. Eseguire T022 e lasciare la verifica Esplora file/Start/taskbar a T030. (FR-003, SC-002)

## Fase 6 — Integrazione e gate di rilascio, senza pubblicare

- [X] T025 Documentare in `README.md` build personale, prerequisiti, dati e prove sul PC host.
- [X] T026 Dopo tutte le storie, eseguire il gate WSL2 prescritto in `specs/005-windows-installer/quickstart.md`: `npm ci`, `npm test`, `npm run build`, `cargo fmt --manifest-path src-tauri/Cargo.toml --all --check`, `cargo clippy --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --all-targets -- -D warnings`, `cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core`. Dopo preparazione cache, test senza servizi live, account, `.env` o GUI Linux. Registrare esiti e correggere fallimenti. (Costituzione V)
- [X] T027 Dopo T026, eseguire peer review `ponytail-review` sul diff contro `AGENTS.md`, `.specify/memory/constitution.md`, `specs/005-windows-installer/contracts/release-windows.md` e `specs/005-windows-installer/quickstart.md`. Chiudere i rilievi su scope percorsi, mantenimento dati, rami NSIS, isolamento App Key e invarianti I–V; rieseguire i check interessati prima del nativo. (FR-005, FR-006, FR-008)
- [ ] T028 Dopo T027, su host Windows NTFS locale fuori Dropbox eseguire `npm ci`, `cargo test --locked --manifest-path src-tauri/Cargo.toml --workspace --target x86_64-pc-windows-msvc` e `npm run tauri -- dev --target x86_64-pc-windows-msvc -- --locked`; chiudere il dev. Eseguire `src-tauri/tests/windows_release_preflight.tests.ps1` con input sintetici. Registrare in `specs/005-windows-installer/quickstart.md`. (FR-004, FR-005, FR-008; Costituzione V)
- [ ] T029 Dopo T028 generare il solo NSIS 1.0.0 x64 currentUser col driver, registrare SHA-256 e metadati in `quickstart.md`.
- [ ] T030 A: installare, avviare da Start, controllare icone e ricerca locale sul PC personale.
- [ ] T031 B/C: verificare aggiornamento in-place, disinstallazione e reinstallazione con conservazione integrale dello stato (DB schema 11, miniature, config, override, DPAPI).
- [ ] T032 D: annullamento e ripresa, verificare i rami WebView2 senza rimuovere il runtime.
- [ ] T033 F/G: Dropbox installato, sessione e sync, zero byte idratati e zero mutazioni alle sorgenti.
- [ ] T034 E: audit setup e cartella installata prima di OAuth, niente `.env`, credenziali o prerequisiti inattesi.
- [ ] T035 Registrare A–G sullo stesso hash in `quickstart.md`; chiusura §5.2 solo dopo prove positive. Nessuna pubblicazione.

## Dipendenze e parallelismo

- T001 → T002 → T003/T004 → storie. Non anticipare codice rispetto alle prove della relativa storia.
- **US1:** T005/T006/T007 in parallelo; quindi T008 → T009 → T010 → T011; T012 chiude il percorso locale. Le prove definitive arrivano solo dopo il gate condiviso.
- **US2:** T013/T014/T015 in parallelo dopo le fondamenta; T016 dopo T005. T017 alimenta T018/T019, su file distinti. T020 dopo T018; non cambiare `src/App.tsx` insieme a T012. L'integrazione con l'installer usa T009–T011.
- **US3:** T022 può partire durante US1/US2; T021 attende T016 perché entrambi scrivono nel quickstart. T023 può procedere mentre si chiude OAuth; T024 modifica la stessa config di US1 e attende T010/T011.
- Gate: T025 → T026 → T027 → T028 → T029 → T030 → T031 → T032 → T034 → T033 → T035.
- US1, US2 e US3 vanno verificate insieme sullo stesso setup personale.

## Tracciabilità — 14/14 ID con task e prova

| ID | Task di consegna o controllo | Prova di accettazione |
|---|---|---|
| FR-001 | T003, T005, T008–T011, T019, T025, T029 | T030–T032 + registro T035 |
| FR-002 | T006, T008–T009, T012 | T030–T031: Start, versione, indicizzazione/ricerca offline |
| FR-003 | T021–T024 | T029–T030: metadati e tre superfici reali sul PC |
| FR-004 | T013–T019 | T028–T029, T033: preflight e OAuth/sync da installata |
| FR-005 | T013–T019 | T034: audit contenuto e DPAPI locale; T027: provenienza e wiring |
| FR-006 | T004–T005, T007, T009–T011, T016 | T030–T033: conservazione, sola lettura, guard/2D/3D/tassonomia |
| FR-007 | T005, T010–T011, T014, T016, T020 | T032–T033: annullamento, errore prerequisito, offline/negazione Dropbox e retry |
| FR-008 | T002, T015, T019, T025, T027–T029 | T030–T035: setup e audit sul PC |
| SC-001 | T005–T012, T025, T029 | T030/T031: Start, in-place e reinstallazione |
| SC-002 | T021–T024 | T030: 3/3 icone sul PC |
| SC-003 | T013–T020 | T033: sync sul PC, 0 configurazioni manuali; T034: 0 `.env`/credenziali |
| SC-004 | T004–T005, T007, T010, T016 | T030–T033: 0 mutazioni, 0 byte idratati, 0 byte asset 2D |
| SC-005 | T005, T011, T014, T016, T020 | T032/T033: ripresa, mock e ispezione |
| SC-006 | T002, T029 | T035: un registro host e audit |

Copertura documentale: **8/8 FR e 6/6 SC**. Nessuna prova del candidato è attestata da questo elenco.
