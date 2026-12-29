//! A source is selected explicitly. No branch substitutes a different source
//! when the selected hardware, transport, or a health check fails.
use crate::{
    Result,
    config::{Config, Source},
    direct::{self, Direct},
    health::Monitor,
    local::{self, Local},
    physical::{self, Physical},
    record::Receipt,
    stream::Fill,
};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

pub const HYBRID_NAME: &str = "macos:avfoundation:builtin:v1+https://lfdr.de/qrng_api/qrng";

struct Pair {
    local: Physical,
    remote: Direct,
    output: Monitor,
}
impl Pair {
    fn chunk(&mut self, want: usize) -> Result<Zeroizing<Vec<u8>>> {
        let n = want
            .clamp(physical::MIN, physical::MAX_VISUAL)
            .next_multiple_of(physical::MIN);
        // The request depends only on the amount needed. Keep no open devices
        // during network I/O. The two input streams are checked separately.
        let external = self.remote.chunk(n)?;
        let mut local = self.local.chunk(n)?;
        if external.len() != n || local.len() != n {
            return Err("The input streams differ in length. Sampling stopped.".into());
        }
        for (x, y) in local.iter_mut().zip(external.iter()) {
            *x ^= *y;
        }
        self.output.inspect(&local)?;
        Ok(local)
    }
    fn receipt(self, bits: u64) -> Receipt {
        let a = self.local.receipt(bits);
        let b = self.remote.receipt(bits);
        let mut h = Sha256::new();
        h.update(b"TRNG/paired/v1");
        h.update(a.input_commitment.as_bytes());
        h.update(b.input_commitment.as_bytes());
        Receipt {
            source: HYBRID_NAME.into(),
            delivered_bytes: a.delivered_bytes + b.delivered_bytes,
            usable_bytes: a.usable_bytes,
            used_bits: bits,
            blocks: a.blocks,
            channels: a.channels,
            sensors: a.sensors,
            incoming: b.incoming,
            local_conditioned: Some(a.conditioned),
            conditioned: self.output.stats,
            input_commitment: hex::encode(h.finalize()),
            first_response_s: a.first_response_s.min(b.first_response_s),
            last_response_s: a.last_response_s.max(b.last_response_s),
        }
    }
}

enum Device {
    Physical(Box<Physical>),
    Direct(Box<Direct>),
    Paired(Box<Pair>),
}

pub(crate) struct Feed {
    device: Device,
    requested: usize,
}
impl Feed {
    pub(crate) fn new(config: &Config, want: usize) -> Result<Self> {
        let timing = local::collect(config);
        let device = match config.source {
            Source::Quantum | Source::Rdseed => {
                Device::Direct(Box::new(Direct::new(config.source, timing)?))
            }
            Source::Hybrid => Device::Paired(Box::new(Pair {
                local: Physical::new(Source::Local, timing, want)?,
                // Take direct one-for-one bytes. Only the local side uses timing.
                remote: Direct::new(
                    Source::Quantum,
                    Local {
                        summary: vec![],
                        mask: None,
                    },
                )?,
                output: Monitor::default(),
            })),
            source => Device::Physical(Box::new(Physical::new(source, timing, want)?)),
        };
        Ok(Self {
            device,
            requested: want.clamp(physical::MIN, direct::MAX_CHUNK),
        })
    }
    fn chunk(&mut self, want: usize) -> Result<Zeroizing<Vec<u8>>> {
        match &mut self.device {
            Device::Physical(d) => d.chunk(want),
            Device::Direct(d) => d.chunk(want),
            Device::Paired(d) => d.chunk(want),
        }
    }
    pub(crate) fn receipt(self, bits: u64) -> Receipt {
        match self.device {
            Device::Physical(d) => d.receipt(bits),
            Device::Direct(d) => d.receipt(bits),
            Device::Paired(d) => d.receipt(bits),
        }
    }
}
impl Fill for Feed {
    fn more(&mut self) -> Result<Zeroizing<Vec<u8>>> {
        let out = self.chunk(self.requested)?;
        self.requested = (self.requested * 2).min(direct::MAX_CHUNK);
        Ok(out)
    }
}

pub fn bytes(size: usize, source: Source, timing: bool) -> Result<(Zeroizing<Vec<u8>>, Receipt)> {
    if !(1..=physical::MAX_CAPTURE).contains(&size) {
        return Err("Request between 1 and 16,777,216 bytes per batch.".into());
    }
    let config = Config {
        source,
        timing,
        ..Default::default()
    };
    let mut feed = Feed::new(&config, size)?;
    let mut data = Zeroizing::new(Vec::with_capacity(size));
    while data.len() < size {
        let left = size - data.len();
        let block = feed.chunk(left)?;
        data.extend_from_slice(&block[..left.min(block.len())]);
    }
    Ok((data, feed.receipt(size as u64 * 8)))
}
