use thiserror::Error;

/// Everything that can go wrong inside rentkeeper-core.
#[derive(Debug, Error)]
pub enum Error {
    #[error("unknown network `{name}`; valid presets are: {valid}")]
    UnknownNetwork { name: String, valid: String },

    #[error("no {field} for this network: {hint}")]
    MissingNetworkField { field: &'static str, hint: String },

    #[error("`{0}` is not a contract address (expected a C... strkey)")]
    InvalidContractId(String),

    #[error("invalid storage key: {0}")]
    InvalidKey(String),

    #[error("config: {0}")]
    Config(String),

    #[error("fee account: {0}")]
    Key(String),

    #[error("plan: {0}")]
    Plan(String),

    #[error(
        "this run would cost {} stroops, over the cap of {} stroops",
        total_stroops,
        cap_stroops
    )]
    OverBudget {
        total_stroops: i64,
        cap_stroops: i64,
    },

    #[error("submit: {0}")]
    Submit(String),

    #[error("alert: {0}")]
    Alert(String),

    #[error("RPC error: {0}")]
    Rpc(String),
}
