use thiserror::Error;

/// Everything that can go wrong inside rentkeeper-core.
#[derive(Debug, Error)]
pub enum Error {
    #[error("unknown network `{name}`; valid presets are: {valid}")]
    UnknownNetwork { name: String, valid: String },

    #[error("no {field} for this network: {hint}")]
    MissingNetworkField { field: &'static str, hint: String },
}
