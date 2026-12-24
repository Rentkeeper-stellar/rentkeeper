//! Plain-text rendering of a status report.

use rentkeeper_core::inspect::{EntryStatus, Report};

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
    fn healthy_summary() {
        let report = Report {
            latest_ledger: 1,
            entries: vec![entry("A", TtlState::Healthy, Some(5))],
        };
        assert_eq!(summary(&report), "All 1 entries are healthy.");
    }
}
