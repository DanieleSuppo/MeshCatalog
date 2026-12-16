# 010-slicer-integration — Apertura in Bambu Studio e Lychee Slicer

Input per `/speckit-specify` · MeshCatalog M5 (v2+)

- `GIT_BRANCH_NAME=010-slicer-integration`
- `SPECIFY_FEATURE_DIRECTORY=specs/010-slicer-integration`

Usa questi identificativi espliciti, non il prossimo numero libero. Conserva `spec_prompt.md`. Segui `AGENTS.md` e la Costituzione vigente in `.specify/memory/constitution.md`. Leggi `docs/01-PRODUCT-SPEC.md` §5, `docs/05-ROADMAP.md` e `docs/02-ARCHITECTURE.md`, `docs/04-UI-UX-AND-IPC.md`, la specifica 004 e i risultati effettivi di 008–009. Verifica sul ramo di partenza quali funzionalità esistono già.

## Obiettivo utente

Voglio aprire nello slicer installato la versione esatta che intendo stampare, senza cercare il file in Esplora risorse e senza scaricare un’intera collezione. La copertina della famiglia non determina il file di stampa.

## Comportamento richiesto

1. Offri «Apri in Bambu Studio» e «Apri in Lychee Slicer» solo con un esito comprensibile per applicazione assente, formato non supportato o file indisponibile. Distingui il supporto nativo dello slicer dalla semplice capacità di MeshCatalog di mostrare una miniatura.
2. Permetti di scegliere esplicitamente parte, variante e preparazione quando la selezione è ambigua. Prima dell’avvio rendi identificabili file, provenienza e applicazione. Non avviare lo slicer selezionando una scheda, aprendo QuickLook o passando il mouse.
3. Distingui file residente, remoto, segnaposto e membro di archivio. Per il remoto richiedi un’azione separata con dimensione in MB, avanzamento e annullamento. Recupera solo il contenuto autorizzato tramite Dropbox API. Se non è possibile farlo in sicurezza, spiega il limite senza ripiegare sull’idratazione.
4. Proteggi gli originali anche durante il passaggio allo slicer. Specifica disponibilità e pulizia delle copie di lavoro nei dati dell’app, anche dopo errori o riavvio. Non eliminare una copia ancora in uso. Gestisci revisioni cambiate, spazio insufficiente, riferimenti esterni e trasferimenti parziali.

## Scenari da rendere verificabili

- Una famiglia mostra un render pulito ma l’utente sceglie lo STL supportato: allo slicer arriva proprio quella variante. Verifica file con spazi, Unicode e caratteri speciali su Windows.
- Costruisci una matrice verificabile per applicazione, formato e provenienza, inclusi STL, 3MF, LYS, LYT e membri ZIP. Non promettere compatibilità non dimostrata; un riferimento mancante non equivale a un progetto autonomo.
- Prova annullamento, rete assente, applicazione rimossa, contenuto cambiato e archivio non sicuro. Nessun avvio con dati incompleti, comando arbitrario, scrittura nelle sorgenti o trasferimento dell’intero pack non autorizzato.

## Vincoli e confini

Destinazioni limitate alle due applicazioni attendibili; nomi, metadati e contenuti del catalogo sono dati non fidati, mai comandi. Nessuna installazione automatica, invio alla stampante, modifica delle associazioni Windows o salvataggio sugli originali. Non riusare il consenso al rendering come consenso al download.

Sorgenti in sola lettura. Rispetta la protezione anti-idratazione anche su radici e antenati. La navigazione 2D usa solo catalogo e cache locali: zero byte da Dropbox, nessun WebGL o parsing di mesh nelle schede, obiettivo < 16 ms per frame. Usa casi sintetici riproducibili, senza includere dati privati nel repository.

## Da chiarire se ancora aperto

Quali combinazioni applicazione/formato devono essere operative al primo rilascio, e quando una copia di lavoro può essere rimossa senza perdere modifiche dell’utente?

Produci in italiano solo `spec.md` e `checklists/requirements.md` per questo verticale. Definisci storie prioritarie indipendentemente verificabili, requisiti funzionali, casi limite e criteri di successo misurabili. Separa osservazioni storiche e obiettivi. Fermati prima di `/speckit-clarify`: niente piano, task o codice.
