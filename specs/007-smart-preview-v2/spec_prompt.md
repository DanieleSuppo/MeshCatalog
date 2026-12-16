# 007-smart-preview-v2 — Copertine rappresentative e angolazione iniziale

Input per `/speckit-specify` · MeshCatalog M5 (v2+)

- `GIT_BRANCH_NAME=007-smart-preview-v2`
- `SPECIFY_FEATURE_DIRECTORY=specs/007-smart-preview-v2`

Usa questi identificativi espliciti, non il prossimo numero libero. Conserva `spec_prompt.md`. Segui `AGENTS.md` e la Costituzione vigente in `.specify/memory/constitution.md`. Leggi `docs/01-PRODUCT-SPEC.md` §5, `docs/05-ROADMAP.md` e `docs/02-ARCHITECTURE.md`, `docs/04-UI-UX-AND-IPC.md` e le specifiche 002 e 004. Verifica sul ramo di partenza quali funzionalità esistono già.

## Obiettivo utente

Voglio riconoscere a colpo d’occhio cosa posso stampare, anche se il file più pesante è una base o la foto più grande è una guida. Nello snapshot a `055c163` la variante supportata pesava di più in 402 coppie su 402. Il peso non misura la completezza.

## Comportamento richiesto

1. Distingui la scelta del soggetto, la scelta della rappresentazione e il costo per acquisirla. Valuta insieme immagini del creatore, foto, anteprime incorporate e render disponibili. Nessuna origine vince sempre.
2. Privilegia forma completa e leggibile, corrispondenza col soggetto e versione pulita. Considera Complete, Whole, Assembled e Uncut come indizi. Penalizza componenti, supporti, screenshot PFV e guide solo nel contesto appropriato. Risoluzione, byte e triangoli non bastano. Conserva alternative e istruzioni consultabili.
3. Scegli una vista iniziale leggibile tra le quattro già disponibili considerando silhouette, dettaglio, margini e orientamento. Mantieni tutte le angolazioni e lo scorrimento manuale. All’uscita del puntatore ripristina la vista preferita, non necessariamente la prima. Un esito stabile non deve oscillare tra scansioni equivalenti.
4. Rivaluta anche la cache esistente. Riusa render compatibili dello stesso contenuto verificato, mai del solo omonimo. Gestisci miniature mancanti, corrotte o obsolete e contenuti cambiati senza mostrare una copertina di un altro file.

## Scenari da rendere verificabili

- BlueDragon: preferire Complete da 62,6 MB alla base da 82,7 MB. Diplodocus: Whole da 15 MB prima di body da 20 MB. Una libreria di basette deve invece mostrare basette.
- Una foto del kit assemblato supera il render di una vite. Un render del personaggio supera uno screenshot tecnico. Una tavola comparativa può vincere per un set.
- Per un soggetto lungo visto di punta verificare la scelta del profilo senza rigenerazione. Se il modello completo supera il limite automatico, usare una rappresentazione disponibile senza aggirare il limite.
- Copri con test automatici 20–30 archetipi sintetici riproducibili. In `quickstart.md` prevedi su Windows un piccolo campione del catalogo reale, distribuito tra le tipologie. Confronta prima/dopo registrando solo conteggi aggregati di miglioramenti, pareggi, regressioni, trasferimenti e render aggiuntivi. Nessun sistema di annotazione richiesto.

## Vincoli e confini

Vincolo per `/speckit-plan`: analizza i quattro riquadri dello sprite WebP 1024×256 solo in background durante l’indicizzazione o la rivalutazione della cache. Salva in SQLite `preferred_frame` (0..3) per miniatura. Ricalcolalo quando cambia lo sprite. La griglia legge solo il valore salvato e usa 0 se assente, non valido o a fotogramma singolo. Verifica che lo scorrimento non avvii mai analisi dei pixel nel frontend.

Mantieni i limiti automatici vigenti, incluso quello di 100 MiB per gli STL cloud se ancora applicabile, e il consenso `render_cloud_stl_in_ram` solo per la Passata 3. Non estendere implicitamente i download ai pack con foto. Nessun rendering di massa, AI, modifica del file di stampa o nuova struttura di famiglie.

Sorgenti in sola lettura. Rispetta la protezione anti-idratazione anche su radici e antenati. La navigazione 2D usa solo catalogo e cache locali: zero byte da Dropbox, nessun WebGL o parsing di mesh nelle schede, obiettivo < 16 ms per frame. Usa casi sintetici riproducibili, senza includere dati privati nel repository.

## Da chiarire se ancora aperto

Se resta solo una guida poco leggibile, quali alternative già autorizzate usare e quando lasciare la scelta del rendering all’utente?

Produci in italiano solo `spec.md` e `checklists/requirements.md` per questo verticale. Definisci storie prioritarie indipendentemente verificabili, requisiti funzionali, casi limite e criteri di successo misurabili. Separa osservazioni storiche e obiettivi. Fermati prima di `/speckit-clarify`: niente piano, task o codice.
