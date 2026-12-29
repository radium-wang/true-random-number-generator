//! Per-batch provenance and a local, append-only record of previously seen
//! block fingerprints. Raw sensor samples and bit streams are never stored.
use crate::{Result, health::Health, local::Channel};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub source: String,
    pub delivered_bytes: usize,
    pub usable_bytes: usize,
    pub used_bits: u64,
    pub blocks: usize,
    pub channels: Vec<Channel>,
    pub sensors: Vec<crate::physical::SensorHealth>,
    pub incoming: Option<Health>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_conditioned: Option<Health>,
    pub conditioned: Health,
    pub input_commitment: String,
    pub first_response_s: u64,
    pub last_response_s: u64,
}
pub(crate) fn state_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("TRNG_STATE_DIR").filter(|s| !s.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    #[cfg(target_os = "macos")]
    let base =
        std::env::var_os("HOME").map(|p| PathBuf::from(p).join("Library/Application Support"));
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/state")));
    base.map(|p| p.join("TrueRandomNumberGenerator"))
        .ok_or_else(|| "Cannot locate the local replay ledger.".into())
}
pub(crate) fn ledger(dir: &Path, inputs: &[(&[u8], usize)]) -> Result<()> {
    if inputs.is_empty()
        || inputs.iter().any(|(data, width)| {
            *width == 0 || data.is_empty() || !data.len().is_multiple_of(*width)
        })
    {
        return Err("Invalid block size for the replay ledger.".into());
    }
    // Commit before release. The ledger contains only 256-bit fingerprints.
    fs::create_dir_all(dir).map_err(|_| "Cannot create the replay ledger directory.")?;
    let path = dir.join("seen-v1.sha256");
    if path.is_symlink() {
        return Err("The replay ledger must not be a symbolic link.".into());
    }
    let mut open = OpenOptions::new();
    open.create(true).read(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600);
    }
    let mut f = open
        .open(&path)
        .map_err(|_| "Cannot open the replay ledger.")?;
    f.lock()
        .map_err(|_| "Cannot exclusively lock the replay ledger.")?;
    let len = f
        .metadata()
        .map_err(|_| "Cannot read the ledger size.")?
        .len();
    if len > 64 * 1024 * 1024 || len % 32 != 0 {
        return Err("The replay ledger is corrupt or too large. Check local storage.".into());
    }
    let mut old = Vec::with_capacity(len as usize);
    f.read_to_end(&mut old)
        .map_err(|_| "Cannot read the replay ledger.")?;
    let mut seen = std::collections::HashSet::<[u8; 32]>::with_capacity(
        old.len() / 32 + inputs.iter().map(|(d, n)| d.len() / n).sum::<usize>(),
    );
    for line in old.as_chunks::<32>().0 {
        let mut item = [0; 32];
        item.copy_from_slice(line);
        if !seen.insert(item) {
            return Err("Duplicate entries in the replay ledger. Check local storage.".into());
        }
    }
    let mut records = Vec::new();
    for block in inputs
        .iter()
        .flat_map(|(data, width)| data.chunks_exact(*width))
    {
        let fingerprint: [u8; 32] = Sha256::digest(block).into();
        if !seen.insert(fingerprint) {
            return Err("This input has already been seen. Sampling stopped.".into());
        }
        records.extend_from_slice(&fingerprint);
    }
    if len as usize + records.len() > 64 * 1024 * 1024 {
        return Err("The local replay ledger is full.".into());
    }
    f.write_all(&records)
        .and_then(|_| f.sync_data())
        .map_err(|_| "Cannot persist the replay ledger. Sampling stopped.")?;
    Ok(())
}
