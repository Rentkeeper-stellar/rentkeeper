//! `rentkeeper.toml`: which contracts and keys to keep alive, and the policy
//! for doing it.

use std::path::Path;

use serde::Deserialize;
use stellar_xdr::{ContractId, ScVal};

use crate::keys::{self, Durability};
use crate::ttl::days_to_ledgers;
use crate::Error;

/// Extend when an entry has a week or less left, unless the config says otherwise.
pub const DEFAULT_THRESHOLD_LEDGERS: u32 = 7 * 17_280;
/// Extend to about 30 days, unless the config says otherwise.
pub const DEFAULT_EXTEND_TO_LEDGERS: u32 = 30 * 17_280;

/// The file as written on disk.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// A preset name: testnet, futurenet, mainnet or local.
    pub network: Option<String>,
    pub rpc_url: Option<String>,
    pub network_passphrase: Option<String>,
    /// The most a single run may spend on fees, in XLM.
    pub max_fee_per_run_xlm: Option<f64>,
    #[serde(default)]
    pub alerts: Option<AlertsConfig>,
    #[serde(rename = "contract", default)]
    pub contracts: Vec<ContractConfig>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct AlertsConfig {
    pub webhook_url: Option<String>,
    /// Alert when an entry has this many ledgers or fewer left.
    pub warn_within_ledgers: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContractConfig {
    pub id: String,
    /// Optional name shown in output, such as `token` or `escrow`.
    pub name: Option<String>,
    #[serde(default = "yes")]
    pub include_instance: bool,
    #[serde(default = "yes")]
    pub include_wasm: bool,
    pub threshold_ledgers: Option<u32>,
    pub threshold_days: Option<u32>,
    pub extend_to_ledgers: Option<u32>,
    pub extend_to_days: Option<u32>,
    #[serde(rename = "key", default)]
    pub keys: Vec<KeyConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyConfig {
    pub symbol: Option<String>,
    pub xdr: Option<String>,
    #[serde(default)]
    pub durability: Durability,
    /// Optional name shown in output. Useful for XDR keys.
    pub label: Option<String>,
}

fn yes() -> bool {
    true
}

/// A contract ready to inspect: parsed id, parsed keys and a concrete policy.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub contract: ContractId,
    pub name: Option<String>,
    pub include_instance: bool,
    pub include_wasm: bool,
    pub policy: Policy,
    pub keys: Vec<TargetKey>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    pub threshold_ledgers: u32,
    pub extend_to_ledgers: u32,
}

impl Default for Policy {
    fn default() -> Self {
        Policy {
            threshold_ledgers: DEFAULT_THRESHOLD_LEDGERS,
            extend_to_ledgers: DEFAULT_EXTEND_TO_LEDGERS,
        }
    }
}

impl Policy {
    pub fn validate(&self) -> Result<(), String> {
        if self.extend_to_ledgers == 0 {
            return Err("extend_to must be more than zero".into());
        }
        if self.threshold_ledgers >= self.extend_to_ledgers {
            return Err(format!(
                "threshold ({} ledgers) must be lower than extend_to ({} ledgers), \
                 or every run would extend again",
                self.threshold_ledgers, self.extend_to_ledgers
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TargetKey {
    pub val: ScVal,
    pub durability: Durability,
    pub label: Option<String>,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, Error> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| Error::Config(format!("cannot read {}: {e}", path.display())))?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Self, Error> {
        toml::from_str(text).map_err(|e| Error::Config(e.to_string()))
    }

    /// Check every contract and key, and turn them into ready-to-use targets.
    /// Errors name the contract and key they come from.
    pub fn targets(&self) -> Result<Vec<Target>, Error> {
        if self.contracts.is_empty() {
            return Err(Error::Config(
                "no [[contract]] sections; add at least one contract to watch".into(),
            ));
        }
        if let Some(fee) = self.max_fee_per_run_xlm {
            if !(fee.is_finite() && fee > 0.0) {
                return Err(Error::Config(
                    "max_fee_per_run_xlm must be a positive number".into(),
                ));
            }
        }
        self.contracts
            .iter()
            .enumerate()
            .map(|(i, c)| {
                c.target()
                    .map_err(|e| Error::Config(format!("contract #{}: {e}", i + 1)))
            })
            .collect()
    }
}

impl ContractConfig {
    fn target(&self) -> Result<Target, String> {
        let contract = keys::parse_contract_id(&self.id).map_err(|e| e.to_string())?;
        let threshold = pick(self.threshold_ledgers, self.threshold_days, "threshold")?
            .unwrap_or(DEFAULT_THRESHOLD_LEDGERS);
        let extend_to = pick(self.extend_to_ledgers, self.extend_to_days, "extend_to")?
            .unwrap_or(DEFAULT_EXTEND_TO_LEDGERS);
        let policy = Policy {
            threshold_ledgers: threshold,
            extend_to_ledgers: extend_to,
        };
        policy.validate()?;
        if !self.include_instance && !self.include_wasm && self.keys.is_empty() {
            return Err("nothing to watch: no keys, and instance and wasm are both off".into());
        }
        let keys = self
            .keys
            .iter()
            .enumerate()
            .map(|(j, k)| k.target().map_err(|e| format!("key #{}: {e}", j + 1)))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Target {
            contract,
            name: self.name.clone(),
            include_instance: self.include_instance,
            include_wasm: self.include_wasm,
            policy,
            keys,
        })
    }
}

impl KeyConfig {
    fn target(&self) -> Result<TargetKey, String> {
        let val = match (&self.symbol, &self.xdr) {
            (Some(s), None) => keys::symbol_val(s),
            (None, Some(x)) => keys::xdr_val(x),
            (Some(_), Some(_)) => return Err("give either symbol or xdr, not both".into()),
            (None, None) => return Err("needs a symbol or an xdr value".into()),
        }
        .map_err(|e| e.to_string())?;
        Ok(TargetKey {
            val,
            durability: self.durability,
            label: self.label.clone().or_else(|| self.symbol.clone()),
        })
    }
}

fn pick(ledgers: Option<u32>, days: Option<u32>, field: &str) -> Result<Option<u32>, String> {
    match (ledgers, days) {
        (Some(_), Some(_)) => Err(format!("set {field}_ledgers or {field}_days, not both")),
        (Some(l), None) => Ok(Some(l)),
        (None, Some(d)) => Ok(Some(days_to_ledgers(d))),
        (None, None) => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stellar_xdr::Hash;

    fn cid() -> String {
        ContractId(Hash([1; 32])).to_string()
    }

    fn parse(extra: &str) -> Result<Vec<Target>, Error> {
        let text = format!(
            "network = \"testnet\"\n[[contract]]\nid = \"{}\"\n{extra}",
            cid()
        );
        Config::parse(&text)?.targets()
    }

    #[test]
    fn example_config_loads() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/examples/rentkeeper.toml");
        let cfg = Config::load(&path).unwrap();
        assert_eq!(cfg.network.as_deref(), Some("testnet"));
        let targets = cfg.targets().unwrap();
        assert_eq!(targets[0].policy.threshold_ledgers, 7 * 17_280);
        assert_eq!(targets[0].keys.len(), 1);
    }

    #[test]
    fn defaults_apply() {
        let t = &parse("").unwrap()[0];
        assert!(t.include_instance && t.include_wasm);
        assert_eq!(t.policy, Policy::default());
    }

    #[test]
    fn days_convert_to_ledgers() {
        let t = &parse("threshold_days = 2\nextend_to_days = 10").unwrap()[0];
        assert_eq!(t.policy.threshold_ledgers, 34_560);
        assert_eq!(t.policy.extend_to_ledgers, 172_800);
    }

    #[test]
    fn threshold_must_be_below_extend_to() {
        let err = parse("threshold_ledgers = 500\nextend_to_ledgers = 500").unwrap_err();
        assert!(err.to_string().contains("contract #1"), "{err}");
        assert!(err.to_string().contains("lower than extend_to"), "{err}");
    }

    #[test]
    fn ledgers_and_days_together_are_rejected() {
        assert!(parse("threshold_ledgers = 5\nthreshold_days = 1").is_err());
    }

    #[test]
    fn keys_need_exactly_one_form() {
        let both = "[[contract.key]]\nsymbol = \"A\"\nxdr = \"AAAADwAAAAFB\"";
        let err = parse(both).unwrap_err().to_string();
        assert!(err.contains("key #1") && err.contains("not both"), "{err}");
        assert!(parse("[[contract.key]]\ndurability = \"persistent\"").is_err());
    }

    #[test]
    fn bad_contract_id_is_named() {
        let err = Config::parse("[[contract]]\nid = \"CNOPE\"")
            .unwrap()
            .targets()
            .unwrap_err();
        assert!(err.to_string().contains("CNOPE"), "{err}");
    }

    #[test]
    fn unknown_fields_are_rejected_with_a_line_number() {
        let err = Config::parse("netwrok = \"testnet\"")
            .unwrap_err()
            .to_string();
        assert!(err.contains("netwrok") && err.contains("line 1"), "{err}");
    }

    #[test]
    fn symbol_becomes_the_label() {
        let t = &parse("[[contract.key]]\nsymbol = \"Admin\"").unwrap()[0];
        assert_eq!(t.keys[0].label.as_deref(), Some("Admin"));
        assert_eq!(t.keys[0].durability, Durability::Persistent);
    }

    #[test]
    fn empty_config_is_an_error() {
        assert!(Config::parse("").unwrap().targets().is_err());
    }

    #[test]
    fn fee_cap_must_be_positive() {
        let text = format!("max_fee_per_run_xlm = 0\n[[contract]]\nid = \"{}\"", cid());
        assert!(Config::parse(&text).unwrap().targets().is_err());
    }
}
