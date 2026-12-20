# Fixture sintetiche 007 — oracolo fissato prima del codice

Seed intero `7007` per permutazioni riproducibili; provare anche ordine inverso e inserimenti singoli. I pixel usano coordinate intere (rettangoli semiaperti), fondo RGBA `(245,245,245,255)`, figura `(48,78,104,255)`; le viste sono strisce orizzontali da 256 pixel. Le dimensioni indicate sono metadati, non allocazioni. ID e percorsi sono sintetici.

| ID | Input fissato | Esito automatico atteso | Suite |
|---|---|---|---|
| 01 | `BlueDragon Complete.stl` 62.600.000 B, `BlueDragon Base.stl` 82.700.000 B, render equivalenti | Complete | Rust hero |
| 02 | `Diplodocus Whole.stl` 15.000.000 B, `Diplodocus Body.stl` 20.000.000 B | Whole | Rust hero |
| 03 | `Basette/round_base.stl`, `Basette/kit_screw.stl`, render | round_base | Rust hero/cartelle |
| 04 | `Kit Assembled.jpg`, `screw.stl` | foto assemblato | Rust hero |
| 05 | `Knight Complete.stl`, `Knight PFV supports.png` | render Knight | Rust hero |
| 06 | `Dragon Set comparison.png`, `Dragon Part 1.stl` | tavola comparativa | Rust hero/cartelle |
| 07 | `Knight Whole.3mf`, `Other Piece.jpg` | incorporata; foto nel dettaglio | Rust hero/IPC |
| 08 | `Knight Whole clean.stl` 10 MB, `Knight Whole supported.stl` 20 MB | clean | Rust hero |
| 09 | `Knight Whole Body.stl`, `Knight Assembled.stl` | Assembled | Rust hero |
| 10 | `Knight A.stl`, `Knight B.stl` equivalenti; ID, batch e ordine invertiti; sprite con 4 copie della stessa vista | A, frame 0, aggregati stabili | Rust hero/cartelle/sprite |
| 11 | frame 0 `[104,152)×[84,172)`, 1 `[43,213)×[94,162)`, 2–3 vuoti | frame 1, zero render | Rust sprite |
| 12 | frame 0 tagliato `[0,230)×[40,210)`, 1–2 uguali `[45,211)×[90,166)` con striscia interna più chiara, 3 solo rumore isolato | frame 1; vuoto → nessuna preferenza | Rust sprite |
| 13 | sprite 1024×256, preferita 2, puntatore a 12,5%, 37,5%, 62,5%, 87,5% | CSS iniziale 2, zone 0–3, leave → 2; cambio contesto o preferita non eredita hover | Frontend scrub |
| 14 | stesso sprite 2 in hero/mosaico/campione; secondo modello sprite 1 | stesso ritaglio 2, cambia modello con scrub/frecce, Escape/blur ripristina | Frontend scrub |
| 15 | singola, assente, null, 1,5, -1, 4, sprite con dimensioni incoerenti; file senza miniatura vicino a render valido | 0, nessuna miniatura presa in prestito | Rust IPC + frontend |
| 16 | profilo 11 spostato al frame 3 nella nuova versione; risultato vecchio arriva dopo | frame 3, nessuna preferenza obsoleta né nuovo render per analisi | Rust sprite/cache |
| 17 | `old` → `new`, stesso hash e formato; sfuso e ZIP, locali e remoti | ID compatibile invariato, zero render | Rust cache |
| 18 | stesso nome, hash A → B, anche ZIP e placeholder; snapshot acquisito con A | nessun riferimento da A per B; stessa versione offline conserva A | Rust cache |
| 19 | WebP rimosso, hash alterato, dimensioni errate, profilo vecchio, cache inaccessibile; recupero identico e poi diverso, ID condiviso | invalid/unavailable non serviti; alternativa o null; byte identici stesso ID, diversi nuovo ID | Rust cache/protocollo + frontend refresh |
| 20 | copia v12 con 2 sorgenti, modelli, file, override e WebP, un asset condiviso; pausa/stop tra batch | DB/cache intatti, WAL/FTS, ripresa idempotente, 0 reimport; schema futuro rifiutato | Rust migrazione/cache |
| 21 | `Knight Guide.pdf`, immagine guida, miniatura valida `Knight Whole`, mesh 100 MiB + 1 | cover valida, guida nel dettaglio, nessuna apertura/download/render, 3D solo su richiesta | Rust hero/cache + frontend sentinelle |
| 22 | come 21 senza miniatura rappresentativa | segnaposto, guida nel dettaglio e stessi contatori | Rust hero/cache + frontend sentinelle |
| 23 | pack separati con foto, guida, incorporata, P2 fallita/saltata; hero e cache alternati | nessuna eleggibilità P3 | Rust Dropbox |
| 24 | pack senza immagini, 2 mesh ordinate; toggle off/on/off, prima rifiutata; ciascuna soglia P2/P3 a -1/0/+1, ZIP 500.000.000 B | off zero, on al massimo una mesh idonea volatile, nessuna seconda; inclusività, Range 206 cumulativo ≤ 9.999.999 B e niente archivio intero | Rust Dropbox/estrattori/coda |
| 25 | guard sintetico su file/cartella/radice/antenato: offline, recall, reparse non ammesso, lookup fallito | nessun open/enum/byte; 2D e rivalutazione senza geometria/rete | Rust guard/cache + frontend sentinelle |
| 26 | viewer a 1 GiB/15 M e ciascun +1, toggle on/off, annullamento, stream troncato, ZIP/XML/MSH1 non validi, immagine remota | 2D 0 byte, conferma unica oltre soglia senza rimuovere sicurezza; non-mesh azione separata con MB, immagini senza tetto di policy | Rust viewer + frontend risorse |

Le prove automatiche non attestano WebView2, GPU, NTFS/Win32 reale, byte di idratazione, latenza su 10.000 schede o qualità del campione privato. Misurarli separatamente su Windows secondo quickstart §§2–3. DB/cache temporanei sotto `/tmp`; prima di migrare, chiudere ogni connessione e copiare insieme DB e cache v12 di prova. Ripristinare quella coppia; non abbassare `user_version`. Usare Node LTS ≥ 22.12.0 e `npm ci` con il lockfile.
