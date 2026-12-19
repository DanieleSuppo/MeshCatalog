# Specifica: Copertine rappresentative e angolazione iniziale

**Ramo**: `007-smart-preview-v2`<br>
**Creata**: 2026-12-18<br>
**Stato**: Bozza<br>
**Input**: [Descrizione del verticale 007 · MeshCatalog M5](spec_prompt.md)

## Clarifications

### Session 2026-12-18

- Q: Se l’unica immagine del pack è una guida che non fa riconoscere il soggetto, cosa deve mostrare la scheda? → A: Opzione A. Preferire una miniatura rappresentativa valida già in cache; se non c'è, mostrare il segnaposto. La guida resta consultabile nel dettaglio. La vista 3D si apre solo su richiesta, se disponibile. Il ripiego non avvia download o render aggiuntivi.

**Esito `/speckit-clarify`: CLARIFY_OK.** Una domanda, una risposta registrata; nessuna ambiguità ad alto impatto ancora aperta.

## Scenari utente e verifica

### Storia 1 — Riconoscere il soggetto dalla copertina (P1)

Sfogliando modelli, pack, archivi e cartelle, voglio capire che cosa posso stampare. Il file più pesante non è necessariamente il soggetto; l'immagine più grande non è necessariamente la copertina migliore.

**Perché P1**: Una copertina fuorviante costringe ad aprire i pack solo per capire cosa contengono.

**Test indipendente**: Indicizzare cartelle e archivi sintetici con miniature già disponibili, senza cambiare la vista iniziale o aggiornare una cache preesistente. Verificare le copertine nella griglia e la presenza delle alternative nel dettaglio.

1. Dati BlueDragon con `Complete` da 62,6 MB e una base da 82,7 MB, e Diplodocus con `Whole` da 15 MB e `body` da 20 MB, quando si sceglie la copertina tra rappresentazioni ugualmente leggibili, allora vincono `Complete` e `Whole`. In una libreria di basette, vincono invece immagini delle basette.
2. Dati tre pack distinti, quando la scelta confronta le immagini disponibili, allora la foto del kit assemblato supera il render della vite; il render del personaggio supera lo screenshot tecnico dei supporti; la tavola comparativa vince per il set quando ne mostra i soggetti meglio delle singole viste.
3. Dati un soggetto rappresentato da un'anteprima incorporata pulita e una foto di un altro pezzo, quando il pack ottiene la copertina, allora vince l'anteprima incorporata. La foto, la guida e le altre parti restano consultabili nel dettaglio.
4. Date due varianti altrettanto complete e leggibili dello stesso personaggio, una pulita e una più pesante con supporti, quando si sceglie la copertina, allora vince la pulita. Dati invece due candidati equivalenti, quando cambia solo l'ordine in cui sono incontrati, allora la copertina resta la stessa.

### Storia 2 — Vedere subito il profilo più leggibile (P2)

Voglio vedere di partenza l'angolazione che spiega meglio la forma, senza perdere la possibilità di esplorare le altre.

**Perché P2**: Anche con il soggetto giusto, una vista di punta può nascondere la forma.

**Test indipendente**: Aprire una scheda con un render a quattro viste già disponibile, senza cambiare la selezione del soggetto. Controllare vista iniziale, scorrimento e ritorno alla vista iniziale.

1. Dato un soggetto lungo con la prima vista di punta e un profilo più leggibile, quando la miniatura è rivalutata in background, allora la scheda mostra inizialmente il profilo, senza generare un nuovo render.
2. Data una scheda con quattro viste, quando si muove il puntatore lungo l'anteprima, allora si raggiungono tutte e quattro; quando esce, ritorna la vista preferita. Lo stesso render mostra la stessa vista iniziale quando appare nel mosaico di una cartella, senza cambiare lo scorrimento tra modelli della cartella.
3. Data una miniatura singola, o una miniatura a quattro viste senza preferenza valida, quando appare nella griglia, allora si vede la sua prima vista. Un successivo aggiornamento in background può impostare la preferenza per una miniatura a quattro viste valida.

### Storia 3 — Migliorare il catalogo esistente senza lavoro o download inattesi (P3)

Voglio ottenere copertine migliori anche per i modelli già catalogati, senza reimportare la raccolta né scaricare o rielaborare file inutilmente.

**Perché P3**: Il valore dell'aggiornamento dipende dalla possibilità di applicarlo a una grande collezione già indicizzata.

