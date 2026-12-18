use serde::{ser::SerializeStruct, Serialize, Serializer};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IpcErrorCode {
    SourceNotFound,
    SourceUnavailable,
    SourceOverlap,
    InvalidPath,
    ScanAlreadyRunning,
    ModelNotFound,
    DatabaseError,
    InternalError,
    FileNotFound,
    CloudPlaceholderBlocked,
    UnsupportedViewerFormat,
    ConfirmationRequired,
    MeshTooLargeBlocked,
    CorruptMeshOrAsset,
    InvalidTag,
    DropboxAuthRequired,
    DropboxAuthFailed,
    DropboxRateLimited,
    DropboxNetworkError,
    RemoteRangeUnsupported,
}

#[derive(Debug, Error)]
pub enum IpcError {
    #[error("Sorgente non trovata.")]
    SourceNotFound,
    #[error("Sorgente non accessibile.")]
    SourceUnavailable,
    #[error("La cartella si sovrappone a una sorgente già registrata.")]
    SourceOverlap,
    #[error("Il percorso non è una cartella valida.")]
    InvalidPath,
    #[error("Una scansione è già in corso per questa sorgente.")]
    ScanAlreadyRunning,
    #[error("Modello non trovato.")]
    ModelNotFound,
    #[error("Operazione sul catalogo non riuscita.")]
    DatabaseError(#[from] rusqlite::Error),
    #[error("Versione dello schema del catalogo non supportata: {0}.")]
    UnsupportedSchema(i64),
    #[error("Impossibile attivare la modalità WAL per il catalogo.")]
    WalUnavailable,
    #[error("Il percorso del catalogo o di un suo file ausiliario non è sicuro.")]
    UnsafeDatabasePath(#[source] std::io::Error),
    #[error("Errore interno.")]
    InternalError,
    #[error("File non trovato.")]
    FileNotFound,
    #[error("Il file non è disponibile localmente senza scaricarlo.")]
    CloudPlaceholderBlocked,
    #[error("Formato non supportato dal visualizzatore.")]
    UnsupportedViewerFormat,
    #[error("Conferma richiesta per caricare un file pesante.")]
    ConfirmationRequired(String),
    #[error("Risorse insufficienti o limite di sicurezza del formato superato.")]
    MeshTooLargeBlocked,
    #[error("Il file è cambiato, è corrotto o non può essere letto.")]
    CorruptMeshOrAsset,
    #[error("Tag non valido. Seleziona un valore del catalogo.")]
    InvalidTag,
    #[error("Riautorizza Dropbox per accedere ai file remoti.")]
    DropboxAuthRequired,
    #[error("Autorizzazione Dropbox non riuscita. Controlla l’account e riprova.")]
    DropboxAuthFailed,
    #[error("Troppe richieste a Dropbox. Attendi e riprova.")]
    DropboxRateLimited,
    #[error("Dropbox non raggiungibile. Controlla la connessione e riprova.")]
    DropboxNetworkError,
    #[error("Dropbox non consente la lettura parziale di questo file. L’archivio non è stato scaricato.")]
    RemoteRangeUnsupported,
}

impl IpcError {
    pub fn code(&self) -> IpcErrorCode {
        match self {
            Self::SourceNotFound => IpcErrorCode::SourceNotFound,
            Self::SourceUnavailable => IpcErrorCode::SourceUnavailable,
            Self::SourceOverlap => IpcErrorCode::SourceOverlap,
            Self::InvalidPath => IpcErrorCode::InvalidPath,
            Self::ScanAlreadyRunning => IpcErrorCode::ScanAlreadyRunning,
            Self::ModelNotFound => IpcErrorCode::ModelNotFound,
            Self::DatabaseError(_)
            | Self::UnsupportedSchema(_)
            | Self::WalUnavailable
            | Self::UnsafeDatabasePath(_) => IpcErrorCode::DatabaseError,
            Self::InternalError => IpcErrorCode::InternalError,
            Self::FileNotFound => IpcErrorCode::FileNotFound,
            Self::CloudPlaceholderBlocked => IpcErrorCode::CloudPlaceholderBlocked,
            Self::UnsupportedViewerFormat => IpcErrorCode::UnsupportedViewerFormat,
            Self::ConfirmationRequired(_) => IpcErrorCode::ConfirmationRequired,
            Self::MeshTooLargeBlocked => IpcErrorCode::MeshTooLargeBlocked,
            Self::CorruptMeshOrAsset => IpcErrorCode::CorruptMeshOrAsset,
            Self::InvalidTag => IpcErrorCode::InvalidTag,
            Self::DropboxAuthRequired => IpcErrorCode::DropboxAuthRequired,
            Self::DropboxAuthFailed => IpcErrorCode::DropboxAuthFailed,
            Self::DropboxRateLimited => IpcErrorCode::DropboxRateLimited,
            Self::DropboxNetworkError => IpcErrorCode::DropboxNetworkError,
            Self::RemoteRangeUnsupported => IpcErrorCode::RemoteRangeUnsupported,
        }
    }
}

impl Serialize for IpcError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct(
            "IpcError",
            if matches!(self, Self::ConfirmationRequired(_)) {
                3
            } else {
                2
            },
        )?;
        state.serialize_field("code", &self.code())?;
        state.serialize_field("message", &self.to_string())?;
        if let Self::ConfirmationRequired(details) = self {
            state.serialize_field("details", details)?;
        }
        state.end()
    }
}
