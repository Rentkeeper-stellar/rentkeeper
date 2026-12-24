mod render;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use rentkeeper_core::config::{Config, Policy, Target, TargetKey};
use rentkeeper_core::inspect::{inspect, Report};
use rentkeeper_core::keys::{self, Durability};
use rentkeeper_core::network::{self, Network};
use rentkeeper_core::rpc::HttpRpc;
use rentkeeper_core::ttl::days_to_ledgers;

/// Keep Soroban contract storage alive.
///
/// Rentkeeper reads the TTL of a contract's instance, Wasm code and storage
/// entries, and tells you which ones are close to being archived.
#[derive(Parser, Debug)]
#[command(name = "rentkeeper", version, about, long_about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Show the TTL of every watched entry.
    Status(StatusArgs),
    /// Like status, but exit with code 2 when anything is due, archived or
    /// missing. Handy in cron jobs and CI.
    Check(StatusArgs),
}

#[derive(Args, Debug)]
struct StatusArgs {
    #[command(flatten)]
    source: Source,
    #[command(flatten)]
    net: NetArgs,
    /// Print JSON instead of a table.
    #[arg(long)]
    json: bool,
}

/// What to watch: a config file, or one contract given on the command line.
#[derive(Args, Debug)]
struct Source {
    /// Path to rentkeeper.toml.
    #[arg(long, short, conflicts_with = "contract")]
    config: Option<PathBuf>,
    /// Contract address (C...) to inspect without a config file.
    #[arg(long)]
    contract: Option<String>,
    /// A storage key given as a symbol, such as Admin. Repeatable.
    #[arg(long = "key", requires = "contract")]
    keys: Vec<String>,
    /// A storage key given as base64 XDR of an ScVal. Repeatable.
    #[arg(long = "key-xdr", requires = "contract")]
    key_xdrs: Vec<String>,
    /// Durability of the keys given with --key and --key-xdr.
    #[arg(long, default_value = "persistent", value_parser = parse_durability, requires = "contract")]
    durability: Durability,
    /// Skip the contract instance entry.
    #[arg(long, requires = "contract")]
    no_instance: bool,
    /// Skip the contract's Wasm code entry.
    #[arg(long, requires = "contract")]
    no_wasm: bool,
    /// Flag entries with this many days or fewer left. Default: 7.
    #[arg(long, requires = "contract")]
    threshold_days: Option<u32>,
}

#[derive(Args, Debug)]
struct NetArgs {
    /// Network preset: testnet, futurenet, mainnet or local.
    #[arg(long, env = "RENTKEEPER_NETWORK")]
    network: Option<String>,
    /// Stellar RPC URL. Overrides the preset's URL.
    #[arg(long, env = "RENTKEEPER_RPC_URL")]
    rpc_url: Option<String>,
    /// Network passphrase, for custom networks.
    #[arg(long, env = "RENTKEEPER_NETWORK_PASSPHRASE")]
    passphrase: Option<String>,
}

fn parse_durability(s: &str) -> Result<Durability, String> {
    s.parse().map_err(|e: rentkeeper_core::Error| e.to_string())
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::from(1)
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    match cli.command {
        Command::Status(args) => {
            let (report, network) = load_report(&args)?;
            print_report(&report, &network, args.json)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Check(args) => {
            let (report, network) = load_report(&args)?;
            print_report(&report, &network, args.json)?;
            Ok(if report.all_healthy() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            })
        }
    }
}

fn load_report(args: &StatusArgs) -> Result<(Report, Network)> {
    let (targets, config) = targets_from(&args.source)?;
    let network = resolve_network(&args.net, config.as_ref())?;
    let rpc = HttpRpc::new(&network.rpc_url);
    let report = inspect(&rpc, &targets).context("could not read entries from RPC")?;
    Ok((report, network))
}

fn print_report(report: &Report, network: &Network, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(report)?);
    } else {
        print!("{}", render::table(report, &network.name));
    }
    Ok(())
}

