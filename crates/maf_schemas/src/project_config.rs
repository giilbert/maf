use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::apps::RoomCreationStrategy;

/// The configuration file for a MAF project, stored at `maf-project.toml` in the root of the
/// project directory.
///
/// Unknown keys are rejected: a misspelled table (e.g. `[atuh]`) would otherwise be dropped
/// silently, which for `[auth]` means turning authentication off. Parse with
/// [`ProjectConfigFile::parse`], which also runs [`ProjectConfigFile::validate`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectConfigFile {
    pub name: String,
    #[serde(default = "default_room_creation_strategy")]
    pub rooms: RoomCreationStrategy,
    pub typed: Option<TypedConfig>,
    pub debug: Option<TargetConfig>,
    pub release: Option<TargetConfig>,
    pub auth: Option<AuthConfig>,
}

/// An invalid project config.
#[derive(Debug, thiserror::Error)]
pub enum ProjectConfigError {
    #[error("invalid TOML: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("{0}")]
    Invalid(String),
}

impl ProjectConfigFile {
    /// Parses a config from TOML and validates it. Use this instead of `toml::from_str`, so every
    /// entry point applies the same checks.
    pub fn parse(toml: &str) -> Result<Self, ProjectConfigError> {
        let config: Self = toml::from_str(toml)?;
        config.validate().map_err(ProjectConfigError::Invalid)?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.rooms == RoomCreationStrategy::AutoCreate && self.auth.is_some() {
            return Err("'auth' cannot be set when 'rooms' is 'AutoCreate'".into());
        }

        Ok(())
    }

    /// Creates a default ProjectConfigFile with the app "anonymous" and default values for other
    /// fields.
    pub fn default_anonymous() -> Self {
        Self::default_for("anonymous")
    }

    /// Creates a default ProjectConfigFile with the given name and default values for other fields.
    pub fn default_for(name: impl AsRef<str>) -> ProjectConfigFile {
        ProjectConfigFile {
            name: name.as_ref().to_string(),
            rooms: RoomCreationStrategy::AuthenticatedApiRequest,
            typed: None,
            debug: None,
            release: None,
            auth: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthConfig {
    pub mode: AuthMode,
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize)]
pub enum AuthMode {
    Jwt,
}

impl AuthMode {
    pub fn format_with_description(&self) -> String {
        match self {
            AuthMode::Jwt => "Jwt (Your server needs to create and sign a JWT)".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Language {
    TypeScript,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypedConfig {
    pub language: Language,
    pub out: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetConfig {
    pub command: String,
    pub output: String,
}

fn default_room_creation_strategy() -> RoomCreationStrategy {
    RoomCreationStrategy::AuthenticatedApiRequest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rejects_misspelled_tables() {
        let error = ProjectConfigFile::parse("name = \"app\"\n[atuh]\nmode = \"Jwt\"\n")
            .expect_err("unknown table should be rejected");
        assert!(error.to_string().contains("atuh"), "{error}");
    }

    #[test]
    fn parse_runs_validation() {
        let error = ProjectConfigFile::parse(
            "name = \"app\"\nrooms = \"AutoCreate\"\n[auth]\nmode = \"Jwt\"\n",
        )
        .expect_err("auth with AutoCreate should be rejected");
        assert!(matches!(error, ProjectConfigError::Invalid(_)));
    }

    #[test]
    fn parse_accepts_valid_config() {
        let config = ProjectConfigFile::parse("name = \"app\"\n[auth]\nmode = \"Jwt\"\n").unwrap();
        assert_eq!(config.name, "app");
    }
}
