//! Ledger keys for the three kinds of entry a contract owns: its instance,
//! its Wasm code, and its contract data.

use std::str::FromStr;

use serde::{Deserialize, Serialize};
use stellar_xdr::{
    ContractDataDurability, ContractExecutable, ContractId, Hash, LedgerEntryData, LedgerKey,
    LedgerKeyContractCode, LedgerKeyContractData, Limits, ReadXdr, ScAddress, ScSymbol, ScVal,
    WriteXdr,
};

use crate::Error;

/// Storage durability, as written in config files and on the command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Durability {
    #[default]
    Persistent,
    Temporary,
}

impl From<Durability> for ContractDataDurability {
    fn from(d: Durability) -> Self {
        match d {
            Durability::Persistent => ContractDataDurability::Persistent,
            Durability::Temporary => ContractDataDurability::Temporary,
        }
    }
}

impl FromStr for Durability {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "persistent" => Ok(Durability::Persistent),
            "temporary" => Ok(Durability::Temporary),
            other => Err(Error::InvalidKey(format!(
                "durability must be persistent or temporary, got `{other}`"
            ))),
        }
    }
}

/// Parse a `C...` contract address.
pub fn parse_contract_id(s: &str) -> Result<ContractId, Error> {
    ContractId::from_str(s.trim()).map_err(|_| Error::InvalidContractId(s.trim().to_string()))
}

/// The key of a contract's instance entry. Instances are always persistent.
pub fn instance_key(contract: &ContractId) -> LedgerKey {
    LedgerKey::ContractData(LedgerKeyContractData {
        contract: ScAddress::Contract(contract.clone()),
        key: ScVal::LedgerKeyContractInstance,
        durability: ContractDataDurability::Persistent,
    })
}

/// The key of an uploaded Wasm blob.
pub fn wasm_key(hash: Hash) -> LedgerKey {
    LedgerKey::ContractCode(LedgerKeyContractCode { hash })
}

/// The key of one contract data entry.
pub fn data_key(contract: &ContractId, key: ScVal, durability: Durability) -> LedgerKey {
    LedgerKey::ContractData(LedgerKeyContractData {
        contract: ScAddress::Contract(contract.clone()),
        key,
        durability: durability.into(),
    })
}

/// A storage key given as a plain symbol, such as `Admin` or `COUNTER`.
pub fn symbol_val(symbol: &str) -> Result<ScVal, Error> {
    let valid = !symbol.is_empty()
        && symbol.len() <= 32
        && symbol
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !valid {
        return Err(Error::InvalidKey(format!(
            "`{symbol}` is not a valid symbol (1 to 32 characters of a-z, A-Z, 0-9 and _)"
        )));
    }
    ScSymbol::try_from(symbol)
        .map(ScVal::Symbol)
        .map_err(|_| Error::InvalidKey(format!("`{symbol}` is not a valid symbol")))
}

/// A storage key given as base64 XDR of an `ScVal`, for keys like `Balance(Address)`.
pub fn xdr_val(b64: &str) -> Result<ScVal, Error> {
    ScVal::from_xdr_base64(b64.trim(), Limits::none())
        .map_err(|e| Error::InvalidKey(format!("key XDR is not a valid ScVal: {e}")))
}

/// Base64 XDR of a ledger key, the form Stellar RPC expects.
pub fn key_to_base64(key: &LedgerKey) -> String {
    key.to_xdr_base64(Limits::none())
        .expect("ledger keys built here always encode")
}

/// Decode a base64 ledger key returned by Stellar RPC.
pub fn key_from_base64(b64: &str) -> Result<LedgerKey, Error> {
    LedgerKey::from_xdr_base64(b64, Limits::none())
        .map_err(|e| Error::Rpc(format!("RPC returned an undecodable ledger key: {e}")))
}

