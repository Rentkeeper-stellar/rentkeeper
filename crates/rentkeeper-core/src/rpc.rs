//! A small Stellar RPC client. Only the methods Rentkeeper needs are here.
//!
//! The [`Rpc`] trait keeps the rest of the crate testable without a network:
//! tests use [`crate::mock::MockRpc`], and the CLI uses [`HttpRpc`].

use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use stellar_xdr::{LedgerEntryData, LedgerKey, Limits, ReadXdr, SorobanTransactionData};

use crate::keys::{key_from_base64, key_to_base64};
use crate::Error;

/// Stellar RPC accepts at most this many keys in one getLedgerEntries call.
pub const MAX_KEYS_PER_REQUEST: usize = 200;

/// One entry as returned by getLedgerEntries.
#[derive(Debug, Clone, PartialEq)]
pub struct FetchedEntry {
    pub key: LedgerKey,
    pub data: LedgerEntryData,
    pub last_modified_ledger: u32,
    /// The last ledger this entry is live in. RPC leaves it out for
    /// entries that have no TTL, such as accounts.
    pub live_until_ledger: Option<u32>,
}

/// The result of a getLedgerEntries call.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LedgerEntries {
    pub latest_ledger: u32,
    /// Only the keys that exist; missing keys are simply absent.
    pub entries: Vec<FetchedEntry>,
}

/// What simulateTransaction tells us about a transaction.
#[derive(Debug, Clone, PartialEq)]
pub struct Simulation {
    /// Resources and footprint to attach before signing.
    pub transaction_data: SorobanTransactionData,
    /// Resource fee in stroops, on top of the inclusion fee.
    pub min_resource_fee: i64,
    pub latest_ledger: u32,
}

/// Status of a submitted transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxStatus {
    Success,
    Failed,
    NotFound,
}

/// What sendTransaction returned.
#[derive(Debug, Clone, PartialEq)]
pub struct Submission {
    pub hash: String,
    /// PENDING, DUPLICATE, TRY_AGAIN_LATER or ERROR.
    pub status: String,
    pub error_result_xdr: Option<String>,
}

/// The RPC calls Rentkeeper makes.
pub trait Rpc {
    /// Fetch entries for any number of keys. Implementations split the
    /// request into chunks the server accepts.
    fn get_ledger_entries(&self, keys: &[LedgerKey]) -> Result<LedgerEntries, Error>;

    /// Simulate a base64 transaction envelope.
    fn simulate_transaction(&self, envelope_xdr: &str) -> Result<Simulation, Error>;

    /// Submit a signed base64 transaction envelope.
    fn send_transaction(&self, envelope_xdr: &str) -> Result<Submission, Error>;

    /// Look up a submitted transaction by hash.
    fn get_transaction(&self, hash: &str) -> Result<TxStatus, Error>;
}

/// Stellar RPC over HTTP, using JSON-RPC 2.0.
pub struct HttpRpc {
    url: String,
    agent: ureq::Agent,
}

impl HttpRpc {
    pub fn new(url: impl Into<String>) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .build();
        HttpRpc {
            url: url.into(),
            agent: ureq::Agent::new_with_config(config),
        }
    }

    fn call<T: DeserializeOwned>(&self, method: &str, params: Value) -> Result<T, Error> {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let mut response =
            self.agent.post(&self.url).send_json(&body).map_err(|e| {
                Error::Rpc(format!("{method}: request to {} failed: {e}", self.url))
            })?;
        let status = response.status();
        let value: Value = response.body_mut().read_json().map_err(|e| {
            Error::Rpc(format!(
                "{method}: HTTP {status}, response was not JSON: {e}"
            ))
        })?;
        unwrap_jsonrpc(method, value)
    }
}

impl Rpc for HttpRpc {
    fn get_ledger_entries(&self, keys: &[LedgerKey]) -> Result<LedgerEntries, Error> {
        let mut out = LedgerEntries::default();
        for chunk in keys.chunks(MAX_KEYS_PER_REQUEST) {
            let encoded: Vec<String> = chunk.iter().map(key_to_base64).collect();
            let raw: RawLedgerEntries =
                self.call("getLedgerEntries", json!({ "keys": encoded }))?;
            let part = raw.decode()?;
            out.latest_ledger = out.latest_ledger.max(part.latest_ledger);
            out.entries.extend(part.entries);
        }
        Ok(out)
    }

    fn simulate_transaction(&self, envelope_xdr: &str) -> Result<Simulation, Error> {
        let raw: RawSimulation = self.call(
            "simulateTransaction",
            json!({ "transaction": envelope_xdr }),
        )?;
        raw.decode()
    }

