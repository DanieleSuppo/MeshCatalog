# 012-local-ai-vision — Valutazione opzionale della classificazione visiva offline

Input per `/speckit-specify` · MeshCatalog M5 (v2+)

- `GIT_BRANCH_NAME=012-local-ai-vision`
- `SPECIFY_FEATURE_DIRECTORY=specs/012-local-ai-vision`

Usa questi identificativi espliciti, non il prossimo numero libero. Conserva `spec_prompt.md`. Segui `AGENTS.md` e la Costituzione vigente in `.specify/memory/constitution.md`. Leggi `docs/01-PRODUCT-SPEC.md` §5, `docs/05-ROADMAP.md` e `docs/03-TAXONOMY-ENGINE.md`, `docs/04-UI-UX-AND-IPC.md` e i risultati effettivi di 006–009. Verifica sul ramo di partenza quali funzionalità esistono già.

## Obiettivo utente

Voglio ritrovare soggetti con nomi opachi anche quando il percorso non offre indizi utili. Prima di introdurre un modello visivo, voglio sapere se migliora davvero la tassonomia aggiornata su Windows. Questo verticale è condizionato a una decisione esplicita di avvio.

## Comportamento richiesto

1. Delimita i casi residui con evidenze testuali insufficienti. Confronta la classificazione attuale con quella assistita dalle sole miniature locali già disponibili. Se il problema residuo è trascurabile, ammetti come esito la rinuncia all’integrazione.
2. Usa solo categorie della tassonomia versionata pertinenti al contenuto visibile. Distingui suggerimento visivo, evidenza testuale e correzione manuale. Un’immagine non dimostra da sola autore, scala reale o tecnologia di stampa. In caso di conflitto o scarsa affidabilità consenti l’astensione.
3. Valuta viste ripetute, pack eterogenei, guide, screenshot e parti isolate senza estendere automaticamente a tutto il pack il soggetto di una miniatura. Preserva esclusioni e aggiunte utente.
4. Rendi la funzione facoltativa, disattivabile e reversibile. Il catalogo deve restare utilizzabile senza modello, rete o GPU dedicata. Distingui risultati obsoleti dopo un cambio di immagine o versione. Rendi noti provenienza, licenza, ingombro e requisiti prima dell’eventuale attivazione.

## Scenari da rendere verificabili

- Confronta su un campione annotato e separato dalla calibrazione: nomi opachi, nomi già informativi, miniature assenti, contenuto ambiguo e controlli negativi. Evita copie dello stesso soggetto tra i due campioni.
- Misura precisione, copertura aggiuntiva, errori per categoria, astensioni, tempo, memoria, spazio e impatto sulla navigazione. Concorda soglie di adozione prima di valutare il campione finale.
- Prova funzionamento offline, interruzione, disattivazione e modello assente o incompatibile. Nessuna correzione manuale persa, nessuna immagine inviata all’esterno, nessun accesso agli originali.

## Vincoli e confini

Valutazione prima dell’adozione. CLIP e ONNX sono ipotesi, non vincoli né autorizzazione a installare o distribuire pesi. Escludi servizi remoti, invio di telemetria, addestramento sui dati personali e dipendenze obbligatorie per il catalogo base.

Sorgenti in sola lettura. Rispetta la protezione anti-idratazione anche su radici e antenati. La navigazione 2D usa solo catalogo e cache locali: zero byte da Dropbox, nessun WebGL o parsing di mesh nelle schede, obiettivo < 16 ms per frame. Usa casi sintetici riproducibili, senza includere dati privati nel repository.

## Da chiarire se ancora aperto

Quale guadagno minimo e quale costo massimo giustificano l’adozione? In caso di esito positivo, i risultati devono restare suggerimenti o alimentare automaticamente alcuni filtri?

Produci in italiano solo `spec.md` e `checklists/requirements.md` per questo verticale. Definisci storie prioritarie indipendentemente verificabili, requisiti funzionali, casi limite e criteri di successo misurabili. Separa osservazioni storiche e obiettivi. Fermati prima di `/speckit-clarify`: niente piano, task o codice.
