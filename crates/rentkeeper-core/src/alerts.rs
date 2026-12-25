//! Webhook alerts.
//!
//! An alert is a small JSON document with a `text` field, so it can be
//! posted straight to a Slack incoming webhook or to any service that takes
//! JSON. Sending an alert never stops a run: failures are returned for the
//! caller to log.

use std::time::Duration;

use serde::Serialize;

use crate::inspect::Report;
use crate::ttl::TtlState;
use crate::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertKind {
    /// Entries are close to expiring, archived or missing.
    Attention,
    /// A run tried to send transactions and failed.
    RunFailed,
    /// A plan cost more than the fee cap, so nothing was sent.
    OverBudget,
}

#[derive(Debug, Clone, Serialize)]
pub struct AlertEntry {
    pub contract: String,
    pub label: String,
    pub state: TtlState,
    pub ledgers_left: Option<u32>,
}

/// The JSON body Rentkeeper posts.
#[derive(Debug, Clone, Serialize)]
pub struct Alert {
    pub source: &'static str,
    pub kind: AlertKind,
    pub network: String,
    /// One line a person can read; Slack shows this field.
    pub text: String,
    pub entries: Vec<AlertEntry>,
}

impl Alert {
    pub fn new(kind: AlertKind, network: &str, text: impl Into<String>) -> Self {
        Alert {
            source: "rentkeeper",
            kind,
            network: network.to_string(),
            text: text.into(),
            entries: Vec::new(),
        }
    }
}

/// An alert for entries within `warn_within_ledgers` of expiry, or already
/// archived or missing. With no `warn_within_ledgers`, each entry's own
/// threshold applies, so due entries are reported. `None` when nothing
/// qualifies.
pub fn attention_alert(
    report: &Report,
    network: &str,
    warn_within_ledgers: Option<u32>,
) -> Option<Alert> {
    let entries: Vec<AlertEntry> = report
        .entries
        .iter()
        .filter(|e| match e.state {
            TtlState::Archived | TtlState::Missing => true,
            TtlState::Healthy | TtlState::Due => match warn_within_ledgers {
                Some(w) => e.ledgers_left.is_some_and(|l| l <= w),
                None => e.state == TtlState::Due,
            },
        })
        .map(|e| AlertEntry {
            contract: e
                .contract_name
                .clone()
                .unwrap_or_else(|| e.contract.clone()),
            label: e.label.clone(),
            state: e.state,
            ledgers_left: e.ledgers_left,
        })
        .collect();
    if entries.is_empty() {
        return None;
    }
    let names: Vec<String> = entries
        .iter()
        .take(5)
        .map(|e| match e.ledgers_left {
            Some(l) if e.state != TtlState::Archived => {
                format!("{}/{} ({} ledgers left)", e.contract, e.label, l)
            }
            _ => format!("{}/{} ({})", e.contract, e.label, e.state.label()),
        })
        .collect();
    let more = entries.len().saturating_sub(5);
    let text = format!(
        "Rentkeeper on {network}: {} entr{} need attention: {}{}",
        entries.len(),
        if entries.len() == 1 { "y" } else { "ies" },
        names.join(", "),
        if more > 0 {
            format!(" and {more} more")
        } else {
            String::new()
        }
    );
    let mut alert = Alert::new(AlertKind::Attention, network, text);
    alert.entries = entries;
    Some(alert)
}

/// Somewhere to send alerts.
pub trait Notifier {
    fn notify(&self, alert: &Alert) -> Result<(), Error>;
}

/// Posts alerts as JSON, retrying with backoff.
pub struct Webhook {
    url: String,
    agent: ureq::Agent,
    pub attempts: u32,
    pub backoff: Duration,
}

impl Webhook {
    pub fn new(url: impl Into<String>) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .http_status_as_error(false)
            .build();
        Webhook {
            url: url.into(),
            agent: ureq::Agent::new_with_config(config),
            attempts: 3,
            backoff: Duration::from_secs(1),
        }
    }
}

