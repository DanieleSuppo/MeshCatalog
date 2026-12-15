# Quickstart — Prove di release Windows 10/11 x64

**Stato:** procedura da eseguire dopo l'implementazione. Nessuna prova Windows eseguita o attestata in questa fase.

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

Su **host di build Windows**, clone pulito su NTFS locale fuori Dropbox, nessun `.env` di progetto. Installare Node LTS `>=22.12.0`, toolchain MSVC x64, Visual Studio C++ Build Tools, Windows SDK e WebView2 per test nativi. Il maintainer imposta in modo esplicito solo `MESHCATALOG_DROPBOX_CLIENT_ID` (App Key pubblica registrata; non `App Secret`) nell'ambiente del processo. Eseguire il preflight del packaging prima della build; ripetere a parte con variabile rimossa e solo spazi, atteso stop prima di ottenere un candidato. Non confondere gli artefatti rimasti da build precedenti con output nuovi.

```powershell
npm ci
cargo test --locked --manifest-path src-tauri/Cargo.toml --workspace --target x86_64-pc-windows-msvc
npm run tauri -- dev --target x86_64-pc-windows-msvc -- --locked
# Dopo aver chiuso il dev: driver previsto dall'implementazione.
& .\src-tauri\scripts\build-windows-release.ps1
# Il driver, dopo il preflight, invoca:
# npm run tauri -- build --target x86_64-pc-windows-msvc --bundles nsis -- --locked
```

Controllare output NSIS dal log CLI, dipendenze PE x64 e CRT statico (es. `dumpbin /DEPENDENTS` su host di build), metadati `1.0.0`, risorse ICO e prerequisiti. Produrre una baseline interna `0.9.0` da un secondo checkout isolato dello stesso commit. Prima del preflight sostituire solo la versione app in `package.json`, nelle due voci radice di `package-lock.json`, in `src-tauri/tauri.conf.json` e nelle voci `meshcatalog-app` di `src-tauri/Cargo.toml` e `src-tauri/Cargo.lock`. Creare un commit locale non pubblicato, verificare diff limitato alle versioni e checkout pulito, poi rieseguire lo stesso driver con output separato. Verificare versione `0.9.0` in PE, installazione e app, stessa identità, schema 11 e stesso contratto installer; conservare hash e commit/config. Non pubblicarla. Congelare il candidato finale dopo eventuale firma, verificare `Get-AuthenticodeSignature` e `Get-FileHash -Algorithm SHA256` sui rispettivi file. Usare lo stesso SHA-256 finale in ogni prova. Controllare il candidato con provenienza GitHub/download come in release, mantenendo il Mark-of-the-Web per gli avvisi; non sbloccare il file per far passare il test.

## 2. Matrice Windows — ripetere su entrambi i sistemi

Usare snapshot distinti **Windows 10 x64** e **Windows 11 x64**. Registrare edizione, build, account standard, versione WebView2 e stato protezioni di default. Le VM pulite non contengono MeshCatalog/app-data, repository, strumenti di sviluppo o client Dropbox. Copiare solo artefatti di test e fixture sintetiche. Rete off/on mediante la VM, senza cambiare protezioni Windows.

