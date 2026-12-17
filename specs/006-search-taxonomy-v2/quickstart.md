# Collaudo 006 — Procedura ed evidenze di chiusura

Procedura di collaudo ed evidenze consolidate di chiusura della milestone `006-search-taxonomy-v2`. Riferimenti: [criteri](spec.md), [stato e indici](data-model.md), [contratto](contracts/search-catalog.md).

## Preparazione e gate

WSL2, Rust stable, Node LTS ≥22.12.0, lockfile del progetto. Dalla radice:

```bash
export GIT_BRANCH_NAME=006-search-taxonomy-v2 SPECIFY_FEATURE_DIRECTORY=specs/006-search-taxonomy-v2
npm ci
cargo fmt --manifest-path src-tauri/Cargo.toml --all --check
cargo clippy --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --all-targets -- -D warnings
cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core
npm test
npm run build
```

Controllare in particolare `foundation_db`, `installer_state_tests`, `foundation_contracts`, `m3_taxonomy_classifier_tests`, `m3_bilingual_search_and_facets_tests`, `m3_overrides_and_backfill_tests`, `fts5_perf_50k_tests`, anti-idratazione, ZIP, M4 e test UI di ricerca, scroll e client. Eseguire la peer review del diff prima del gate nativo.

Windows 10/11, utente di collaudo isolato, NTFS locale fuori Dropbox, MSVC x64, WebView2, Visual Studio C++ Build Tools, Node come sopra. Non usare dati reali né installare una vecchia build sopra un catalogo aggiornato. In PowerShell dalla radice:

```powershell
npm ci
cargo test --locked --manifest-path src-tauri/Cargo.toml --workspace --target x86_64-pc-windows-msvc
npm run tauri -- dev --target x86_64-pc-windows-msvc -- --locked
```

## Corpus e riferimento congelato

1. Prima di misurare, predisporre in fase di implementazione un generatore **di test** deterministico e un manifesto sintetico, non un’importazione nell’app. Usare lo stesso input sulle due build. Riprendere la distribuzione M3 su 128 rami, 80 pack distinti per ramo (10.240 modelli di fondo), almeno due parti per pack, più i casi sotto. Nomi numerati a larghezza fissa, alternare per indice modulo 5 eroe Fantasy, parete Sci-Fi, busto nano, vassoio e porta medievale. Separare i casi mirati in sottoalberi senza parole delle query nei prefissi neutri. Prevedere due sorgenti, archivio con membri, immagine sfusa, elementi con e senza impronta, metadati remoti sintetici. Verificare il numero reale di modelli dopo il raggruppamento M3. Non simulare la nuova FTS con risultati precompilati.
2. Annotare prima della baseline per ogni richiesta completa e vista: chiavi logiche di **tutti** i positivi noti, negativi, precedenze, totali e conteggi per opzione. Usare chiavi del manifesto (sorgente, pack, membro) indipendenti dai rowid, con mappa esplicita per le rinomine; nessuna etichetta derivata dai risultati del motore. Fissare seed, ordine, limiti, macchina, build, condizioni di cache e correzioni. Non includere nel repository database, token, percorsi o tracce private.
3. **A**: build separata `e393be2`, scansione completata, schema 11, correzioni già applicate. Registrare risultati e chiudere l’app prima di conservare una copia coerente dei soli dati sintetici di prova. **B**: aprire lo stesso catalogo con la nuova build; navigare durante il backfill, attendere il completamento senza reimportare, quindi misurare. **C**: reindicizzare gli stessi dati senza cambiare correzioni o contenuti, attendere la convergenza e ripetere. Provare gli spostamenti separatamente per non alterare il confronto. Non usare `055c163` come baseline.

## Matrice minima preannotata

Ogni testo separato da punto e virgola è una richiesta distinta, ripetuta in **entrambe** le viste e in A/B/C. Annotare anche i casi globali comuni sull’intero fondo, non solo ricerche selettive.