fn targets_from(source: &Source) -> Result<(Vec<Target>, Option<Config>)> {
    if let Some(path) = &source.config {
        let config = Config::load(path)?;
        let targets = config.targets()?;
        return Ok((targets, Some(config)));
    }
    let Some(contract) = &source.contract else {
        bail!("give --config <file> or --contract <C...>");
    };
    let contract = keys::parse_contract_id(contract)?;
    let mut target_keys = Vec::new();
    for symbol in &source.keys {
        target_keys.push(TargetKey {
            val: keys::symbol_val(symbol)?,
            durability: source.durability,
            label: Some(symbol.clone()),
        });
    }
    for xdr in &source.key_xdrs {
        target_keys.push(TargetKey {
            val: keys::xdr_val(xdr)?,
            durability: source.durability,
            label: None,
        });
    }
    let mut policy = Policy::default();
    if let Some(days) = source.threshold_days {
        policy.threshold_ledgers = days_to_ledgers(days);
        policy
            .validate()
            .map_err(|e| anyhow::anyhow!("--threshold-days: {e}"))?;
    }
    let target = Target {
        contract,
        name: None,
        include_instance: !source.no_instance,
        include_wasm: !source.no_wasm,
        policy,
        keys: target_keys,
    };
    Ok((vec![target], None))
}

/// Flags win over the config file, and testnet is the default.
fn resolve_network(net: &NetArgs, config: Option<&Config>) -> Result<Network> {
    let name = net
        .network
        .clone()
        .or_else(|| config.and_then(|c| c.network.clone()));
    let rpc_url = net
        .rpc_url
        .clone()
        .or_else(|| config.and_then(|c| c.rpc_url.clone()));
    let passphrase = net
        .passphrase
        .clone()
        .or_else(|| config.and_then(|c| c.network_passphrase.clone()));
    let name = match (&name, &rpc_url, &passphrase) {
        (None, None, None) => Some("testnet".to_string()),
        _ => name,
    };
    Ok(network::resolve(
        name.as_deref(),
        rpc_url.as_deref(),
        passphrase.as_deref(),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("rentkeeper").chain(args.iter().copied()))
    }

    #[test]
    fn config_and_contract_conflict() {
        assert!(parse(&["status", "--config", "a.toml", "--contract", "C"]).is_err());
    }

    #[test]
    fn keys_need_a_contract() {
        assert!(parse(&["status", "--key", "Admin"]).is_err());
    }

    #[test]
    fn network_defaults_to_testnet() {
        let net = NetArgs {
            network: None,
            rpc_url: None,
            passphrase: None,
        };
        assert_eq!(resolve_network(&net, None).unwrap().name, "testnet");
    }

    #[test]
    fn flag_wins_over_config() {
        let config = Config::parse("network = \"futurenet\"").unwrap();
        let net = NetArgs {
            network: Some("local".into()),
            rpc_url: None,
            passphrase: None,
        };
        assert_eq!(resolve_network(&net, Some(&config)).unwrap().name, "local");
        let none = NetArgs {
            network: None,
            rpc_url: None,
            passphrase: None,
        };
        assert_eq!(
            resolve_network(&none, Some(&config)).unwrap().name,
            "futurenet"
        );
    }

    #[test]
    fn contract_flags_build_one_target() {
        let cli = parse(&[
            "status",
            "--contract",
            "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABSC4",
            "--key",
            "Admin",
            "--no-wasm",
            "--threshold-days",
            "3",
        ])
        .unwrap();
        let Command::Status(args) = cli.command else {
            panic!()
        };
        let (targets, _) = targets_from(&args.source).unwrap();
        assert_eq!(targets.len(), 1);
        assert!(!targets[0].include_wasm);
        assert_eq!(targets[0].keys[0].label.as_deref(), Some("Admin"));
        assert_eq!(targets[0].policy.threshold_ledgers, 51_840);
    }
}
