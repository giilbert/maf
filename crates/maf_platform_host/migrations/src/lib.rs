use sea_orm_migration::prelude::*;

pub mod entity;

mod m20220101_000001_setup_users_orgs_apps;
mod m20250419_015427_create_apps;
mod m20250614_150343_create_app_config;
mod m20260819_160554_oauth2_setup;
mod m20261201_000000_hash_cli_tokens;
mod m20261201_000001_hash_app_api_secrets;

pub struct Migrator;

impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20220101_000001_setup_users_orgs_apps::Migration),
            Box::new(m20250419_015427_create_apps::Migration),
            Box::new(m20250614_150343_create_app_config::Migration),
            Box::new(m20260819_160554_oauth2_setup::Migration),
            Box::new(m20261201_000000_hash_cli_tokens::Migration),
            Box::new(m20261201_000001_hash_app_api_secrets::Migration),
        ]
    }
}
