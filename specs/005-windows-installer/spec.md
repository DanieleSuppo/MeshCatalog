# Specifica: distribuzione Windows di MeshCatalog v1.0

**Branch**: `005-windows-installer`\
**Creata**: 2026-12-15\
**Status**: Draft\
**Richiesta**: distribuire MeshCatalog v1.0 con un installer `.exe`, icone proprie e collegamento Dropbox pronto all'uso. Verificare l'installazione pulita su Windows 10 e 11 senza distribuire `.env` o segreti.

## Clarifications

### Session 2026-12-15

- Q: La pubblicazione di MeshCatalog v1.0 deve richiedere un installer `.exe` con firma digitale attendibile per Windows, oppure può avvenire senza firma? → A: La firma è facoltativa. La release ufficiale documenta gli eventuali avvisi Windows attesi e l'installazione deve poter essere completata senza modificare o disattivare le protezioni di Windows.
- Q: Dopo aver scaricato l’installer di MeshCatalog v1.0, l’utente deve poter installare e avviare l’app senza Internet anche se manca WebView2, il componente Windows che mostra l’interfaccia? → A: Internet può servire durante l'installazione solo se manca WebView2. Se il download non riesce, l'installer mostra un errore chiaro e consente di riprovare. Il catalogo locale funziona offline dopo l'installazione.
- Q: Oltre all’installazione pulita, quali prove deve superare MeshCatalog v1.0 per la disinstallazione, la reinstallazione o la sostituzione di una copia già installata? → A: Verificare anche la disinstallazione seguita da reinstallazione e la sostituzione diretta di una copia già installata, senza disinstallazione preliminare. Entrambi i percorsi conservano catalogo e impostazioni e lasciano intatti i file dei modelli.

## Scenari utente e verifiche

### Storia 1 — Installare e avviare MeshCatalog (P1)

Chi usa Windows vuole scaricare la release v1.0, installarla e aprire il catalogo senza preparare un ambiente di sviluppo.

**Priorità**: è il percorso minimo per consegnare la v1.0 a chi non ha il repository.

**Verifica indipendente**: usare lo stesso installer candidato alla pubblicazione su un ambiente pulito Windows 10 x64 e uno Windows 11 x64. Eseguire il percorso dall'installer alla prima indicizzazione di una cartella di prova, senza Internet, con WebView2 già presente e Dropbox scollegato. Su entrambi i Windows, usare copie già installate con dati di prova per verificare separatamente i due percorsi di reinstallazione e sostituzione diretta.

1. **Dato** un ambiente senza MeshCatalog, repository, strumenti di sviluppo o configurazione dell'app, **quando** si esegue l'installer ufficiale, **allora** l'installazione completa e MeshCatalog si apre dal menu Start come versione 1.0.
2. **Data** una prima apertura senza account Dropbox collegato, **quando** l'utente aggiunge una cartella con un modello di prova e lo cerca per nome, **allora** lo trova nel catalogo senza modifiche alla cartella sorgente.
3. **Data** una copia installata con un catalogo popolato e impostazioni personalizzate, **quando** l'utente disinstalla l'app e la reinstalla con l'installer v1.0, **allora** ritrova il catalogo e le impostazioni senza modifiche ai file dei modelli.
4. **Data** una copia installata con un catalogo popolato e impostazioni personalizzate, **quando** l'utente esegue l'installer v1.0 senza prima disinstallare la copia esistente, **allora** la v1.0 sostituisce la copia ed è avviabile con lo stesso catalogo e le stesse impostazioni, senza modifiche ai file dei modelli.

### Storia 2 — Collegare Dropbox dalla release installata (P1)

Chi conserva modelli su Dropbox vuole collegare il proprio account con il flusso già disponibile, senza procurarsi parametri di sviluppo o credenziali dell'app.

**Priorità**: l'installer deve consegnare anche l'integrazione Dropbox già inclusa nella v1.

**Verifica indipendente**: partendo da un'installazione pulita della release, autorizzare l'app nel browser con un account di prova e sincronizzare una cartella remota. Esaminare a parte il contenuto consegnato e la configurazione di rilascio, senza usare o riprodurre segreti reali nelle evidenze.

1. **Data** una release installata e non configurata, **quando** l'utente autorizza MeshCatalog nel browser e sincronizza una cartella remota di prova, **allora** il modello di prova compare nel catalogo senza inserire un identificativo applicativo, modificare configurazioni o installare il client Dropbox.
2. **Dato** lo stesso percorso con una cartella locale Dropbox contenente un segnaposto *Online-Only*, **quando** l'utente sincronizza la sorgente remota, scansiona la sorgente locale e naviga il catalogo in 2D, **allora** il segnaposto resta *Online-Only*, senza scaricare il suo contenuto. La navigazione 2D non trasferisce dati dei modelli.
3. **Dato** il pacchetto candidato, **quando** il responsabile del rilascio verifica ciò che viene distribuito, **allora** l'identificativo Dropbox pubblico è l'unico dato di registrazione Dropbox incorporato. Non ci sono file `.env`, segreti applicativi, token o credenziali preconfigurati.

