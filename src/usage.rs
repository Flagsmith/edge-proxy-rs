use serde::Serialize;

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[serde(rename_all = "kebab-case")]
pub enum Resource {
    Flags,
    Identities,
    EnvironmentDocument,
}

/// Told about each served request that counts as usage, by the client key
/// of the environment it was served for. Called on the request path, so it
/// must not block.
pub trait UsageTracker: Send + Sync {
    fn track(&self, client_key: &str, resource: Resource);
}
