# Modello dati — Installer Windows v1.0

Modello di rilascio, non nuove tabelle o configurazioni. Il setup non apre il database e non legge, converte o copia lo stato utente.

| Entità | Campi e vincoli |
|---|---|
| Candidato | Tag `v1.0.0`, versione `1.0.0`, commit, target `x86_64-pc-windows-msvc`, bundle NSIS, filename, SHA-256, stato Authenticode/signer se firmato, toolchain e lockfile. L'hash identifica esattamente il pacchetto in tutte le prove. |
| Copia installata | Versione PE/visualizzata, product name e identifier `MeshCatalog`, scope utente, destinazione richiesta (da verificare con T003/T030) `%LOCALAPPDATA%\Programs\MeshCatalog`, collegamento Start e registrazione NSIS. Per sostituzione diretta la copia di input deve essere veramente installata, con identità uguale e versione diversa (`0.9.0` interna). |
| Stato applicativo | `%LOCALAPPDATA%\MeshCatalog\catalog.db` con `user_version=11`, WAL/SHM quando presenti, `config.json`, `cache\thumbs\`, dati webview e eventuale `dropbox-session.dpapi`. Stesso utente tra installazione e riapertura. Nessun campo aggiunto e nessuna nuova root; preservare i dati senza chiedere ricostruzione e senza registrare token. |
| Registrazione Dropbox | Solo App Key pubblica incorporata in release al build; redirect loopback `http://localhost:53682/callback` e scope attuali. ID non nullo al packaging, configurazione validata da OAuth/sync reali. Dati di sessione separati, prodotti dopo consenso, mai input del build/installer. Riuso DPAPI locale per la sessione. |
| Evidenza Windows | SHA-256 candidato, build/edizione/architettura OS, runtime iniziale/finale, rete, stato protezioni invariato, scenario, versione iniziale se applicabile, versione finale e risultato/osservazioni. Conservare riferimento a screenshot/tracce redatti, stato/hash delle fixture residenti, attributi dei placeholder e conteggi di byte. |
| Evidenza contenuto | SHA-256 candidato, inventario prima del bundle e dopo installazione, esito ispezione eseguibili/risorse/eventuali allegati, licenze/notices, assenza file `.env` e credenziali preconfigurati, App Key come unico dato di registrazione. Non riportare risultati sensibili in chiaro; eventuale match blocca. |

## Relazioni e transizioni

- Un candidato ha una verifica contenuto e due serie complete Windows, tutte sullo stesso hash. Solo esiti obbligatori positivi consentono la pubblicazione.
- `Assente → installata` e `0.9.0 → 1.0.0` mutano solo copia installata, collegamenti e registrazione. `Installata → disinstallata → 1.0.0` lascia intatto lo stato applicativo; le normali aperture possono cambiare WAL e metadati, dunque la prova di preservazione è logica (voce, override, config) oltre al controllo d'assenza di cancellazioni.
- `WebView2 assente → prerequisito installato → app installata`; in errore/annullamento il setup non dichiara successo. Ritentare con lo stesso file. Non toccare la vecchia app nella fase prerequisito.
- `Dropbox scollegato → consenso e scambio PKCE → collegato`; negazione/fallimento da stato iniziale mantiene il catalogo locale fruibile e Dropbox non collegato. Disinstallare l'app non equivale a disconnettere Dropbox.
- Versione installata e schema DB sono indipendenti. Nessuna migrazione di 005; nuovo catalogo segue la catena esistente, DB a 11 resta a 11.
