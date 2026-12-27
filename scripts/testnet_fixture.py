"""Make a throwaway testnet fixture for the live extend test.

Creates a fresh keypair, funds it with friendbot, and deploys a Stellar Asset
Contract for a new asset issued by that account. A new contract instance
starts with the network's minimum TTL, so Rentkeeper has something to extend.

Prints shell lines for GitHub Actions: RK_SECRET, RK_ACCOUNT and RK_CONTRACT.
Testnet only. The key is thrown away when the job ends.
"""

import secrets
import string
import sys
import time

import requests
from stellar_sdk import Asset, Keypair, Network, SorobanServer, TransactionBuilder
from stellar_sdk.soroban_rpc import GetTransactionStatus

RPC = "https://soroban-testnet.stellar.org"
FRIENDBOT = "https://friendbot.stellar.org"
PASSPHRASE = Network.TESTNET_NETWORK_PASSPHRASE


def main() -> None:
    kp = Keypair.random()
    r = requests.get(FRIENDBOT, params={"addr": kp.public_key}, timeout=60)
    r.raise_for_status()

    server = SorobanServer(RPC)
    account = server.load_account(kp.public_key)
    code = "RK" + "".join(secrets.choice(string.ascii_uppercase) for _ in range(6))
    asset = Asset(code, kp.public_key)
    tx = (
        TransactionBuilder(account, PASSPHRASE, base_fee=100)
        .append_create_stellar_asset_contract_from_asset_op(asset)
        .set_timeout(120)
        .build()
    )
    tx = server.prepare_transaction(tx)
    tx.sign(kp)
    sent = server.send_transaction(tx)
    for _ in range(30):
        got = server.get_transaction(sent.hash)
        if got.status == GetTransactionStatus.SUCCESS:
            break
        if got.status == GetTransactionStatus.FAILED:
            sys.exit(f"deploy failed: {sent.hash}")
        time.sleep(2)
    else:
        sys.exit(f"deploy not confirmed: {sent.hash}")

    contract = asset.contract_id(PASSPHRASE)
    print(f"RK_SECRET={kp.secret}")
    print(f"RK_ACCOUNT={kp.public_key}")
    print(f"RK_CONTRACT={contract}")


if __name__ == "__main__":
    main()
