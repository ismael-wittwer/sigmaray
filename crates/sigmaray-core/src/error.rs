use thiserror::Error;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("invalid parameters: {0}")]
    InvalidParams(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("output already exists: {0}")]
    OutputExists(String),
    #[error("operation cancelled")]
    Cancelled,
    #[error("model or plugin unavailable: {0}")]
    Unavailable(String),
    #[error("provider error: {0}")]
    Provider(String),
    #[error("gpu error: {0}")]
    Gpu(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Other(String),
}

impl Error {
    pub fn other(msg: impl std::fmt::Display) -> Self {
        Error::Other(msg.to_string())
    }

    pub fn input(msg: impl std::fmt::Display) -> Self {
        Error::InvalidInput(msg.to_string())
    }

    pub fn params(msg: impl std::fmt::Display) -> Self {
        Error::InvalidParams(msg.to_string())
    }

    /// Stable machine-readable error code, shared by the CLI, MCP and HTTP front-ends.
    pub fn code(&self) -> &'static str {
        match self {
            Error::InvalidInput(_) => "invalid_input",
            Error::InvalidParams(_) => "invalid_params",
            Error::NotFound(_) => "not_found",
            Error::OutputExists(_) => "output_exists",
            Error::Cancelled => "cancelled",
            Error::Unavailable(_) => "unavailable",
            Error::Provider(_) => "provider_error",
            Error::Gpu(_) => "gpu_error",
            Error::Io(_) => "io_error",
            Error::Other(_) => "error",
        }
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::InvalidParams(e.to_string())
    }
}
