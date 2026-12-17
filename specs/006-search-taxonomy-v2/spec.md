# Feature Specification: Ricerca per rilevanza e tassonomia bilingue

**Feature Branch**: `006-search-taxonomy-v2`

**Created**: 2026-12-16

**Status**: Implemented

**Input**: [Mandato 006](spec_prompt.md) · MeshCatalog M5. Chi cerca «drago» vuole trovare prima i draghi; chi cerca uno studio vuole trovarne le opere senza confondere autore e soggetto.

**Osservazione storica, non soglia di accettazione.** Nello snapshot `055c163`, 2.743 dei 3.620 risultati per `dragon*` dipendevano solo dai tag e nessuna scheda aveva un creatore assegnato. Il confronto di collaudo usa invece la stessa raccolta sintetica prima e dopo l’aggiornamento.

**Punto di partenza verificato (`e393be2`).** Esistono già ricerca bilingue, filtri combinabili, conteggi, riconoscimento contestuale di alcuni alias (anche OPR), aggiornamento delle classificazioni e correzioni persistenti. Oggi le pagine seguono l’ordine alfabetico anche con testo; il tema Fantasy rende ricercabili anche termini specifici come `dragon` e `wizard`, e `Hollow` figura fra gli indizi di pre-supporto. Il verticale corregge questi comportamenti, non sostituisce la navigazione.

## Clarifications

### Session 2026-12-16

- Q: Se una ricerca come «drago» non trova corrispondenze dirette, quando vuoi vedere i modelli affini solo per tema, come un cavaliere Fantasy? → A: Solo su richiesta esplicita, in una sezione distinta.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Trovare il soggetto in entrambe le lingue (Priority: P1)

Come collezionista voglio trovare il soggetto cercato anche quando il nome inglese è scritto senza spazi.

**Priorità**: un risultato solo tematico può nascondere proprio il modello cercato.

**Prova indipendente**: usare un catalogo sintetico con soggetti noti, un cavaliere solo Fantasy e una parete attribuita a Dragon’s Rest.

**Scenari di accettazione**:

1. **Dati** `BlueDragon`, il cavaliere e la parete, **quando** cerco `drago` o `dragon`, **allora** `BlueDragon` è primo; né il cavaliere né la parete sono corrispondenze dirette. Cercando `Fantasy` ritrovo il cavaliere.
2. **Dati** `IceWizard`, `DwarfKing`, `GoblinScout` e il cavaliere, **quando** cerco `wizard`/`mago`, `dwarf`/`nano` o `goblin`, **allora** ciascuna ricerca trova il proprio soggetto prima degli altri e nessun altro è un positivo diretto per il solo tema comune.
3. **Dati** un modello `BlueDragon`, un kit con componente `DragonWing` e una torre nella raccolta `Dragon Valley`, **quando** cerco `dragon`, **allora** il modello precede il kit e il kit precede il solo riferimento di raccolta. Un riferimento secondario non riclassifica il soggetto principale.
4. **Dati** `BlueDragon32mm_AB007`, `BLUE-DRAGON_32mm_AB008` e `Blue_Dragon_75mm`, **quando** cerco `blue dragon 32mm`, **allora** trovo i primi due; `AB007` distingue il primo e il nome originale resta consultabile.
5. **Dato** un ambito con il solo cavaliere Fantasy, **quando** cerco `drago`, **allora** vedo zero corrispondenze dirette e nessuna scheda suggerita. Solo quando chiedo le affinità tematiche compare il cavaliere in una sezione distinta; il totale diretto resta zero.

### User Story 2 - Cercare lo studio senza alterare la classificazione (Priority: P1)

Come proprietario di raccolte organizzate per studio voglio filtrare le opere di un autore anche quando una cartella usa una sigla.

**Priorità**: un’attribuzione sbagliata si propaga a tutta la raccolta.

**Prova indipendente**: confrontare percorsi sintetici equivalenti con studio esteso, sigla contestualizzata, sigla isolata e preparazioni diverse, senza correzioni manuali.

**Scenari di accettazione**:

1. **Data** `Resina/Dragon’s Rest/Città/Wall/32mm/Hollow`, **quando** cerco `Dragon’s Rest` o filtro per quello studio, **allora** ritrovo la parete come scenario in resina da 32 mm; non è una creatura e non risulta pre-supportata. Il motivo dell’attribuzione indica lo studio, non la parete.
2. **Dati** `One Page Rules/Guard`, `OPR_2025-03/Scout` e il codice isolato `OPR-12` senza altri indizi, **quando** cerco lo studio per nome o alias, **allora** ritrovo le prime due opere sotto un unico autore; il filtro autore non include la terza, ancora reperibile per codice.
3. **Dati** tre pack con `Hollow` solo, `Hollow/Presupported` e varianti `Presupported` e `Unsupported` insieme, **quando** confronto lo stato dei supporti, **allora** il primo non dichiara uno stato sulla sola base di `Hollow`, il secondo è pre-supportato e il terzo misto.