**Test indipendente**: Partire da un catalogo popolato e da una cache a cui mancano alcune miniature. Usare miniature valide, obsolete e corrotte, file rinominati, file sostituiti e candidati fuori budget; osservare copertine, trasferimenti e render. Il test non richiede una nuova scelta dell'angolazione.

1. Dato un render compatibile e lo stesso contenuto verificato dopo una rinomina, quando il catalogo viene rivalutato, allora riusa il render senza rigenerarlo. Se un file omonimo è stato sostituito, non eredita il render precedente.
2. Data una copertina mancante, corrotta, obsoleta o riferita a contenuto cambiato, quando il problema è rilevato, allora la scheda mostra un'alternativa valida o il segnaposto; gli altri modelli restano navigabili. Quando un'anteprima valida diventa disponibile, la scheda si aggiorna senza reimportare i modelli.
3. Dati un soggetto completo fuori budget e una miniatura rappresentativa valida già in cache, quando si rivaluta il pack, allora si usa quella miniatura, anche in presenza di una guida non rappresentativa. Nessun render fuori limite.
4. Data una guida non rappresentativa come unica immagine del pack e nessun'altra miniatura rappresentativa valida in cache, quando si rivaluta o si sfoglia il pack, allora la scheda mostra il segnaposto. La guida resta consultabile nel dettaglio. Non partono download o render aggiuntivi; la vista 3D si apre solo su richiesta, se disponibile.
5. Dati un pack Dropbox con foto o anteprima incorporata, un pack idoneo senza immagini e un segnaposto locale *Online-Only*, quando si rivaluta la cache o si naviga, allora nessuna delle due azioni avvia nuovi download o render. La normale Passata 3, con l'interruttore acceso, può elaborare solo il pack già idoneo entro i limiti vigenti; il segnaposto non viene idratato. Con interruttore spento non parte alcun trasferimento automatico di mesh cloud.

### Casi limite

- **Basette, supporti, screenshot PFV e guide**: Il contesto determina se sono accessori o il soggetto stesso. Una tavola tecnica che rappresenta bene tutto un set non viene scartata solo perché tecnica. Una guida che non permette di riconoscere il soggetto non fa da copertina.
- **Nomi ambigui e varianti quasi identiche**: `Complete`, `Whole`, `Assembled` e `Uncut` sono indizi, non prove. Un nome promettente non rende pertinente una figura incompleta o di un altro soggetto.
- **Viste equivalenti o difettose**: A parità di leggibilità resta la prima vista tra quelle equivalenti. Se la miniatura è illeggibile o danneggiata, si ripiega su un'altra miniatura valida o sul segnaposto, non su una vista dello stesso asset corrotto.
- **Sostituzione durante l'elaborazione o archivio aggiornato**: Un risultato della versione precedente non torna in griglia dopo che il catalogo ha rilevato il cambio. Una cache valida per la versione corrente resta consultabile anche offline; un'identità non verificabile non autorizza il riuso per un'altra voce.
- **Fonte offline, foto poco leggibile o nessun render disponibile**: Nessun download, apertura della sorgente o lavoro di rendering aggiuntivo per sanare la copertina durante la navigazione o la rivalutazione. Una foto esistente non rende un pack cloud idoneo alla Passata 3 solo perché non viene scelta come copertina.

## Requisiti

### Requisiti funzionali