| Ambito sintetico | Testi | Attese B/C |
|---|---|---|
| US1: `BlueDragon`, kit con `DragonWing`, torre in `Dragon Valley`, cavaliere Fantasy, parete Dragon’s Rest | `drago`; `draghi`; `dragon`; `Fantasy` | Ordine soggetto → parte → raccolta; cavaliere e parete non diretti per drago; Fantasy include il cavaliere. In File, solo la parte pertinente del kit. |
| US1: `IceWizard`, `DwarfKing`, `GoblinScout`, cavaliere Fantasy | `wizard`; `mago`; `nano`; `dwarf`; `goblin` | Primo il soggetto giusto, nessun altro per solo tema. |
| US1: tre varianti 32/75 mm della spec | `blue dragon 32mm`; `AB007`; `AB008`; `bluedragon` | Due a 32 mm; codici distinti, originali leggibili; riconoscere la forma concatenata. |
| US1: solo cavaliere Fantasy | `drago`; `wizard`; `ZZZ999999` | Zero diretti; niente suggerimenti automatici. Per drago clic esplicito, sezione separata col cavaliere e totale diretto immutato. Nessuna espansione del codice. |
| US2: `Resina/Dragon’s Rest/Città/Wall/32mm/Hollow` | `Dragon’s Rest`; `Dragon's Rest`; `dragon` | Studio e filtro trovano la parete; ultimo testo zero. Scenario, resina, 32 mm, motivazione corretta, non creatura né pre-supportata. |
| US2: Guard, Scout e codice isolato della spec | `OPR`; `One Page Rules`; `OnePageRules`; `OPR-12` | Unico studio per Guard e Scout, mai il codice isolato nel filtro; codice reperibile. |
| US2/4: `Hollow`, `Hollow/Presupported`, varianti opposte | `già supportato`; `senza supporti` | Verificare anche filtri: Hollow solo senza stato, secondo pre-supportato, terzo misto; nessuna falsa prova da Hollow. |
| US3: sottoalbero con almeno 193 omonimi `Città` Fantasy, due scale selezionate e Scenario, sorgente fissata | `città fantasy`; `CITTA fantasy` | Stessi id ordinati su ≥3 pagine da 96, nessun intruso; duplicare controlli fuori ambito e con categoria incompatibile. |
| US3: sola immagine sfusa `Dragon’s Rest/Wall.png` | `Dragon’s Rest`; `Wall`; `dragon` | Solo in File per i primi due testi; zero per il terzo. Nessun tag né contributo al filtro o al conteggio autore. |
| US3: pack `Ranger` con due file e categoria Miniatura | `Ranger`; `SpadaUnica` | Totali e conteggi Miniatura (Modelli/File) 1/2 e 1/1 rispettivamente; nessun fratello sul nome esclusivo. |
| Globale e filtri | `pupazzetti fantasy`; `scenari fantascienza`; `fantasy`; `resina`; `dragon` con filtro incompatibile | Congiunzioni e dizionario M3, query frequenti e zero filtrato. |
| US4: pack corretto privo di termini letterali relativi ai tag | `horror` aggiunto; `fantasy` escluso | Presenza e assenza coerenti con override anche in conteggi e File. |

## Prove complementari

- **SC-002/003**: controllare anche conflitto `Resina/FDM_Terrain`, studio ignoto, titolo solo tecnico e immagine sfusa. Percorrere due volte tutte le pagine e una oltre la fine; confrontare la concatenazione con l’ordine completo annotato e ogni conteggio disgiuntivo. Cambiare vista e tornare; cancellare testo, provare spazi e punteggiatura con filtri, poi azzerare i filtri. Verificare ritorno alle cartelle e all’ordine ordinario. Simulare risposta tardiva di affinità, cambio ambito, nuova revisione con diretto, errore e offset oltre l’ultima pagina: nessuna contaminazione dei diretti.
- **SC-004**: includere versione 0 e 3, FTS obsolete di entrambi i tipi e una sorgente di sole immagini sfuse. Interrompere fra batch e simulare errore nel batch, riaprire, verificare ripresa e seconda apertura senza lavoro. Confrontare B/C per classificazioni, insiemi, conteggi, appartenenze e ID delle copertine. Correggere anche durante il backfill. Spostare o rinominare **esternamente** pack e ZIP sintetici con impronta verificata, ripetere la scansione; verificare anche identità Dropbox simulata. Provare segnaposto ancora presente, impronta acquisita successivamente e sparizione prima della verifica con omonimo. Atteso 100% di conservazione nei casi garantiti, zero trasferimenti incerti.
- **SC-006**: isolare aggiornamento semantico e navigazione da sync e passate grafiche. Su Windows osservare I/O del processo, traffico e stato Online-Only prima/dopo; integrare con ispettore simulato per radice, antenato, elemento, bit recall/offline, tag sconosciuti, junction e errori. Mai aprire contenuti per misurare lo stato. Cercare, filtrare, richiedere affinità, scorrere e selezionare senza attivare il viewer. Attesi 0 byte Dropbox, 0 accessi protetti o scritture sulle sorgenti, 0 variazioni pack/copertine, 0 contesti WebGL o parsing di geometrie nelle schede.

