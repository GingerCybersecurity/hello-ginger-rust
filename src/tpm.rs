//! Quotes PCRs with the attestation key that `gingervm tpm provision-ak` left at a persistent
//! handle in the VM's TPM, through the kernel resource manager and Ginger's TPM client.

use ginger_tpm::client::Tpm;
use ginger_tpm::error::TpmError;
use ginger_tpm::pcr::{HashAlgorithm, PcrSelection, PcrValue};
use ginger_tpm::public::AkPublic;
use ginger_tpm::transport::{DeviceTransport, Transport, DEFAULT_DEVICE};
use sha2::{Digest, Sha256};
use std::fmt;

pub use ginger_tpm::client::MAX_NONCE_LEN;

/// Where provision-ak was told to keep the attestation key.
pub const AK_HANDLE: u32 = 0x8101_0100;

/// A signed quote over a set of SHA-256 PCRs, plus the PCR values it covers.
pub struct Quote {
    pub handle: u32,
    pub ak: AkPublic,
    pub pcrs: Vec<PcrValue>,
    pub quote: ginger_tpm::attest::Quote,
    /// Whether SHA-256 over the read PCR values matches the PCR digest the TPM signed.
    pub digest_matches: bool,
}

/// Quotes the given SHA-256 PCRs with `nonce` as the qualifying data. The key is never created
/// here: a TPM with nothing at the handle is an error.
pub fn quote(pcrs: &[u32], nonce: &[u8]) -> Result<Quote, TpmError> {
    let mut tpm = Tpm::new(DeviceTransport::open(DEFAULT_DEVICE)?);
    quote_with(&mut tpm, AK_HANDLE, pcrs, nonce)
}

pub fn quote_with<T: Transport>(
    tpm: &mut Tpm<T>,
    handle: u32,
    pcrs: &[u32],
    nonce: &[u8],
) -> Result<Quote, TpmError> {
    let selection = PcrSelection::new(HashAlgorithm::Sha256, pcrs)?;
    let ak = AkPublic::from_public_area(&tpm.read_public(handle)?)?;
    let quote = tpm.quote(handle, nonce, &selection)?;
    // A quote carries only a digest of the PCRs, so read the values themselves separately. If a
    // PCR is extended between the two commands, the digest check reports the mismatch.
    let values = tpm.pcr_read(&selection)?;
    let mut hasher = Sha256::new();
    for value in &values {
        hasher.update(value.digest());
    }
    let digest_matches = hasher.finalize().as_slice() == quote.info().pcr_digest();
    Ok(Quote {
        handle,
        ak,
        pcrs: values,
        quote,
        digest_matches,
    })
}

impl fmt::Display for Quote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let info = self.quote.info();
        writeln!(f, "TPM quote (sha256)")?;
        for value in &self.pcrs {
            writeln!(f, "  PCR {:>2}: {}", value.index(), hex(value.digest()))?;
        }
        let status = if self.digest_matches { "matches PCR values" } else { "DOES NOT MATCH PCR values" };
        writeln!(f, "  PCR digest:    {} ({status})", hex(info.pcr_digest()))?;
        writeln!(f, "  nonce:         {}", hex(info.extra_data()))?;
        writeln!(f, "  clock:         {} ms", info.clock())?;
        writeln!(f, "  reset count:   {}", info.reset_count())?;
        writeln!(f, "  restart count: {}", info.restart_count())?;
        writeln!(f, "  attest:        {}", hex(self.quote.attest()))?;
        writeln!(f, "  signature r:   {}", hex(self.quote.signature_r()))?;
        writeln!(f, "  signature s:   {}", hex(self.quote.signature_s()))?;
        writeln!(f, "  AK handle:     0x{:08x}", self.handle)?;
        writeln!(f, "  AK public x:   {}", hex(self.ak.x()))?;
        write!(f, "  AK public y:   {}", hex(self.ak.y()))
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn parse_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}
