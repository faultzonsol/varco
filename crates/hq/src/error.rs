use std::path::PathBuf;

/// Everything a call to hq can fail with.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Neither `HQ_URL`/`HQ_TOKEN` nor the config file gave a url and a token.
    #[error("not logged in to hq: run `hq login <url> <token>` (or set HQ_URL and HQ_TOKEN); looked in {}", .path.as_ref().map_or_else(|| "<no home directory>".into(), |p| p.display().to_string()))]
    NotLoggedIn { path: Option<PathBuf> },

    /// The config file exists but could not be read or parsed.
    #[error("hq config {}: {message}", .path.display())]
    Config { path: PathBuf, message: String },

    /// The server answered with a non-success status. `message` is the
    /// server's `{error}` text when it sent one, else the raw body (clipped).
    #[error("hq {status}: {message}")]
    Api {
        status: u16,
        message: String,
        /// hq answered (its `{error}`), not something in between.
        from_hq: bool,
    },

    /// Connecting, sending or reading the body failed.
    #[error("hq request failed: {0}")]
    Network(#[from] reqwest::Error),

    /// The response was not the JSON we expected.
    #[error("hq returned unexpected JSON for {what}: {source}")]
    Decode {
        what: String,
        #[source]
        source: serde_json::Error,
    },
}

impl Error {
    /// The HTTP status, for [`Error::Api`].
    pub fn status(&self) -> Option<u16> {
        match self {
            Error::Api { status, .. } => Some(*status),
            Error::Network(e) => e.status().map(|s| s.as_u16()),
            _ => None,
        }
    }

    /// The token is missing, wrong, or lacks the scope: a 401, or a 403 of
    /// hq's own. Cloudflare's 403, on a network it does not trust, passes.
    pub fn is_unauthorized(&self) -> bool {
        match self {
            Error::Api { status: 403, from_hq, .. } => *from_hq,
            _ => self.status() == Some(401),
        }
    }

    pub fn is_not_found(&self) -> bool {
        self.status() == Some(404)
    }

    /// 409: e.g. answering an ask that was already answered.
    pub fn is_conflict(&self) -> bool {
        self.status() == Some(409)
    }

    /// The server's own message (`{error}`), when this is an API error.
    pub fn server_message(&self) -> Option<&str> {
        match self {
            Error::Api { message, .. } => Some(message),
            _ => None,
        }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
