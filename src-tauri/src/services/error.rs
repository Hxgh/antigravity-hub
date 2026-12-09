use std::fmt;

/// Structured service-layer error carrying an HTTP-compatible status code and user-facing message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceError {
    pub status: u16,
    pub message: String,
}

impl ServiceError {
    pub fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(400, message)
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(401, message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(403, message)
    }

    pub fn payload_too_large(message: impl Into<String>) -> Self {
        Self::new(413, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(500, message)
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ServiceError {}

impl From<(u16, String)> for ServiceError {
    fn from((status, message): (u16, String)) -> Self {
        Self { status, message }
    }
}

impl From<ServiceError> for (u16, String) {
    fn from(err: ServiceError) -> Self {
        (err.status, err.message)
    }
}

impl From<ServiceError> for String {
    fn from(err: ServiceError) -> Self {
        err.message
    }
}
