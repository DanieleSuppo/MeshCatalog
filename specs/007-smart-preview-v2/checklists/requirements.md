# Checklist di qualità: Copertine rappresentative e angolazione iniziale

**Scopo**: Validare completezza e qualità dei requisiti prima della chiarificazione.<br>
**Creata**: 2026-12-18<br>
**Specifica**: [spec.md](../spec.md)<br>
**Esito**: **16/16 PASS**, revisione documentale.

## Qualità dei contenuti

- [x] CHK001 — Nessun dettaglio di implementazione nei requisiti: la specifica rimanda all'input per il vincolo tecnico del futuro piano.
- [x] CHK002 — Valore utente esplicito: riconoscere il soggetto senza aprire il pack e senza costi inattesi.
- [x] CHK003 — Testo comprensibile ai referenti di prodotto: le tre storie descrivono risultati osservabili e il loro valore.
- [x] CHK004 — Tutte le sezioni obbligatorie compilate: scenari e verifica, requisiti, criteri di successo.

## Completezza dei requisiti

- [x] CHK005 — Nessun marcatore di chiarimento bloccante; il caso della guida è coperto da FR-003 e da un default esplicito.
- [x] CHK006 — Requisiti verificabili: gli esiti di FR-001–FR-012 si controllano con scenari, casi al limite e regressioni dei flussi esistenti.
- [x] CHK007 — Criteri misurabili: SC-001–SC-005 indicano dimensioni dei campioni, esiti attesi o budget.
- [x] CHK008 — Criteri indipendenti dall'implementazione: si misurano scelte, trascorsi per fotogramma, trasferimenti e render, non strutture interne.
- [x] CHK009 — Scenari di accettazione definiti per tutte e tre le storie, compresi ritorno alla vista preferita e aggiornamento della cache.
- [x] CHK010 — Casi limite espliciti: basette, guide, pareggi, sprite non disponibili, contenuti sostituiti, sorgenti offline e limiti automatici.
- [x] CHK011 — Perimetro delimitato: nessuna AI, famiglia virtuale, modifica dei sorgenti, estensione dei download o campagna di rendering.
- [x] CHK012 — Dipendenze e assunzioni esplicite: catalogo esistente, cache, Costituzione, test nativo e default per la guida.

## Preparazione del verticale

- [x] CHK013 — Copertura dei requisiti: Storia 1 e SC-001 per FR-001–002; Storie 1–2 e SC-001–002 per FR-004–006; Storia 3 e SC-003–004 per FR-003 e FR-007–010; SC-004 per FR-011–012.
- [x] CHK014 — Flussi primari indipendenti: selezione con miniature disponibili, scelta della vista su render esistente, recupero su catalogo già popolato.
- [x] CHK015 — Esiti collegati a prove future: 20–30 archetipi automatici, confronto prima/dopo su Windows e misurazione dei costi. Non attesta che la funzionalità sia implementata o che i test siano già passati.
- [x] CHK016 — Separazione spec/piano: policy e risultati in specifica; analisi dei riquadri, persistenza e valore tecnico di ripiego restano nel vincolo del prompt per `/speckit-plan`.

## Note di validazione

Baseline verificata per ispezione del ramo `007-smart-preview-v2`, `HEAD` `ed39d0a8093dd54c038d50903540ebbd796740fa`, uguale alla cache `$ctx`:

| Area | Evidenza della baseline | Delta 007 |
| --- | --- | --- |
| Copertine | [`refresh_hero`](../../../src-tauri/crates/meshcatalog-core/src/db/writer.rs#L163) ordina per origine, poi per metriche geometriche per i render. Le [Smart Folder](../../../src-tauri/crates/meshcatalog-core/src/db/writer.rs#L1744) hanno già aggregazione, mosaico e campioni. | Scelta per soggetto e qualità nel contesto, indipendente dall'ordine fisso delle origini. Non rifare il mosaico. |
| Vista | [`ThumbnailPreview`](../../../src/components/ThumbnailPreview.tsx#L13) usa quattro viste e al termine del passaggio ripristina `0`; [`FolderCard`](../../../src/components/FolderCard.tsx#L8) ha uno scorrimento distinto tra modelli. | Vista preferita già determinata; conservare entrambe le forme di scorrimento. |
| Cache | [`read_cached_thumbnail`](../../../src-tauri/crates/meshcatalog-core/src/thumbs/mod.rs#L84) verifica impronta dei byte e dimensioni; [`rendered_geometry`](../../../src-tauri/crates/meshcatalog-core/src/pipeline/graphics.rs#L644) cerca già un render compatibile. | Rivalutare miniature preesistenti e ripiegare in sicurezza; non introdurre un secondo meccanismo di cache. |
| Dropbox e limiti | [Passata 3](../../../src-tauri/crates/meshcatalog-core/src/pipeline/graphics.rs#L357) controlla l'interruttore e seleziona un candidato; [la coda](../../../src-tauri/crates/meshcatalog-core/src/db/assets.rs#L57) richiede assenza di copertina e [ordina inizialmente per peso](../../../src-tauri/crates/meshcatalog-core/src/db/assets.rs#L138). La guardia [controlla la residenza](../../../src-tauri/crates/meshcatalog-core/src/scanner/attr_guard.rs#L234). | Non usare la mancata scelta di una foto come nuova autorizzazione. Il codice attuale usa anche un controllo generico dei formati mesh e un percorso `.3mf`; il verticale non amplia l'idoneità remota. |

Le specifiche 002 e 004 sono fonti storiche. Per il viewer prevalgono la Costituzione v3.0.0, `AGENTS.md` e i riferimenti master aggiornati. I test sintetici e nativi sono criteri di accettazione futura, non eseguiti durante `/speckit-specify`.
