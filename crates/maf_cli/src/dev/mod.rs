mod dev_server;
mod host;
mod typed;

use std::path::Path;
use std::process;

use dev_server::StartDevServerConfig;

use crate::Context;
use crate::dev::dev_server::{DevServerBuildMode, StartDevServerMode};

// TODO: watch mode implementation?

pub const DEFAULT_ADDRESS: &str = "127.0.0.1:1147"; // Looks vaguely like MAF

#[derive(Debug, Clone, clap::Args)]
pub struct RunCommand {
    /// Path to the WASM file to run. If not provided, the development server will look for a
    /// `maf-project.toml` file in the current directory and run the project defined in that
    /// file.
    pub file: Option<String>,
    /// Address and port to bind the development server to.
    #[arg(long, short, default_value_t = DEFAULT_ADDRESS.to_string())]
    pub address: String,
    /// Whether to use the release mode settings when building the project. If not provided, the
    /// development server will use the debug mode settings.
    #[arg(long, default_value_t = false)]
    pub release: bool,
}

pub async fn handle_run(context: &mut Context, args: RunCommand) -> anyhow::Result<()> {
    let build_mode = if args.release {
        DevServerBuildMode::Release
    } else {
        DevServerBuildMode::Debug
    };

    // How we run the development server depends on whether the user provided a WASM file to run or
    // not. This will probably change in the future.
    let mode = match args.file {
        Some(file_path) => StartDevServerMode::RunWasmFile { file_path },
        // Only running a project needs a project; `maf run file.wasm` works anywhere.
        None => StartDevServerMode::RunProject {
            config: context.assert_project()?.clone(),
            build_mode,
        },
    };

    dev_server::start_local_server(
        context,
        StartDevServerConfig {
            mode,
            address: args.address,
            build: build_mode,
        },
    )
    .await
}

pub fn run_build_command(base_path: &Path, command: &str) -> anyhow::Result<()> {
    print_dimmed!("[dev] Running build command `{}`", command);

    let start = std::time::Instant::now();
    // `split_whitespace` so repeated spaces don't produce empty arguments. (No shell quoting is
    // supported: arguments cannot contain spaces.)
    let mut command = command.split_whitespace();
    let executable = command
        .next()
        .ok_or_else(|| anyhow::anyhow!("build command is empty"))?;

    let args = command.collect::<Vec<_>>();

    let status = process::Command::new(executable)
        .args(args)
        .current_dir(base_path)
        .spawn()?
        .wait()?;

    if !status.success() {
        println!(
            "{}",
            format!(
                "[dev] Build command failed with status code: {}",
                status
                    .code()
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "<unknown>".to_string())
            )
            .red()
        );
        anyhow::bail!("build command failed");
    }

    print_dimmed!("[dev] Build completed in {:.2?}", start.elapsed());

    Ok(())
}

#[macro_export]
macro_rules! print_dimmed {
    ($($arg:tt)*) => {
        #[allow(unused_imports)]
        use colored::Colorize as _;
        println!("{}", format!($($arg)*).dimmed());
    };
}

pub use print_dimmed;
