# Contratto IPC e UI — Anteprime 007

## DTO (additivo)

Estendere `ThumbnailDto` con `preferredFrame?: number | null` (`preferred_frame: Option<u8>` in Rust, serializzato camelCase). `id`, `origin`, `frameCount`, `width` e `height` invariati. Valore non nullo ammesso solo per `frameCount: 4`, dimensioni 1024×256, stato valido e analisi della versione corrente, intero in `[0,3]`. Preferenza assente, nulla, frazionaria, fuori intervallo o con `frameCount: 1` → `0` in UI. Cache non servibile → miniatura `null`/assente, non indice zero dello stesso asset.

Usare la stessa proiezione ovunque si emette `ThumbnailDto`: `search_catalog` (hero modelli/affinità, anteprima di ciascun file, hero/mosaico/scrub cartelle) e `get_model_detail` (hero e file). I JSON delle cartelle mantengono gli ID e il lookup SQLite in batch; nessuna lettura aggiuntiva di cache/mesh nelle query. In **Singoli File** una scheda mostra solo il proprio `thumbnail`; non prende in prestito hero o anteprima di un altro file. Il dettaglio mantiene elenco e accesso alle guide con i meccanismi esistenti, anche quando il pack non ha hero.

## Rendering 2D e ripiego

- CSS normale: WebP singolo o uno dei quattro ritagli esistenti. Dopo arrivo DTO stare sulla preferita; scrub del puntatore divide l'area in quattro zone `0–3` e all'uscita rimuove l'override, non imposta `0`. Se cambia miniatura, contesto virtualizzato o preferenza durante l'hover, partire dalla nuova preferita senza riportare uno scrub vecchio. Non abilitare scrub su touch se già escluso.
- Smart Folder: applicare la stessa vista iniziale a hero, ai tre riquadri e al campione aperto. Non usare il movimento del puntatore della cartella per cambiare l'angolo del campione: continua a scegliere il modello. Frecce/Escape/blur, badge e struttura della card invariati.
- Se manca una rappresentazione valida: segnaposto esistente senza CTA nuova. Una guida non rappresentativa non lo sostituisce e non genera mai trasferimento o render automatico. Se un asset diventa non servibile, nessuna immagine di un altro file/versione viene usata per riempire il suo spazio; per la cover del pack/cartella è ammessa solo un'alternativa rappresentativa propria.
- Vietati `Canvas`, `getImageData`, estrazione di pixel, classificazione, chiamate 3D e accesso diretto a percorsi. La normale decodifica del browser per mostrare il WebP non è analisi di angolazione.

## Aggiornamenti e trasporto

`mcthumb` resta asincrono, solo ID numerici positivi e immutabili, senza percorsi o parametri URL; `assetProtocol` resta disabilitato. Conservare guard su cache e reparse, verifica hash/lunghezza/dimensioni, risposte non valide `no-store`. La conferma di un guasto cache e la rivalutazione rimangono nel worker Rust. L'IPC di ricerca non fa retry di immagini né invoca acquisizioni.

Riutilizzare `indexer://batch_updated` con campi esistenti e aggiungere `previewOnly?: true` per commit contenenti soltanto modifiche alle anteprime. Assente equivale a evento attuale. Emettere identificativi di modelli e cartelle interessati, anche se cambia solo la preferenza di una miniatura condivisa; per soli file orfani, è comunque necessario un refresh della vista (lista modelli vuota). Per aggiornamenti misti usare il comportamento ordinario. La UI aggiorna pagina visibile e dettaglio interessato con il debounce esistente, conservando query, filtri, selezione e ancoraggio di scroll. Un batch `previewOnly` non invalida la cache delle mesh del viewer. Nessun comando nuovo e nessuna modifica alle richieste o alle conferme del viewer.
