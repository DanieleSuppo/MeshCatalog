# Quickstart — MeshCatalog sul PC personale Windows x64

**Stato T026:** WSL2, Node 22.24.0: `npm ci`, 89 test frontend e build superati. Rust: fmt, Clippy e 220 test core superati. Preflight PowerShell con stub superato.

**T027:** review indipendente completata. Corretti parser di sviluppo, ordine di rimozione NSIS e riferimenti al precedente perimetro. Prova socket loopback isolata sul PC: 6/6 riaperture con porta esclusiva in entrambe le modalità di chiusura. Non sostituisce il test OAuth Windows. Template con icona compilato tramite makensis con payload sintetico.

## 1. Gate sviluppatore e build

In WSL2, dal commit candidato, preparare cache Cargo/npm da lockfile se necessarie; eseguire i test senza servizi live, account, `.env` o tool GUI Linux:

```sh
npm ci
npm test
npm run build
cargo fmt --manifest-path src-tauri/Cargo.toml --all --check
cargo clippy --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --all-targets -- -D warnings
cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core
```

Con cache pronta, usare `--offline` per i comandi Cargo se la rete è disconnessa; `npm ci` è preparazione, non requisito di rete dei test. Leggere gli esiti delle fixture OAuth con mock, del lookup ID non vuoto/assente, config/DB e regressioni core. Eseguire la peer review richiesta da `AGENTS.md` prima del gate Windows.

## 2. Host personale

Stesso account Windows, clone su NTFS locale fuori Dropbox. Chiudere MeshCatalog (anche dev) normalmente e attendere la fine delle scritture. Prima delle prove fare una copia di sicurezza privata dell'intera directory dati su disco locale protetto fuori dalle sorgenti, senza inserirla nel repo. Non cancellare o azzerare dati per predisporre i test. Non rimuovere WebView2 né disattivare protezioni.

```powershell
npm ci
cargo test --locked --manifest-path src-tauri/Cargo.toml --workspace --target x86_64-pc-windows-msvc
npm run tauri -- dev --target x86_64-pc-windows-msvc -- --locked
# Chiudere la copia dev prima di procedere.
powershell -NoProfile -File .\src-tauri\tests\windows_release_preflight.tests.ps1
powershell -NoProfile -File .\src-tauri\scripts\build-windows-release.ps1
```

Serve la toolchain MSVC x64 con Windows SDK e Node LTS >=22.12.0. Per la build basta l'ultimo comando con dipendenze pronte. App Key pubblica in ambiente oppure nel solo `.env` della root. Niente segreti. Registrare SHA-256 del nuovo setup con Get-FileHash, edizione/build OS, versione WebView2, eventuali avvisi e versione di partenza. Non pubblicare l'artefatto.

**T028–T029 — Eseguiti sul PC personale**, commit `5010193`, NTFS, Windows 11 Pro x64 build 26300, WebView2 158.0.4370.61, Node 26.13.0 LTS. Passati npm ci, preflight PowerShell con stub e workspace MSVC (231 superati, 0 falliti, 2 ignorati: renderer GPU e timeout lungo). Finestra dev responsiva, chiusura normale, CLI uscita 0. Driver eseguito con successo: setup NSIS per utente corrente, versione 1.0.0, 7.557.439 byte. Stub NSIS PE32, applicazione PE32+ x86-64. Verificate le sei risorse icona su entrambi i PE (16/24/32/48/64/256). Lo script NSIS generato include come payload solo il PE applicativo. Questo non attesta la resa visiva, l'audit completo o la conservazione dei dati dopo l'installazione.

## 3. Prove sullo stesso setup

**Prima e dopo ogni transizione, prima di riaprire l'app**, confrontare localmente inventario e hash relativi dell'intera `%LOCALAPPDATA%\MeshCatalog` a programma chiuso, inclusi DB, WAL/SHM se presenti, miniature, config, dati WebView e sessione DPAPI (solo confronto opaco, mai decifrare né riportare i contenuti). Se cambiano per opera del setup, fermarsi. Dopo ogni avvio verificare semanticamente la stessa voce, override, preferenza, miniature e connessione; apertura normale può cambiare WAL e cache. Schema 11 prima e dopo, usando diagnostica in sola lettura. Non avviare una scansione per ricostruire lo stato.

- **A — Installazione.** Verificare metadati x64 e versione, cartella `%LOCALAPPDATA%\Programs\MeshCatalog`, singola registrazione e collegamento. Avviare da Start, verificare versione e ricerca locale anche offline. Confrontare setup in Esplora file, Start e taskbar con il master: nessun simbolo generico. Se la cache icone è obsoleta controllare le risorse PE e ripetere la verifica visiva.
- **B — In-place.** Chiudere l'app e rilanciare il setup sopra la copia installata. Verificare sostituzione diretta senza avviare la disinstallazione, senza doppioni, con i controlli dati sopra. Annotare se si è provata la stessa versione, senza chiamarla prova tra versioni diverse.
- **C — Disinstallazione e reinstallazione.** Da Impostazioni rimuovere solo MeshCatalog. Controllare subito assenza di binari, Start e registrazione e presenza integrale dei dati. Reinstallare, confrontare nuovamente e avviare.
- **D — Ripresa.** Annullare prima della copia, verificare che nulla risulti completato e ritentare. Controllare staticamente i rami percorso non sicuro, copia fallita, file in uso ed errore WebView2. Se il runtime è presente non eseguire il caso assente: nessun download richiesto. Se manca davvero, verificare acquisizione, eventuale errore e ripresa.
- **E — Contenuto.** Prima di OAuth ispezionare staging, file installati, risorse e provenienza degli input: nessun .env, token, segreto, DB o sessione preconfezionata. Controllare dipendenze PE e licenze. Non confondere lo stato personale preesistente con il pacchetto.
- **F — Dropbox.** Da Start e senza variabile di sviluppo né .env installato, verificare la sessione esistente e sincronizzare una cartella di prova via API. Solo se scollegato: consenso nel browser e sincronizzazione. Non revocare una sessione valida per il test; usare i mock per negazione, offline e retry.
- **G — Sorgenti.** Copiare [MeshCatalog005Tetra.stl](fixtures/MeshCatalog005Tetra.stl) in una cartella residente di prova separata prima della misura. Confrontare inventario e hash dei soli file residenti prima e dopo le prove. Su placeholder Online-Only già esistente rilevare solo attributi e tag Win32, mai aprire né calcolare hash. Con rendering cloud automatico spento, tracciare eventi file e rete sul processo app e provider (es. Process Monitor e diagnostica Dropbox), separando scansione, navigazione 2D e viewer esplicito. Controllare nessuna scrittura nelle sorgenti, 0 byte idratati, 0 byte asset durante selezione/ricerca 2D. I soli attributi non provano il conteggio: segnare non verificato se mancano misure.

| Host/build, runtime | SHA-256 e versioni | A–D, dati e icone | E–F, audit e sync | G, byte e mutazioni | Avvisi e note redatte |
|---|---|---|---|---|---|
| Windows 11 Pro 26300, WebView2 158.0.4370.61 | `5c233c672496c3d73bf89c8dafd4efd9a58fefbaee96dcaf901ab8795dc972fd` · 1.0.0 | Non eseguiti | Non eseguiti | Non misurati | — |
