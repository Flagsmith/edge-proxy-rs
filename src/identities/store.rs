use crate::models::{IdentityWithTraits, TraitModel};
use async_trait::async_trait;

#[async_trait]
pub trait IdentityStore: Send + Sync {
    async fn sync_traits(
        &self,
        environment: &serde_json::Value,
        identity: &IdentityWithTraits,
        key_type: EnvironmentKeyType,
    ) -> IdentityTraits;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityTraits {
    pub traits: Vec<TraitModel>,
    pub system_traits: Vec<TraitModel>,
    /// Key to hash the identity with for multivariate values and percentage
    /// splits. `None` or an empty key keeps the default,
    /// `{environment_key}_{identifier}`.
    pub hash_key: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvironmentKeyType {
    Client,
    Server,
}
