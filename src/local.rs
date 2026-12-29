use crate::config::Config;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    hint::black_box,
    io::{Read, Seek, SeekFrom},
    time::Instant,
};
use zeroize::{Zeroize, Zeroizing};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Channel {
    pub id: String,
    pub samples: usize,
    pub changes: usize,
    pub levels: usize,
    pub included: bool,
}
pub struct Local {
    pub summary: Vec<Channel>,
    pub mask: Option<Zeroizing<[u8; 32]>>,
}
fn field(hash: &mut Sha256, id: &str, bytes: &[u8]) {
    hash.update((id.len() as u32).to_be_bytes());
    hash.update(id.as_bytes());
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
}
fn timings() -> [Vec<u64>; 3] {
    const N: usize = 1024;
    let mut cpu = Vec::with_capacity(N);
    let mut mem = Vec::with_capacity(N);
    let mut io = Vec::with_capacity(N);
    let chain: Vec<usize> = (0..65536).map(|x| (x * 5 + 1) & 65535).collect();
    // Only read our own executable. This measures cached I/O, not SSD media.
    let mut file = std::env::current_exe()
        .ok()
        .and_then(|p| File::open(p).ok());
    let mut buf = [0_u8; 4096];
    let mut x = 7_u64;
    let mut k = 0;
    for _ in 0..N {
        let start = Instant::now();
        for _ in 0..600 {
            x = black_box((x ^ (x >> 11)).wrapping_mul(0x517CC1B727220A95));
        }
        cpu.push(start.elapsed().as_nanos() as u64);
        let start = Instant::now();
        for _ in 0..320 {
            k = black_box(chain[k]);
        }
        mem.push(start.elapsed().as_nanos() as u64);
        if let Some(f) = file.as_mut() {
            let start = Instant::now();
            if f.seek(SeekFrom::Start(0))
                .and_then(|_| f.read_exact(&mut buf))
                .is_ok()
            {
                io.push(start.elapsed().as_nanos() as u64);
            } else {
                file = None;
            }
        }
    }
    [cpu, mem, io]
}
pub fn collect(c: &Config) -> Local {
    let mut hash = Sha256::new();
    hash.update(b"TRNG/mac/local/v1");
    let mut summary = vec![];
    if c.timing {
        for (id, mut values) in ["cpu", "memory", "cached_read"].into_iter().zip(timings()) {
            let samples = values.len();
            let changes = values.windows(2).filter(|p| p[0] != p[1]).count();
            let mut unique = values.clone();
            unique.sort_unstable();
            unique.dedup();
            let levels = unique.len();
            unique.zeroize();
            let included = samples == 1024 && changes >= 16 && levels >= 2;
            if included {
                let mut sub = Sha256::new();
                for v in &values {
                    sub.update(v.to_be_bytes());
                }
                field(&mut hash, id, &sub.finalize());
            }
            values.zeroize();
            summary.push(Channel {
                id: id.into(),
                samples,
                changes,
                levels,
                included,
            });
        }
    }
    let mask = summary
        .iter()
        .any(|v| v.included)
        .then(|| Zeroizing::new(hash.finalize().into()));
    Local { summary, mask }
}
