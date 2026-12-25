mod render;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use rentkeeper_core::alerts::{Notifier, Webhook};
use rentkeeper_core::config::{Config, Policy, Target, TargetKey};
use rentkeeper_core::extend::{self, Polling};
use rentkeeper_core::inspect::{inspect, Report};
use rentkeeper_core::keys::{self, Durability};
use rentkeeper_core::network::{self, Network};
use rentkeeper_core::rpc::HttpRpc;
use rentkeeper_core::signer::{self, Signer};
use rentkeeper_core::ttl::days_to_ledgers;
use rentkeeper_core::watch;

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
    /// Extend every due entry. Plans and simulates only, unless --yes.
    ///
    /// Exit codes: 0 done (or nothing to do), 1 error, 3 over the fee cap.
    Extend(TxArgs),
    /// Restore archived persistent entries, then extend them. Plans and
    /// simulates only, unless --yes.
    ///
    /// Exit codes: 0 done (or nothing to do), 1 error, 3 over the fee cap.
    Restore(RestoreArgs),
    /// Check on an interval and alert by webhook. With --yes, also extend
    /// due entries within the fee cap. Use --once for cron.
    Watch(WatchArgs),
}

#[derive(Args, Debug)]
struct WatchArgs {
    #[command(flatten)]
    tx: TxArgs,
    /// Time between checks, such as 30m, 1h or 1d. At least 1 minute.
    #[arg(long, default_value = "1h")]
    interval: String,
    /// Run one cycle and exit. Exit code 1 if the cycle hit an error.
    #[arg(long)]
    once: bool,
    /// Webhook to post alerts to. Overrides alerts.webhook_url.
    #[arg(long, env = "RENTKEEPER_WEBHOOK_URL")]
    webhook_url: Option<String>,
}

#[derive(Args, Debug)]
struct RestoreArgs {
    #[command(flatten)]
    tx: TxArgs,
    /// Also try persistent entries the RPC returned nothing for. If an entry
    /// never existed, simulation fails and nothing is sent.
    #[arg(long)]
    include_missing: bool,
}

/// Options shared by every command that may send transactions.
#[derive(Args, Debug)]
struct TxArgs {
    #[command(flatten)]
    source: Source,
    #[command(flatten)]
    net: NetArgs,
    /// Sign and submit. Without this, nothing is sent.
    #[arg(long)]
    yes: bool,
    /// Environment variable that holds the fee account's S... secret.
    /// The secret is never read from a flag or the config file.
    #[arg(long, default_value = "RENTKEEPER_SECRET")]
    secret_env: String,
    /// Fee account address (G...), to see fees in a dry run without a secret.
    #[arg(long)]
    fee_account: Option<String>,
    /// The most this run may spend, in XLM. Overrides max_fee_per_run_xlm.
    #[arg(long)]
    max_fee_xlm: Option<f64>,
    /// Print JSON instead of text.
    #[arg(long)]
    json: bool,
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
        Command::Extend(args) => run_extend(args),
        Command::Restore(args) => run_restore(args),
        Command::Watch(args) => run_watch(args),
    }
}

/// Exit code when a plan costs more than the fee cap.
const EXIT_OVER_BUDGET: u8 = 3;

/// How far one plan got.
enum Outcome {
    /// Sent and confirmed; carries the fees spent in stroops.
    Done(i64),
    /// Printed and stopped: nothing to do, no fee account, or a dry run.
    Stopped,
    OverBudget,
}

/// Everything a run that may send transactions needs.
struct TxContext {
    targets: Vec<Target>,
    rpc: HttpRpc,
    network: Network,
    signer: Option<Signer>,
    fee_account: Option<[u8; 32]>,
    cap: Option<f64>,
    yes: bool,
    json: bool,
    secret_env: String,
}

impl TxContext {
    fn new(args: &TxArgs) -> Result<Self> {
        let (targets, config) = targets_from(&args.source)?;
        let network = resolve_network(&args.net, config.as_ref())?;
        let signer = match std::env::var(&args.secret_env) {
            Ok(secret) if !secret.trim().is_empty() => Some(Signer::from_secret(&secret)?),
            _ => None,
        };
        if args.yes && signer.is_none() {
            bail!(
                "--yes needs the fee account's secret in ${}; nothing was sent",
                args.secret_env
            );
        }
        let fee_account = match (&signer, &args.fee_account) {
            (Some(s), _) => Some(s.public_key()),
            (None, Some(addr)) => Some(signer::parse_public_key(addr)?),
            (None, None) => None,
        };
        let cap = args
            .max_fee_xlm
            .or_else(|| config.as_ref().and_then(|c| c.max_fee_per_run_xlm));
        Ok(TxContext {
            targets,
            rpc: HttpRpc::new(&network.rpc_url),
            network,
            signer,
            fee_account,
            cap,
            yes: args.yes,
            json: args.json,
            secret_env: args.secret_env.clone(),
        })
    }

    fn report(&self) -> Result<Report> {
        inspect(&self.rpc, &self.targets).context("could not read entries from RPC")
    }

