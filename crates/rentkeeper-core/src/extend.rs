//! Extend entries before they expire, and restore the ones that already did.
//!
//! The flow is plan, simulate, check the budget, then (only when asked)
//! sign and submit:
//!
//! 1. [`plan`] picks the due entries from a status [`Report`] and groups them
//!    into transactions, one `ExtendFootprintTtlOp` each.
//! 2. [`simulate`] asks RPC for the resources and fee of each transaction.
//! 3. [`check_budget`] refuses a plan that costs more than the cap.
//! 4. [`submit`] signs, sends and waits for each transaction.
//!
//! [`plan_restore`] builds the same kind of plan with `RestoreFootprintOp`
//! for archived persistent entries; the rest of the flow is shared.

use std::time::Duration;

use serde::Serialize;
use stellar_xdr::{
    ExtendFootprintTtlOp, ExtensionPoint, LedgerFootprint, LedgerKey, LedgerKeyAccount, Limits,
    Memo, MuxedAccount, Operation, OperationBody, Preconditions, PublicKey, RestoreFootprintOp,
    SequenceNumber, SorobanResources, SorobanTransactionData, SorobanTransactionDataExt,
    Transaction, TransactionEnvelope, TransactionExt, TransactionV1Envelope, Uint256, WriteXdr,
};

use crate::inspect::Report;
use crate::rpc::{Rpc, TxStatus};
use crate::signer::{envelope_hash_hex, Signer};
use crate::ttl::TtlState;
use crate::Error;

/// Inclusion fee per transaction, in stroops, on top of the resource fee.
pub const BASE_FEE_STROOPS: u32 = 100;
/// A conservative cap on keys per transaction. Fitting each transaction to
/// the network's real resource limits is a planned improvement.
pub const MAX_KEYS_PER_TX: usize = 20;
pub const STROOPS_PER_XLM: i64 = 10_000_000;

/// What a planned transaction does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TxKind {
    /// `ExtendFootprintTtlOp` with the keys in the read-only footprint.
    Extend,
    /// `RestoreFootprintOp` with the keys in the read-write footprint.
    Restore,
}

/// One planned transaction.
#[derive(Debug, Clone, Serialize)]
pub struct PlannedTx {
    pub kind: TxKind,
    /// Ledgers to extend to. Unused for restores.
    pub extend_to_ledgers: u32,
    /// Human names of the entries in this transaction.
    pub entries: Vec<String>,
    #[serde(skip)]
    pub keys: Vec<LedgerKey>,
    /// Filled in by [`simulate`].
    pub resource_fee_stroops: Option<i64>,
    pub total_fee_stroops: Option<i64>,
    #[serde(skip)]
    pub soroban_data: Option<SorobanTransactionData>,
    /// Filled in by [`submit`].
    pub hash: Option<String>,
    pub status: Option<String>,
}

/// An entry the plan leaves alone, and why.
#[derive(Debug, Clone, Serialize)]
pub struct Skipped {
    pub contract: String,
    pub label: String,
    pub state: TtlState,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExtendPlan {
    pub healthy: usize,
    pub transactions: Vec<PlannedTx>,
    pub skipped: Vec<Skipped>,
}

impl ExtendPlan {
    pub fn is_empty(&self) -> bool {
        self.transactions.is_empty()
    }

    /// Total fee in stroops, once simulated.
    pub fn total_fee_stroops(&self) -> Option<i64> {
        self.transactions
            .iter()
            .map(|t| t.total_fee_stroops)
            .sum::<Option<i64>>()
    }

