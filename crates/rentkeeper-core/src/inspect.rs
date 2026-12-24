//! Read the TTL of every entry a set of targets cares about.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use stellar_xdr::{Hash, LedgerKey};

use crate::config::Target;
use crate::keys::{self, Durability};
use crate::rpc::{FetchedEntry, Rpc};
use crate::ttl::{classify, humanize_ledgers, ledgers_left, TtlState};
use crate::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Instance,
    Wasm,
    Data,
}

/// One row of a status report.
#[derive(Debug, Clone, Serialize)]
pub struct EntryStatus {
    pub contract: String,
    pub contract_name: Option<String>,
    pub kind: EntryKind,
    pub label: String,
    pub durability: Durability,
    pub live_until_ledger: Option<u32>,
    pub ledgers_left: Option<u32>,
    pub time_left: Option<String>,
    pub state: TtlState,
    /// Policy that applied to this entry.
    pub threshold_ledgers: u32,
    pub extend_to_ledgers: u32,
    /// Base64 XDR of the ledger key, for scripts and for the extend step.
    pub key_xdr: String,
    #[serde(skip)]
    pub key: LedgerKey,
}

/// Everything `rentkeeper status` prints.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub latest_ledger: u32,
    pub entries: Vec<EntryStatus>,
}

impl Report {
    /// Entries that are due, archived or missing.
    pub fn needing_action(&self) -> impl Iterator<Item = &EntryStatus> {
        self.entries.iter().filter(|e| e.state.needs_action())
    }

    pub fn all_healthy(&self) -> bool {
        self.needing_action().next().is_none()
    }
}

/// Fetch every watched entry and classify it against its contract's policy.
///
/// This takes two rounds: the first reads instances and data keys, and the
/// second reads the Wasm code that each instance points to.
pub fn inspect(rpc: &dyn Rpc, targets: &[Target]) -> Result<Report, Error> {
    // Round 1: instances and data keys.
    let mut first: Vec<LedgerKey> = Vec::new();
    for t in targets {
        if t.include_instance || t.include_wasm {
            first.push(keys::instance_key(&t.contract));
        }
        for k in &t.keys {
            first.push(keys::data_key(&t.contract, k.val.clone(), k.durability));
        }
    }
    let first = dedupe(first);
    let round1 = rpc.get_ledger_entries(&first)?;
    let mut latest = round1.latest_ledger;
    let mut found = index(round1.entries);

    // Round 2: Wasm code behind each instance.
    let wasm_for: Vec<Option<Hash>> = targets
        .iter()
        .map(|t| {
            if !t.include_wasm {
                return None;
            }
            found
                .get(&keys::key_to_base64(&keys::instance_key(&t.contract)))
                .and_then(|e| keys::wasm_hash_of_instance(&e.data))
        })
        .collect();
    let second = dedupe(
        wasm_for
            .iter()
            .flatten()
            .cloned()
            .map(keys::wasm_key)
            .collect(),
    );
    if !second.is_empty() {
        let round2 = rpc.get_ledger_entries(&second)?;
        latest = latest.max(round2.latest_ledger);
        found.extend(index(round2.entries));
    }

    let mut entries = Vec::new();
    for (t, wasm) in targets.iter().zip(&wasm_for) {
        let contract = t.contract.to_string();
        let row = |kind, label: String, durability, key: LedgerKey| {
            let fetched = found.get(&keys::key_to_base64(&key));
            let live_until = fetched.and_then(|e| e.live_until_ledger);
            let state = classify(live_until, latest, t.policy.threshold_ledgers);
            let left = live_until.map(|lu| ledgers_left(lu, latest));
            EntryStatus {
                contract: contract.clone(),
                contract_name: t.name.clone(),
                kind,
                label,
                durability,
                live_until_ledger: live_until,
                ledgers_left: left,
                time_left: left.map(humanize_ledgers),
                state,
                threshold_ledgers: t.policy.threshold_ledgers,
                extend_to_ledgers: t.policy.extend_to_ledgers,
                key_xdr: keys::key_to_base64(&key),
                key,
            }
        };

        let instance_key = keys::instance_key(&t.contract);
        let instance_found = found.contains_key(&keys::key_to_base64(&instance_key));
        if t.include_instance {
            entries.push(row(
                EntryKind::Instance,
                "instance".into(),
                Durability::Persistent,
                instance_key,
            ));
        }
        if t.include_wasm {
            match wasm {
                Some(hash) => {
                    let key = keys::wasm_key(hash.clone());
                    let label = keys::describe(&key);
                    entries.push(row(EntryKind::Wasm, label, Durability::Persistent, key));
                }
                // An instance with no Wasm is a Stellar Asset Contract: nothing to watch.
                None if instance_found => {}
                // Without the instance we can't know the Wasm hash.
                None => {
                    if !t.include_instance {
                        entries.push(row(
                            EntryKind::Instance,
                            "instance (needed to find wasm)".into(),
                            Durability::Persistent,
                            keys::instance_key(&t.contract),
                        ));
                    }
                }
            }
        }
        for k in &t.keys {
            let key = keys::data_key(&t.contract, k.val.clone(), k.durability);
            let label = k.label.clone().unwrap_or_else(|| keys::describe(&key));
            entries.push(row(EntryKind::Data, label, k.durability, key));
        }
    }

    Ok(Report {
        latest_ledger: latest,
        entries,
    })
}