### User Story 3 - Restringere la ricerca e sfogliare senza perdere risultati (Priority: P2)

Come utente di una grande raccolta voglio cambiare pagina e vista senza perdere filtri né rivedere la stessa scheda.

**Priorità**: i totali devono aiutare a scegliere il filtro anche quando molti titoli coincidono.

**Prova indipendente**: predisporre in due sorgenti e più cartelle pack distinti con titolo `Città`, tag noti e più file; distribuire i pari merito su almeno tre pagine.

**Scenari di accettazione**:

1. **Dati** questi pack, **quando** cerco `città fantasy` e `CITTA fantasy` nella stessa cartella e sorgente, seleziono due scale e la categoria Scenario e percorro le pagine due volte, **allora** ottengo la stessa sequenza completa senza ripetizioni. Nessun elemento fuori ambito entra nei risultati.
2. **Dato** un solo pack ammesso con due file che ereditano il titolo, **quando** passo da Modelli a File e ritorno, **allora** vedo un pack, due file, poi lo stesso pack, a ricerca e filtri invariati. Cercando invece un nome esclusivo di un componente trovo il pack e, in File, solo quel componente.
3. **Data** una ricerca attiva, **quando** cancello il testo, **allora** i filtri rimasti continuano a operare nel sottoalbero; rimuovendo anche quelli ritrovo cartelle e voci nell’ordine ordinario.

### User Story 4 - Ritrovare il catalogo aggiornato e le proprie correzioni (Priority: P2)

Come utente con un catalogo già popolato voglio beneficiare delle nuove regole senza ricatalogare a mano né perdere le eccezioni.

**Priorità**: limitare le correzioni alle nuove importazioni lascerebbe irrisolta la ricerca sulle raccolte esistenti.

**Prova indipendente**: partire da schede precedenti con associazioni obsolete, un’aggiunta e un’esclusione su attributi distinti, un archivio con impronta verificata e un segnaposto senza impronta.

**Scenari di accettazione**:

1. **Dato** il catalogo precedente, **quando** riapro l’applicazione e termina l’aggiornamento automatico, **allora** la navigazione è rimasta disponibile, il solo Fantasy non vale più come drago e il solo `Hollow` non vale più come pre-supporto, anche nei filtri e nei conteggi. Le correzioni prevalgono.
2. **Dato** un pack o archivio corretto con impronta verificata, **quando** lo sposto o rinomino esternamente senza cambiarne il contenuto e ripeto la scansione, **allora** aggiunta ed esclusione restano efficaci in entrambe le viste.
3. **Dato** un segnaposto o un antenato non residente, **quando** aggiorno la classificazione, cerco, filtro, scorro e seleziono in 2D, **allora** non si scarica nulla e le correzioni della scheda ancora presente sono conservate.

### Edge Cases

