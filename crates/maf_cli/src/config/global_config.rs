use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct GlobalConfig {
    pub server_url: Option<String>,
    pub token: Option<String>,
}

impl std::fmt::Debug for GlobalConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GlobalConfig")
            .field("server_url", &self.server_url)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// Writes `contents` to `path`, readable and writable only by the current user (`0600` on Unix).
/// Used for files holding credentials. Also tightens the permissions of an existing file.
pub fn write_private_file(path: &Path, contents: &str) -> std::io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(0o600);
        // `mode` only applies when the file is created, so fix up an existing file too.
        if path.exists() {
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        }
    }

    use std::io::Write;
    options.open(path)?.write_all(contents.as_bytes())
}

impl GlobalConfig {
    pub fn config_directory() -> anyhow::Result<PathBuf> {
        let directory = if let Some(proj_dirs) = ProjectDirs::from("com", "giilbert", "maf") {
            proj_dirs.config_dir().to_path_buf()
        } else {
            return Err(anyhow::anyhow!("Unsupported operating system"));
        };

        if !directory.exists() {
            std::fs::create_dir_all(&directory)
                .with_context(|| format!("Failed to create config directory at {:?}", directory))?;
        }

        Ok(directory)
    }

    pub fn get_config_file() -> anyhow::Result<PathBuf> {
        let config_dir = Self::config_directory()?;
        Ok(config_dir.join("config.toml"))
    }

    pub fn load() -> anyhow::Result<Self> {
        if !fs::exists(Self::get_config_file()?)? {
            return Ok(Self::default());
        }

        let mut config_data = toml::from_str::<GlobalConfig>(
            &fs::read_to_string(Self::get_config_file()?).context("Failed to read config file")?,
        )
        .context("Failed to parse config file")?;

        if let Some(ref url) = config_data.server_url
            && !url.starts_with("http://")
            && !url.starts_with("https://")
        {
            return Err(anyhow::anyhow!(
                "Server URL must start with 'http://' or 'https://'"
            ));
        }

        if let Ok(token_variable) = dotenvy::var("MAF_CLI_TOKEN") {
            config_data.token = Some(token_variable);
        }

        if let Ok(server_url_variable) = dotenvy::var("MAF_CLI_SERVER_URL") {
            config_data.server_url = Some(server_url_variable);
        }

        Ok(config_data)
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let config_file = Self::get_config_file()?;
        let config_data = toml::to_string(self).context("Failed to serialize config data")?;

        // The config holds the CLI token.
        write_private_file(&config_file, &config_data).context("Failed to write config file")?;

        Ok(())
    }
}