### Storia 3 — Riconoscere MeshCatalog in Windows (P2)

Chi installa o avvia MeshCatalog vuole riconoscerlo dalle sue icone, anziché da quelle generiche o di sviluppo.

**Priorità**: rende riconoscibile la release prima e dopo l'installazione.

**Verifica indipendente**: confrontare l'icona del file di installazione in Esplora file, quella del collegamento Start e quella dell'app aperta nella barra delle applicazioni.

1. **Dati** l'installer e l'app installata, **quando** l'utente osserva le tre superfici, **allora** ciascuna usa un'icona MeshCatalog riconoscibile e coerente con le altre, non un'icona generica o provvisoria.

### Casi limite

- **Installazione annullata o non riuscita**: il flusso non annuncia un'installazione riuscita. L'utente può riprovare senza cancellare o spostare i propri modelli.
- **WebView2 assente e non scaricabile**: l'installer indica che serve WebView2 e consente di riprovare quando il download è disponibile, senza dichiarare l'installazione completata.
- **Dropbox offline o consenso negato**: il catalogo locale resta utilizzabile. L'utente vede che Dropbox non è connesso e può riprovare; nessun dato della sessione viene esposto.
- **Identificativo pubblico assente o non valido per la release**: il candidato non supera il gate di pubblicazione, anche se il catalogo locale si avvia.

## Requisiti

### Requisiti funzionali

- **FR-001 — Pacchetto di release.** MeshCatalog v1.0 deve essere scaricabile dalla release ufficiale come installer `.exe` per Windows 10 e 11 x64. Non deve richiedere sorgenti, strumenti di sviluppo o configurazione manuale dell'app per installazione e avvio. La firma digitale è facoltativa. Le note della release ufficiale devono documentare gli eventuali avvisi Windows attesi. L'installazione deve poter essere completata senza modificare o disattivare le protezioni di Windows. Una volta scaricato l'installer, Internet può servire solo per ottenere WebView2 se manca. La v1.0 deve poter sostituire direttamente una copia già installata senza disinstallazione preliminare.
- **FR-002 — Avvio e uso locale.** L'installer deve rendere MeshCatalog avviabile dal menu Start. La versione installata deve identificarsi come 1.0 e permettere di aggiungere, indicizzare e cercare una sorgente locale senza Internet e senza account Dropbox.
- **FR-003 — Identità visiva.** Il file di installazione in Esplora file, il collegamento Start e l'app in esecuzione nella barra delle applicazioni devono mostrare icone MeshCatalog coerenti. Nessuna di queste superfici deve usare icone generiche o provvisorie.
- **FR-004 — Dropbox pronto all'uso.** La release deve incorporare, al momento della produzione del pacchetto, il client ID pubblico dell'app Dropbox. L'utente deve poter collegare il proprio account tramite il flusso esistente nel browser e sincronizzare una cartella remota senza inserire il client ID, copiare `.env` o installare il client Dropbox.
- **FR-005 — Nessun segreto distribuito.** L'installer, l'app installata e gli eventuali file di accompagnamento non devono contenere file `.env`, segreti dell'app Dropbox, token di accesso o rinnovo, o altre credenziali preconfigurate. Le credenziali di sessione nascono solo dopo l'autorizzazione dell'utente e restano custodite localmente come nella v1 esistente.
- **FR-006 — Invarianti v1.** Installazione, disinstallazione, reinstallazione, sostituzione diretta, avvio e uso del catalogo non devono alterare i file dei modelli né aggiungere file alle cartelle sorgente. La disinstallazione deve preservare il catalogo e le impostazioni per la reinstallazione. La sostituzione diretta deve conservare gli stessi dati. Lo stato dell'app deve restare nell'area locale dedicata. L'app distribuita deve mantenere la protezione *Online-Only*, la navigazione 2D locale senza trasferimenti di dati dei modelli, il 3D su richiesta e la tassonomia automatica esistente.
- **FR-007 — Errori recuperabili.** Se l'installazione viene annullata o fallisce, non deve risultare completata e deve poter essere ritentata. Se manca WebView2 e il download non riesce, l'installer deve indicare chiaramente la causa e consentire un nuovo tentativo. Se Dropbox è irraggiungibile o l'utente nega il consenso, l'app deve indicare che non è connesso, permettere un nuovo tentativo e mantenere disponibile il catalogo locale.
- **FR-008 — Gate di pubblicazione.** Prima della pubblicazione, il responsabile del rilascio deve registrare per lo stesso installer candidato la versione dell'artefatto, la versione di ciascun Windows provato e gli esiti dei controlli d'installazione pulita, disinstallazione e reinstallazione, sostituzione diretta, avvio, catalogo locale, icone, Dropbox e assenza di segreti. Per la sostituzione diretta deve registrare la versione della copia iniziale. Se un controllo obbligatorio fallisce o manca, l'installer non è pronto per la pubblicazione.