- Nessun positivo nell’ambito, anche se esistono modelli dello stesso tema altrove: zero corrispondenze dirette. Una pagina oltre l’ultima è vuota, con totali invariati.
- Solo spazi o punteggiatura non annullano i filtri. Accenti, apostrofi tipografici o semplici, trattini e termini misti non causano errori. Un titolo composto solo da codici resta leggibile e non vuoto.
- Uno studio non censito resta cercabile per testo, senza diventare un nuovo autore. Una raccolta omonima di un soggetto non prova da sola il contenuto di ogni pack.
- Un’immagine sfusa resta solo in File, senza tag di modello. `Dragon’s Rest/Wall.png` è reperibile per `Dragon’s Rest` e `Wall`, non per il soggetto `dragon` né tramite il filtro autore. Un file non eredita il nome di un altro file dello stesso pack.
- Se la scheda scompare prima della verifica dell’impronta, non trasferire correzioni per sola omonimia. Se l’impronta diventa disponibile mentre la scheda esiste, le correzioni la seguono nei successivi spostamenti.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: La ricerca deve distinguere equivalenti diretti IT/EN, soggetti specifici, categorie e temi. `drago`/`draghi`/`dragon`, `mago`/`wizard`, `nano`/`dwarf` e `goblin` devono identificare i rispettivi soggetti. Un tema o una categoria da soli non provano il soggetto, neppure in assenza di risultati diretti. Una richiesta esplicita di tema o categoria resta ampia.
- **FR-002**: Ogni concetto richiesto deve essere soddisfatto, accettando le sue varianti come alternative. Conservare le espressioni composte esistenti, tra cui `pupazzetti fantasy`, `scenari fantascienza` e `già supportato`, e rispettare sempre i filtri espliciti, anche se incompatibili con il testo.
- **FR-003**: Riconoscere parole concatenate, cambi di maiuscola, separatori, accenti e confini tra parole e numeri nei nomi e nelle ricerche. Mantenere consultabili e ricercabili nomi originali e codici, inclusi gli zeri iniziali, oltre ai titoli leggibili.
- **FR-004**: A parità degli altri vincoli, ordinare le corrispondenze per soggetto o titolo prima di quelle limitate ai componenti e queste prima del solo contesto di percorso. Non presentare una coincidenza nel solo nome dello studio come soggetto. Solo in assenza di corrispondenze dirette, consentire di mostrare le affinità tematiche su richiesta esplicita in una sezione distinta. Escluderle dai risultati diretti, dai relativi conteggi e dalle misure di precisione e recupero.
- **FR-005**: A catalogo, ambito e ricerca invariati l’ordine deve essere ripetibile anche a parità di titolo e pertinenza. Dividere i risultati in pagine non deve cambiare la sequenza, saltare o duplicare voci distinte.
- **FR-006**: Distinguere nel percorso tecnologia, autore, collezione o uscita, soggetto, scala e preparazione. Un indizio specifico vicino al modello prevale su un contesto generico contrario. Rendere consultabile la motivazione dei tag automatici e non attribuirli in assenza di indicazioni sufficienti.
- **FR-007**: Consentire ricerca e filtro per studio censito, riconoscendo Dragon’s Rest e riunendo One Page Rules, OnePageRules e OPR quando il contesto conferma l’autore. Una sigla ambigua isolata non basta per attribuire lo studio. Per i file senza modello conservare il nome dello studio come prova testuale di autore distinta dal soggetto, senza attribuire tag né contribuire al filtro autore o ai suoi conteggi.
- **FR-008**: `Hollow` da solo non deve determinare presenza né assenza dei supporti. Rispettare indicazioni esplicite e distinguere i pack misti.
- **FR-009**: Conservare testo, cartella, sorgente e filtri al cambio vista. Accettare almeno uno dei valori selezionati nella stessa dimensione e richiedere tutte le dimensioni attive. Con testo o filtri di classificazione cercare ricorsivamente nell’ambito, senza schede cartella; senza entrambi conservare la navigazione e l’ordine consueti.
- **FR-010**: Contare modelli e file distinti sull’intero insieme pertinente, non sulla pagina. I file ereditano il contesto del modello ma non i nomi dei file fratelli. Per ogni opzione di filtro contare le voci della vista corrente rispettando testo, ambito e tutti i filtri tranne quelli della dimensione conteggiata.
- **FR-011**: Applicare automaticamente all’avvio le regole bilingui versionate alle schede mancanti di classificazione o obsolete e aggiornare anche gli indici di ricerca esistenti, senza bloccare la navigazione né richiedere una nuova importazione. A parità di dati, una nuova indicizzazione deve produrre gli stessi esiti.
- **FR-012**: Conservare la correzione puntuale con valori censiti. Aggiunte ed esclusioni prevalgono subito nella classificazione, nella ricerca per tag e nei conteggi, anche dopo aggiornamenti e scansioni. Legarle all’impronta verificata appena disponibile e conservarle dopo spostamento o rinomina a contenuto invariato; in sua assenza conservarle sulla scheda presente senza trasferimenti incerti.
- **FR-013**: Lasciare intatte sorgenti, struttura dei pack e copertine. Conservare lo stato solo nell’area dati dell’applicazione. Prima di esplorare cartelle o aprire file locali verificare dai soli metadati radice, ogni antenato ed elemento; in caso di non residenza, richiamo, collegamento non sicuro o verifica incerta interrompere l’accesso, anche per anteprime.
- **FR-014**: Usare per ricerca, filtri, navigazione e selezione 2D solo catalogo e miniature locali. Nessun trasferimento da Dropbox, avvio di scene 3D o lettura di geometrie nelle schede. Riclassificare i segnaposto dai soli dati già disponibili. Il visualizzatore resta su richiesta esplicita.

### Key Entities

