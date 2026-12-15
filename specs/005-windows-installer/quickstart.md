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

**T028–T029 — Eseguiti sul PC personale**, test workspace e avvio dev su `5010193`, setup finale su `b0bfdc7`, NTFS, Windows 11 Pro x64 build 26300, WebView2 158.0.4370.61, Node 26.13.0 LTS. Passati npm ci, preflight PowerShell con stub e workspace MSVC (231 superati, 0 falliti, 2 ignorati: renderer GPU e timeout lungo). Finestra dev responsiva, chiusura normale, CLI uscita 0. Driver eseguito con successo: setup NSIS per utente corrente, versione 1.0.0, 7.556.481 byte. Stub NSIS PE32, applicazione PE32+ x86-64. Verificate le sei risorse icona su entrambi i PE (16/24/32/48/64/256). Lo script NSIS generato include come payload solo il PE applicativo.

## 3. Prove sullo stesso setup

**Prima e dopo ogni transizione, prima di riaprire l'app**, confrontare localmente inventario e hash relativi dell'intera `%LOCALAPPDATA%\MeshCatalog` a programma chiuso, inclusi DB, WAL/SHM se presenti, miniature, config, dati WebView e sessione DPAPI (solo confronto opaco, mai decifrare né riportare i contenuti). Se cambiano per opera del setup, fermarsi. Dopo ogni avvio verificare semanticamente la stessa voce, override, preferenza, miniature e connessione; apertura normale può cambiare WAL e cache. Schema 11 prima e dopo, usando diagnostica in sola lettura. Non avviare una scansione per ricostruire lo stato.

- **A — Installazione.** Verificare metadati x64 e versione, cartella `%LOCALAPPDATA%\Programs\MeshCatalog`, singola registrazione e collegamento. Avviare da Start, verificare versione e ricerca locale anche offline. Confrontare setup in Esplora file, Start e taskbar con il master: nessun simbolo generico. Se la cache icone è obsoleta controllare le risorse PE e ripetere la verifica visiva.
- **B — In-place.** Chiudere l'app e rilanciare il setup sopra la copia installata. Verificare sostituzione diretta senza avviare la disinstallazione, senza doppioni, con i controlli dati sopra. Annotare se si è provata la stessa versione, senza chiamarla prova tra versioni diverse.
- **C — Disinstallazione e reinstallazione.** Da Impostazioni rimuovere solo MeshCatalog. Controllare subito assenza di binari, Start e registrazione e presenza integrale dei dati. Reinstallare, confrontare nuovamente e avviare.
- **D — Ripresa.** Annullare prima della copia, verificare che nulla risulti completato e ritentare. Controllare staticamente i rami percorso non sicuro, copia fallita, file in uso ed errore WebView2. Se il runtime è presente non eseguire il caso assente: nessun download richiesto. Se manca davvero, verificare acquisizione, eventuale errore e ripresa.
- **E — Contenuto.** Prima di OAuth ispezionare staging, file installati, risorse e provenienza degli input: nessun .env, token, segreto, DB o sessione preconfezionata. Controllare dipendenze PE e licenze. Non confondere lo stato personale preesistente con il pacchetto.
- **F — Dropbox.** Da Start e senza variabile di sviluppo né .env installato, verificare la sessione esistente e sincronizzare una cartella di prova via API. Solo se scollegato: consenso nel browser e sincronizzazione. Non revocare una sessione valida per il test; usare i mock per negazione, offline e retry.
- **G — Sorgenti.** Sul PC personale non aggiungere fixture al catalogo. Confrontare lo stato di segnaposto esistenti solo via metadati Win32. Monitorare mutazioni, aperture file nella radice Dropbox e rete separando sync da navigazione 2D. Fermare le anteprime dopo la sincronizzazione se il rendering automatico è attivo. Gli attributi da soli non dimostrano il conteggio dei byte.

### Esito sul PC personale — T030–T035

