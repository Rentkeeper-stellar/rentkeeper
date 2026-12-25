//! One watch cycle: inspect, optionally extend within the cap, and alert.
//!
//! The CLI's `watch` command runs [`run_cycle`] on an interval, or once with
//! `--once` for cron. Keeping the cycle here makes it testable with
//! [`crate::mock::MockRpc`].

use std::time::Duration;

use serde::Serialize;

use crate::alerts::{attention_alert, Alert, AlertKind, Notifier};
use crate::config::Target;
use crate::extend::{self, format_xlm, Polling};
use crate::inspect::inspect;
use crate::rpc::Rpc;
use crate::signer::Signer;
use crate::Error;

pub struct CycleOptions<'a> {
    pub network_name: &'a str,
    pub passphrase: &'a str,
    /// Alert window in ledgers; `None` alerts on due entries.
    pub warn_within_ledgers: Option<u32>,
    /// When set, due entries are extended and paid for by this account.
    pub signer: Option<&'a Signer>,
    pub max_fee_xlm: Option<f64>,
    pub polling: Polling,
}

/// What one cycle did, for logging.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CycleOutcome {
    pub latest_ledger: u32,
    pub entries: usize,
    pub needing_action: usize,
    pub extended: usize,
    pub spent_stroops: i64,
    pub alerts_sent: usize,
    /// Alerts that could not be delivered.
    pub alert_errors: Vec<String>,
    /// Why the cycle stopped early, if it did.
    pub error: Option<String>,
}

impl CycleOutcome {
    /// One log line for this cycle.
    pub fn line(&self) -> String {
        if let (Some(e), 0) = (&self.error, self.latest_ledger) {
            return format!("error: {e}");
        }
        let mut parts = vec![format!(
            "ledger {}: {} entries, {} need attention",
            self.latest_ledger, self.entries, self.needing_action
        )];
        if self.extended > 0 {
            parts.push(format!(
                "extended {} for {}",
                self.extended,
                format_xlm(self.spent_stroops)
            ));
        }
        if self.alerts_sent > 0 {
            parts.push(format!("{} alert(s) sent", self.alerts_sent));
        }
        for e in &self.alert_errors {
            parts.push(format!("alert not delivered: {e}"));
        }
        if let Some(e) = &self.error {
            parts.push(format!("error: {e}"));
        }
        parts.join("; ")
    }
}

fn send(notifier: Option<&dyn Notifier>, alert: &Alert, out: &mut CycleOutcome) {
    let Some(n) = notifier else { return };
    match n.notify(alert) {
        Ok(()) => out.alerts_sent += 1,
        Err(e) => out.alert_errors.push(e.to_string()),
    }
}

/// Run one cycle. Never returns an error: problems are recorded in the
/// outcome and, where possible, sent as alerts, so a long-running watch
/// keeps going.
pub fn run_cycle(
    rpc: &dyn Rpc,
    targets: &[Target],
    opts: &CycleOptions,
    notifier: Option<&dyn Notifier>,
) -> CycleOutcome {
    let mut out = CycleOutcome::default();
    let fail = |out: &mut CycleOutcome, kind: AlertKind, err: Error| {
        let msg = err.to_string();
        let alert = Alert::new(
            kind,
            opts.network_name,
            format!("Rentkeeper on {}: {msg}", opts.network_name),
        );
        send(notifier, &alert, out);
        out.error = Some(msg);
    };

    let mut report = match inspect(rpc, targets) {
        Ok(r) => r,
        Err(e) => {
            fail(&mut out, AlertKind::RunFailed, e);
            return out;
        }
    };

    if let Some(signer) = opts.signer {
        let mut plan = extend::plan(&report);
        if !plan.is_empty() {
            let result = extend::simulate(&mut plan, rpc, signer.public_key())
                .and_then(|_| extend::check_budget(&plan, opts.max_fee_xlm))
                .and_then(|_| {
                    extend::submit(&mut plan, rpc, signer, opts.passphrase, opts.polling)
                });
            match result {
                Ok(()) => {
                    out.extended = plan.entry_count();
                    out.spent_stroops = plan.total_fee_stroops().unwrap_or_default();
                    // Read again so alerts reflect the new TTLs.
                    match inspect(rpc, targets) {
                        Ok(r) => report = r,
                        Err(e) => {
                            fail(&mut out, AlertKind::RunFailed, e);
                            return out;
                        }
                    }
                }
                Err(e @ Error::OverBudget { .. }) => fail(&mut out, AlertKind::OverBudget, e),
                Err(e) => fail(&mut out, AlertKind::RunFailed, e),
            }
        }
    }

    out.latest_ledger = report.latest_ledger;
    out.entries = report.entries.len();
    out.needing_action = report.needing_action().count();
    if let Some(alert) = attention_alert(&report, opts.network_name, opts.warn_within_ledgers) {
        send(notifier, &alert, &mut out);
    }
    out
}

