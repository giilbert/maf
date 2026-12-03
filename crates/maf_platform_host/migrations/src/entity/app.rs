use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

use super::org;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, DeriveEntityModel)]
#[sea_orm(table_name = "app")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: Uuid,
    pub name: String,
    pub org_id: Uuid,
    pub updated_at: chrono::NaiveDateTime,
    pub config: Option<String>,
    pub api_client_id: String,
    /// Hash of the API secret (see `maf_core::server::hash_api_secret`). Never serialized, so
    /// returning this model from an API cannot leak it.
    #[serde(skip)]
    pub api_secret_hash: String,
}

impl std::fmt::Debug for Model {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Model")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("org_id", &self.org_id)
            .field("updated_at", &self.updated_at)
            .field("config", &self.config)
            .field("api_client_id", &self.api_client_id)
            .field("api_secret_hash", &"<redacted>")
            .finish()
    }
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "org::Entity",
        from = "Column::OrgId",
        to = "org::Column::Id"
    )]
    Org,
}

impl Related<org::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Org.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}

pub fn generate_api_client_id_and_secret() -> (String, String) {
    use rand::Rng;
    let mut rng = rand::rng();

    let client_id = format!(
        "maf-client-{}",
        (0..16)
            .map(|_| rng.sample(rand::distr::Alphanumeric) as char)
            .collect::<String>()
    );

    let client_secret = (0..64)
        .map(|_| rng.sample(rand::distr::Alphanumeric) as char)
        .collect();

    (client_id, client_secret)
}
