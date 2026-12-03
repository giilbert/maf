use std::sync::Arc;

use axum::extract::{FromRequestParts, Path};
use axum::http::request::Parts;
use maf_schemas::ErrorResponse;
use maf_schemas::apps::{AppNameAndOrgSlug, RoomKey, RoomKeyAndApp};
use maf_schemas::project_config::ProjectConfigFile;
use uuid::Uuid;

use crate::server::RoomHostImpl;
use crate::server::types::AppOrgPath;

/// Information about an application, a bundled set of code and resources that can be used to create
/// MAF rooms.
///
/// This is the internal representation of an app, with more functionality than the serialized
/// representation [`maf_schemas::apps::App`].
///
/// This struct is also an [`axum::extract::FromRequestParts`] extractor, allowing it to be used in
/// route handlers to automatically look up an app by its name and organization slug from the
/// request path. If the app does not exist, the extractor will return a 404 error response.
///
/// TODO: make sure this isn't getting loaded multiple times per request
#[derive(Debug, Clone)]
pub struct App(Arc<AppInner>);

struct AppInner {
    id: Uuid,
    name: String,
    org: String,
    config: ProjectConfigFile,
    api_client_id: String,
    /// See [`hash_api_secret`].
    api_secret_hash: String,
}

/// Hashes an app API secret for storage and comparison: base64 (standard, padded) of SHA-256.
///
/// The secrets are 32+ random characters, so a fast unsalted hash is enough: there is nothing to
/// brute-force. Must stay in sync with the `hash_app_api_secrets` migration.
pub fn hash_api_secret(secret: &str) -> String {
    use base64::Engine;
    use sha2::{Digest, Sha256};

    base64::engine::general_purpose::STANDARD.encode(Sha256::digest(secret.as_bytes()))
}

impl std::fmt::Debug for AppInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppInner")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("org", &self.org)
            .field("config", &self.config)
            .field("api_client_id", &self.api_client_id)
            .field("api_secret_hash", &"<redacted>")
            .finish()
    }
}

impl App {
    /// Creates a new [`App`] from the serialized representation of an app, parsing the config if it
    /// exists, or using a default config if it does not. If the config is invalid, this function
    /// will return the error from the TOML parser.
    pub fn from_serialized(
        name: impl AsRef<str>,
        org: impl AsRef<str>,
        serialized: maf_schemas::apps::App,
        api_secret_hash: String,
    ) -> Result<Self, maf_schemas::project_config::ProjectConfigError> {
        Ok(Self(Arc::new(AppInner {
            id: serialized.id,
            name: name.as_ref().to_string(),
            org: org.as_ref().to_string(),
            config: serialized
                .config
                .map(|config| ProjectConfigFile::parse(&config))
                .transpose()?
                .unwrap_or_else(|| ProjectConfigFile::default_for(name)),
            api_client_id: serialized.api_client_id,
            api_secret_hash,
        })))
    }

    /// Getter for the app's config, which is a parsed representation of the app's `config` field in
    /// the serialized representation of an app.
    pub fn config(&self) -> &ProjectConfigFile {
        &self.0.config
    }

    /// Getter for the app's ID.
    pub fn id(&self) -> Uuid {
        self.0.id
    }

    /// Getter for the app's name.
    pub fn name(&self) -> &str {
        &self.0.name
    }

    /// Getter for the app's organization.
    pub fn org(&self) -> &str {
        &self.0.org
    }

    /// Checks if the given API credentials match the app's stored credentials. This is used to
    /// authenticate service accounts that are trying to access the app's resources.
    pub fn validate_api_credentials(&self, id: &str, secret: &str) -> bool {
        use subtle::ConstantTimeEq;

        // Constant-time comparison, so response timing does not reveal how much of a guessed
        // secret is correct. Both checks always run (`&`, not `&&`).
        let id_matches = self.0.api_client_id.as_bytes().ct_eq(id.as_bytes());
        let secret_matches = self
            .0
            .api_secret_hash
            .as_bytes()
            .ct_eq(hash_api_secret(secret).as_bytes());
        (id_matches & secret_matches).into()
    }

    /// Returns an [`AppNameAndOrgSlug`] for this app, which is used in various places as a unique
    /// identifier for an app.
    pub fn app_name_and_org_slug(&self) -> AppNameAndOrgSlug {
        // XXX: less clones
        AppNameAndOrgSlug {
            app: self.0.name.clone(),
            org: self.0.org.clone(),
        }
    }

    /// Returns a [`RoomKeyHash`] for the given room key, which can be used to look up a room by its
    /// key in the [`crate::server::room_storage::RoomsStorage`].
    pub fn room_key_hash(&self, room_key: RoomKey) -> RoomKeyAndApp {
        // XXX: less clones
        RoomKeyAndApp {
            app_id: self.app_name_and_org_slug(),
            key: room_key,
        }
    }

    pub fn parse_room_key(&self, room_key: &str) -> Result<RoomKey, ErrorResponse> {
        RoomKey::new(room_key, self.0.config.rooms).ok_or_else(|| {
            ErrorResponse::bad_request(Some(
                "invalid room key for the app's room creation strategy",
            ))
        })
    }
}

impl<R> FromRequestParts<R> for App
where
    R: RoomHostImpl,
{
    type Rejection = ErrorResponse;

    async fn from_request_parts(parts: &mut Parts, state: &R) -> Result<Self, Self::Rejection> {
        let path = Path::<AppOrgPath>::from_request_parts(parts, state)
            .await
            .inspect_err(|err| {
                tracing::error!(
                    error=?err,
                    "the App extractor should only be used on routes with a org_slug and app_name parameter"
                );
            })
            .map_err(|_| ErrorResponse::internal_server_error(None))?;

        let app = state
            .app(path.app_org())
            .await
            .map_err(|err| {
                tracing::error!(error=?err, "failed to look up app");
                ErrorResponse::internal_server_error(None)
            })?
            .ok_or_else(|| ErrorResponse::not_found(Some("App not found.")))?;

        Ok(app)
    }
}

#[cfg(test)]
mod tests {
    use super::hash_api_secret;

    #[test]
    fn hash_matches_database_migration_format() {
        // Produced by the migration's SQL: encode(sha256(convert_to(.., 'UTF8')), 'base64').
        assert_eq!(
            hash_api_secret("test-token-é123"),
            "p1mdMvxsu8AgJ4rtUI4Dpf//aOg3Pjn+LSmGvg89bLM="
        );
    }
}