- **Richiesta**: testo e concetti cercati, ambito di cartella e sorgente, filtri, vista e pagina.
- **Corrispondenza**: modello o file distinto e motivo del ritrovamento (soggetto, titolo, componente, autore o altro contesto). Un’affinità tematica non equivale a un positivo per soggetto.
- **Scheda e classificazione**: nome originale, titolo, componenti, attributi motivati e studio con alias riconosciuti. Una correzione riguarda un valore sulla scheda e, quando verificata, la sua identità di contenuto.
- **Ricerca annotata**: richiesta riproducibile con positivi noti, esclusioni e precedenze attese stabiliti prima della prova per la vista considerata.

## Success Criteria *(mandatory)*

### Protocollo di confronto

Usare una raccolta sintetica riproducibile di almeno **10.000 modelli**, senza dati privati. Fissare prima del confronto almeno **20 ricerche distinte** con risultati attesi annotati, includendo i casi delle quattro storie, richieste composte, filtri, casi senza positivi e casi con soli vicini tematici. Eseguire ogni ricerca in entrambe le viste, nelle medesime condizioni e sulla stessa macchina: versione precedente, catalogo esistente dopo aggiornamento completato, poi catalogo reindicizzato. A parità di contenuto e correzioni registrare per ogni prova i primi 20 risultati ordinari o tutti se meno, anche quando sono zero, i totali e il tempo. Confrontare separatamente ciascuna vista e ciascuna fase con la precedente versione.

- **Precisione nei primi 20**: positivi annotati ritrovati nelle prime 20 posizioni divisi per le voci effettivamente restituite in quelle posizioni. Con positivi attesi ma nessuna voce vale zero.
- **Recupero nei primi 20**: positivi noti ritrovati nelle prime 20 posizioni divisi per tutti i positivi noti della richiesta. Contare ciascuna identità una sola volta. Per entrambe le misure usare la media delle ricerche con positivi; valutare separatamente quelle senza positivi, senza divisioni per zero.
- **Latenza**: tempo dalla conferma della richiesta alla prima pagina con totali aggiornati o all’esito vuoto visibile. Misurare anche le ricerche vuote di risultati, senza confondere il tempo di risposta con quello di scorrimento.

### Measurable Outcomes

- **SC-001**: Dopo aggiornamento e dopo reindicizzazione, in entrambe le viste, la precisione media nei primi 20 migliora rispetto al riferimento (o resta al 100% se già perfetta) e il recupero medio non diminuisce. Il 100% dei casi senza positivi ha zero risultati diretti e non mostra affinità tematiche prima della richiesta esplicita.
- **SC-002**: In tutti i confronti delle storie 1 e 2 si rispettano precedenze, equivalenze, codici, attribuzioni e stati attesi. Zero falsi soggetti dovuti al solo tema o studio, zero attribuzioni dalla sola sigla ambigua e zero pre-supporti dedotti dal solo `Hollow`.
- **SC-003**: Nel 100% delle prove della storia 3, sequenze complete, totali e conteggi per opzione coincidono con le annotazioni della vista; zero omissioni, ripetizioni o perdite di filtri. La ricerca cancellata ripristina il comportamento precedente.
- **SC-004**: Il 100% delle schede di prova obsolete riflette le nuove regole senza reimportazione; dopo reindicizzazione coincidono classificazioni, insiemi di risultati e conteggi. Il 100% delle correzioni della storia 4 sopravvive nei casi di identità verificata o scheda conservata; zero trasferimenti per sola omonimia.
- **SC-005**: In ciascuna vista dopo aggiornamento e reindicizzazione almeno il 95% delle ricerche risponde in meno di 100 ms. Durante lo scorrimento della raccolta di prova l’obiettivo resta sotto 16 ms per fotogramma.
- **SC-006**: Nelle prove di aggiornamento semantico e navigazione, inclusi segnaposto su radice, antenato o elemento e verifiche incerte: 0 byte scaricati da Dropbox, 0 accessi ai contenuti protetti, 0 scritture nelle sorgenti, 0 modifiche a composizione dei pack o copertine e 0 attivazioni 3D o letture di geometrie nelle schede.

## Assumptions

- Si estendono [M3](../003-taxonomy-smart-folders/spec.md), il [vocabolario bilingue](../../docs/03-TAXONOMY-ENGINE.md) e le [viste esistenti](../../docs/04-UI-UX-AND-IPC.md), con le protezioni locali e Dropbox già vigenti. I casi specifici di tema, autore e `Hollow` qui descritti correggono le precedenti interpretazioni troppo ampie.
- Come da [perimetro prodotto §5](../../docs/01-PRODUCT-SPEC.md) e [roadmap M5](../../docs/05-ROADMAP.md), sono esclusi configuratori, tagging libero, classificazione visiva, servizi esterni, modifiche a famiglie, copertine e navigazione, integrazioni slicer e gestione duplicati. Nessun peso di ordinamento è prescritto.
