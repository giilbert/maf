//! Stores app API secrets (`MAF_CLIENT_SECRET`) hashed instead of in plaintext.
//!
//! Renames `app.api_secret` to `app.api_secret_hash` and replaces every existing value with its
//! hash: base64 (standard, padded) of SHA-256 over the secret's UTF-8 bytes, matching
//! `maf_core::server::hash_api_secret`. Existing secrets keep working. Since the server can no
//! longer return a secret, `maf app credentials` now rotates it and shows the new one once.
//!
//! **Not reversible:** `down` only renames the column back. Every app's credentials must be rotated
//! after a rollback.

use sea_orm_migration::prelude::*;

#[derive(DeriveIden)]
enum App {
    Table,
    ApiSecret,
    ApiSecretHash,
}

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(App::Table)
                    .rename_column(App::ApiSecret, App::ApiSecretHash)
                    .to_owned(),
            )
            .await?;

        // A SHA-256 digest encodes to 44 base64 characters, below the 76 at which Postgres'
        // `encode` inserts line breaks, so this matches the Rust hash exactly.
        manager
            .get_connection()
            .execute_unprepared(
                "UPDATE app SET api_secret_hash = encode(sha256(convert_to(api_secret_hash, 'UTF8')), 'base64')",
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(App::Table)
                    .rename_column(App::ApiSecretHash, App::ApiSecret)
                    .to_owned(),
            )
            .await
    }
}
