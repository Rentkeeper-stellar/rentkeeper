//! Core library for Rentkeeper.
//!
//! Rentkeeper keeps Soroban contract storage alive. This crate holds the parts
//! that do not depend on a terminal: network presets, TTL arithmetic, ledger
//! keys, configuration, and the Stellar RPC client.

pub mod alerts;
pub mod config;
mod error;
pub mod extend;
pub mod inspect;
pub mod keys;
pub mod mock;
pub mod network;
pub mod rpc;
pub mod signer;
pub mod ttl;
pub mod watch;

pub use error::Error;
pub use stellar_xdr as xdr;