/// Parse an interval such as `90s`, `15m`, `1h` or `1d`. A bare number is
/// seconds. Intervals under a minute are refused, to go easy on public RPC.
pub fn parse_interval(s: &str) -> Result<Duration, Error> {
    let s = s.trim();
    let (num, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()));
    let n: u64 = num
        .parse()
        .map_err(|_| Error::Config(format!("`{s}` is not an interval like 30m or 1h")))?;
    let secs = match unit {
        "" | "s" => n,
        "m" => n * 60,
        "h" => n * 3_600,
        "d" => n * 86_400,
        _ => {
            return Err(Error::Config(format!(
                "`{s}` is not an interval like 30m or 1h"
            )))
        }
    };
    if secs < 60 {
        return Err(Error::Config(
            "the interval must be at least 1 minute".into(),
        ));
    }
    Ok(Duration::from_secs(secs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Policy, TargetKey};
    use crate::extend::STROOPS_PER_XLM;
    use crate::keys::{data_key, symbol_val, Durability};
    use crate::mock::{account_entry, data_entry, MockRpc};
    use crate::rpc::TxStatus;
    use std::cell::RefCell;
    use stellar_xdr::{
        AccountId, ContractDataDurability, ContractId, Hash, LedgerKey, LedgerKeyAccount,
        PublicKey, ScVal, Uint256,
    };

    const NOW: u32 = 10_000;

    #[derive(Default)]
    struct Recorder {
        alerts: RefCell<Vec<Alert>>,
        fail: bool,
    }

    impl Notifier for Recorder {
        fn notify(&self, alert: &Alert) -> Result<(), Error> {
            if self.fail {
                return Err(Error::Alert("hook down".into()));
            }
            self.alerts.borrow_mut().push(alert.clone());
            Ok(())
        }
    }

    fn signer() -> Signer {
        let seed = stellar_strkey::Unredacted(&stellar_strkey::ed25519::PrivateKey([5; 32]))
            .to_string()
            .to_string();
        Signer::from_secret(&seed).unwrap()
    }

    fn setup(admin_live_until: u32) -> (MockRpc, Vec<Target>, Signer) {
        let t = Target {
            contract: ContractId(Hash([1; 32])),
            name: Some("vault".into()),
            include_instance: false,
            include_wasm: false,
            policy: Policy {
                threshold_ledgers: 100,
                extend_to_ledgers: 1_000,
            },
            keys: vec![TargetKey {
                val: symbol_val("Admin").unwrap(),
                durability: Durability::Persistent,
                label: Some("Admin".into()),
            }],
        };
        let s = signer();
        let mut rpc = MockRpc::new(NOW);
        let k = symbol_val("Admin").unwrap();
        rpc.insert(
            data_key(&t.contract, k.clone(), Durability::Persistent),
            data_entry(
                &t.contract,
                k,
                ContractDataDurability::Persistent,
                ScVal::Void,
            ),
            admin_live_until,
        );
        let pk = s.public_key();
        rpc.insert(
            LedgerKey::Account(LedgerKeyAccount {
                account_id: AccountId(PublicKey::PublicKeyTypeEd25519(Uint256(pk))),
            }),
            account_entry(pk, 1, STROOPS_PER_XLM),
            0,
        );
        (rpc, vec![t], s)
    }

    fn opts<'a>(signer: Option<&'a Signer>, cap: Option<f64>) -> CycleOptions<'a> {
        CycleOptions {
            network_name: "testnet",
            passphrase: "P",
            warn_within_ledgers: None,
            signer,
            max_fee_xlm: cap,
            polling: Polling {
                interval: Duration::ZERO,
                attempts: 1,
            },
        }
    }

    #[test]
    fn watch_only_alerts_on_due_entries() {
        let (rpc, targets, _) = setup(NOW + 50);
        let rec = Recorder::default();
        let out = run_cycle(&rpc, &targets, &opts(None, None), Some(&rec));
        assert_eq!(out.needing_action, 1);
        assert_eq!(out.extended, 0);
        assert_eq!(rec.alerts.borrow()[0].kind, AlertKind::Attention);
        assert!(rpc.sent.borrow().is_empty());
    }

    #[test]
    fn with_a_signer_due_entries_are_extended() {
        let (rpc, targets, s) = setup(NOW + 50);
        let rec = Recorder::default();
        let out = run_cycle(&rpc, &targets, &opts(Some(&s), Some(1.0)), Some(&rec));
        assert_eq!(out.extended, 1);
        assert_eq!(out.spent_stroops, 50_100);
        assert_eq!(rpc.sent.borrow().len(), 1);
        assert!(out.error.is_none());
        assert!(
            out.line().contains("extended 1 for 0.0050100 XLM"),
            "{}",
            out.line()
        );
    }

    #[test]
    fn over_budget_sends_nothing_and_alerts() {
        let (rpc, targets, s) = setup(NOW + 50);
        let rec = Recorder::default();
        let out = run_cycle(&rpc, &targets, &opts(Some(&s), Some(0.001)), Some(&rec));
        assert!(rpc.sent.borrow().is_empty());
        let kinds: Vec<_> = rec.alerts.borrow().iter().map(|a| a.kind).collect();
        assert_eq!(kinds, vec![AlertKind::OverBudget, AlertKind::Attention]);
        assert!(out.error.unwrap().contains("over the cap"));
    }

    #[test]
    fn failed_transaction_alerts_as_run_failed() {
        let (mut rpc, targets, s) = setup(NOW + 50);
        rpc.tx_status = Some(TxStatus::Failed);
        let rec = Recorder::default();
        let out = run_cycle(&rpc, &targets, &opts(Some(&s), None), Some(&rec));
        assert_eq!(rec.alerts.borrow()[0].kind, AlertKind::RunFailed);
        assert!(out.error.is_some());
    }

    #[test]
    fn healthy_cycle_is_quiet() {
        let (rpc, targets, s) = setup(NOW + 5_000);
        let rec = Recorder::default();
        let out = run_cycle(&rpc, &targets, &opts(Some(&s), None), Some(&rec));
        assert!(rec.alerts.borrow().is_empty());
        assert!(rpc.simulated.borrow().is_empty());
        assert_eq!(out.line(), "ledger 10000: 1 entries, 0 need attention");
    }

    #[test]
    fn undeliverable_alerts_are_recorded_not_fatal() {
        let (rpc, targets, _) = setup(NOW + 50);
        let rec = Recorder {
            fail: true,
            ..Default::default()
        };
        let out = run_cycle(&rpc, &targets, &opts(None, None), Some(&rec));
        assert_eq!(out.alert_errors.len(), 1);
        assert!(out.line().contains("alert not delivered"));
    }

    #[test]
    fn intervals_parse() {
        assert_eq!(parse_interval("90").unwrap(), Duration::from_secs(90));
        assert_eq!(parse_interval("15m").unwrap(), Duration::from_secs(900));
        assert_eq!(parse_interval("1h").unwrap(), Duration::from_secs(3_600));
        assert_eq!(parse_interval("1d").unwrap(), Duration::from_secs(86_400));
        assert!(parse_interval("30s").is_err());
        assert!(parse_interval("1w").is_err());
        assert!(parse_interval("soon").is_err());
    }
}
