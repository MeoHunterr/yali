use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

pub const DEFAULT_API_SERVER_PORT: u16 = 11435;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiServerConfig {
    pub port: u16,
    pub enable_cors: bool,
    pub api_key: Option<String>,
}

impl fmt::Debug for ApiServerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiServerConfig")
            .field("port", &self.port)
            .field("enable_cors", &self.enable_cors)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

impl Default for ApiServerConfig {
    fn default() -> Self {
        Self {
            port: DEFAULT_API_SERVER_PORT,
            enable_cors: false,
            api_key: None,
        }
    }
}

impl ApiServerConfig {
    pub fn normalized_api_key(&self) -> Option<&str> {
        self.api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn validate(&self) -> Result<(), CoreError> {
        if let Some(raw) = &self.api_key
            && (raw.contains('\r') || raw.contains('\n'))
        {
            return Err(CoreError::Validation(
                "api_key must not contain CR/LF characters".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiServerStatus {
    pub running: bool,
    pub bind_addr: Option<String>,
    pub port: u16,
    pub enable_cors: bool,
    pub require_api_key: bool,
}

impl Default for ApiServerStatus {
    fn default() -> Self {
        Self {
            running: false,
            bind_addr: None,
            port: DEFAULT_API_SERVER_PORT,
            enable_cors: false,
            require_api_key: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApiRequestLog {
    pub timestamp_unix_ms: i64,
    pub method: String,
    pub path: String,
    pub model: Option<String>,
    pub status: u16,
    pub latency_ms: u64,
    pub tokens_per_second: Option<f64>,
}