Il setup iniziale si fermava prima della copia: il comando NSIS `GetFullPathName` restituiva una stringa vuota per la destinazione non ancora creata. Riprodotto con una sonda locale; `b0bfdc7` usa il controllo lessicale Win32, senza rimuovere i controlli su antenati, reparse e handle. Quattro test configurazione/icone superati. Ripetute le prove sotto con il solo setup corretto.

| Host | SHA-256 setup 1.0.0, 7.556.481 byte | A–D | E–F | G |
|---|---|---|---|---|
| Windows 11 Pro x64 26300, WebView2 158.0.4370.61 | `c560232dbb265ae98d70e1e61ffce6420dff329ee835b2f650f20f0fbbb3aa33` | PASS | PASS | PASS |

- **A/D.** Prima della copia: annullamento dalla pagina di benvenuto, nessuna directory binari, registrazione o collegamento. Rilancio dello stesso file, uscita 0. Installazione per utente, versione 1.0.0 confermata. Setup non firmato, nessuna modifica alle protezioni. Runtime presente e lasciato intatto; il ramo assente è stato ispezionato, non eseguito. Avvio dal collegamento di Start, finestra responsiva, ricerca con e senza risultati e ripristino del conteggio. Icona verificata 3/3 tramite Shell per setup e collegamento, e riscontro visivo della taskbar.
- **B/C.** Setup sopra 1.0.0 senza disinstallare (non è una prova fra versioni diverse), poi disinstallazione e reinstallazione. Codice 0 per tutte le operazioni. Verificata la rimozione di cartella binari, registrazione e collegamento; alla fine una sola voce Start funzionante. Prima di ogni riapertura, inventario relativo e SHA-256 di tutti i file app-data identici a quelli rilevati a programma chiuso immediatamente prima della transizione, inclusi DB/WAL/SHM, config, miniature e DPAPI. Nessun override personale presente: persistenza di un override non vuoto coperta dal test core, senza introdurre dati nel catalogo.
- **E.** Un solo payload PE nello script generato; installati solo applicazione e disinstallatore. Nessun .env, database o file di sessione nel pacchetto. Byte del PE installato identici all'output di build salvo il marcatore Tauri documentato `UNK → NSS`. Verificati risorse, input di build, assenza di assegnazioni di credenziali e chiavi private nei prodotti e dipendenze PE di sistema. Nessuna libreria aggiunta, template e icona originali. WebView2 di sistema.
- **F.** Sessione reale riusata dopo la reinstallazione, elenco remoto ottenuto via API senza nuova configurazione, selettore chiuso senza aggiungere sorgenti. Sincronizzazione incrementale della sola sorgente esistente completata in passata 1: avanzamento della data di scansione, stato finale pronto. Interrotta deliberatamente la passata 2 all'avvio, prima dei render; non è una rigenerazione completa delle anteprime. Impostazione di rendering personale lasciata invariata. Nessuna revoca o lettura dei token.
- **G.** Due esecuzioni per distinguere rete e accessi file. ETW Kernel-File filtrato su app e WebView: zero aperture nel percorso Dropbox durante sync e ricerca 2D; Kernel-Network: attività durante le richieste API, nessun evento attribuito ai processi osservati durante la ricerca 2D. Monitor ricorsivo sulla radice residente: zero mutazioni o errori. Su 121 segnaposto Online-Only controllati solo con metadati Win32: stato, dimensioni e data invariati. Zero byte idratati attribuibili all'app nelle finestre osservate. Nessuna sorgente di prova registrata.
- **Chiusura.** Confronto finale a programma chiuso su copie coerenti di DB/WAL/SHM: `PRAGMA integrity_check = ok`, schema 11, nessun modello o file iniziale perso, stessa sorgente. Config e intera cache miniature identiche. Sessione DPAPI aggiornata dopo l'accesso Dropbox e riutilizzata. Backup temporaneo, incluse miniature, verificato e rimosso solo al termine. Applicazione lasciata installata e chiusa.
