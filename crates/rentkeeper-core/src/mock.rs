//! An in-memory [`Rpc`] for tests, examples and dry runs.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use stellar_xdr::{
    AccountEntry, AccountEntryExt, AccountId, ContractCodeEntry, ContractCodeEntryExt,
    ContractDataDurability, ContractDataEntry, ContractExecutable, ContractId, ExtensionPoint,
    Hash, LedgerEntryData, LedgerKey, Limits, PublicKey, ReadXdr, ScAddress, ScContractInstance,
    ScVal, SequenceNumber, Thresholds, TransactionEnvelope, TransactionExt, Uint256,
};

use crate::keys::key_to_base64;
use crate::rpc::{FetchedEntry, LedgerEntries, Rpc, Simulation, Submission, TxStatus};
use crate::Error;

/// A fake ledger. Insert entries with [`MockRpc::insert`].
#[derive(Debug, Default)]
pub struct MockRpc {
    pub latest_ledger: u32,
    entries: HashMap<String, FetchedEntry>,
    calls: Cell<usize>,
    /// Resource fee every simulation returns, in stroops.
    pub resource_fee: i64,
    /// Make simulateTransaction fail with this message.
    pub simulate_error: Option<String>,
    /// Status getTransaction reports for every hash.
    pub tx_status: Option<TxStatus>,
    /// Envelopes passed to sendTransaction, in order.
    pub sent: RefCell<Vec<String>>,
    /// Envelopes passed to simulateTransaction, in order.
    pub simulated: RefCell<Vec<String>>,
}

impl MockRpc {
    pub fn new(latest_ledger: u32) -> Self {
        MockRpc {
            latest_ledger,
            resource_fee: 50_000,
            tx_status: Some(TxStatus::Success),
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

    /// Echoes back the transaction's own Soroban data with a fixed fee.
    fn simulate_transaction(&self, envelope_xdr: &str) -> Result<Simulation, Error> {
        self.simulated.borrow_mut().push(envelope_xdr.to_string());
        if let Some(msg) = &self.simulate_error {
            return Err(Error::Rpc(format!("simulation failed: {msg}")));
        }
        let env = TransactionEnvelope::from_xdr_base64(envelope_xdr, Limits::none())
            .map_err(|e| Error::Rpc(format!("mock: bad envelope: {e}")))?;
        let TransactionEnvelope::Tx(v1) = env else {
            return Err(Error::Rpc("mock: expected a v1 envelope".into()));
        };
        let TransactionExt::V1(mut data) = v1.tx.ext else {
            return Err(Error::Rpc("mock: transaction has no Soroban data".into()));
        };
        data.resource_fee = self.resource_fee;
        data.resources.disk_read_bytes = 1_000;
        Ok(Simulation {
            transaction_data: data,
            min_resource_fee: self.resource_fee,
            latest_ledger: self.latest_ledger,
        })
    }

    fn send_transaction(&self, envelope_xdr: &str) -> Result<Submission, Error> {
        let mut sent = self.sent.borrow_mut();
        sent.push(envelope_xdr.to_string());
        Ok(Submission {
            hash: format!("{:064x}", sent.len()),
            status: "PENDING".into(),
            error_result_xdr: None,
        })
    }

    fn get_transaction(&self, _hash: &str) -> Result<TxStatus, Error> {
        Ok(self.tx_status.unwrap_or(TxStatus::NotFound))
    }
}

/// An account entry with a sequence number, for fee-account lookups.
pub fn account_entry(public_key: [u8; 32], seq_num: i64, balance: i64) -> LedgerEntryData {
    LedgerEntryData::Account(AccountEntry {
        account_id: AccountId(PublicKey::PublicKeyTypeEd25519(Uint256(public_key))),
        balance,
        seq_num: SequenceNumber(seq_num),
        num_sub_entries: 0,
        inflation_dest: None,
        flags: 0,
        home_domain: Default::default(),
        thresholds: Thresholds([1, 0, 0, 0]),
        signers: Default::default(),
        ext: AccountEntryExt::V0,
    })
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