fn dedupe(keys: Vec<LedgerKey>) -> Vec<LedgerKey> {
    let mut seen = HashSet::new();
    keys.into_iter()
        .filter(|k| seen.insert(keys::key_to_base64(k)))
        .collect()
}

fn index(entries: Vec<FetchedEntry>) -> HashMap<String, FetchedEntry> {
    entries
        .into_iter()
        .map(|e| (keys::key_to_base64(&e.key), e))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Policy, TargetKey};
    use crate::keys::{data_key, instance_key, symbol_val, wasm_key};
    use crate::mock::{code_entry, data_entry, instance_entry, MockRpc};
    use stellar_xdr::{ContractDataDurability, ContractId, ScVal};

    const NOW: u32 = 10_000;

    fn policy() -> Policy {
        Policy {
            threshold_ledgers: 100,
            extend_to_ledgers: 1_000,
        }
    }

    fn target(id: u8, keys: Vec<TargetKey>) -> Target {
        Target {
            contract: ContractId(Hash([id; 32])),
            name: Some(format!("c{id}")),
            include_instance: true,
            include_wasm: true,
            policy: policy(),
            keys,
        }
    }

    fn sym(s: &str, durability: Durability) -> TargetKey {
        TargetKey {
            val: symbol_val(s).unwrap(),
            durability,
            label: Some(s.into()),
        }
    }

    #[test]
    fn reports_instance_wasm_and_data_with_states() {
        let t = target(
            1,
            vec![
                sym("Admin", Durability::Persistent),
                sym("Gone", Durability::Persistent),
            ],
        );
        let mut rpc = MockRpc::new(NOW);
        rpc.insert(
            instance_key(&t.contract),
            instance_entry(&t.contract, Some(Hash([9; 32]))),
            NOW + 5_000,
        );
        rpc.insert(wasm_key(Hash([9; 32])), code_entry(Hash([9; 32])), NOW + 50);
        rpc.insert(
            data_key(
                &t.contract,
                symbol_val("Admin").unwrap(),
                Durability::Persistent,
            ),
            data_entry(
                &t.contract,
                symbol_val("Admin").unwrap(),
                ContractDataDurability::Persistent,
                ScVal::Void,
            ),
            NOW - 1,
        );

        let report = inspect(&rpc, &[t]).unwrap();
        assert_eq!(rpc.calls(), 2);
        let states: Vec<_> = report
            .entries
            .iter()
            .map(|e| (e.kind, e.label.as_str(), e.state))
            .collect();
        assert_eq!(
            states,
            vec![
                (EntryKind::Instance, "instance", TtlState::Healthy),
                (EntryKind::Wasm, "wasm:09090909..", TtlState::Due),
                (EntryKind::Data, "Admin", TtlState::Archived),
                (EntryKind::Data, "Gone", TtlState::Missing),
            ]
        );
        assert_eq!(report.entries[1].ledgers_left, Some(50));
        assert!(!report.all_healthy());
        assert_eq!(report.needing_action().count(), 3);
    }

    #[test]
    fn stellar_asset_contract_has_no_wasm_row() {
        let t = target(2, vec![]);
        let mut rpc = MockRpc::new(NOW);
        rpc.insert(
            instance_key(&t.contract),
            instance_entry(&t.contract, None),
            NOW + 5_000,
        );
        let report = inspect(&rpc, &[t]).unwrap();
        assert_eq!(report.entries.len(), 1);
        assert_eq!(rpc.calls(), 1, "no second round without wasm");
        assert!(report.all_healthy());
    }

    #[test]
    fn wasm_only_target_reports_missing_instance() {
        let mut t = target(3, vec![]);
        t.include_instance = false;
        let rpc = MockRpc::new(NOW);
        let report = inspect(&rpc, &[t]).unwrap();
        assert_eq!(report.entries[0].label, "instance (needed to find wasm)");
        assert_eq!(report.entries[0].state, TtlState::Missing);
    }

    #[test]
    fn shared_wasm_is_fetched_once() {
        let a = target(4, vec![]);
        let b = target(5, vec![]);
        let mut rpc = MockRpc::new(NOW);
        for t in [&a, &b] {
            rpc.insert(
                instance_key(&t.contract),
                instance_entry(&t.contract, Some(Hash([8; 32]))),
                NOW + 5_000,
            );
        }
        rpc.insert(
            wasm_key(Hash([8; 32])),
            code_entry(Hash([8; 32])),
            NOW + 5_000,
        );
        let report = inspect(&rpc, &[a, b]).unwrap();
        assert_eq!(report.entries.len(), 4);
        assert!(report.all_healthy());
    }

    #[test]
    fn temporary_keys_keep_their_durability() {
        let t = target(6, vec![sym("Nonce", Durability::Temporary)]);
        let rpc = MockRpc::new(NOW);
        let report = inspect(&rpc, &[t]).unwrap();
        let nonce = report.entries.iter().find(|e| e.label == "Nonce").unwrap();
        assert_eq!(nonce.durability, Durability::Temporary);
    }

    #[test]
    fn json_output_has_no_internal_key_field() {
        let t = target(7, vec![]);
        let report = inspect(&MockRpc::new(NOW), &[t]).unwrap();
        let json = serde_json::to_value(&report).unwrap();
        let first = &json["entries"][0];
        assert!(first.get("key").is_none());
        assert!(first["key_xdr"].is_string());
        assert_eq!(first["state"], "missing");
    }
}
