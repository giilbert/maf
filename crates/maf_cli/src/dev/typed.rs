use anyhow::Context;
use colored::Colorize;
use maf_schemas::project_config::{Language, TypedConfig};
use maf_schemas::typed::AppSchema;

use crate::config::ProjectConfig;

pub async fn create_types_file_for_project(
    project: &ProjectConfig,
    config: &TypedConfig,
    schema: AppSchema,
) -> anyhow::Result<()> {
    let contents = match config.language {
        Language::TypeScript => {
            let codegen = maf_typed::TypeScriptCodegen::new(schema);
            let types = codegen.emit()?;

            let warnings = codegen.clear_warnings();

            if !warnings.is_empty() {
                println!(
                    "{}",
                    "[dev] Warnings while generating types:"
                        .to_string()
                        .yellow()
                );
                for warning in warnings {
                    println!("{}", format!("[dev] - {}", warning).yellow());
                }
            }

            types
        }
    };

    // No `canonicalize` here: it fails when the output file does not exist yet (the first run).
    let out_path = project.base.join(&config.out);
    if let Some(parent) = out_path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("failed to create directory {}", parent.display()))?;
    }

    tokio::fs::write(&out_path, contents)
        .await
        .with_context(|| format!("failed to write generated types to {}", out_path.display()))?;

    Ok(())
}
