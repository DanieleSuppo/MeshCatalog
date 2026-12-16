# 006-search-taxonomy-v2 — Ricerca per rilevanza e tassonomia bilingue

Input per `/speckit-specify` · MeshCatalog M5 (v2+)

- `GIT_BRANCH_NAME=006-search-taxonomy-v2`
- `SPECIFY_FEATURE_DIRECTORY=specs/006-search-taxonomy-v2`

Usa questi identificativi espliciti, non il prossimo numero libero. Conserva `spec_prompt.md`. Segui `AGENTS.md` e la Costituzione vigente in `.specify/memory/constitution.md`. Leggi `docs/01-PRODUCT-SPEC.md` §5, `docs/05-ROADMAP.md` e `docs/03-TAXONOMY-ENGINE.md`, `docs/04-UI-UX-AND-IPC.md` e `specs/003-taxonomy-smart-folders/spec.md`. Verifica sul ramo di partenza quali funzionalità esistono già.

## Obiettivo utente

Voglio cercare «drago» e trovare prima i draghi, non ogni oggetto fantasy. Voglio anche poter cercare per studio senza che il suo nome venga scambiato per il soggetto. Nello snapshot a `055c163`, 2.743 dei 3.620 risultati per `dragon*` dipendevano solo dai tag. Nessuna scheda aveva un creatore assegnato. Questi dati motivano il lavoro, non sono soglie di collaudo.

## Comportamento richiesto

1. Distingui equivalenze dirette IT/EN, termini specifici, categorie e temi più generali. Un drago può essere fantasy; il solo tag Fantasy non prova che sia un drago. Mantieni i filtri espliciti e le query composte.
2. Riconosci parole concatenate, separatori, numeri e varianti di maiuscole senza perdere il nome originale o i codici identificativi. Ordina per pertinenza: soggetto e titolo prima dei componenti, contesto del percorso dopo. A parità garantisci ordine stabile e paginazione senza ripetizioni. Conserva la navigazione ordinaria a ricerca vuota.
3. Interpreta il ruolo dei segmenti di percorso: tecnologia, autore, collezione, soggetto, scala e preparazione. Riconosci alias contestuali come OPR e One Page Rules. Evita attribuzioni su sigle ambigue isolate. Non dedurre supporti dal solo termine Hollow.
4. Applica le correzioni anche alle schede e agli indici già presenti. Conserva aggiunte ed esclusioni manuali, anche dopo spostamento o nuova scansione. Mantieni coerenti risultati, filtri e conteggi nelle viste Modelli e File.

## Scenari da rendere verificabili

- Con BlueDragon, un cavaliere Fantasy e una parete dello studio Dragon’s Rest, «drago» e «dragon» trovano prima BlueDragon. La parete non diventa una creatura; resta reperibile per autore.
- Verifica wizard/mago, dwarf/nano e goblin con controlli negativi Fantasy. Prova insieme filtri, accenti, titoli identici e passaggio tra pagine.
- Confronta prima e dopo sui primi 20 risultati di almeno 20 ricerche annotate. Definisci precisione, recupero dei positivi noti e latenza; includi casi senza risultati. Ripeti dopo aggiornamento di un catalogo esistente e dopo reindicizzazione.

## Vincoli e confini

Regole versionate, nessun configuratore, classificatore visivo o servizio esterno. Non modificare la struttura dei pack né le copertine. Non fissare pesi algoritmici come requisiti di prodotto.

Sorgenti in sola lettura. Rispetta la protezione anti-idratazione anche su radici e antenati. La navigazione 2D usa solo catalogo e cache locali: zero byte da Dropbox, nessun WebGL o parsing di mesh nelle schede, obiettivo < 16 ms per frame. Usa casi sintetici riproducibili, senza includere dati privati nel repository.

## Da chiarire se ancora aperto

Quando mancano corrispondenze dirette, mostrare i risultati tematici in una sezione distinta o solo su richiesta?

Produci in italiano solo `spec.md` e `checklists/requirements.md` per questo verticale. Definisci storie prioritarie indipendentemente verificabili, requisiti funzionali, casi limite e criteri di successo misurabili. Separa osservazioni storiche e obiettivi. Fermati prima di `/speckit-clarify`: niente piano, task o codice.
