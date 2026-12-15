# Specifica: MeshCatalog v1.0 per il PC Windows personale

**Branch**: `005-windows-installer` · **Status**: In progress

## Clarifications

### Session 2026-12-15

- Q: Firma obbligatoria? → A: No. Annotare eventuali avvisi senza abbassare le protezioni.
- Q: Installazione offline? → A: Rete solo se manca WebView2, con errore chiaro e possibilità di riprovare.
- Q: Ciclo di vita? → A: Anche aggiornamento diretto e disinstallazione seguita da reinstallazione, conservando tutti i dati.
- Revisione utente: solo host personale x64 su NTFS locale fuori Dropbox. Nessuna pubblicazione, VM, seconda versione di Windows, baseline artificiale o rimozione del runtime. Build in un comando con fallback alla sola App Key nel file locale del progetto.

## Scenari utente e verifiche

### US1 — Installare e conservare il catalogo (P1)

Dal mio PC genero il setup e avvio la copia installata da Start. A programma chiuso ripeto il setup in-place, poi disinstallo e reinstallo. Ritrovo catalogo, impostazioni, miniature, correzioni e sessione senza nuove scansioni. Un errore non deve mai essere presentato come successo.

### US2 — Usare Dropbox dalla copia installata (P1)

Con la sessione esistente sincronizzo una sorgente di prova. Se non connesso, autorizzo nel browser. Nessuna richiesta di App Key nell'app. Se manca la rete il catalogo locale resta disponibile.

### US3 — Riconoscere MeshCatalog (P2)

Riconosco la stessa icona originale su setup, Start e barra delle applicazioni.

## Requisiti funzionali

- **FR-001 — Pacchetto personale.** Un solo installer .exe v1.0.0 x64 per l'utente corrente. Build in un comando sul PC personale. Nessuna pubblicazione o aggiornamento automatico.
- **FR-002 — Avvio e uso locale.** L'installer deve rendere MeshCatalog avviabile dal menu Start. La versione installata deve identificarsi come 1.0 e permettere di aggiungere, indicizzare e cercare una sorgente locale senza Internet e senza account Dropbox.
- **FR-003 — Identità visiva.** Il file di installazione in Esplora file, il collegamento Start e l'app in esecuzione nella barra delle applicazioni devono mostrare icone MeshCatalog coerenti. Nessuna di queste superfici deve usare icone generiche o provvisorie.
- **FR-005 — Nessun segreto distribuito.** L'installer, l'app installata e gli eventuali file di accompagnamento non devono contenere file `.env`, segreti dell'app Dropbox, token di accesso o rinnovo, o altre credenziali preconfigurate. Le credenziali di sessione nascono solo dopo l'autorizzazione dell'utente e restano custodite localmente come nella v1 esistente.
- **FR-006 — Invarianti v1.** Installazione, disinstallazione, reinstallazione, sostituzione diretta, avvio e uso del catalogo non devono alterare i file dei modelli né aggiungere file alle cartelle sorgente. La disinstallazione deve preservare il catalogo e le impostazioni per la reinstallazione. La sostituzione diretta deve conservare gli stessi dati. Lo stato dell'app deve restare nell'area locale dedicata. L'app installata deve mantenere la protezione *Online-Only*, la navigazione 2D locale senza trasferimenti di dati dei modelli, il 3D su richiesta e la tassonomia automatica esistente.
- **FR-007 — Errori recuperabili.** Se l'installazione viene annullata o fallisce, non deve risultare completata e deve poter essere ritentata. Se manca WebView2 e il download non riesce, l'installer deve indicare chiaramente la causa e consentire un nuovo tentativo. Se Dropbox è irraggiungibile o l'utente nega il consenso, l'app deve indicare che non è connesso, permettere un nuovo tentativo e mantenere disponibile il catalogo locale.
- **FR-004 — Dropbox.** Incorporare solo l'App Key pubblica alla compilazione: prima la variabile di processo `MESHCATALOG_DROPBOX_CLIENT_ID`, se assente la stessa chiave in `.env` nella root del repo. Nessuna configurazione di sviluppo per la copia installata. Conservare autorizzazione, rinnovo e sincronizzazione esistenti.
- **FR-008 — Verifica personale.** Registrare hash del setup, versione, sistema host, stato iniziale e risultati del [quickstart](quickstart.md) senza informazioni private. Nessun test nativo è implicito nel superamento dei test portabili.

## Criteri di successo

- **SC-001**: avvio da Start e ricerca locale offline; aggiornamento in-place, disinstallazione e reinstallazione preservano integralmente la directory dati, incluse sessione e correzioni. Non serve un secondo installer.
- **SC-002**: 3/3 superfici con l'icona originale.
- **SC-003**: sincronizzazione dall'app installata con zero configurazioni manuali, zero file .env o segreti incorporati.
- **SC-004**: zero mutazioni nelle sorgenti, zero byte idratati sui placeholder, zero byte di asset trasferiti durante la navigazione 2D.
- **SC-005**: annullamento e ripresa senza falso successo; errori Dropbox e prerequisito mancante coperti con test o ispezione dei rami, senza revocare la sessione o rimuovere WebView2.
- **SC-006**: un registro host completo e audit dello stesso setup. Le prove mancanti restano esplicite.
