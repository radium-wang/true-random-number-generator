use crate::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Diagnostics on the delivered bits, not an estimate of the chip's raw entropy.
#[derive(Default, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Health {
    pub bits: u64,
    pub ones: u64,
    pub longest_run: u32,
    pub worst_1024_deviation: u32,
    pub transitions: u64,
}
#[derive(Default)]
pub struct Monitor {
    pub stats: Health,
    last: Option<u8>,
    run: u32,
}
impl Monitor {
    pub fn inspect(&mut self, data: &[u8]) -> Result<()> {
        if data.len() < 2048 || !data.len().is_multiple_of(128) {
            return Err("Incomplete or insufficient input blocks. Sampling stopped.".into());
        }
        let mut seen = HashSet::with_capacity(data.len() / 32);
        for block in data.as_chunks::<32>().0 {
            if !seen.insert(block) {
                return Err("Duplicate block within the same input. Sampling stopped.".into());
            }
        }
        for window in data.as_chunks::<128>().0 {
            let mut ones = 0_u32;
            for &x in window {
                ones += x.count_ones();
                for bit in (0..8).rev() {
                    let b = (x >> bit) & 1;
                    if self.last == Some(b) {
                        self.run += 1;
                    } else {
                        if self.last.is_some() {
                            self.stats.transitions += 1;
                        }
                        self.last = Some(b);
                        self.run = 1;
                    }
                    if self.run >= 64 {
                        return Err("Run of 64 identical bits. Sampling stopped.".into());
                    }
                    self.stats.longest_run = self.stats.longest_run.max(self.run);
                }
            }
            let deviation = ones.abs_diff(512);
            if deviation > 120 {
                return Err("Severe local bit imbalance. Sampling stopped.".into());
            }
            self.stats.ones += u64::from(ones);
            self.stats.bits += 1024;
            self.stats.worst_1024_deviation = self.stats.worst_1024_deviation.max(deviation);
        }
        Ok(())
    }
}