    fn send_transaction(&self, envelope_xdr: &str) -> Result<Submission, Error> {
        let raw: RawSubmission =
            self.call("sendTransaction", json!({ "transaction": envelope_xdr }))?;
        Ok(Submission {
            hash: raw.hash,
            status: raw.status,
            error_result_xdr: raw.error_result_xdr,
        })
    }

    fn get_transaction(&self, hash: &str) -> Result<TxStatus, Error> {
        let raw: RawTxStatus = self.call("getTransaction", json!({ "hash": hash }))?;
        parse_tx_status(&raw.status)
    }
}

pub(crate) fn parse_tx_status(status: &str) -> Result<TxStatus, Error> {
    match status {
        "SUCCESS" => Ok(TxStatus::Success),
        "FAILED" => Ok(TxStatus::Failed),
        "NOT_FOUND" => Ok(TxStatus::NotFound),
        other => Err(Error::Rpc(format!(
            "getTransaction: unknown status `{other}`"
        ))),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawSimulation {
    transaction_data: Option<String>,
    min_resource_fee: Option<String>,
    error: Option<String>,
    latest_ledger: u32,
}

impl RawSimulation {
    pub(crate) fn decode(self) -> Result<Simulation, Error> {
        if let Some(err) = self.error {
            return Err(Error::Rpc(format!("simulation failed: {err}")));
        }
        let data = self
            .transaction_data
            .ok_or_else(|| Error::Rpc("simulation returned no transactionData".into()))?;
        let transaction_data = SorobanTransactionData::from_xdr_base64(&data, Limits::none())
            .map_err(|e| Error::Rpc(format!("simulation returned bad transactionData: {e}")))?;
        let min_resource_fee = self
            .min_resource_fee
            .ok_or_else(|| Error::Rpc("simulation returned no minResourceFee".into()))?
            .parse::<i64>()
            .map_err(|e| Error::Rpc(format!("simulation returned bad minResourceFee: {e}")))?;
        Ok(Simulation {
            transaction_data,
            min_resource_fee,
            latest_ledger: self.latest_ledger,
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSubmission {
    hash: String,
    status: String,
    error_result_xdr: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawTxStatus {
    status: String,
}

/// Pull `result` out of a JSON-RPC response, or turn `error` into an [`Error`].
pub(crate) fn unwrap_jsonrpc<T: DeserializeOwned>(method: &str, value: Value) -> Result<T, Error> {
    if let Some(err) = value.get("error") {
        let code = err.get("code").and_then(Value::as_i64).unwrap_or_default();
        let message = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("no message");
        return Err(Error::Rpc(format!(
            "{method}: server error {code}: {message}"
        )));
    }
    let result = value
        .get("result")
        .cloned()
        .ok_or_else(|| Error::Rpc(format!("{method}: response has no result")))?;
    serde_json::from_value(result)
        .map_err(|e| Error::Rpc(format!("{method}: unexpected result shape: {e}")))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawLedgerEntries {
    #[serde(default)]
    entries: Option<Vec<RawEntry>>,
    latest_ledger: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawEntry {
    key: String,
    xdr: String,
    last_modified_ledger_seq: u32,
    live_until_ledger_seq: Option<u32>,
}

impl RawLedgerEntries {
    pub(crate) fn decode(self) -> Result<LedgerEntries, Error> {
        let entries = self
            .entries
            .unwrap_or_default()
            .into_iter()
            .map(|e| {
                Ok(FetchedEntry {
                    key: key_from_base64(&e.key)?,
                    data: LedgerEntryData::from_xdr_base64(&e.xdr, Limits::none()).map_err(
                        |err| Error::Rpc(format!("RPC returned undecodable entry data: {err}")),
                    )?,
                    last_modified_ledger: e.last_modified_ledger_seq,
                    live_until_ledger: e.live_until_ledger_seq,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(LedgerEntries {
            latest_ledger: self.latest_ledger,
            entries,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::instance_key;
    use crate::mock::instance_entry;
    use stellar_xdr::{ContractId, Hash, WriteXdr};

    #[test]
    fn decodes_a_get_ledger_entries_result() {
        let contract = ContractId(Hash([3; 32]));
        let key = instance_key(&contract);
        let data = instance_entry(&contract, Some(Hash([4; 32])));
        let response = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": {
                "entries": [{
                    "key": key_to_base64(&key),
                    "xdr": data.to_xdr_base64(Limits::none()).unwrap(),
                    "lastModifiedLedgerSeq": 900,
                    "liveUntilLedgerSeq": 2_000
                }],
                "latestLedger": 1_000
            }
        });
        let raw: RawLedgerEntries = unwrap_jsonrpc("getLedgerEntries", response).unwrap();
        let got = raw.decode().unwrap();
        assert_eq!(got.latest_ledger, 1_000);
        assert_eq!(got.entries.len(), 1);
        assert_eq!(got.entries[0].key, key);
        assert_eq!(got.entries[0].live_until_ledger, Some(2_000));
    }

    #[test]
    fn missing_entries_field_means_no_entries() {
        let response = json!({ "result": { "latestLedger": 5 } });
        let raw: RawLedgerEntries = unwrap_jsonrpc("getLedgerEntries", response).unwrap();
        assert!(raw.decode().unwrap().entries.is_empty());
    }

    #[test]
    fn jsonrpc_errors_surface_code_and_message() {
        let response = json!({ "error": { "code": -32602, "message": "invalid key" } });
        let err = unwrap_jsonrpc::<Value>("getLedgerEntries", response).unwrap_err();
        assert_eq!(
            err.to_string(),
            "RPC error: getLedgerEntries: server error -32602: invalid key"
        );
    }

    #[test]
    fn simulation_decodes_data_and_fee() {
        use stellar_xdr::WriteXdr;
        let data = SorobanTransactionData::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let response = json!({ "result": {
            "transactionData": data, "minResourceFee": "51234", "latestLedger": 9
        }});
        let raw: RawSimulation = unwrap_jsonrpc("simulateTransaction", response).unwrap();
        let sim = raw.decode().unwrap();
        assert_eq!(sim.min_resource_fee, 51_234);
        assert_eq!(sim.transaction_data, SorobanTransactionData::default());
    }

    #[test]
    fn simulation_error_is_surfaced() {
        let response = json!({ "result": { "error": "HostError: budget", "latestLedger": 9 }});
        let raw: RawSimulation = unwrap_jsonrpc("simulateTransaction", response).unwrap();
        assert!(raw.decode().unwrap_err().to_string().contains("budget"));
    }

    #[test]
    fn tx_statuses_parse() {
        assert_eq!(parse_tx_status("SUCCESS").unwrap(), TxStatus::Success);
        assert_eq!(parse_tx_status("NOT_FOUND").unwrap(), TxStatus::NotFound);
        assert!(parse_tx_status("MAYBE").is_err());
    }

    #[test]
    fn bad_xdr_is_reported() {
        let response = json!({ "result": { "latestLedger": 1, "entries": [{
            "key": "AAAA", "xdr": "AAAA", "lastModifiedLedgerSeq": 1
        }]}});
        let raw: RawLedgerEntries = unwrap_jsonrpc("getLedgerEntries", response).unwrap();
        assert!(raw.decode().is_err());
    }

    /// Serve one canned HTTP response on a local port and return its URL.
    fn serve_once(body: String) -> (String, std::thread::JoinHandle<String>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            // Read until the headers and the whole body have arrived.
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = stream.read(&mut buf).unwrap();
                raw.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&raw).to_string();
                if let Some(split) = text.find("\r\n\r\n") {
                    let length = text[..split]
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if raw.len() >= split + 4 + length {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            let request = String::from_utf8_lossy(&raw).to_string();
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(reply.as_bytes()).unwrap();
            request
        });
        (url, handle)
    }

    #[test]
    fn http_client_sends_jsonrpc_and_decodes_reply() {
        let contract = ContractId(Hash([5; 32]));
        let key = instance_key(&contract);
        let data = instance_entry(&contract, None);
        let body = json!({ "jsonrpc": "2.0", "id": 1, "result": {
            "latestLedger": 77,
            "entries": [{
                "key": key_to_base64(&key),
                "xdr": data.to_xdr_base64(Limits::none()).unwrap(),
                "lastModifiedLedgerSeq": 70,
                "liveUntilLedgerSeq": 90
            }]
        }})
        .to_string();
        let (url, server) = serve_once(body);
        let got = HttpRpc::new(url)
            .get_ledger_entries(std::slice::from_ref(&key))
            .unwrap();
        let request = server.join().unwrap();
        let body_start = request.find("\r\n\r\n").expect("request has a body") + 4;
        let sent: Value = serde_json::from_str(&request[body_start..]).unwrap();
        assert_eq!(sent["jsonrpc"], "2.0");
        assert_eq!(sent["method"], "getLedgerEntries");
        assert_eq!(sent["params"]["keys"][0], key_to_base64(&key));
        assert_eq!(got.latest_ledger, 77);
        assert_eq!(got.entries[0].live_until_ledger, Some(90));
    }
}