    pub fn entry_count(&self) -> usize {
        self.transactions.iter().map(|t| t.keys.len()).sum()
    }
}

/// Pick the due entries and group them into transactions.
///
/// Entries are grouped by their extend-to value, because one
/// `ExtendFootprintTtlOp` extends every key in its footprint to the same
/// number of ledgers. Archived and missing entries are skipped: extending
/// can't bring them back.
pub fn plan(report: &Report) -> ExtendPlan {
    let mut groups: Vec<(u32, Vec<(String, LedgerKey)>)> = Vec::new();
    let mut skipped = Vec::new();
    let mut healthy = 0;
    for e in &report.entries {
        match e.state {
            TtlState::Healthy => healthy += 1,
            TtlState::Due => {
                let name = match &e.contract_name {
                    Some(n) => format!("{n}/{}", e.label),
                    None => e.label.clone(),
                };
                match groups.iter_mut().find(|(to, _)| *to == e.extend_to_ledgers) {
                    Some((_, items)) => items.push((name, e.key.clone())),
                    None => groups.push((e.extend_to_ledgers, vec![(name, e.key.clone())])),
                }
            }
            TtlState::Archived => skipped.push(Skipped {
                contract: e.contract.clone(),
                label: e.label.clone(),
                state: e.state,
                reason: "archived; extending can't bring it back, it needs a restore".into(),
            }),
            TtlState::Missing => skipped.push(Skipped {
                contract: e.contract.clone(),
                label: e.label.clone(),
                state: e.state,
                reason: "not found; check the key and durability".into(),
            }),
        }
    }

    let mut transactions = Vec::new();
    for (extend_to, items) in groups {
        // The same key can appear twice if two contracts share Wasm.
        let mut seen = std::collections::HashSet::new();
        let items: Vec<_> = items
            .into_iter()
            .filter(|(_, k)| seen.insert(crate::keys::key_to_base64(k)))
            .collect();
        for chunk in items.chunks(MAX_KEYS_PER_TX) {
            transactions.push(PlannedTx {
                kind: TxKind::Extend,
                extend_to_ledgers: extend_to,
                entries: chunk.iter().map(|(n, _)| n.clone()).collect(),
                keys: chunk.iter().map(|(_, k)| k.clone()).collect(),
                resource_fee_stroops: None,
                total_fee_stroops: None,
                soroban_data: None,
                hash: None,
                status: None,
            });
        }
    }
    ExtendPlan {
        healthy,
        transactions,
        skipped,
    }
}

/// Which archived entries [`plan_restore`] should try to bring back.
#[derive(Debug, Clone, Copy, Default)]
pub struct RestoreOptions {
    /// Also try persistent entries the RPC returned nothing for. Some RPC
    /// servers leave archived entries out of getLedgerEntries; if an entry
    /// never existed, simulation fails and nothing is sent.
    pub include_missing: bool,
}

/// Pick archived persistent entries (including instances and Wasm) and group
/// them into `RestoreFootprintOp` transactions. Temporary entries are gone
/// for good once they expire, so they are skipped.
pub fn plan_restore(report: &Report, opts: RestoreOptions) -> ExtendPlan {
    let mut items: Vec<(String, LedgerKey)> = Vec::new();
    let mut skipped = Vec::new();
    let mut healthy = 0;
    let mut seen = std::collections::HashSet::new();
    for e in &report.entries {
        let wanted = match e.state {
            TtlState::Archived => true,
            TtlState::Missing => opts.include_missing,
            TtlState::Healthy | TtlState::Due => {
                healthy += 1;
                continue;
            }
        };
        if !wanted {
            skipped.push(Skipped {
                contract: e.contract.clone(),
                label: e.label.clone(),
                state: e.state,
                reason: "not found; pass --include-missing to try restoring it anyway".into(),
            });
            continue;
        }
        if e.durability == crate::keys::Durability::Temporary {
            skipped.push(Skipped {
                contract: e.contract.clone(),
                label: e.label.clone(),
                state: e.state,
                reason: "temporary entries are deleted when they expire and can't be restored"
                    .into(),
            });
            continue;
        }
        if seen.insert(crate::keys::key_to_base64(&e.key)) {
            let name = match &e.contract_name {
                Some(n) => format!("{n}/{}", e.label),
                None => e.label.clone(),
            };
            items.push((name, e.key.clone()));
        }
    }
    let transactions = items
        .chunks(MAX_KEYS_PER_TX)
        .map(|chunk| PlannedTx {
            kind: TxKind::Restore,
            extend_to_ledgers: 0,
            entries: chunk.iter().map(|(n, _)| n.clone()).collect(),
            keys: chunk.iter().map(|(_, k)| k.clone()).collect(),
            resource_fee_stroops: None,
            total_fee_stroops: None,
            soroban_data: None,
            hash: None,
            status: None,
        })
        .collect();
    ExtendPlan {
        healthy,
        transactions,
        skipped,
    }
}

/// Soroban data with only a footprint, for simulation. Extends read the
/// keys; restores write them.
fn footprint_only(kind: TxKind, keys: &[LedgerKey]) -> Result<SorobanTransactionData, Error> {
    let keys: stellar_xdr::VecM<LedgerKey> = keys
        .to_vec()
        .try_into()
        .map_err(|_| Error::Plan("too many keys for one footprint".into()))?;
    let (read_only, read_write) = match kind {
        TxKind::Extend => (keys, Default::default()),
        TxKind::Restore => (Default::default(), keys),
    };
    Ok(SorobanTransactionData {
        ext: SorobanTransactionDataExt::V0,
        resources: SorobanResources {
            footprint: LedgerFootprint {
                read_only,
                read_write,
            },
            instructions: 0,
            disk_read_bytes: 0,
            write_bytes: 0,
        },
        resource_fee: 0,
    })
}

/// Build an extend or restore transaction from a fee account.
pub fn build_tx(
    source: [u8; 32],
    seq_num: i64,
    kind: TxKind,
    extend_to: u32,
    fee: u32,
    data: SorobanTransactionData,
) -> Transaction {
    let body = match kind {
        TxKind::Extend => OperationBody::ExtendFootprintTtl(ExtendFootprintTtlOp {
            ext: ExtensionPoint::V0,
            extend_to,
        }),
        TxKind::Restore => OperationBody::RestoreFootprint(RestoreFootprintOp {
            ext: ExtensionPoint::V0,
        }),
    };
    let op = Operation {
        source_account: None,
        body,
    };
    Transaction {
        source_account: MuxedAccount::Ed25519(Uint256(source)),
        fee,
        seq_num: SequenceNumber(seq_num),
        cond: Preconditions::None,
        memo: Memo::None,
        operations: vec![op].try_into().expect("one operation fits"),
        ext: TransactionExt::V1(data),
    }
}

fn unsigned_envelope_xdr(tx: Transaction) -> Result<String, Error> {
    TransactionEnvelope::Tx(TransactionV1Envelope {
        tx,
        signatures: Default::default(),
    })
    .to_xdr_base64(Limits::none())
    .map_err(|e| Error::Plan(format!("could not encode transaction: {e}")))
}

/// The fee account's current sequence number.
pub fn fetch_sequence(rpc: &dyn Rpc, source: [u8; 32]) -> Result<i64, Error> {
    let key = LedgerKey::Account(LedgerKeyAccount {
        account_id: stellar_xdr::AccountId(PublicKey::PublicKeyTypeEd25519(Uint256(source))),
    });
    let got = rpc.get_ledger_entries(&[key])?;
    match got.entries.first().map(|e| &e.data) {
        Some(stellar_xdr::LedgerEntryData::Account(a)) => Ok(a.seq_num.0),
        _ => Err(Error::Key(
            "the fee account doesn't exist on this network yet; fund it first".into(),
        )),
    }
}

/// Simulate every transaction to learn its resources and fee.
pub fn simulate(plan: &mut ExtendPlan, rpc: &dyn Rpc, source: [u8; 32]) -> Result<(), Error> {
    for t in &mut plan.transactions {
        let tx = build_tx(
            source,
            0,
            t.kind,
            t.extend_to_ledgers,
            BASE_FEE_STROOPS,
            footprint_only(t.kind, &t.keys)?,
        );
        let sim = rpc.simulate_transaction(&unsigned_envelope_xdr(tx)?)?;
        t.resource_fee_stroops = Some(sim.min_resource_fee);
        t.total_fee_stroops = Some(i64::from(BASE_FEE_STROOPS) + sim.min_resource_fee);
        t.soroban_data = Some(sim.transaction_data);
    }
    Ok(())
}

/// Refuse a plan that costs more than `max_fee_xlm`.
pub fn check_budget(plan: &ExtendPlan, max_fee_xlm: Option<f64>) -> Result<(), Error> {
    let Some(cap_xlm) = max_fee_xlm else {
        return Ok(());
    };
    let total = plan
        .total_fee_stroops()
        .ok_or_else(|| Error::Plan("simulate the plan before checking the budget".into()))?;
    // Round the cap down so we never spend a fraction of a stroop over it.
    let cap = (cap_xlm * STROOPS_PER_XLM as f64).floor() as i64;
    if total > cap {
        return Err(Error::OverBudget {
            total_stroops: total,
            cap_stroops: cap,
        });
    }
    Ok(())
}

/// How long to wait for each transaction to land.
#[derive(Debug, Clone, Copy)]
pub struct Polling {
    pub interval: Duration,
    pub attempts: u32,
}

impl Default for Polling {
    fn default() -> Self {
        Polling {
            interval: Duration::from_secs(2),
            attempts: 30,
        }
    }
}

/// Sign, send and wait for each transaction in order. Stops at the first
/// failure, leaving later transactions unsent.
pub fn submit(
    plan: &mut ExtendPlan,
    rpc: &dyn Rpc,
    signer: &Signer,
    passphrase: &str,
    polling: Polling,
) -> Result<(), Error> {
    let mut seq = fetch_sequence(rpc, signer.public_key())?;
    for t in &mut plan.transactions {
        let data = t
            .soroban_data
            .clone()
            .ok_or_else(|| Error::Plan("simulate the plan before submitting".into()))?;
        let fee = u32::try_from(t.total_fee_stroops.unwrap_or_default())
            .map_err(|_| Error::Plan("fee too large for one transaction".into()))?;
        seq += 1;
        let tx = build_tx(
            signer.public_key(),
            seq,
            t.kind,
            t.extend_to_ledgers,
            fee,
            data,
        );
        let envelope = signer.sign(tx, passphrase)?;
        let hash = envelope_hash_hex(&envelope, passphrase)?;
        let xdr = envelope
            .to_xdr_base64(Limits::none())
            .map_err(|e| Error::Plan(format!("could not encode transaction: {e}")))?;
        t.hash = Some(hash.clone());

        let sent = rpc.send_transaction(&xdr)?;
        if sent.status != "PENDING" && sent.status != "DUPLICATE" {
            t.status = Some(sent.status.clone());
            return Err(Error::Submit(format!(
                "transaction {hash} was not accepted ({}){}",
                sent.status,
                sent.error_result_xdr
                    .map(|x| format!(", result {x}"))
                    .unwrap_or_default()
            )));
        }

        let mut status = TxStatus::NotFound;
        for attempt in 0..polling.attempts {
            if attempt > 0 {
                std::thread::sleep(polling.interval);
            }
            status = rpc.get_transaction(&hash)?;
            if status != TxStatus::NotFound {
                break;
            }
        }
        t.status = Some(format!("{status:?}").to_lowercase());
        match status {
            TxStatus::Success => {}
            TxStatus::Failed => {
                return Err(Error::Submit(format!("transaction {hash} failed on chain")))
            }
            TxStatus::NotFound => {
                return Err(Error::Submit(format!(
                "transaction {hash} was sent but not seen on chain yet; check it before retrying"
            )))
            }
        }
    }
    Ok(())
}

/// Stroops as XLM with seven decimals.
pub fn format_xlm(stroops: i64) -> String {
    let sign = if stroops < 0 { "-" } else { "" };
    let s = stroops.unsigned_abs();
    format!(
        "{sign}{}.{:07} XLM",
        s / STROOPS_PER_XLM as u64,
        s % STROOPS_PER_XLM as u64
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Policy, Target, TargetKey};
    use crate::inspect::inspect;
    use crate::keys::{data_key, instance_key, symbol_val, wasm_key, Durability};
    use crate::mock::{account_entry, code_entry, data_entry, instance_entry, MockRpc};
    use stellar_xdr::{ContractDataDurability, ContractId, Hash, ReadXdr, ScVal};

    const NOW: u32 = 10_000;

    fn signer() -> Signer {
        let seed = stellar_strkey::Unredacted(&stellar_strkey::ed25519::PrivateKey([7; 32]))
            .to_string()
            .to_string();
        Signer::from_secret(&seed).unwrap()
    }

    fn target(keys: &[&str]) -> Target {
        Target {
            contract: ContractId(Hash([1; 32])),
            name: Some("vault".into()),
            include_instance: true,
            include_wasm: true,
            policy: Policy {
                threshold_ledgers: 100,
                extend_to_ledgers: 1_000,
            },
            keys: keys
                .iter()
                .map(|k| TargetKey {
                    val: symbol_val(k).unwrap(),
                    durability: Durability::Persistent,
                    label: Some((*k).into()),
                })
                .collect(),
        }
    }

    /// instance healthy, wasm due, Admin due, Old archived, Gone missing.
    fn ledger(t: &Target, signer: &Signer) -> MockRpc {
        let mut rpc = MockRpc::new(NOW);
        let c = &t.contract;
        rpc.insert(
            instance_key(c),
            instance_entry(c, Some(Hash([9; 32]))),
            NOW + 5_000,
        );
        rpc.insert(wasm_key(Hash([9; 32])), code_entry(Hash([9; 32])), NOW + 20);
        for (name, live_until) in [("Admin", NOW + 50), ("Old", NOW - 5)] {
            let k = symbol_val(name).unwrap();
            rpc.insert(
                data_key(c, k.clone(), Durability::Persistent),
                data_entry(c, k, ContractDataDurability::Persistent, ScVal::Void),
                live_until,
            );
        }
        let pk = signer.public_key();
        rpc.insert(
            LedgerKey::Account(LedgerKeyAccount {
                account_id: stellar_xdr::AccountId(PublicKey::PublicKeyTypeEd25519(Uint256(pk))),
            }),
            account_entry(pk, 41, 100 * STROOPS_PER_XLM),
            0,
        );
        rpc
    }

    #[test]
    fn plan_takes_due_entries_and_skips_the_rest() {
        let t = target(&["Admin", "Old", "Gone"]);
        let s = signer();
        let rpc = ledger(&t, &s);
        let p = plan(&inspect(&rpc, &[t]).unwrap());
        assert_eq!(p.healthy, 1);
        assert_eq!(p.transactions.len(), 1);
        assert_eq!(
            p.transactions[0].entries,
            vec!["vault/wasm:09090909..", "vault/Admin"]
        );
        assert_eq!(p.transactions[0].extend_to_ledgers, 1_000);
        let skipped: Vec<_> = p
            .skipped
            .iter()
            .map(|s| (s.label.as_str(), s.state))
            .collect();
        assert_eq!(
            skipped,
            vec![("Old", TtlState::Archived), ("Gone", TtlState::Missing)]
        );
    }

    #[test]
    fn large_plans_are_split_and_grouped_by_extend_to() {
        let names: Vec<String> = (0..45).map(|i| format!("K{i}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut a = target(&refs);
        a.include_instance = false;
        a.include_wasm = false;
        let mut b = target(&["Other"]);
        b.contract = ContractId(Hash([2; 32]));
        b.include_instance = false;
        b.include_wasm = false;
        b.policy.extend_to_ledgers = 2_000;
        let mut rpc = MockRpc::new(NOW);
        for t in [&a, &b] {
            for k in &t.keys {
                rpc.insert(
                    data_key(&t.contract, k.val.clone(), k.durability),
                    data_entry(
                        &t.contract,
                        k.val.clone(),
                        ContractDataDurability::Persistent,
                        ScVal::Void,
                    ),
                    NOW + 10,
                );
            }
        }
        let p = plan(&inspect(&rpc, &[a, b]).unwrap());
        let sizes: Vec<_> = p
            .transactions
            .iter()
            .map(|t| (t.extend_to_ledgers, t.keys.len()))
            .collect();
        assert_eq!(
            sizes,
            vec![(1_000, 20), (1_000, 20), (1_000, 5), (2_000, 1)]
        );
        assert_eq!(p.entry_count(), 46);
    }

    #[test]
    fn simulation_fills_in_fees_and_footprint() {
        let t = target(&["Admin"]);
        let s = signer();
        let rpc = ledger(&t, &s);
        let mut p = plan(&inspect(&rpc, &[t]).unwrap());
        simulate(&mut p, &rpc, s.public_key()).unwrap();
        assert_eq!(p.total_fee_stroops(), Some(50_100));

        // The simulated envelope carries the right op and footprint.
        let sent = rpc.simulated.borrow();
        let env = TransactionEnvelope::from_xdr_base64(&sent[0], Limits::none()).unwrap();
        let TransactionEnvelope::Tx(v1) = env else {
            panic!()
        };
        let OperationBody::ExtendFootprintTtl(op) = &v1.tx.operations[0].body else {
            panic!()
        };
        assert_eq!(op.extend_to, 1_000);
        let TransactionExt::V1(data) = &v1.tx.ext else {
            panic!()
        };
        assert_eq!(data.resources.footprint.read_only.len(), 2);
        assert!(data.resources.footprint.read_write.is_empty());
    }

    #[test]
    fn budget_blocks_expensive_plans() {
        let t = target(&["Admin"]);
        let s = signer();
        let rpc = ledger(&t, &s);
        let mut p = plan(&inspect(&rpc, &[t]).unwrap());
        assert!(
            check_budget(&p, Some(1.0)).is_err(),
            "unsimulated plan can't be checked"
        );
        simulate(&mut p, &rpc, s.public_key()).unwrap();
        // 50,100 stroops is 0.005 XLM.
        assert!(check_budget(&p, None).is_ok());
        assert!(check_budget(&p, Some(0.00501)).is_ok());
        assert!(check_budget(&p, Some(0.005_009_9)).is_err());
        let err = check_budget(&p, Some(0.005)).unwrap_err();
        assert!(matches!(
            err,
            Error::OverBudget {
                total_stroops: 50_100,
                cap_stroops: 50_000
            }
        ));
    }

    #[test]
    fn submit_signs_sends_in_sequence_and_records_status() {
        let mut t = target(&["Admin"]);
        t.keys.extend((0..25).map(|i| TargetKey {
            val: symbol_val(&format!("K{i}")).unwrap(),
            durability: Durability::Persistent,
            label: None,
        }));
        let s = signer();
        let mut rpc = ledger(&t, &s);
        for k in &t.keys[1..] {
            rpc.insert(
                data_key(&t.contract, k.val.clone(), k.durability),
                data_entry(
                    &t.contract,
                    k.val.clone(),
                    ContractDataDurability::Persistent,
                    ScVal::Void,
                ),
                NOW + 10,
            );
        }
        let mut p = plan(&inspect(&rpc, &[t]).unwrap());
        assert_eq!(p.transactions.len(), 2);
        simulate(&mut p, &rpc, s.public_key()).unwrap();
        let fast = Polling {
            interval: Duration::ZERO,
            attempts: 3,
        };
        submit(&mut p, &rpc, &s, "Test SDF Network ; September 2015", fast).unwrap();

        let sent = rpc.sent.borrow();
        assert_eq!(sent.len(), 2);
        let seqs: Vec<i64> = sent
            .iter()
            .map(|x| {
                let TransactionEnvelope::Tx(v1) =
                    TransactionEnvelope::from_xdr_base64(x, Limits::none()).unwrap()
                else {
                    panic!()
                };
                assert_eq!(v1.signatures.len(), 1);
                assert_eq!(v1.tx.fee, 50_100);
                v1.tx.seq_num.0
            })
            .collect();
        assert_eq!(seqs, vec![42, 43]);
        assert!(p
            .transactions
            .iter()
            .all(|t| t.status.as_deref() == Some("success")));
    }

    #[test]
    fn submit_stops_at_a_failed_transaction() {
        let t = target(&["Admin"]);
        let s = signer();
        let mut rpc = ledger(&t, &s);
        rpc.tx_status = Some(TxStatus::Failed);
        let mut p = plan(&inspect(&rpc, &[t]).unwrap());
        simulate(&mut p, &rpc, s.public_key()).unwrap();
        let fast = Polling {
            interval: Duration::ZERO,
            attempts: 1,
        };
        let err = submit(&mut p, &rpc, &s, "P", fast).unwrap_err();
        assert!(err.to_string().contains("failed on chain"));
    }

    #[test]
    fn restore_plan_takes_archived_persistent_entries() {
        let mut t = target(&["Admin", "Old", "Gone"]);
        t.keys.push(TargetKey {
            val: symbol_val("Nonce").unwrap(),
            durability: Durability::Temporary,
            label: Some("Nonce".into()),
        });
        let s = signer();
        let mut rpc = ledger(&t, &s);
        let nonce = symbol_val("Nonce").unwrap();
        rpc.insert(
            data_key(&t.contract, nonce.clone(), Durability::Temporary),
            data_entry(
                &t.contract,
                nonce,
                ContractDataDurability::Temporary,
                ScVal::Void,
            ),
            NOW - 1,
        );
        let report = inspect(&rpc, &[t]).unwrap();

        let p = plan_restore(&report, RestoreOptions::default());
        assert_eq!(p.transactions.len(), 1);
        assert_eq!(p.transactions[0].kind, TxKind::Restore);
        assert_eq!(p.transactions[0].entries, vec!["vault/Old"]);
        let reasons: Vec<_> = p.skipped.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(reasons, vec!["Gone", "Nonce"]);

        let with_missing = plan_restore(
            &report,
            RestoreOptions {
                include_missing: true,
            },
        );
        assert_eq!(
            with_missing.transactions[0].entries,
            vec!["vault/Old", "vault/Gone"]
        );
    }

    #[test]
    fn restore_puts_keys_in_the_read_write_footprint() {
        let t = target(&["Old"]);
        let s = signer();
        let rpc = ledger(&t, &s);
        let mut p = plan_restore(&inspect(&rpc, &[t]).unwrap(), RestoreOptions::default());
        simulate(&mut p, &rpc, s.public_key()).unwrap();
        let sent = rpc.simulated.borrow();
        let TransactionEnvelope::Tx(v1) =
            TransactionEnvelope::from_xdr_base64(&sent[0], Limits::none()).unwrap()
        else {
            panic!()
        };
        assert!(matches!(
            v1.tx.operations[0].body,
            OperationBody::RestoreFootprint(_)
        ));
        let TransactionExt::V1(data) = &v1.tx.ext else {
            panic!()
        };
        assert!(data.resources.footprint.read_only.is_empty());
        assert_eq!(data.resources.footprint.read_write.len(), 1);
    }

    #[test]
    fn missing_fee_account_is_explained() {
        let rpc = MockRpc::new(NOW);
        let err = fetch_sequence(&rpc, [3; 32]).unwrap_err();
        assert!(err.to_string().contains("fund it first"));
    }

    #[test]
    fn xlm_formatting() {
        assert_eq!(format_xlm(50_100), "0.0050100 XLM");
        assert_eq!(format_xlm(12 * STROOPS_PER_XLM + 5), "12.0000005 XLM");
    }
}