### Entità principali

- **Installer v1.0**: pacchetto di distribuzione identificato per versione e piattaforma, da verificare prima della pubblicazione.
- **Client ID Dropbox**: identificativo pubblico dell'app, distinto dalle credenziali private della registrazione e dai token di sessione dell'utente.
- **Evidenza di rilascio**: associa l'installer candidato, l'ambiente Windows e gli esiti dei controlli senza includere credenziali.

### Perimetro

Solo distribuzione Windows v1.0 e verifica delle funzioni esistenti dalla release installata. Esclusi Slicer (`006`), Duplicati (`007`), altri epic, nuove funzioni di catalogazione, aggiornamento automatico e applicazioni per altri sistemi operativi.

## Criteri di successo

### Risultati misurabili

- **SC-001 — Installazione e sostituzione**: per l'installazione pulita, su **2 ambienti su 2**, uno Windows 10 x64 e uno Windows 11 x64, con WebView2 già presente e Internet disconnesso, lo stesso installer porta dal file scaricato all'avvio dal menu Start e alla ricerca riuscita di un modello locale, senza strumenti o configurazione di sviluppo. L'installazione riesce senza modificare o disattivare le protezioni di Windows. Le note della release ufficiale documentano gli eventuali avvisi Windows attesi per il candidato (FR-001, FR-002). Su ciascun Windows, passano anche **2 prove su 2** con lo stesso candidato: disinstallazione seguita da reinstallazione e sostituzione diretta senza disinstallazione preliminare. In entrambe la v1.0 si avvia e restituisce, senza reindicizzazione o riconfigurazione manuale, la voce di catalogo e il valore dell'impostazione di prova registrati prima dell'operazione (FR-001, FR-002, FR-006).
- **SC-002 — Icone**: su entrambi i Windows, **3 superfici su 3** mostrano l'icona MeshCatalog: file di installazione, menu Start e barra delle applicazioni (FR-003).
- **SC-003 — Dropbox e contenuto distribuito**: su **2 ambienti su 2**, l'autorizzazione e una prima sincronizzazione di prova riescono con **0 configurazioni manuali di Dropbox nell'app**. Il controllo di quanto distribuito rileva **0 file `.env` e 0 segreti o credenziali preconfigurati** (FR-004, FR-005).
- **SC-004 — Sola lettura e protezione**: su entrambi i Windows, le prove di installazione pulita, disinstallazione, reinstallazione, sostituzione diretta e catalogazione lasciano **0 file aggiunti, modificati, rinominati, spostati o eliminati** nelle cartelle dei modelli. Un segnaposto *Online-Only* di prova mantiene il suo stato con **0 byte** di idratazione dovuta all'app. Selezione e navigazione 2D trasferiscono **0 byte** di dati dei modelli (FR-006).
- **SC-005 — Ripresa**: su entrambi i Windows, passano **3 prove su 3**: annullare e ritentare l'installazione; negare e ritentare il consenso Dropbox senza perdere l'accesso al catalogo locale; verificare che, con WebView2 assente e download non disponibile, l'installer indichi la causa e che l'installazione riesca al nuovo tentativo con download disponibile (FR-001, FR-007).
- **SC-006 — Tracciabilità**: **2 esiti completi su 2** per la matrice Windows e **1 esito di controllo del contenuto** sono registrati sullo stesso candidato prima della pubblicazione (FR-008).

## Assunzioni e dipendenze

- *Installazione pulita* significa un ambiente senza MeshCatalog o suoi dati, repository, strumenti di sviluppo o impostazioni Dropbox per MeshCatalog. Un secondo scenario con il client Dropbox e un segnaposto reale serve a verificare la protezione, non è un prerequisito per installare o usare il catalogo locale.
- Le prove Dropbox richiedono rete, browser e un account di prova autorizzabile. Il responsabile del rilascio deve disporre di un client ID pubblico valido per la registrazione Dropbox prevista.
- Il target x64 e gli invarianti vengono da [AGENTS.md](../../AGENTS.md) e dalla [Costituzione](../../.specify/memory/constitution.md). Il riferimento funzionale resta la [specifica di prodotto](../../docs/01-PRODUCT-SPEC.md) con il [connettore Dropbox esistente](../004-dropbox-connector/spec.md).
