//! Plain-text rendering of a status report.

use rentkeeper_core::extend::{format_xlm, ExtendPlan, TxKind};
use rentkeeper_core::inspect::{EntryStatus, Report};
use rentkeeper_core::ttl::humanize_ledgers;

/// `CABC…WXYZ` for long contract addresses.
pub fn short_id(id: &str) -> String {
    if id.len() <= 12 {
        id.to_string()
    } else {
        format!("{}…{}", &id[..4], &id[id.len() - 4..])
    }
}

fn contract_col(e: &EntryStatus) -> String {
    e.contract_name
        .clone()
        .unwrap_or_else(|| short_id(&e.contract))
}

/// A fixed-width table, one row per entry, plus a one-line summary.
pub fn table(report: &Report, network: &str) -> String {
    let headers = [
        "CONTRACT",
        "ENTRY",
        "DURABILITY",
        "LIVE UNTIL",
        "LEFT",
        "STATE",
    ];
    let rows: Vec<[String; 6]> = report
        .entries
        .iter()
        .map(|e| {
            [
                contract_col(e),
                e.label.clone(),
                format!("{:?}", e.durability).to_lowercase(),
                e.live_until_ledger
                    .map(|l| l.to_string())
                    .unwrap_or_else(|| "-".into()),
                match (e.ledgers_left, &e.time_left) {
                    (Some(l), Some(t)) => format!("{l} (~{t})"),
                    _ => "-".into(),
                },
                e.state.label().to_string(),
            ]
        })
        .collect();

    let mut widths = headers.map(str::len);
    for row in &rows {
        for (w, cell) in widths.iter_mut().zip(row) {
            *w = (*w).max(cell.chars().count());
        }
    }

    let line = |cells: &[String]| {
        cells
            .iter()
            .zip(widths)
            .map(|(c, w)| format!("{c:<w$}"))
            .collect::<Vec<_>>()
            .join("  ")
            .trim_end()
            .to_string()
    };

    let mut out = String::new();
    out.push_str(&format!(
        "Network {network}, latest ledger {}\n\n",
        report.latest_ledger
    ));
    out.push_str(&line(&headers.map(String::from)));
    out.push('\n');
    for row in &rows {
        out.push_str(&line(row));
        out.push('\n');
    }
    out.push('\n');
    out.push_str(&summary(report));
    out.push('\n');
    out
}

/// One sentence on what needs attention.
pub fn summary(report: &Report) -> String {
    let total = report.entries.len();
    let attention: Vec<_> = report.needing_action().collect();
    if attention.is_empty() {
        return format!("All {total} entries are healthy.");
    }
    let count = |s| attention.iter().filter(|e| e.state.label() == s).count();
    let mut parts = Vec::new();
    for (state, word) in [
        ("due", "due for extension"),
        ("archived", "archived"),
        ("missing", "missing"),
    ] {
        let n = count(state);
        if n > 0 {
            parts.push(format!("{n} {word}"));
        }
    }
    format!(
        "{} of {total} entries need attention: {}.",
        attention.len(),
        parts.join(", ")
    )
}

