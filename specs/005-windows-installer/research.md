# Ricerca — Installer Windows v1.0

## R1 — Bundler e identità

**Decisione:** un solo installer NSIS `.exe` x64 Tauri v2, per utente corrente (`currentUser`), senza updater né MSI. Mantenere `productName` e `identifier` uguali a `MeshCatalog`; fissare lo stesso nome dell'eseguibile installato per installazioni successive. Configurare il target Windows nel bundle, senza introduzione di un secondo progetto.

**Evidenza:** `package-lock.json` fissa `@tauri-apps/cli` 2.12.6; `src-tauri/Cargo.lock` fissa `tauri` 2.12.7, `tauri-build` 2.7.6 e `tauri-utils` 2.10.4. Lo schema della CLI installata (`node_modules/@tauri-apps/cli/config.schema.json`) e `tauri-utils/src/config.rs` dichiarano `bundle.windows.nsis.installMode`, `installerIcon`, `installerHooks`, `template`, `startMenuFolder`, `allowDowngrades` e `mainBinaryName` (quest'ultimo a livello root). Il comando `build … -- --locked` è già documentato nel `README.md`; aggiungere `--bundles nsis`, togliere `--no-bundle`. Vedere [installer Windows](https://v2.tauri.app/distribute/windows-installer/) e [configurazione Tauri](https://v2.tauri.app/reference/config/).

**Alternative:** WiX/MSI non consegna l'unico `.exe` richiesto. `perMachine`/`both` introduce privilegi o scope multipli senza vantaggio. Cambiare identifier a reverse DNS sposterebbe il percorso dati esistente.

## R2 — Separazione dati, disinstallazione e sostituzione

**Decisione:** binari fissi in `%LOCALAPPDATA%\Programs\MeshCatalog`, dati in `%LOCALAPPDATA%\MeshCatalog`. Un solo setup anche per la sostituzione diretta, ad app chiusa.

**T003/T004 — Ispezione:** il [lock CLI 2.12.6](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.12.6/Cargo.lock) fissa [tauri-bundler 2.10.6](https://crates.io/crates/tauri-bundler/2.10.6). In `src/bundle/windows/nsis/installer.nsi`, `.onInit` usa `$LOCALAPPDATA\${PRODUCTNAME}` per currentUser: coincide con `app_local_data_dir()` usata in `src-tauri/src/lib.rs` per il catalogo (migrazioni fino a 011) e `secret_store.rs` per DPAPI. La pagina manutenzione usa `Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCTNAME}` e può eseguire UninstallString. La sezione WebView2 prima di Install legge `pv` EdgeUpdate HKLM/HKCU e scarica se assente. La pagina uninstall permette la cancellazione ricorsiva di `$LOCALAPPDATA\${BUNDLEID}`. Config e hook non eliminano queste pagine e destinazioni: usare template dedicato per il solo PE, senza scelta directory o pulizia dati.

**Alternativa e soglia:** preferire impostazioni native e hook documentati se impongono il contratto. Se il default espone scelta directory, pulizia dati, disinstallazione preliminare obbligatoria o fallisce il contratto WebView2, usare `nsis.template` con copia upstream fissata, licenza/notices e delta minimo tracciato. Rimuovere le opzioni e i rami incompatibili, non rivoltarli in azioni nascoste. Validare percorso canonico e punti di reparse prima di scrivere/rimuovere; rifiutare registrazioni in conflitto anziché accettare un percorso arbitrario. Non introdurre backup automatici, nuovi registri applicativi o migrazioni.

## R3 — WebView2 e prerequisiti

**Decisione:** `bundle.windows.webviewInstallMode` di tipo `downloadBootstrapper`, inizialmente `silent: true`; non impostare `minimumWebview2Version`, che può scatenare update anche con runtime presente. Presenza effettiva rilevata prima della rete; se assente, acquisire e avviare il bootstrapper Evergreen Microsoft. Rilevare di nuovo il runtime prima di pubblicare l'installazione come riuscita. Se download, esecuzione o nuova rilevazione falliscono: messaggio esplicito, stop, ritentare rilanciando lo stesso setup. Se un aggiornamento fallisce nella fase prerequisito, la copia precedente rimane disponibile. Non promettere rollback atomico del filesystem dopo l'inizio della copia.

**Evidenza:** `tauri-utils` 2.10.4 documenta `downloadBootstrapper` con rete, `silent` predefinito `true` e `minimumWebview2Version` con tentativo di aggiornamento. Il comportamento nei rami di errore/retry va verificato sul template generato e sul candidato nativo; se mancante, adattare solo il ramo necessario come in R2. [Distribuzione Evergreen e rilevamento Microsoft](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution#detect-if-a-webview2-runtime-is-already-installed): verificare presenza valida a livello macchina o utente, non quella del browser Edge. Il runtime Evergreen è un prerequisito di sistema Microsoft, non libreria incorporata per parsing/rendering/database né una licenza d'uso a pagamento di MeshCatalog.

**Alternative:** `skip` non installa il runtime; `embedBootstrapper` lo distribuisce ma richiede comunque rete; `offlineInstaller`/`fixedRuntime` distribuiscono il runtime e non sono necessari con il chiarimento B. Nessun download di Visual C++ durante il setup: `build.windows.staticVCRuntime: true` (default documentato nello schema CLI 2.12.6, voce 2.12.0 del changelog), senza `bundleVCRuntime`. Controllare dipendenze effettive e GPU/driver nativi: se il pacchetto richiede un altro download o tool per installare o partire, bloccare la release e correggere il build. Rust, Node, Windows SDK e Build Tools servono solo sulla macchina di build.

## R4 — Versione, icone e firma

**Decisione:** `1.0.0` in manifest Tauri, manifest del binario Rust e `package.json`, sincronizzando i lockfile interessati; non bumpare il crate core solo per il bundle. Versione mostrata da API Tauri `getVersion()` in una superficie UI esistente; nessun nuovo IPC. Nome asset esplicito contenente versione e `x64`. Nessun tag pubblico. Usare un master originale MeshCatalog tracciato e generare ICO multirisoluzione e PNG con `npm run tauri -- icon <master>`; `bundle.icon` e `installerIcon` puntano agli asset approvati. Conservare la stessa icona nel PE da cui si risolve il collegamento Start e nella finestra. Firma Authenticode opzionale: verificare lo stato reale, includere SHA-256 e avvisi osservati nel registro locale, non promettere assenza di SmartScreen.

**Evidenza:** oggi `tauri.conf.json` elenca `icons/icon.ico` e `icons/icon.png`; l'immagine PNG osservata contiene un monogramma, ma prova delle tre superfici, paternità e taglie ICO non attestata. `tauri-build` 2.7.6 `src/lib.rs` seleziona l'ICO da `bundle.icon` e scrive le versioni PE; `tauri-codegen` 2.7.6 `src/context.rs` carica l'icona Windows dalla risorsa dell'app in produzione. Vedere [icone Tauri](https://v2.tauri.app/develop/icons/) e [firma Windows](https://v2.tauri.app/distribute/sign/windows/).

**Alternative:** mantenere stock NSIS/generic, duplicare version string nel frontend o pagare una firma come requisito: nessuna soddisfa o semplifica il contratto. Se una protezione blocca il candidato nelle prove richieste, non cambiarla: fermare la verifica, valutare firma e rigenerare evidenza sul nuovo hash.

Il master `src-tauri/icons/meshcatalog-master.png` è un disegno geometrico originale creato per MeshCatalog (strati isometrici, nessun asset esterno). PNG e ICO derivano dal master con la CLI Tauri fissata.

## R5 — Client ID pubblico, rebuild e confini

**Decisione:** Il driver PowerShell usa `MESHCATALOG_DROPBOX_CLIENT_ID` di processo o, solo se assente, legge la stessa chiave dal `.env` della root senza eseguirlo. Rifiuta valori vuoti. Solo il valore pubblico arriva alla compilazione; niente lookup runtime nella release. Fallback del core solo in sviluppo. Conservare PKCE, callback `http://localhost:53682/callback` e scope attuali. Provare la sync dalla copia installata.

**Evidenza:** `meshcatalog-core/build.rs` legge oggi la variabile o un file di sviluppo e dichiara `rerun-if-env-changed`; `dropbox/oauth.rs` risolve oggi env runtime, `.env` da CWD/parent, poi `option_env!`. Il flusso esistente è Authorization Code PKCE S256 con state e callback loopback; `dropbox/reqwest_client.rs` e `secret_store.rs` possiedono rispettivamente rete e persistenza DPAPI, con trait `DropboxClient`/`SecretStore` e mock già usati nei test. Vedere [guida OAuth Dropbox](https://developers.dropbox.com/oauth-guide). Non si è letto alcun `.env` reale.

**Alternative:** non distribuire `.env` o un pannello Client ID, non introdurre un client secret, un backend o nuove dipendenze OAuth. Non forzare rete o credenziali per lint/test WSL2. Audit del contenuto e della provenienza del build, senza registrare token o stampare eventuali match sensibili; solo l'App Key pubblica è autorizzata tra i dati di registrazione.

## R6 — Licenze e verifica

**Decisione:** nessun cambio a parser/renderer/database; dipendenze e asset nuovi solo se indispensabili, con licenze permissive OSI per codice/librerie e diritti di ridistribuzione verificati per asset. MeshCatalog è MIT; Tauri è MIT/Apache-2.0. NSIS è tool di build con licenza principale zlib; verificare anche licenze dei plug-in/stub effettivamente inclusi e notices prima del rilascio, senza dedurre la conformità dal solo nome NSIS. Windows, driver e WebView2 sono prerequisiti di piattaforma; WebView2 si ottiene dal fornitore e non è redistribuito nel candidato. Il notice esistente riguarda Spec Kit: non equivale a un audit delle dipendenze distribuite. Verificare anche che il candidato non spedisca strumenti di build, toolchain o DLL redistribuibili non previste.

**Alternative:** evitare nuovi parser, servizi e tool proprietari redistribuiti. La prova finale resta nativa: schema/sorgenti locali dimostrano opzioni e integrazione, non esiti Windows, reputazione o trasferimenti reali.