## Verbale e soglie

Per riga registrare fase, build, macchina, vista, richiesta, primi 20 id ordinari ordinati (anche `[]`), entrambi i totali, conteggi, positivi noti e ritrovati, durata visibile. Misurare in WebView2 dalla conferma della richiesta al primo frame con pagina e totali aggiornati o esito vuoto; stesso protocollo in A/B/C, includere attese successive alla conferma. Non sostituire con `queryTimeMs`. Separare lo scorrimento tramite traccia frame.

- **SC-001**: sui casi con positivi, precisione = positivi distinti nei primi 20 / voci effettive nei primi 20 (zero se vuoto); recupero = positivi distinti ritrovati nei primi 20 / tutti i positivi noti. Medie per richiesta, separatamente per vista. B contro A e C contro A: precisione migliora o resta 100%, recupero non cala. Casi senza positivi fuori dalle medie: 100% zero diretti e nessuna affinità automatica. Mai includere suggerimenti.
- **SC-005**: per ogni vista in B e C, almeno 95% delle richieste, inclusi esiti vuoti, in meno di 100 ms; obiettivo di scorrimento <16 ms/frame. Riportare anche gli scostamenti, senza compensare una vista con l’altra. Tutte le precedenze, attribuzioni, sequenze e verifiche di integrità delle altre prove devono passare.

## Esito verifiche e chiusura (2026-12-17)

- **Gate automatici WSL2 (`1ef7ee0`, `e3c3cdc`, `35ba431`)**: superati `npm ci`, `cargo fmt --all --check`, `cargo clippy --locked -p meshcatalog-core --all-targets -- -D warnings`, `cargo test --locked -p meshcatalog-core` (`246` superati, `2` ignorati), `npm test` (`90/90`), `npm run build` e `ponytail-review` (rilievo medio su stati di supporto opposti risolto e coperto da test bidirezionale). Confronto automatico `A/B/C` eseguito sul corpus sintetico di `10.466` modelli / `20.929` file (`60` richieste × `2` viste): `Precision@20` `80,27% → 100%` (Modelli) e `80,28% → 100%` (File); `Recall@20` `67,53% → 80,32%` e `68,67% → 80,60%`; parità funzionale `B == C` su `120/120` richieste e `60/60 < 100 ms` nel core.
- **Gate nativo Windows 11 x64 (`35ba431`, NTFS locale fuori Dropbox `C:\Users\dsupp\MeshCatalog\git`, Node `26.13.0`, MSVC `14.44`, Tauri `2.13.1`)**:
  - `cargo test --locked --manifest-path src-tauri/Cargo.toml --workspace --target x86_64-pc-windows-msvc` superato sull'intero workspace, inclusi i test nativi di avvio `T034` (`scanner_service.rs`) e il probe WebView2 `thumbnail_webview` (dopo rimozione del manifest di test duplicato in `src-tauri/build.rs`).
  - `npm run tauri -- dev --target x86_64-pc-windows-msvc -- --locked` validato dall'utente sul catalogo personale reale (SSD + Dropbox *Online-Only*): migrazione schema `11 → 12`, backfill semantico v4 offline da solo SQLite senza blocchi UI, pertinenza ricerche bilingui/studi/supporti confermata, **0 byte** scaricati o idratati sui placeholder Dropbox e **0 mutazioni** alle cartelle sorgente.
- **Revisione utente**: omessa per decisione esplicita dell'utente la ripetizione manuale in WebView2 della matrice sintetica `A/B/C` (`MeshCatalog-Fixture006` / worktree `MeshCatalog-A`), già verificata programmaticamente su `120/120` query in `T041`, privilegiando la validazione diretta sull'app e sul catalogo reale.
