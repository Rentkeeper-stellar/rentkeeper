//! The fee account: parse its keys and sign transactions with it.
//!
//! Rentkeeper only ever needs a fee-paying account. Extending a TTL needs no
//! authorization from the contract, so never give Rentkeeper an admin key.

use ed25519_dalek::{Signer as _, SigningKey};
use sha2::{Digest, Sha256};
use stellar_strkey::ed25519::{PrivateKey, PublicKey as StrPublicKey};
use stellar_xdr::{
    DecoratedSignature, Signature, SignatureHint, Transaction, TransactionEnvelope,
    TransactionV1Envelope,
};

use crate::Error;

/// A fee account that can sign.
pub struct Signer {
    key: SigningKey,
}

impl std::fmt::Debug for Signer {
    // Never print the secret.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Signer")
            .field("address", &self.address())
            .finish()
    }
}

impl Signer {
    /// Parse an `S...` secret seed.
    pub fn from_secret(secret: &str) -> Result<Self, Error> {
        let seed = PrivateKey::from_string(secret.trim())
            .map_err(|_| Error::Key("the secret is not a valid S... seed".into()))?;
        Ok(Signer {
            key: SigningKey::from_bytes(&seed.0),
        })
    }

    pub fn public_key(&self) -> [u8; 32] {
        self.key.verifying_key().to_bytes()
    }

    /// The `G...` address of the fee account.
    pub fn address(&self) -> String {
        StrPublicKey(self.public_key()).to_string().to_string()
    }

    /// Sign a transaction for a network and wrap it in an envelope.
    pub fn sign(&self, tx: Transaction, passphrase: &str) -> Result<TransactionEnvelope, Error> {
        let mut envelope = TransactionV1Envelope {
            tx,
            signatures: Default::default(),
        };
        let hash = envelope
            .hash(network_id(passphrase))
            .map_err(|e| Error::Key(format!("could not hash the transaction: {e}")))?;
        let signature = self.key.sign(&hash);
        let public = self.public_key();
        let decorated = DecoratedSignature {
            hint: SignatureHint([public[28], public[29], public[30], public[31]]),
            signature: Signature(
                signature
                    .to_bytes()
                    .to_vec()
                    .try_into()
                    .expect("ed25519 signatures are 64 bytes"),
            ),
        };
        envelope.signatures = vec![decorated]
            .try_into()
            .expect("one signature fits in an envelope");
        Ok(TransactionEnvelope::Tx(envelope))
    }
}

/// The network id is the SHA-256 of its passphrase.
pub fn network_id(passphrase: &str) -> [u8; 32] {
    Sha256::digest(passphrase.as_bytes()).into()
}

/// Parse a `G...` address into raw public key bytes.
pub fn parse_public_key(address: &str) -> Result<[u8; 32], Error> {
    StrPublicKey::from_string(address.trim())
        .map(|k| k.0)
        .map_err(|_| {
            Error::Key(format!(
                "`{}` is not a G... account address",
                address.trim()
            ))
        })
}

/// Hash of a signed or unsigned envelope, as hex.
pub fn envelope_hash_hex(
    envelope: &TransactionEnvelope,
    passphrase: &str,
) -> Result<String, Error> {
    let hash = envelope
        .hash(network_id(passphrase))
        .map_err(|e| Error::Key(format!("could not hash the transaction: {e}")))?;
    Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Verifier, VerifyingKey};
    use stellar_xdr::{Memo, MuxedAccount, Preconditions, SequenceNumber, TransactionExt, Uint256};

    // A throwaway key generated for these tests only. It holds nothing.
    fn test_signer() -> Signer {
        let seed = stellar_strkey::Unredacted(&PrivateKey([42; 32]))
            .to_string()
            .to_string();
        Signer::from_secret(&seed).unwrap()
    }

    fn tx(source: [u8; 32]) -> Transaction {
        Transaction {
            source_account: MuxedAccount::Ed25519(Uint256(source)),
            fee: 100,
            seq_num: SequenceNumber(1),
            cond: Preconditions::None,
            memo: Memo::None,
            operations: Default::default(),
            ext: TransactionExt::V0,
        }
    }

    #[test]
    fn network_id_matches_known_testnet_value() {
        let hex: String = network_id("Test SDF Network ; September 2015")
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(
            hex,
            "cee0302d59844d32bdca915c8203dd44b33fbb7edc19051ea37abedf28ecd472"
        );
    }

    #[test]
    fn address_round_trips() {
        let s = test_signer();
        assert!(s.address().starts_with('G'));
        assert_eq!(parse_public_key(&s.address()).unwrap(), s.public_key());
        assert!(parse_public_key("CNOPE").is_err());
    }

    #[test]
    fn bad_secret_is_rejected_without_echoing_it() {
        let err = Signer::from_secret("SNOTASECRET").unwrap_err().to_string();
        assert!(!err.contains("SNOTASECRET"));
    }

    #[test]
    fn debug_output_hides_the_secret() {
        let s = test_signer();
        let seed = stellar_strkey::Unredacted(&PrivateKey([42; 32]))
            .to_string()
            .to_string();
        assert!(!format!("{s:?}").contains(seed.as_str()));
    }

    #[test]
    fn signature_verifies_against_the_transaction_hash() {
        let s = test_signer();
        let pass = "Test SDF Network ; September 2015";
        let env = s.sign(tx(s.public_key()), pass).unwrap();
        let TransactionEnvelope::Tx(v1) = &env else {
            panic!()
        };
        assert_eq!(v1.signatures.len(), 1);
        let unsigned = TransactionV1Envelope {
            tx: v1.tx.clone(),
            signatures: Default::default(),
        };
        let hash = unsigned.hash(network_id(pass)).unwrap();
        let sig =
            ed25519_dalek::Signature::from_slice(v1.signatures[0].signature.0.as_slice()).unwrap();
        VerifyingKey::from_bytes(&s.public_key())
            .unwrap()
            .verify(&hash, &sig)
            .unwrap();
        assert_eq!(v1.signatures[0].hint.0, s.public_key()[28..32]);
    }
}
