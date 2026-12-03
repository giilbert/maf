use anyhow::Context as _;
use reqwest::header::HeaderMap;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::config::{GlobalConfig, ProjectConfig};

pub struct Context {
    pub client: reqwest::Client,
    pub global_config: GlobalConfig,
    pub project_config: Option<ProjectConfig>,

    server_url: Option<Url>,
}

impl Context {
    pub fn new() -> anyhow::Result<Self> {
        let global_config = GlobalConfig::load()?;

        let mut headers = HeaderMap::new();
        headers.insert(
            "Authorization",
            format!("Bearer {}", global_config.token.as_deref().unwrap_or(""))
                .parse()
                .context("failed to parse header")?,
        );

        let server_url = global_config
            .server_url
            .clone()
            .and_then(|url| Url::parse(&url).ok());

        let client = reqwest::Client::builder()
            .default_headers(headers)
            .build()
            .context("failed to build client")?;

        Ok(Context {
            client,
            server_url,
            global_config,
            project_config: ProjectConfig::load()?,
        })
    }

    /// Returns the current project's configuration, or an error if the command is not run inside
    /// a project.
    pub fn assert_project(&self) -> anyhow::Result<&ProjectConfig> {
        self.project_config.as_ref().ok_or_else(|| {
            anyhow::anyhow!(
                "No project configuration found in the current directory or any parent directory."
            )
        })
    }

    /// Returns an error if the user is not logged in.
    pub fn assert_token(&self) -> anyhow::Result<()> {
        let token = self.global_config.token.as_deref();
        if token.is_some_and(|t| !t.is_empty()) {
            Ok(())
        } else {
            anyhow::bail!(
                "You need to be logged in to perform this action. Please run `maf auth login`."
            )
        }
    }

    pub fn url(&self, url: impl AsRef<str>) -> anyhow::Result<Url> {
        self.server_url
            .clone()
            .ok_or_else(|| anyhow::anyhow!("MAF_CLI_SERVER_URL environment variable is not set"))?
            .join(url.as_ref())
            .context("failed to join url")
    }

    pub async fn fetch(
        &self,
        url: impl AsRef<str>,
        fetch: impl FnOnce(reqwest::Client, Url) -> reqwest::RequestBuilder,
    ) -> anyhow::Result<reqwest::Response> {
        let url = self.url(url).context("failed to join url")?;
        let request = fetch(self.client.clone(), url);
        let response = request.send().await?;

        if response.status().is_success() {
            Ok(response)
        } else {
            Err(handle_error_response(response).await.into())
        }
    }

    pub async fn get<T: DeserializeOwned>(&self, url: impl AsRef<str>) -> anyhow::Result<T> {
        self.fetch(url, |client, url| client.get(url))
            .await?
            .json()
            .await
            .context("Failed to deserialize response")
    }

    pub async fn post<T: DeserializeOwned>(
        &self,
        url: impl AsRef<str>,
        body: impl Serialize,
    ) -> anyhow::Result<T> {
        self.fetch(url, |client, url| client.post(url).json(&body))
            .await?
            .json()
            .await
            .context("Failed to deserialize response")
    }

    pub async fn delete<T: DeserializeOwned>(
        &self,
        url: impl AsRef<str>,
        body: impl Serialize,
    ) -> anyhow::Result<T> {
        self.fetch(url, |client, url| client.delete(url).json(&body))
            .await?
            .json()
            .await
            .context("Failed to deserialize response")
    }
}

/// A non-success HTTP response from the MAF server. Callers can `downcast_ref` to this to react
/// to specific statuses (e.g. 404).
#[derive(Debug, thiserror::Error)]
#[error("Request failed with status: {status}.\nMessage: \"{message}\"")]
pub struct HttpError {
    pub status: reqwest::StatusCode,
    pub message: String,
}

/// Turns a non-success response into an [`HttpError`]. Bodies that are not MAF error JSON (for
/// example an HTML 502 page from a proxy) still keep their status code.
pub async fn handle_error_response(response: reqwest::Response) -> HttpError {
    let status = response.status();
    let body = response.text().await.unwrap_or_default();

    let message = match serde_json::from_str::<ErrorResponse>(&body) {
        Ok(error) if error.r#type == "error" => error.data.message,
        _ if body.trim().is_empty() => "<empty response body>".to_string(),
        _ => {
            const MAX_LEN: usize = 200;
            let mut text: String = body.chars().take(MAX_LEN).collect();
            if body.chars().count() > MAX_LEN {
                text.push('…');
            }
            text
        }
    };

    HttpError { status, message }
}

#[derive(Deserialize)]
struct ErrorResponse {
    #[serde(rename = "type")]
    r#type: String,
    data: ErrorMessage,
}

#[derive(Deserialize)]
struct ErrorMessage {
    message: String,
}