/// The Wasm hash behind a contract instance entry, if it runs uploaded Wasm.
/// Stellar Asset Contracts have no Wasm entry, so they return `None`.
pub fn wasm_hash_of_instance(data: &LedgerEntryData) -> Option<Hash> {
    match data {
        LedgerEntryData::ContractData(entry) => match &entry.val {
            ScVal::ContractInstance(instance) => match &instance.executable {
                ContractExecutable::Wasm(hash) => Some(hash.clone()),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

/// A short, human-readable name for a ledger key.
pub fn describe(key: &LedgerKey) -> String {
    match key {
        LedgerKey::ContractData(d) => match &d.key {
            ScVal::LedgerKeyContractInstance => "instance".to_string(),
            ScVal::Symbol(s) => s.to_utf8_string_lossy(),
            other => format!("{:?}", other.discriminant()).to_lowercase(),
        },
        LedgerKey::ContractCode(c) => {
            let hex: String = c
                .hash
                .0
                .iter()
                .take(4)
                .map(|b| format!("{b:02x}"))
                .collect();
            format!("wasm:{hex}..")
        }
        other => format!("{:?}", other.discriminant()).to_lowercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stellar_xdr::{ContractDataEntry, ExtensionPoint, ScContractInstance};

    fn contract() -> ContractId {
        ContractId(Hash([7; 32]))
    }

    #[test]
    fn contract_id_round_trips_through_strkey() {
        let id = contract();
        let s = id.to_string();
        assert!(s.starts_with('C'));
        assert_eq!(parse_contract_id(&s).unwrap(), id);
    }

    #[test]
    fn account_address_is_not_a_contract_id() {
        let err = parse_contract_id("GAAZI4TCR3TY5OJHCTJC2A4QSY6CJWJH5IAJTGKIN2ER7LBNVKOCCWN7");
        assert!(matches!(err, Err(Error::InvalidContractId(_))));
    }

    #[test]
    fn instance_key_is_persistent_and_round_trips() {
        let key = instance_key(&contract());
        let LedgerKey::ContractData(d) = &key else {
            panic!("wrong key type")
        };
        assert_eq!(d.durability, ContractDataDurability::Persistent);
        assert_eq!(key_from_base64(&key_to_base64(&key)).unwrap(), key);
        assert_eq!(describe(&key), "instance");
    }

    #[test]
    fn symbol_keys_validate() {
        assert!(symbol_val("COUNTER").is_ok());
        assert!(symbol_val("has space").is_err());
        assert!(symbol_val(&"a".repeat(33)).is_err());
        assert!(symbol_val("").is_err());
        assert!(symbol_val(&"a".repeat(32)).is_ok());
    }

    #[test]
    fn xdr_keys_decode() {
        let val = symbol_val("Admin").unwrap();
        let b64 = val.to_xdr_base64(Limits::none()).unwrap();
        assert_eq!(xdr_val(&b64).unwrap(), val);
        assert!(xdr_val("not-xdr").is_err());
    }

    #[test]
    fn data_key_uses_requested_durability() {
        let key = data_key(
            &contract(),
            symbol_val("Nonce").unwrap(),
            Durability::Temporary,
        );
        let LedgerKey::ContractData(d) = &key else {
            panic!()
        };
        assert_eq!(d.durability, ContractDataDurability::Temporary);
        assert_eq!(describe(&key), "Nonce");
    }

    #[test]
    fn wasm_hash_is_read_from_instance() {
        let data = LedgerEntryData::ContractData(ContractDataEntry {
            ext: ExtensionPoint::V0,
            contract: ScAddress::Contract(contract()),
            key: ScVal::LedgerKeyContractInstance,
            durability: ContractDataDurability::Persistent,
            val: ScVal::ContractInstance(ScContractInstance {
                executable: ContractExecutable::Wasm(Hash([9; 32])),
                storage: None,
            }),
        });
        assert_eq!(wasm_hash_of_instance(&data), Some(Hash([9; 32])));
        assert_eq!(describe(&wasm_key(Hash([9; 32]))), "wasm:09090909..");
    }

    #[test]
    fn durability_parses_from_text() {
        assert_eq!(
            "Persistent".parse::<Durability>().unwrap(),
            Durability::Persistent
        );
        assert!("forever".parse::<Durability>().is_err());
    }
}