    /// Simulate, check the cap, and send when --yes was given.
    fn execute(&self, plan: &mut extend::ExtendPlan, cap: Option<f64>) -> Result<Outcome> {
        if plan.is_empty() {
            print_plan(plan, cap, self.json, None)?;
            return Ok(Outcome::Stopped);
        }
        let Some(source) = self.fee_account else {
            let note = format!(
                "Fees not simulated: set ${} or pass --fee-account G... to see them.",
                self.secret_env
            );
            print_plan(plan, cap, self.json, Some(&note))?;
            return Ok(Outcome::Stopped);
        };
        extend::simulate(plan, &self.rpc, source).context("simulation failed")?;
        if let Err(err) = extend::check_budget(plan, cap) {
            print_plan(plan, cap, self.json, Some("Nothing was sent."))?;
            eprintln!("error: {err}");
            return Ok(Outcome::OverBudget);
        }
        let Some(signer) = self.signer.as_ref().filter(|_| self.yes) else {
            let note = "Dry run: nothing was sent. Run again with --yes to submit.";
            print_plan(plan, cap, self.json, Some(note))?;
            return Ok(Outcome::Stopped);
        };
        let result = extend::submit(
            plan,
            &self.rpc,
            signer,
            &self.network.passphrase,
            Polling::default(),
        );
        if let Err(err) = result {
            print_plan(plan, cap, self.json, None)?;
            return Err(err.into());
        }
        print_plan(plan, cap, self.json, Some("All transactions succeeded."))?;
        Ok(Outcome::Done(plan.total_fee_stroops().unwrap_or_default()))
    }
}

fn exit_for(outcome: &Outcome) -> ExitCode {
    match outcome {
        Outcome::OverBudget => ExitCode::from(EXIT_OVER_BUDGET),
        _ => ExitCode::SUCCESS,
    }
}

fn run_extend(args: TxArgs) -> Result<ExitCode> {
    let ctx = TxContext::new(&args)?;
    let mut plan = extend::plan(&ctx.report()?);
    let outcome = ctx.execute(&mut plan, ctx.cap)?;
    if matches!(outcome, Outcome::Done(_)) && !ctx.json {
        println!("\n{}", render::summary(&ctx.report()?));
    }
    Ok(exit_for(&outcome))
}

/// Restore archived entries, then extend them so they don't lapse again.
fn run_restore(args: RestoreArgs) -> Result<ExitCode> {
    let ctx = TxContext::new(&args.tx)?;
    let opts = extend::RestoreOptions {
        include_missing: args.include_missing,
    };
    let mut plan = extend::plan_restore(&ctx.report()?, opts);
    let outcome = ctx.execute(&mut plan, ctx.cap)?;
    let Outcome::Done(spent) = outcome else {
        return Ok(exit_for(&outcome));
    };

    // A restored entry comes back with the network's minimum TTL, so extend
    // it right away, within what is left of the cap.
    if !ctx.json {
        println!("\nExtending restored entries:\n");
    }
    let remaining = ctx
        .cap
        .map(|c| c - spent as f64 / extend::STROOPS_PER_XLM as f64);
    let mut follow_up = extend::plan(&ctx.report()?);
    let outcome = ctx.execute(&mut follow_up, remaining)?;
    if !ctx.json {
        println!("\n{}", render::summary(&ctx.report()?));
    }
    Ok(exit_for(&outcome))
}

fn run_watch(args: WatchArgs) -> Result<ExitCode> {
    let interval = watch::parse_interval(&args.interval)?;
    let (_, config) = targets_from(&args.tx.source)?;
    let ctx = TxContext::new(&args.tx)?;
    let alerts = config
        .as_ref()
        .and_then(|c| c.alerts.clone())
        .unwrap_or_default();
    let webhook = args
        .webhook_url
        .clone()
        .or(alerts.webhook_url)
        .map(Webhook::new);
    let opts = watch::CycleOptions {
        network_name: &ctx.network.name,
        passphrase: &ctx.network.passphrase,
        warn_within_ledgers: alerts.warn_within_ledgers,
        signer: ctx.signer.as_ref().filter(|_| ctx.yes),
        max_fee_xlm: ctx.cap,
        polling: Polling::default(),
    };
    if !ctx.json {
        eprintln!(
            "Watching {} contract(s) on {}{}{}",
            ctx.targets.len(),
            ctx.network,
            if opts.signer.is_some() {
                ", extending due entries"
            } else {
                ", alerts only"
            },
            if webhook.is_some() {
                ""
            } else {
                " (no webhook set, logging only)"
            }
        );
    }
    loop {
        let outcome = watch::run_cycle(
            &ctx.rpc,
            &ctx.targets,
            &opts,
            webhook.as_ref().map(|w| w as &dyn Notifier),
        );
        if ctx.json {
            println!("{}", serde_json::to_string(&outcome)?);
        } else {
            println!("{}", outcome.line());
        }
        if args.once {
            return Ok(if outcome.error.is_some() {
                ExitCode::from(1)
            } else {
                ExitCode::SUCCESS
            });
        }
        std::thread::sleep(interval);
    }
}

fn print_plan(
    plan: &extend::ExtendPlan,
    cap: Option<f64>,
    json: bool,
    note: Option<&str>,
) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(plan)?);
    } else {
        print!("{}", render::plan(plan, cap));
        if let Some(note) = note {
            println!("\n{note}");
        }
    }
    Ok(())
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
    fn watch_takes_interval_and_once() {
        let cli = parse(&[
            "watch",
            "--config",
            "r.toml",
            "--interval",
            "15m",
            "--once",
            "--yes",
        ])
        .unwrap();
        let Command::Watch(args) = cli.command else {
            panic!()
        };
        assert!(args.once && args.tx.yes);
        assert_eq!(args.interval, "15m");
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