impl Notifier for Webhook {
    fn notify(&self, alert: &Alert) -> Result<(), Error> {
        let mut last = String::new();
        for attempt in 0..self.attempts.max(1) {
            if attempt > 0 {
                // 1x, 2x, 4x the base backoff.
                std::thread::sleep(self.backoff * 2u32.pow(attempt - 1));
            }
            match self.agent.post(&self.url).send_json(alert) {
                Ok(resp) if resp.status().is_success() => return Ok(()),
                // A 4xx won't get better by retrying.
                Ok(resp) if resp.status().is_client_error() => {
                    return Err(Error::Alert(format!(
                        "webhook refused the alert: HTTP {}",
                        resp.status()
                    )))
                }
                Ok(resp) => last = format!("HTTP {}", resp.status()),
                Err(e) => last = e.to_string(),
            }
        }
        Err(Error::Alert(format!(
            "webhook failed after {} attempts: {last}",
            self.attempts.max(1)
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inspect::{EntryKind, EntryStatus};
    use crate::keys::{instance_key, Durability};
    use std::io::{Read, Write};
    use stellar_xdr::{ContractId, Hash};

    fn entry(label: &str, state: TtlState, left: Option<u32>) -> EntryStatus {
        EntryStatus {
            contract: "C".into(),
            contract_name: Some("vault".into()),
            kind: EntryKind::Data,
            label: label.into(),
            durability: Durability::Persistent,
            live_until_ledger: left.map(|l| 100 + l),
            ledgers_left: left,
            time_left: None,
            state,
            threshold_ledgers: 10,
            extend_to_ledgers: 100,
            key_xdr: String::new(),
            key: instance_key(&ContractId(Hash([0; 32]))),
        }
    }

    #[test]
    fn attention_alert_picks_close_archived_and_missing() {
        let report = Report {
            latest_ledger: 100,
            entries: vec![
                entry("Fine", TtlState::Healthy, Some(5_000)),
                entry("Soon", TtlState::Healthy, Some(40)),
                entry("Old", TtlState::Archived, Some(0)),
                entry("Gone", TtlState::Missing, None),
            ],
        };
        let alert = attention_alert(&report, "testnet", Some(50)).unwrap();
        let labels: Vec<_> = alert.entries.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels, vec!["Soon", "Old", "Gone"]);
        assert_eq!(
            alert.text,
            "Rentkeeper on testnet: 3 entries need attention: vault/Soon (40 ledgers left), vault/Old (archived), vault/Gone (missing)"
        );
        let json = serde_json::to_value(&alert).unwrap();
        assert_eq!(json["source"], "rentkeeper");
        assert_eq!(json["kind"], "attention");
    }

    #[test]
    fn without_a_warning_window_due_entries_alert() {
        let report = Report {
            latest_ledger: 100,
            entries: vec![
                entry("Fine", TtlState::Healthy, Some(40)),
                entry("Due", TtlState::Due, Some(5)),
            ],
        };
        let alert = attention_alert(&report, "testnet", None).unwrap();
        assert_eq!(alert.entries.len(), 1);
        assert_eq!(alert.entries[0].label, "Due");
    }

    #[test]
    fn no_alert_when_everything_is_far_off() {
        let report = Report {
            latest_ledger: 100,
            entries: vec![entry("Fine", TtlState::Healthy, Some(5_000))],
        };
        assert!(attention_alert(&report, "testnet", Some(50)).is_none());
    }

    #[test]
    fn long_lists_are_shortened() {
        let report = Report {
            latest_ledger: 100,
            entries: (0..8)
                .map(|i| entry(&format!("K{i}"), TtlState::Missing, None))
                .collect(),
        };
        let alert = attention_alert(&report, "testnet", Some(0)).unwrap();
        assert!(alert.text.ends_with("and 3 more"), "{}", alert.text);
        assert_eq!(alert.entries.len(), 8);
    }

    /// Answer each connection with the next status code, then stop.
    fn server(statuses: Vec<u16>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/hook", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut bodies = Vec::new();
            for status in statuses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                loop {
                    let n = stream.read(&mut buf).unwrap();
                    raw.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&raw).to_string();
                    if let Some(split) = text.find("\r\n\r\n") {
                        let len = text[..split]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if raw.len() >= split + 4 + len {
                            bodies.push(text[split + 4..].to_string());
                            break;
                        }
                    }
                    if n == 0 {
                        break;
                    }
                }
                let reply = format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                stream.write_all(reply.as_bytes()).unwrap();
            }
            bodies
        });
        (url, handle)
    }

    fn fast(url: String) -> Webhook {
        let mut hook = Webhook::new(url);
        hook.backoff = Duration::ZERO;
        hook
    }

    #[test]
    fn webhook_posts_json_with_text() {
        let (url, srv) = server(vec![200]);
        let alert = Alert::new(AlertKind::RunFailed, "testnet", "extend failed");
        fast(url).notify(&alert).unwrap();
        let bodies = srv.join().unwrap();
        let sent: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
        assert_eq!(sent["text"], "extend failed");
        assert_eq!(sent["kind"], "run_failed");
    }

    #[test]
    fn webhook_retries_server_errors() {
        let (url, srv) = server(vec![503, 502, 200]);
        let alert = Alert::new(AlertKind::OverBudget, "testnet", "over");
        fast(url).notify(&alert).unwrap();
        assert_eq!(srv.join().unwrap().len(), 3);
    }

    #[test]
    fn webhook_gives_up_after_three_tries() {
        let (url, srv) = server(vec![500, 500, 500]);
        let err = fast(url)
            .notify(&Alert::new(AlertKind::RunFailed, "t", "x"))
            .unwrap_err();
        assert!(err.to_string().contains("after 3 attempts"), "{err}");
        srv.join().unwrap();
    }

    #[test]
    fn webhook_does_not_retry_client_errors() {
        let (url, srv) = server(vec![404]);
        let err = fast(url)
            .notify(&Alert::new(AlertKind::RunFailed, "t", "x"))
            .unwrap_err();
        assert!(err.to_string().contains("404"), "{err}");
        assert_eq!(srv.join().unwrap().len(), 1);
    }
}
