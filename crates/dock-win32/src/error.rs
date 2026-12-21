use thiserror::Error;

#[derive(Debug, Error)]
pub enum OsError {
    #[error("operating system call failed in {context}: {message}")]
    Api { context: &'static str, message: String },
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("requested operation is unsupported on this platform: {0}")]
    Unsupported(&'static str),
}

pub type OsResult<T> = Result<T, OsError>;
