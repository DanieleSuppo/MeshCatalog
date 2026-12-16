# 011-duplicate-management — Individuazione e confronto dei duplicati esatti

Input per `/speckit-specify` · MeshCatalog M5 (v2+)

- `GIT_BRANCH_NAME=011-duplicate-management`
- `SPECIFY_FEATURE_DIRECTORY=specs/011-duplicate-management`

Usa questi identificativi espliciti, non il prossimo numero libero. Conserva `spec_prompt.md`. Segui `AGENTS.md` e la Costituzione vigente in `.specify/memory/constitution.md`. Leggi `docs/01-PRODUCT-SPEC.md` §5, `docs/05-ROADMAP.md` e `docs/02-ARCHITECTURE.md`, le specifiche 001 e 004 e i risultati effettivi di 008. Verifica sul ramo di partenza quali funzionalità esistono già.

## Obiettivo utente

Voglio sapere quali contenuti sono identici e dove si trovano, senza scambiare varianti di stampa per duplicati. Voglio distinguere ripetizioni logiche e spazio potenzialmente recuperabile. Questo verticale è di sola analisi.

## Comportamento richiesto

1. Raggruppa le occorrenze con identità binaria verificata. Mostra nome, sorgente, posizione, dimensione, eventuale archivio, stato e motivo del confronto. Mantieni raggiungibile ogni occorrenza dal catalogo.
2. Confronta solo prove compatibili e riferite alla revisione corrente. BLAKE3 e Dropbox content_hash non sono direttamente confrontabili. Nome, dimensione, miniatura simile e CRC da soli non dimostrano uguaglianza. Se manca una prova, distingui candidato e non verificabile da duplicato confermato.
3. Distingui ZIP identici, singoli membri identici e corrispondenza completa o parziale tra archivio e cartella estratta. Considera struttura, molteplicità e contenuti extra. Non implicare che due contenitori siano identici per un solo membro comune.
4. Distingui byte logici ripetuti, occupazione locale e remota, contenuti compressi e spazio non stimabile. Evita doppi conteggi di percorsi sovrapposti, membri ZIP e segnaposto. Aggiorna i gruppi dopo spostamento, modifica o scomparsa di un file senza trasferire correzioni tra copie.
5. Offri «Copia percorso negli appunti» per ogni occorrenza, su azione esplicita. Copia come testo il percorso locale o Dropbox già catalogato; per un membro ZIP distingui il percorso dell’archivio da quello interno. Non includere credenziali o link temporanei. Non interrogare il filesystem, aprire Esplora file o invocare la Shell.

## Scenari da rendere verificabili

- Tre copie da 10 MB in file locali indipendenti danno 20 MB logici ridondanti, non 30. Non contare un segnaposto remoto come spazio locale recuperabile.
- Due omonimi diversi e uno STL con supporti rispetto all’originale non sono duplicati confermati. Due copie rinominate con identità verificata lo sono. Una revisione non più valida perde la conferma.
- Copia un percorso Unicode con spazi, un segnaposto online-only e un membro ZIP anche offline. Verifica testo esatto, zero accessi alla sorgente e zero richieste Dropbox. Se gli appunti non sono disponibili segnala il problema senza mostrare una falsa conferma.
- Prova ZIP completo, parziale, annidato o non leggibile, cartella con file extra e hash incompatibili. Verifica zero scritture sulle sorgenti, zero idratazioni e risultati ripetibili.

## Vincoli e confini

Il Principio I prevale sulle precedenti ipotesi di pulizia. Escludi Cestino, eliminazione, rinomina, spostamento, riscrittura di archivi e azioni Dropbox distruttive. Qualsiasi pulizia richiede prima un emendamento costituzionale esplicito e un verticale separato. Non scaricare originali per completare hash mancanti.

Sorgenti in sola lettura. Rispetta la protezione anti-idratazione anche su radici e antenati. La navigazione 2D usa solo catalogo e cache locali: zero byte da Dropbox, nessun WebGL o parsing di mesh nelle schede, obiettivo < 16 ms per frame. Usa casi sintetici riproducibili, senza includere dati privati nel repository.

## Da chiarire se ancora aperto

Presentare i candidati non verificati in una sezione separata o soltanto su richiesta? Quali confronti tra archivi e cartelle sono utili quando le prove sono incomplete?

Produci in italiano solo `spec.md` e `checklists/requirements.md` per questo verticale. Definisci storie prioritarie indipendentemente verificabili, requisiti funzionali, casi limite e criteri di successo misurabili. Separa osservazioni storiche e obiettivi. Fermati prima di `/speckit-clarify`: niente piano, task o codice.
