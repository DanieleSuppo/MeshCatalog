# 009-adaptive-browsing — Navigazione visiva adattiva

Input per `/speckit-specify` · MeshCatalog M5 (v2+)

- `GIT_BRANCH_NAME=009-adaptive-browsing`
- `SPECIFY_FEATURE_DIRECTORY=specs/009-adaptive-browsing`

Usa questi identificativi espliciti, non il prossimo numero libero. Conserva `spec_prompt.md`. Segui `AGENTS.md` e la Costituzione vigente in `.specify/memory/constitution.md`. Leggi `docs/01-PRODUCT-SPEC.md` §5, `docs/05-ROADMAP.md` e `docs/04-UI-UX-AND-IPC.md` e i risultati effettivi di 006–008. Verifica sul ramo di partenza quali funzionalità esistono già.

## Obiettivo utente

Voglio capire dalla scheda se sto guardando un personaggio, un kit o una raccolta. Voglio esplorare la varietà senza aprire ogni cartella e senza perdere la posizione. Nello snapshot a `055c163`, 73 cartelle ripetevano almeno una miniatura nella sequenza di anteprime e 97 cartelle senza modelli contenevano comunque file.

## Comportamento richiesto

1. Adatta la presentazione alle informazioni disponibili: copertina dominante per il soggetto singolo, varianti identificabili per una famiglia, scena assemblata e parti per un kit, mosaico diversificato per raccolte e librerie. Per gli ZIP conta il contenuto. Se la tipologia è incerta, conserva la presentazione standard.
2. Riusa la Smart Folder Preview e lo scorrimento delle anteprime. Distingui rotazione dello stesso oggetto e passaggio tra soggetti diversi. Evita ripetizioni identiche e, quando possibile, quasi identiche. Non riempire il mosaico duplicando immagini mancanti.
3. Distingui conteggi di modelli, varianti e file. Riduci i passaggi tra cartelle puramente tecniche senza nascondere la gerarchia reale. Rendi raggiungibili file di riferimento e cartelle senza modelli senza associare immagini orfane indiscriminatamente.
4. Preserva ricerca, filtri, percorso, selezione, posizione di scorrimento e ritorno dal dettaglio. Le informazioni raggiungibili al passaggio del mouse devono essere accessibili anche da tastiera, con focus visibile e descrizioni comprensibili.

## Scenari da rendere verificabili

- Confronta personaggio a quattro viste, famiglia a tre preparazioni, kit, libreria da 200 parti e ZIP misto. Mostra elementi diversi se disponibili e un ripiego stabile con zero o una miniatura.
- Attraversa un ramo tecnico, apri un membro filtrato, torna alla griglia e passa alla vista File. Verifica contesto e conteggi anche dopo aggiornamento della cache e cambio della dimensione delle schede.
- Su Windows con catalogo rappresentativo misura tempi per frame durante scorrimento e anteprime, consumo di memoria e accessi remoti. Verifica tastiera, ridimensionamento e fattori di scala Windows.

## Vincoli e confini

Non cambiare la composizione delle famiglie o la classificazione. Non richiedere nuove miniature cloud. Nessun redesign generale, riproduzione automatica continua o dipendenza obbligatoria dall’AI.

Sorgenti in sola lettura. Rispetta la protezione anti-idratazione anche su radici e antenati. La navigazione 2D usa solo catalogo e cache locali: zero byte da Dropbox, nessun WebGL o parsing di mesh nelle schede, obiettivo < 16 ms per frame. Usa casi sintetici riproducibili, senza includere dati privati nel repository.

## Da chiarire se ancora aperto

Quali rami puramente tecnici comprimere per impostazione predefinita e come tornare alla struttura fisica completa?

Produci in italiano solo `spec.md` e `checklists/requirements.md` per questo verticale. Definisci storie prioritarie indipendentemente verificabili, requisiti funzionali, casi limite e criteri di successo misurabili. Separa osservazioni storiche e obiettivi. Fermati prima di `/speckit-clarify`: niente piano, task o codice.