| Prova | Passi | Atteso |
|---|---|---|
| A — Pulita offline (FR-001–003, SC-001/002/004) | Con WebView2 presente e rete disconnessa, avviare setup. Cercare MeshCatalog in Start, avviare, aggiungere una fixture residente e cercare un nome univoco. Osservare icone setup/Start/taskbar, versione, cartella binari e root dati. Registrare eventuali avvisi. | Avvio `1.0.0`, ricerca riuscita, 3 icone riconoscibili, nessuna dipendenza aggiuntiva o rete dell'installer, nessuna protezione alterata. |
| B — Disinstalla/reinstalla (FR-006, SC-001/004) | Da A completata, terminare scansioni, registrare voce cercabile, override e un'impostazione non di default (es. toggle cloud RAM), poi chiudere. Disinstallare via Windows. Osservare rimozione binari/Start e presenza della root dati. Reinstallare il candidato e cercare la voce con rete ancora disconnessa. | Stessi dati e override senza nuova scansione, configurazione o copia manuale; schema 11, nessuna opzione di pulizia app-data. Ripristinare il toggle a `false` prima delle prove Dropbox. |
| C — Sostituzione diretta (FR-001/006/008, SC-001/004/006) | Da snapshot pulito installare `0.9.0` interna, popolare fixture e preferenze, registrare PE/versione/hash binario e registrazione. Chiudere. Lanciare solo `1.0.0`; usare il percorso in-place senza prima eseguire un uninstaller. Controllare log/traccia di processo e binario/registrazione finali. | Stesso percorso, una installazione e uno Start, nessun percorso uninstall, binario cambiato a `1.0.0`, voce e preferenza presenti senza scansione o riconfigurazione. |
| D — Annullamento (FR-007, SC-005) | Da snapshot pulito annullare una volta il setup prima della copia. Verificare che non abbia segnalato successo; rilanciare lo stesso file. | Secondo tentativo riuscito; nessuna modifica alle sorgenti. |
| E — WebView2 assente/retry (FR-001/007, SC-005) | Usare snapshot separato con runtime **realmente assente** per utente e macchina, confermato con rilevazione Microsoft; non simulare con chiavi di registro modificate o browser Edge rimosso. Impedire download disconnettendo la rete, avviare e registrare il messaggio. Ricollegare, rilanciare lo stesso file, poi avviare e ripetere ricerca locale offline. | Prima esecuzione non completa; messaggio WebView2 con indicazione di ritentare; download dal fornitore e secondo tentativo positivi; poi uso locale offline. Non contare lo scenario come superato se non si dispone dell'immagine con runtime davvero assente, anche su Windows 11. |
| F — Dropbox pronto e recupero (FR-004/007, SC-003/005) | Dalla release installata pulita senza client Dropbox, con rete, negare una volta il consenso e verificare stato scollegato e ricerca locale. Riprovare e autorizzare con account di prova; selezionare e sincronizzare cartella remota sintetica. Provare anche irraggiungibilità con rete off da profilo scollegato, risposta recuperabile e ripresa. | Sync e modello visibile su entrambi gli OS, zero configurazione manuale del connettore, accesso locale in caso di errore, nessun dato di sessione nell'evidenza. |
| G — Online-Only e regressioni (FR-006, SC-004) | Solo in snapshot distinto installare il client Dropbox di prova; creare un placeholder reale Online-Only, controllarne attributi/tag via soli metadati. Con auto-render cloud disattivato, sincronizzare sorgente API e scansionare la sorgente locale. Terminata la sync, selezionare, filtrare, cercare in IT/EN e scorrere in 2D; tracciare separatamente traffico, idratazione, frame e aperture (es. ETW/strumenti host). Aprire 3D esplicitamente su fixture residente e provare annullamento su mesh remota separata. | Placeholder invariato e zero byte idratati, zero byte di asset durante 2D, viewer attivo solo su azione. Regole, override, rendering GPU e target frame `<16 ms` verificati. Non contare il traffico di sync o viewer come traffico di navigazione. |

Per A–G confrontare inventario, nomi, hash e metadati dei **soli file residenti** delle sorgenti prima/dopo. Per i placeholder rilevare soltanto metadati Win32 e correlare I/O/traffico al percorso e ai processi, senza aprire il contenuto per verificarlo. Misurare un intervallo 2D senza sync in background, distinto dalla fase di scansione. Per B/C verificare `PRAGMA user_version=11` sulla copia di prova con app chiusa e accesso in sola lettura (oppure tramite test nativo); non confrontare byte WAL come requisito. Se su una protezione standard l'esecuzione risulta bloccata, registrare il blocco e non aggirarlo.

## 3. Audit e registrazione degli esiti

Verificare inventario di sorgenti dichiarate, staging bundle e file installati **prima di OAuth**. Controllare risorse PE, bundle frontend, installer e allegati: solo App Key pubblica tra i dati di registrazione, zero `.env`, segreti, token, configurazioni/account preinstallati. Usare ispezione di contenuto e provenienza, non solo il nome dei file; redigere eventuali match. Provare che non compaiono DB/config già popolati o sessioni distribuite. Fare inventario delle componenti incluse, delle licenze permissive/notices e dei soli prerequisiti di sistema; controllare assenza di toolchain e download extra. Dopo OAuth verificare solo presenza e collocazione locale dell'eventuale store DPAPI, non leggerlo.

Registrare due righe di matrice complete, una per OS, e un audit sul medesimo hash:

| SHA-256 e versione | OS/build x64 | Prerequisito + rete | Prove A–G/esiti | Predecessore/hash | Avvisi, prove redatte e misure |
|---|---|---|---|---|---|
| Da registrare | Windows 10 | Da registrare | Non eseguite | Da registrare | Da registrare |
| Da registrare | Windows 11 | Da registrare | Non eseguite | Da registrare | Da registrare |

Audit contenuto/licenze: **non eseguito**. Note release: riportare esito firma, hash, prerequisito condizionale e avvisi realmente osservati. Qualsiasi obbligo mancante/fallito (inclusi App Key non valida, VM senza runtime indisponibile, installazione bloccata o prova di sostituzione con sola versione identica) blocca la pubblicazione. Correggere, rigenerare se il binario cambia e rieseguire la matrice sul nuovo hash.
