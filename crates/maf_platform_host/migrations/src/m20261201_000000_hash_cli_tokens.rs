//! Stores CLI tokens hashed instead of in plaintext.
//!
//! Renames `token.token` to `token.token_hash` and replaces every existing value with its hash, in
//! the same format as session tokens: base64 (standard, padded) of SHA-256 over the token's UTF-8
//! bytes. Existing tokens keep working, since lookups hash the presented token the same way.
//!
//! **Not reversible:** `down` only renames the column back. Hashes cannot be turned back into
//! tokens, so every CLI token must be re-issued after a rollback.

use sea_orm_migration::prelude::*;

#[derive(DeriveIden)]
enum Token {
    Table,
    #[allow(clippy::enum_variant_names)]
    Token,
    #[allow(clippy::enum_variant_names)]
    TokenHash,
}

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Token::Table)
                    .rename_column(Token::Token, Token::TokenHash)
                    .to_owned(),
            )
            .await?;

        // Postgres' base64 `encode` only inserts line breaks every 76 characters, and a SHA-256
        // digest encodes to 44, so this matches `hash_token` in the host exactly.
        manager
            .get_connection()
            .execute_unprepared(
                "UPDATE token SET token_hash = encode(sha256(convert_to(token_hash, 'UTF8')), 'base64')",
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Token::Table)
                    .rename_column(Token::TokenHash, Token::Token)
                    .to_owned(),
            )
            .await
    }
}
