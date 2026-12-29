use crate::config::Source;
use crate::{
    Result,
    health::Monitor,
    local::Local,
    record::{Receipt, ledger, state_dir},
};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::{Zeroize, Zeroizing};

pub const ENDPOINT: &str = "https://lfdr.de/qrng_api/qrng";
const MIN_BLOCK: usize = 2048;
pub const MAX_CHUNK: usize = 524288;
const LIMIT: usize = 32 * 1024 * 1024;
const MAX_REQUESTS: usize = 96;

pub const CPU_NAME: &str = "cpu:x86_64:rdseed:v1";

pub fn cpu_supported() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::is_x86_feature_detected!("rdseed") && rdrand::RdSeed::new().is_ok()
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

fn processor(n: usize) -> Result<Zeroizing<Vec<u8>>> {
    #[cfg(target_arch = "x86_64")]
    {
        use rand_core::TryRng;
        if !cpu_supported() {
            return Err("This processor does not advertise RDSEED".into());
        }
        // Use only RdSeed. No seed is stored or used to initialize a software
        // generator. One successfully retrieved CPU word supplies eight bytes.
        let mut device = rdrand::RdSeed::new().map_err(|_| "RDSEED is unavailable")?;
        let mut data = Zeroizing::new(vec![0; n]);
        for word in data.as_chunks_mut::<8>().0 {
            let mut v = device
                .try_next_u64()
                .map_err(|_| "RDSEED exhausted its hardware retries")?;
            word.copy_from_slice(&v.to_le_bytes());
            v.zeroize();
        }
        Ok(data)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = n;
        Err("RDSEED requires compatible x86-64 hardware".into())
    }
}

enum Provider {
    Cpu,
    #[cfg(feature = "remote")]
    Service(ureq::Agent),
}
impl Provider {
    fn receive(&self, n: usize) -> Result<(Zeroizing<Vec<u8>>, u64)> {
        match self {
            Self::Cpu => {
                let raw = processor(n)?;
                let at = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_err(|_| "System clock error")?
                    .as_secs();
                Ok((raw, at))
            }
            #[cfg(feature = "remote")]
            Self::Service(agent) => crate::quantum::receive(agent, n),
        }
    }
}
fn mix(raw: &[u8], mask: &[u8; 32]) -> Zeroizing<Vec<u8>> {
    // Each output bit consumes a fresh input bit plus one disjoint
    // auxiliary bit. No PRNG and no recycling of a pad across blocks.
    let mut result = Zeroizing::new(Vec::with_capacity(raw.len() / 2));
    for pair in raw.as_chunks::<64>().0 {
        let mut h = Sha256::new();
        h.update(b"TRNG/mix/v1");
        h.update(mask);
        h.update(&pair[32..]);
        let mut pad = h.finalize();
        for i in 0..32 {
            result.push(pair[i] ^ pad[i]);
        }
        pad.as_mut_slice().zeroize();
    }
    result
}
pub struct Direct {
    provider: Provider,
    name: &'static str,
    dir: PathBuf,
    local: Local,
    delivered: usize,
    usable: usize,
    blocks: usize,
    first: u64,
    last: u64,
    commit: Sha256,
    incoming: Monitor,
    outgoing: Monitor,
}
impl Direct {
    pub fn new(source: Source, local: Local) -> Result<Self> {
        let (provider, name, dir) = match source {
            Source::Rdseed if cpu_supported() => {
                (Provider::Cpu, CPU_NAME, state_dir()?.join("rdseed"))
            }
            Source::Rdseed => {
                return Err(
                    "RDSEED is not available on this computer. No substitute was used.".into(),
                );
            }
            #[cfg(feature = "remote")]
            Source::Quantum => (
                Provider::Service(crate::quantum::agent()),
                ENDPOINT,
                state_dir()?,
            ),
            _ => return Err("The requested source is not enabled in this build".into()),
        };
        let mut commit = Sha256::new();
        commit.update(b"TRNG/received/v1");
        Ok(Self {
            provider,
            name,
            dir,
            local,
            delivered: 0,
            usable: 0,
            blocks: 0,
            first: 0,
            last: 0,
            commit,
            incoming: Monitor::default(),
            outgoing: Monitor::default(),
        })
    }
    pub fn receipt(self, bits: u64) -> Receipt {
        Receipt {
            source: self.name.into(),
            delivered_bytes: self.delivered,
            usable_bytes: self.usable,
            used_bits: bits,
            blocks: self.blocks,
            channels: self.local.summary,
            sensors: vec![],
            incoming: Some(self.incoming.stats),
            local_conditioned: None,
            conditioned: self.outgoing.stats,
            input_commitment: hex::encode(self.commit.finalize()),
            first_response_s: self.first,
            last_response_s: self.last,
        }
    }
    pub fn chunk(&mut self, want: usize) -> Result<Zeroizing<Vec<u8>>> {
        let k = if self.local.mask.is_some() { 2 } else { 1 };
        let usable = want.clamp(MIN_BLOCK, MAX_CHUNK).next_multiple_of(MIN_BLOCK);
        let n = k * usable;
        if self.blocks >= MAX_REQUESTS || self.delivered + n > LIMIT {
            return Err(
                "Input budget exhausted. Reduce the batch size or relax the constraints.".into(),
            );
        }
        let (raw, time) = self.provider.receive(n)?;
        self.incoming.inspect(&raw)?;
        ledger(&self.dir, &[(&raw, MIN_BLOCK)])?;
        self.commit.update((n as u64).to_be_bytes());
        self.commit.update(Sha256::digest(&raw));
        let out = if let Some(h) = &self.local.mask {
            mix(&raw, h)
        } else {
            raw
        };
        self.outgoing.inspect(&out)?;
        self.delivered += n;
        self.usable += usable;
        if self.blocks == 0 {
            self.first = time;
        }
        self.last = time;
        self.blocks += 1;
        Ok(out)
    }
}