- **FR-001 — Soggetto**: Scegliere prima il soggetto rappresentativo del modello, pack o cartella. Privilegiare la forma completa rispetto a parti, basette, viti o supporti quando sono accessori. A parità di completezza e leggibilità, privilegiare la variante pulita su quella con supporti. Trattare i segnali di completezza come indizi. Peso e triangoli non devono, da soli, far vincere un candidato.
- **FR-002 — Rappresentazione**: Confrontare immagini del creatore, foto, anteprime incorporate e render disponibili in base a pertinenza, completezza, leggibilità e assenza di elementi che nascondono il soggetto. Nessuna origine vince sempre. Risoluzione, byte o triangoli da soli non decidono. Conservare file, alternative e istruzioni consultabili tramite i flussi esistenti.
- **FR-003 — Costo e ripiego**: Distinguere l'utilità di una rappresentazione dal costo per ottenerla. Se c'è una miniatura rappresentativa valida già in cache, preferirla a una guida non rappresentativa. In assenza di una miniatura rappresentativa valida, mostrare il segnaposto esistente. La guida resta consultabile nel dettaglio. Il ripiego non avvia download o render aggiuntivi. La vista 3D resta disponibile solo su richiesta e non genera una copertina permanente.
- **FR-004 — Scelta stabile**: Con gli stessi contenuti, candidati e indizi, due valutazioni equivalenti devono produrre lo stesso soggetto, copertina e vista preferita, indipendentemente dall'ordine di elaborazione.
- **FR-005 — Vista iniziale**: Scegliere in background la vista più leggibile tra le quattro già disponibili, considerando silhouette, dettagli distinguibili, margini e orientamento. Registrare la preferenza insieme alla miniatura e rivalutarla quando cambia l'immagine a quattro viste. Non rigenerare un render per scegliere la vista.
- **FR-006 — Interazioni**: Mostrare subito la vista preferita già registrata; in sua assenza, se non valida o se l'immagine ha una sola vista, mostrare la prima. Conservare tutte le angolazioni e lo scorrimento manuale; al termine dello scorrimento col puntatore, tornare alla preferita. Non cambiare mosaico, navigazione tra campioni della cartella o controlli esistenti. In **Singoli File** mostrare solo l'anteprima del file corrispondente.
- **FR-007 — Aggiornamento del catalogo esistente**: Rivalutare in background copertine e miniature già catalogate senza richiedere reimportazione né avviare letture delle sorgenti, trasferimenti o render a questo solo scopo. Riusare un render compatibile solo se il contenuto corrisponde in modo verificato; il nome non costituisce prova d'identità.
- **FR-008 — Integrità e recupero**: Scartare miniature mancanti, corrotte, obsolete o non più associate alla versione corrente quando il problema è rilevato. Usare un'alternativa valida o il segnaposto. Non applicare una preferenza di vista riferita alla versione precedente. Pubblicare le anteprime ripristinate senza interrompere la consultazione.
- **FR-009 — Limiti del lavoro automatico**: Conservare i limiti esistenti: Passata 2, 50 MiB per immagini e 32 MiB per `.lys`/`.lyt`; Passata 3, 100 MiB e 3 milioni di triangoli per mesh locali, in archivio e cloud idonee. Il ranking non deve ampliare le autorizzazioni per il cloud, superare i budget degli archivi remoti o generare render in massa. L'interruttore esistente, spento inizialmente, vale solo per la Passata 3 e non estende i trasferimenti ai pack con foto o anteprime incorporate, anche se non scelte. Acquisire in sola memoria volatile al massimo una mesh remota rappresentativa per modello idoneo; non scaricare altre mesh per confrontare candidati.
- **FR-010 — Sola lettura e anti-idratazione**: Non modificare, spostare, rinominare, cancellare o creare file nelle sorgenti. Conservare lo stato nell'area dati dell'app. Prima di enumerare cartelle o leggere sorgenti locali su Windows, verificare radice, antenati e voce con i soli metadati. Negare l'accesso a segnaposto *Online-Only*, collegamenti non ammessi o quando la verifica fallisce. Mantenere l'accesso remoto autorizzato attraverso il connettore Dropbox esistente, senza idratare segnaposto locali né scaricare interi archivi per ripiego.
- **FR-011 — Navigazione 2D**: Griglia, albero, ricerca, filtri, scorrimento delle anteprime e selezione 2D usano soltanto il catalogo e le miniature locali. Non avviano analisi dei pixel per scegliere una vista, non leggono geometria, non montano scene 3D e non avviano trasferimenti Dropbox. Mostrare nuove copertine senza perdere ricerca, filtri o posizione di scorrimento.
- **FR-012 — Viewer invariato**: Non cambiare le autorizzazioni della [Costituzione v3.0.0, Principio II](../../.specify/memory/constitution.md#ii-dropbox-zero-explosion-win32-anti-hydration-guard). Solo `Carica vista 3D` o QuickLook (`Spazio`) avviano il caricamento mesh. Accesso diretto fino a 1 GiB e 15 milioni di triangoli inclusi; oltre una o entrambe le soglie, una sola conferma con peso e triangoli se noti, poi nessun tetto di policy. Mantenere azione separata con peso in MB per originali non-mesh remoti, nessun tetto di policy su peso o dimensioni delle immagini, annullamento dei trasferimenti e vincoli d'integrità, formato e memoria.

### Entità principali

- **Soggetto rappresentativo**: Oggetto intero, kit, set o categoria di oggetti rappresentata dalla copertina. Può coincidere con una parte se è ciò che la raccolta offre.
- **Rappresentazione candidata**: Foto, immagine del creatore, anteprima incorporata o render riconducibile a un soggetto. Ha una qualità visiva e un costo di acquisizione distinti.
- **Miniatura e vista preferita**: Rappresentazione locale della versione verificata di un contenuto, con una o quattro viste. La preferenza riguarda una versione della miniatura, non il suo nome.

## Criteri di successo

### Risultati misurabili

- **SC-001 — Pertinenza**: Il 100% dei casi attesi in Storia 1 passa su una suite automatica di 20–30 archetipi sintetici riproducibili, con esiti attesi fissati prima dell'esecuzione. La suite comprende anche vista, stabilità, cache, limiti e accessi delle Storie 2 e 3; nessun dato privato entra nel repository.
- **SC-002 — Angolazioni stabili**: Nei casi multi-vista, il 100% delle schede mostra la vista attesa al primo ingresso e dopo l'uscita del puntatore; tutte e quattro le viste sono raggiungibili. Due valutazioni equivalenti producono lo stesso risultato. Zero render aggiuntivi per sole modifiche alla vista preferita.
- **SC-003 — Riuso corretto**: Il 100% dei casi di contenuto invariato e verificato con render compatibile riusa il render; 0 miniature obsolete o di omonimi diversi sono mostrate dopo il rilevamento della sostituzione. Tutti i guasti simulati della cache usano un'alternativa valida o il segnaposto senza nuova importazione. Nei casi con guida non rappresentativa, verificare sia la precedenza dell'alternativa valida già in cache sia il segnaposto in sua assenza. In entrambi i casi verificare che la guida resti consultabile nel dettaglio, che il 3D non si apra senza richiesta e che il ripiego produca 0 download e 0 render aggiuntivi.
- **SC-004 — Costi e fluidità**: Su Windows, misurare lo scorrimento in entrambe le viste su un catalogo sintetico di almeno 10.000 schede con miniature pronte, con obiettivo < 16 ms per fotogramma. Osservare 0 byte Dropbox attribuibili alla navigazione 2D, 0 byte di idratazione con segnaposto anche sugli antenati, 0 scritture sulle sorgenti, 0 analisi di immagini per scegliere l'angolazione durante lo scorrimento e 0 scene 3D o letture mesh dalle schede. L'aggiornamento delle sole copertine già in cache produce 0 trasferimenti e 0 render aggiuntivi. Verificare le soglie ai bordi e la separazione fra Passata 3 e apertura esplicita.
- **SC-005 — Confronto Windows sul catalogo reale**: Nel futuro `quickstart.md`, prevedere un confronto prima/dopo su 12–20 elementi già catalogati: pack locali, archivi, Dropbox, raccolte di parti o basette e render multi-vista, includendo casi misti e difficili. Usare lo stesso campione e stato iniziale per entrambe le versioni. È miglioramento se la nuova copertina o vista rende il soggetto più riconoscibile senza perdere informazioni rilevanti; è regressione se accade l'inverso, altrimenti è pareggio. Obiettivo: almeno un miglioramento, 0 regressioni, 0 trasferimenti e 0 render aggiuntivi imputabili alla sola rivalutazione. Registrare soltanto i conteggi aggregati di miglioramenti, pareggi, regressioni, trasferimenti e render aggiuntivi; niente nomi, percorsi, immagini o sistema di annotazione.

## Assunzioni

- **Perimetro**: Cambiano selezione della copertina, scelta della prima vista e rivalutazione delle miniature. Restano invariati raggruppamento dei modelli, tassonomia, layout e flussi del viewer. Nessuna famiglia virtuale, AI, modifica dei file di stampa, configurazione delle regole o campagna di rendering di massa.
- **Dipendenze**: Catalogo e cache esistenti; verifica nativa su Windows secondo i Principi I–V, comprese le verifiche di portabilità e licenza. Il [vincolo tecnico esplicito nell'input](spec_prompt.md#vincoli-e-confini) resta vincolante per `/speckit-plan`; qui si specificano solo gli effetti verificabili.
- **Osservazione storica, non obiettivo**: Lo snapshot `055c163`, riportato nell'input, contava 402 coppie su 402 in cui la variante supportata pesava più della pulita. Il dato motiva il requisito di non ordinare per peso; non è una verifica su questo ramo né una metrica di accettazione.