/// A numbered list of planned transactions, skipped entries and the total fee.
pub fn plan(plan: &ExtendPlan, cap_xlm: Option<f64>) -> String {
    let mut out = String::new();
    if plan.is_empty() {
        out.push_str(&format!(
            "Nothing to do: {} live, {} skipped.\n",
            plan.healthy,
            plan.skipped.len()
        ));
    } else {
        let n = plan.transactions.len();
        let verb = match plan.transactions[0].kind {
            TxKind::Extend => "extending",
            TxKind::Restore => "restoring",
        };
        let other = match plan.transactions[0].kind {
            TxKind::Extend => "healthy",
            TxKind::Restore => "live",
        };
        out.push_str(&format!(
            "Plan: {n} transaction{} {verb} {} entr{} ({} {other}, {} skipped)\n\n",
            if n == 1 { "" } else { "s" },
            plan.entry_count(),
            if plan.entry_count() == 1 { "y" } else { "ies" },
            plan.healthy,
            plan.skipped.len()
        ));
        for (i, t) in plan.transactions.iter().enumerate() {
            let action = match t.kind {
                TxKind::Extend => format!(
                    "extend to {} ledgers (~{})",
                    t.extend_to_ledgers,
                    humanize_ledgers(t.extend_to_ledgers)
                ),
                TxKind::Restore => "restore".to_string(),
            };
            out.push_str(&format!(
                "{:>3}. {action}: {}\n",
                i + 1,
                t.entries.join(", ")
            ));
            if let Some(fee) = t.total_fee_stroops {
                out.push_str(&format!("     fee {}\n", format_xlm(fee)));
            }
            if let Some(hash) = &t.hash {
                out.push_str(&format!(
                    "     tx {hash} {}\n",
                    t.status.as_deref().unwrap_or("not sent")
                ));
            }
        }
    }
    if !plan.skipped.is_empty() {
        out.push_str("\nSkipped:\n");
        for s in &plan.skipped {
            out.push_str(&format!(
                "  {} {}: {}\n",
                short_id(&s.contract),
                s.label,
                s.reason
            ));
        }
    }
    if let Some(total) = plan.total_fee_stroops().filter(|_| !plan.is_empty()) {
        let cap = cap_xlm
            .map(|c| format!(" (cap {c} XLM)"))
            .unwrap_or_else(|| " (no cap set)".into());
        out.push_str(&format!("\nTotal fee: {}{cap}\n", format_xlm(total)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rentkeeper_core::inspect::EntryKind;
    use rentkeeper_core::keys::{instance_key, Durability};
    use rentkeeper_core::ttl::TtlState;
    use rentkeeper_core::xdr::{ContractId, Hash};

    fn entry(label: &str, state: TtlState, left: Option<u32>) -> EntryStatus {
        let key = instance_key(&ContractId(Hash([1; 32])));
        EntryStatus {
            contract: "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABSC4".into(),
            contract_name: None,
            kind: EntryKind::Data,
            label: label.into(),
            durability: Durability::Persistent,
            live_until_ledger: left.map(|l| 1_000 + l),
            ledgers_left: left,
            time_left: left.map(rentkeeper_core::ttl::humanize_ledgers),
            state,
            threshold_ledgers: 100,
            extend_to_ledgers: 1_000,
            key_xdr: String::new(),
            key,
        }
    }

    #[test]
    fn short_id_keeps_both_ends() {
        assert_eq!(
            short_id("CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABSC4"),
            "CAAA…BSC4"
        );
        assert_eq!(short_id("short"), "short");
    }

    #[test]
    fn table_lines_up_and_summarises() {
        let report = Report {
            latest_ledger: 1_000,
            entries: vec![
                entry("Admin", TtlState::Healthy, Some(17_280)),
                entry("Counter", TtlState::Due, Some(50)),
                entry("Gone", TtlState::Missing, None),
            ],
        };
        let out = table(&report, "testnet");
        assert!(out.starts_with("Network testnet, latest ledger 1000"));
        assert!(out.contains("CAAA…BSC4  Admin"));
        assert!(out.contains("17280 (~1d 0h)"));
        assert!(out.ends_with("2 of 3 entries need attention: 1 due for extension, 1 missing.\n"));
    }

    #[test]
    fn plan_lists_transactions_fees_and_skips() {
        use rentkeeper_core::extend::{PlannedTx, Skipped};
        let p = ExtendPlan {
            healthy: 1,
            transactions: vec![PlannedTx {
                kind: rentkeeper_core::extend::TxKind::Extend,
                extend_to_ledgers: 518_400,
                entries: vec!["vault/Admin".into(), "vault/Counter".into()],
                keys: vec![instance_key(&ContractId(Hash([1; 32])))],
                resource_fee_stroops: Some(50_000),
                total_fee_stroops: Some(50_100),
                soroban_data: None,
                hash: None,
                status: None,
            }],
            skipped: vec![Skipped {
                contract: "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABSC4".into(),
                label: "Old".into(),
                state: TtlState::Archived,
                reason: "archived".into(),
            }],
        };
        let out = plan(&p, Some(5.0));
        assert!(
            out.contains("1. extend to 518400 ledgers (~30d 0h): vault/Admin, vault/Counter"),
            "{out}"
        );
        assert!(out.contains("fee 0.0050100 XLM"));
        assert!(out.contains("CAAA…BSC4 Old: archived"));
        assert!(out.contains("Total fee: 0.0050100 XLM (cap 5 XLM)"));
    }

    #[test]
    fn restore_plan_reads_as_restore() {
        use rentkeeper_core::extend::PlannedTx;
        let p = ExtendPlan {
            healthy: 2,
            transactions: vec![PlannedTx {
                kind: TxKind::Restore,
                extend_to_ledgers: 0,
                entries: vec!["vault/Old".into()],
                keys: vec![instance_key(&ContractId(Hash([1; 32])))],
                resource_fee_stroops: None,
                total_fee_stroops: None,
                soroban_data: None,
                hash: None,
                status: None,
            }],
            skipped: vec![],
        };
        let out = plan(&p, None);
        assert!(
            out.starts_with("Plan: 1 transaction restoring 1 entry (2 live, 0 skipped)"),
            "{out}"
        );
        assert!(out.contains("1. restore: vault/Old"));
    }

    #[test]
    fn empty_plan_says_nothing_to_do() {
        let p = ExtendPlan {
            healthy: 3,
            transactions: vec![],
            skipped: vec![],
        };
        assert_eq!(plan(&p, None), "Nothing to do: 3 live, 0 skipped.\n");
    }

    #[test]
    fn healthy_summary() {
        let report = Report {
            latest_ledger: 1,
            entries: vec![entry("A", TtlState::Healthy, Some(5))],
        };
        assert_eq!(summary(&report), "All 1 entries are healthy.");
    }
}
