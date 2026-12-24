//! Built-in network presets and how to resolve the network a run talks to.

use std::fmt;

use crate::Error;

/// Average ledger close time on Stellar, used only for human-friendly estimates.
pub const SECONDS_PER_LEDGER: u64 = 5;

/// A Stellar network Rentkeeper can talk to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    /// Short name, such as `testnet`.
    pub name: String,
    /// Stellar RPC endpoint.
    pub rpc_url: String,
    /// Network passphrase, needed to sign transactions.
    pub passphrase: String,
}

impl fmt::Display for Network {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.name, self.rpc_url)
    }
}

struct Preset {
    name: &'static str,
    rpc_url: Option<&'static str>,
    passphrase: &'static str,
}

const PRESETS: &[Preset] = &[
    Preset {
        name: "testnet",
        rpc_url: Some("https://soroban-testnet.stellar.org"),
        passphrase: "Test SDF Network ; September 2015",
    },
    Preset {
        name: "futurenet",
        rpc_url: Some("https://rpc-futurenet.stellar.org"),
        passphrase: "Test SDF Future Network ; October 2022",
    },
    // There is no single public mainnet RPC endpoint, so mainnet needs --rpc-url.
    Preset {
        name: "mainnet",
        rpc_url: None,
        passphrase: "Public Global Stellar Network ; September 2015",
    },
    // The stellar/quickstart image in local mode.
    Preset {
        name: "local",
        rpc_url: Some("http://localhost:8000/rpc"),
        passphrase: "Standalone Network ; February 2017",
    },
];

/// Names of every built-in preset, in display order.
pub fn preset_names() -> Vec<&'static str> {
    PRESETS.iter().map(|p| p.name).collect()
}

/// Resolve a network from a preset name and optional overrides.
///
/// With no preset name, both `rpc_url` and `passphrase` must be given.
pub fn resolve(
    name: Option<&str>,
    rpc_url: Option<&str>,
    passphrase: Option<&str>,
) -> Result<Network, Error> {
    let preset = match name {
        Some(n) => Some(
            PRESETS
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(n))
                .ok_or_else(|| Error::UnknownNetwork {
                    name: n.to_string(),
                    valid: preset_names().join(", "),
                })?,
        ),
        None => None,
    };

    let rpc_url = rpc_url
        .map(str::to_string)
        .or_else(|| preset.and_then(|p| p.rpc_url.map(str::to_string)))
        .ok_or_else(|| Error::MissingNetworkField {
            field: "rpc_url",
            hint: match preset {
                Some(p) => format!("the {} preset has no default RPC, pass --rpc-url", p.name),
                None => "pass --network or --rpc-url".to_string(),
            },
        })?;

    let passphrase = passphrase
        .map(str::to_string)
        .or_else(|| preset.map(|p| p.passphrase.to_string()))
        .ok_or_else(|| Error::MissingNetworkField {
            field: "passphrase",
            hint: "pass --network or --passphrase".to_string(),
        })?;

    Ok(Network {
        name: preset.map(|p| p.name).unwrap_or("custom").to_string(),
        rpc_url,
        passphrase,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn testnet_preset_needs_no_flags() {
        let n = resolve(Some("testnet"), None, None).unwrap();
        assert_eq!(n.rpc_url, "https://soroban-testnet.stellar.org");
        assert_eq!(n.passphrase, "Test SDF Network ; September 2015");
    }

    #[test]
    fn preset_names_are_case_insensitive() {
        assert_eq!(
            resolve(Some("TestNet"), None, None).unwrap().name,
            "testnet"
        );
    }

    #[test]
    fn every_preset_resolves_with_an_rpc_url() {
        for name in preset_names() {
            let n = resolve(Some(name), Some("http://example.test"), None).unwrap();
            assert_eq!(n.rpc_url, "http://example.test");
            assert!(!n.passphrase.is_empty());
        }
    }

    #[test]
    fn mainnet_requires_an_rpc_url() {
        let err = resolve(Some("mainnet"), None, None).unwrap_err();
        assert!(err.to_string().contains("--rpc-url"), "{err}");
    }

    #[test]
    fn unknown_name_lists_valid_names() {
        let err = resolve(Some("devnet"), None, None).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("devnet") && msg.contains("testnet, futurenet, mainnet, local"));
    }

    #[test]
    fn overrides_win_over_preset() {
        let n = resolve(Some("local"), Some("http://rpc:9000"), Some("My Net")).unwrap();
        assert_eq!(n.rpc_url, "http://rpc:9000");
        assert_eq!(n.passphrase, "My Net");
    }

    #[test]
    fn custom_network_needs_both_fields() {
        assert!(resolve(None, Some("http://x"), None).is_err());
        let n = resolve(None, Some("http://x"), Some("P")).unwrap();
        assert_eq!(n.name, "custom");
    }
}
