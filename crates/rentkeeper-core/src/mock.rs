//! An in-memory [`Rpc`] for tests, examples and dry runs.

use std::cell::Cell;
use std::collections::HashMap;

use stellar_xdr::{
    ContractCodeEntry, ContractCodeEntryExt, ContractDataDurability, ContractDataEntry,
    ContractExecutable, ContractId, ExtensionPoint, Hash, LedgerEntryData, LedgerKey, ScAddress,
    ScContractInstance, ScVal,
};

use crate::keys::key_to_base64;
use crate::rpc::{FetchedEntry, LedgerEntries, Rpc};
use crate::Error;

/// A fake ledger. Insert entries with [`MockRpc::insert`].
#[derive(Debug, Default)]
pub struct MockRpc {
    pub latest_ledger: u32,
    entries: HashMap<String, FetchedEntry>,
    calls: Cell<usize>,
}

impl MockRpc {
    pub fn new(latest_ledger: u32) -> Self {
        MockRpc {
            latest_ledger,
            ..Default::default()
        }
    }

    pub fn insert(&mut self, key: LedgerKey, data: LedgerEntryData, live_until: u32) {
        self.entries.insert(
            key_to_base64(&key),
            FetchedEntry {
                key,
                data,
                last_modified_ledger: self.latest_ledger.saturating_sub(1),
                live_until_ledger: Some(live_until),
            },
        );
    }

    /// How many times get_ledger_entries was called.
    pub fn calls(&self) -> usize {
        self.calls.get()
    }
}

impl Rpc for MockRpc {
    fn get_ledger_entries(&self, keys: &[LedgerKey]) -> Result<LedgerEntries, Error> {
        self.calls.set(self.calls.get() + 1);
        Ok(LedgerEntries {
            latest_ledger: self.latest_ledger,
            entries: keys
                .iter()
                .filter_map(|k| self.entries.get(&key_to_base64(k)).cloned())
                .collect(),
        })
    }
}

/// A contract instance entry. `wasm: None` makes a Stellar Asset Contract.
pub fn instance_entry(contract: &ContractId, wasm: Option<Hash>) -> LedgerEntryData {
    LedgerEntryData::ContractData(ContractDataEntry {
        ext: ExtensionPoint::V0,
        contract: ScAddress::Contract(contract.clone()),
        key: ScVal::LedgerKeyContractInstance,
        durability: ContractDataDurability::Persistent,
        val: ScVal::ContractInstance(ScContractInstance {
            executable: match wasm {
                Some(h) => ContractExecutable::Wasm(h),
                None => ContractExecutable::StellarAsset,
            },
            storage: None,
        }),
    })
}

/// A contract data entry holding `val`.
pub fn data_entry(
    contract: &ContractId,
    key: ScVal,
    durability: ContractDataDurability,
    val: ScVal,
) -> LedgerEntryData {
    LedgerEntryData::ContractData(ContractDataEntry {
        ext: ExtensionPoint::V0,
        contract: ScAddress::Contract(contract.clone()),
        key,
        durability,
        val,
    })
}

/// An uploaded Wasm entry with an empty body.
pub fn code_entry(hash: Hash) -> LedgerEntryData {
    LedgerEntryData::ContractCode(ContractCodeEntry {
        ext: ContractCodeEntryExt::V0,
        hash,
        code: Default::default(),
    })
}
