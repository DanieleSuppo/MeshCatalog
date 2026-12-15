# Contratto — Pacchetto e ciclo di vita Windows x64

## Interfaccia pubblica

- Setup personale `1.0.0` x64. Firma facoltativa, protezioni Windows invariate. Non pubblicare.
- Installer interattivo per l'utente corrente. Scope stabile, percorso binari richiesto (da verificare sul template in T003 e imporre in T010) `%LOCALAPPDATA%\Programs\MeshCatalog`, Start `MeshCatalog`, disinstallazione via UI Windows. Versione `1.0.0` verificabile nell'app e nei metadati Windows. Icona coerente su setup, Start e taskbar.
- Nessun nuovo IPC, protocollo, servizio di update, opzione di pulizia app-data o flag di compatibilità pubblici. I comandi Dropbox esistenti restano invariati. Nessun input da utente finale per identificativo o segreti.

## Condizioni ed esiti

| Operazione | Condizione | Esito osservabile |
|---|---|---|
| Installazione offline | Runtime WebView2 Evergreen valido già presente | Nessuna richiesta di download del setup. Avvio dal menu Start e catalogo locale disponibili senza rete. |
| Installazione online per prerequisito | WebView2 assente | Solo il percorso Microsoft Evergreen usa rete. Dopo installazione, nuova rilevazione del runtime e completamento del setup. |
| Errore prerequisito | Download negato/indisponibile, bootstrapper fallito o runtime ancora assente | Messaggio che identifica WebView2 e invita a rieseguire lo stesso installer quando disponibile. Nessun successo, nessuna nuova registrazione operativa; copia precedente e stato dati intatti. |
| Annullamento/errore/uso concorrente | Utente annulla, file in uso o errore di copia | Nessun falso successo. Chiudere l'app normalmente se in uso e ritentare; non terminare forzatamente scritture. Stato dati intatto. Non si garantisce rollback atomico dei binari dopo un errore in fase copia. |
| Sostituzione diretta | Copia NSIS compatibile, stesso utente, app chiusa | Setup finale riconosce e sostituisce la copia esistente nello stesso percorso senza disinstallazione preliminare. Verificare che non passi dal percorso di disinstallazione e che restino un solo collegamento e una sola registrazione. ID/schema/caricamento dati invariati. |
| Disinstallazione e reinstallazione | Stesso utente, app chiusa | Solo binari e registrazione applicativa rimossi. Nessuna opzione di cancellazione stato. Reinstallare e ritrovare catalogo e config precedenti. Il runtime WebView2 di sistema non è rimosso. |
| Avvio e uso Dropbox | Pacchetto con App Key valida; rete e consenso disponibili | Autorizzazione nel browser, PKCE con callback loopback, prima sync. Offline/consenso negato: stato scollegato, errore recuperabile e locale fruibile. Nessun token o dettaglio sensibile nei messaggi. |

## Limiti di scrittura ed evidenza

- Lo scope del setup contiene file installati, shortcut e chiavi proprie; staging e runtime Microsoft hanno percorsi propri. Non accettare root arbitrarie o reparse/registrazioni che deviano la destinazione. Nessun accesso del setup alle sorgenti, cancellazione generica della root dati o azione di pulizia DPAPI.
- Preservare file e impostazioni prima di entrambe le transizioni. Stesso utente; niente cambio di scope o promessa di migrazione da copie portabili/installer non correlati.
- Versione unica `1.0.0`. Il test in-place usa lo stesso installer.
- Il driver PowerShell usa `MESHCATALOG_DROPBOX_CLIENT_ID` di processo o, solo se assente, legge la stessa chiave dal `.env` della root senza eseguirlo. Rifiuta valori vuoti. Solo il valore pubblico arriva alla compilazione; niente lookup runtime nella release.
- [Verifiche sul PC personale](../quickstart.md) associate allo SHA-256 del setup.
