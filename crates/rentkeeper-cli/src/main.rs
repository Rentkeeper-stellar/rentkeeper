use clap::Parser;

/// Keep Soroban contract storage alive.
#[derive(Parser, Debug)]
#[command(name = "rentkeeper", version, about)]
struct Cli {}

fn main() {
    let _cli = Cli::parse();
}
