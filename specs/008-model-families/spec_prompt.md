# 008-model-families — Famiglie virtuali, varianti e componenti

Input per `/speckit-specify` · MeshCatalog M5 (v2+)

- `GIT_BRANCH_NAME=008-model-families`
- `SPECIFY_FEATURE_DIRECTORY=specs/008-model-families`

Usa questi identificativi espliciti, non il prossimo numero libero. Conserva `spec_prompt.md`. Segui `AGENTS.md` e la Costituzione vigente in `.specify/memory/constitution.md`. Leggi `docs/01-PRODUCT-SPEC.md` §5, `docs/05-ROADMAP.md` e `docs/02-ARCHITECTURE.md`, `docs/04-UI-UX-AND-IPC.md` e i risultati effettivi di 006 e 007. Verifica sul ramo di partenza quali funzionalità esistono già.

## Obiettivo utente

Voglio vedere una sola volta lo stesso soggetto distribuito come STL, STL supportato e progetto Lychee. Voglio però trovare ogni personaggio di una raccolta senza confondere un kit da montare con una libreria di oggetti. A `055c163`, 1.306 schede suggerivano 452 possibili famiglie: ipotesi da validare, non fusioni approvate.

## Comportamento richiesto

1. Distingui collezione, pack, soggetto, posa o variante, componente e preparazione di stampa. Questi concetti descrivono relazioni interne, non sei livelli di navigazione. Mantieni il solo toggle «Modelli / Pack ↔ Singoli File». Esponi varianti e parti nel dettaglio, senza nuove viste obbligatorie. Il raggruppamento deve essere virtuale, spiegabile e reversibile.
2. Correla rami tecnici fratelli STL, Supported STL e Supported LYS usando identità del contenitore, nome normalizzato e codici parte. Non cancellare differenze di lato, scala, versione, posa, autore o sorgente. In caso di ambiguità mantieni elementi separati.
3. Distingui un kit composto da parti complementari da una raccolta di soggetti autonomi. Mantieni accessibili tutte le parti del kit e rendi esplorabili i singoli elementi delle librerie. Non decidere in base al solo numero di file.
4. Preserva identificativi originali, percorsi, hash, appartenenza agli archivi e correzioni manuali. Nella vista File mostra ogni occorrenza. Nella vista Modelli rendi comprensibili conteggi e corrispondenze dei membri sotto filtri e ricerca. Ricalcola dopo aggiunta, spostamento o rimozione senza perdere la selezione se ancora valida.
5. Mantieni ogni `user_override` (aggiunta o esclusione) sul modello di origine, secondo il suo fingerprint. Nessuna propagazione tra fingerprint diversi. Per correggere un tag richiedi un membro identificato, mai l’intera famiglia. Valuta tutti i filtri sullo stesso membro dopo le correzioni: mostra la famiglia una sola volta se almeno un membro soddisfa l’intera query, indicando quale.

## Scenari da rendere verificabili

- Una terna Warrior_01 su tre rami tecnici diventa una famiglia con tre file raggiungibili. Warrior_02, versioni destra/sinistra e omonimi di altri autori restano distinguibili. Due candidati incompatibili sullo stesso ramo non vengono accorpati alla cieca.
- Un drago in 15 pezzi resta un kit; venti personaggi sono esplorabili; una libreria di 239 spallacci non si riduce a una sola variante. Verifica anche ZIP misti e rami incompleti.
- Con due fingerprint diversi, escludi un tag sul primo e aggiungilo sul secondo. Il filtro trova solo il secondo nella famiglia. Due filtri soddisfatti da membri diversi non bastano. Ripeti dopo separazione, spostamento e reindicizzazione.
- Copri con test automatici 20–30 archetipi sintetici riproducibili, inclusi controlli negativi. In `quickstart.md` prevedi su Windows un piccolo campione reale di rami tecnici, kit e librerie. Registra solo conteggi aggregati di falsi accorpamenti e frammentazioni. Verifica che ogni occorrenza resti raggiungibile in Singoli File.

## Vincoli e confini

Non confondere somiglianza semantica e identità binaria. Nessuna deduplicazione, modifica delle sorgenti o fusione irreversibile dei record. Riusa le copertine disponibili; lascia i nuovi layout a 009.

Sorgenti in sola lettura. Rispetta la protezione anti-idratazione anche su radici e antenati. La navigazione 2D usa solo catalogo e cache locali: zero byte da Dropbox, nessun WebGL o parsing di mesh nelle schede, obiettivo < 16 ms per frame. Usa casi sintetici riproducibili, senza includere dati privati nel repository.

## Da chiarire se ancora aperto

Come presentare varianti con scala o posa diversa e quale conteggio mostrare quando un filtro corrisponde a un solo membro?

Produci in italiano solo `spec.md` e `checklists/requirements.md` per questo verticale. Definisci storie prioritarie indipendentemente verificabili, requisiti funzionali, casi limite e criteri di successo misurabili. Separa osservazioni storiche e obiettivi. Fermati prima di `/speckit-clarify`: niente piano, task o codice.
