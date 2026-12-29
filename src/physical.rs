//! Local capture. Each 256-bit output is conditioned from a new disjoint
//! sensor block. These compression factors are engineering choices, not a
//! claim that the raw entropy rate has been certified on a particular Mac.
use crate::{
    Result,
    config::Source,
    health::Monitor,
    local::{Channel, Local},
    record::{Receipt, ledger, state_dir},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::PathBuf,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

// Engineering limits on unconditioned windows. They are fail-stop health
// checks, not a per-device entropy claim or a certification threshold.
const RUN_LIMIT: usize = 1024;
const PEAK_LIMIT_PPM: u32 = 900_000;
const FRAME_RESIDUALS: usize = 4096;
const AUDIO_RESIDUALS: usize = 4096;
pub(crate) const MAX_VISUAL: usize = 262144;
const MAX_SOUND: usize = 2048;
pub(crate) const MIN: usize = 2048;
pub(crate) const MAX_CAPTURE: usize = 16 * 1024 * 1024;
pub(crate) const MIC_BUDGET: usize = 32768;
pub const NAME: &str = "macos:avfoundation:builtin:v1";

fn sizes(source: Source, n: usize) -> (usize, usize) {
    let blocks = n / 32;
    match source {
        Source::Local => (blocks * FRAME_RESIDUALS, (n / 8).max(16384) * 2),
        Source::Camera => (blocks * FRAME_RESIDUALS, 0),
        Source::Microphone => (0, blocks * AUDIO_RESIDUALS * 2),
        Source::Quantum | Source::Hybrid | Source::Rdseed => (0, 0),
    }
}
fn max_chunk(source: Source) -> usize {
    if source == Source::Microphone {
        MAX_SOUND
    } else {
        MAX_VISUAL
    }
}
fn capture(cam: usize, mic: usize) -> Result<Zeroizing<Vec<u8>>> {
    if !cfg!(target_os = "macos") {
        return Err("The built-in sensor source requires macOS.".into());
    }
    let mut helper =
        std::env::current_exe().map_err(|_| "Cannot locate the sampling executable.")?;
    helper.set_file_name("trng-sensor");
    if helper.is_symlink() || !helper.is_file() {
        return Err("Missing sensor helper. Use a complete macOS build.".into());
    }
    let output = Command::new(helper)
        .arg(cam.to_string())
        .arg(mic.to_string())
        .stdin(Stdio::null())
        .output()
        .map_err(|_| "Cannot start the built-in sensor helper.")?;
    let raw = Zeroizing::new(output.stdout);
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        if message.trim().is_empty() {
            return Err("Capture interrupted. Check microphone and camera permissions.".into());
        }
        return Err(message.trim().chars().take(400).collect());
    }
    if raw.len() != cam + mic {
        return Err("The sensor stream ended early. No partial batch was returned.".into());
    }
    Ok(raw)
}

#[derive(Default)]
struct RawStats {
    samples: usize,
    changes: usize,
    levels: [u64; 4],
    worst: u32,
    longest: usize,
}
impl RawStats {
    fn inspect(&mut self, raw: &[u8], mic: bool) -> Result<()> {
        let stride = if mic { 2 } else { 1 };
        let source = if mic { "Microphone" } else { "Camera" };
        if raw.len() < 4096 || !raw.len().is_multiple_of(if mic { 512 } else { 4096 }) {
            return Err(format!("{source} data has the wrong length."));
        }
        let mut distinct = HashSet::<[u8; 32]>::new();
        let mut last = None;
        let mut run: usize = 0;
        // Balanced windows avoid making a decision on a short final tail.
        let total = raw.len() / stride;
        let windows = raw.len().div_ceil(16384);
        let mut prefix = Zeroizing::new(vec![0u16; 16384]);
        for w in 0..windows {
            let region = &raw[(w * total / windows) * stride..((w + 1) * total / windows) * stride];
            let mut next = [[0u16; 4]; 64];
            let mut context = 0usize;
            let mut counts = [0_u32; 256];
            let fingerprint: [u8; 32] = Sha256::digest(region).into();
            if !distinct.insert(fingerprint) {
                return Err(format!(
                    "{source} input contains repeated segments. Sampling stopped."
                ));
            }
            for (i, &x) in region.iter().step_by(stride).enumerate() {
                // A device can cycle through many values at a perfectly regular
                // rate. Track the shortest exact period via the prefix function.
                if i > 0 {
                    let mut k = usize::from(prefix[i - 1]);
                    while k > 0 && x != region[k * stride] {
                        k = usize::from(prefix[k - 1]);
                    }
                    prefix[i] = (k + usize::from(x == region[k * stride])) as u16;
                }
                // Detect near-deterministic transitions even when the marginal
                // histogram looks varied. Predict low two bits from three prior symbols.
                let low = (x & 3) as usize;
                if i >= 3 {
                    next[context][low] += 1;
                }
                context = ((context << 2) | low) & 63;
                self.samples += 1;
                if x != 0 {
                    self.changes += 1;
                }
                counts[x as usize] += 1;
                self.levels[x as usize / 64] |= 1_u64 << (x % 64);
                run = if last == Some(x) { run + 1 } else { 1 };
                last = Some(x);
                self.longest = self.longest.max(run);
            }
            let n = region.len() / stride;
            let period = n - usize::from(prefix[n - 1]);
            let predictable: usize = next
                .iter()
                .map(|row| usize::from(*row.iter().max().unwrap()))
                .sum();
            if period <= n / 2 || predictable * 100 >= 94 * (n - 3) {
                return Err(format!(
                    "{source} differences have periodic or predictable transitions. Sampling stopped."
                ));
            }
            let peak = *counts.iter().max().unwrap() as usize;
            let dominance = (peak * 1_000_000 / n) as u32;
            self.worst = self.worst.max(dominance);
            if self.longest >= RUN_LIMIT
                || dominance > PEAK_LIMIT_PPM
                || counts.iter().filter(|&&n| n > 0).count() < 3
            {
                return Err(format!(
                    "{source} differences show little variation. Check for a muted, covered or frozen device."
                ));
            }
        }
        Ok(())
    }
    fn summary(&self, id: &str) -> Channel {
        Channel {
            id: id.into(),
            samples: self.samples,
            changes: self.changes,
            levels: self.levels.iter().map(|k| k.count_ones() as usize).sum(),
            included: true,
        }
    }
    fn details(&self, id: &str) -> SensorHealth {
        SensorHealth {
            id: id.into(),
            worst_symbol_ppm: self.worst,
            longest_identical: self.longest,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SensorHealth {
    pub id: String,
    pub worst_symbol_ppm: u32,
    pub longest_identical: usize,
}
struct Conditioned {
    bytes: Zeroizing<Vec<u8>>,
    evidence: Zeroizing<Vec<u8>>,
}

fn condition(camera: &[u8], mic: &[u8], mask: Option<&[u8; 32]>, n: usize) -> Result<Conditioned> {
    let groups = n / 32;
    if groups == 0
        || !n.is_multiple_of(MIN)
        || (!camera.is_empty() && camera.len() != groups * FRAME_RESIDUALS)
        || (camera.is_empty() && mic.len() != groups * AUDIO_RESIDUALS * 2)
        || (!mic.is_empty() && (mic.len() < groups * 2 || !mic.len().is_multiple_of(2)))
    {
        return Err("Insufficient distinct sensor samples to fill every block.".into());
    }
    let mut out = Zeroizing::new(Vec::with_capacity(n));
    let mut evidence = Zeroizing::new(Vec::with_capacity(n));
    let mut unique = HashSet::with_capacity(groups);
    for block in 0..groups {
        let mut h = Sha256::new();
        h.update(b"TRNG/independent-input-blocks/v1");
        if !camera.is_empty() {
            // Distribute pixels over the capture, instead of taking a single row.
            let mut tile = Zeroizing::new([0_u8; FRAME_RESIDUALS]);
            for (i, x) in tile.iter_mut().enumerate() {
                *x = camera[i * groups + block];
            }
            h.update(b"camera");
            h.update(&tile[..]);
        }
        if !mic.is_empty() {
            let a = 2 * (block * (mic.len() / 2) / groups);
            let b = 2 * ((block + 1) * (mic.len() / 2) / groups);
            h.update(b"microphone");
            h.update(&mic[a..b]);
        }
        let digest: [u8; 32] = h.finalize().into();
        if !unique.insert(digest) {
            return Err("Duplicate sensor block detected before timing input was mixed.".into());
        }
        evidence.extend_from_slice(&digest);
        if let Some(timing) = mask {
            let mut mix = Sha256::new();
            mix.update(b"TRNG/local-combine/v1");
            mix.update(timing);
            mix.update(digest);
            out.extend_from_slice(&mix.finalize());
        } else {
            out.extend_from_slice(&digest);
        }
    }
    Ok(Conditioned {
        bytes: out,
        evidence,
    })
}
fn seconds() -> Result<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|t| t.as_secs())
        .map_err(|_| "Invalid system clock.".into())
}
pub struct Physical {
    source: Source,
    timing: Local,
    dir: PathBuf,
    delivered: usize,
    usable: usize,
    first: u64,
    last: u64,
    blocks: usize,
    cam: RawStats,
    mic: RawStats,
    conditioned: Monitor,
    commit: Sha256,
}
impl Physical {
    pub fn new(source: Source, timing: Local, want: usize) -> Result<Self> {
        if matches!(source, Source::Quantum | Source::Hybrid | Source::Rdseed) {
            return Err("The local source does not accept remote data.".into());
        }
        if source == Source::Microphone && want > MIC_BUDGET {
            return Err("Microphone-only capture would take too long. Reduce the count or include the camera.".into());
        }
        let mut commit = Sha256::new();
        commit.update(b"TRNG/physical/v1");
        Ok(Self {
            source,
            timing,
            dir: state_dir()?.join("sensors"),
            delivered: 0,
            usable: 0,
            first: 0,
            last: 0,
            blocks: 0,
            cam: Default::default(),
            mic: Default::default(),
            conditioned: Default::default(),
            commit,
        })
    }
    pub fn chunk(&mut self, want: usize) -> Result<Zeroizing<Vec<u8>>> {
        let n = want
            .clamp(MIN, max_chunk(self.source))
            .next_multiple_of(MIN);
        if self.blocks >= 96
            || self.usable + n > MAX_CAPTURE
            || (self.source == Source::Microphone && self.usable + n > MIC_BUDGET)
        {
            return Err(
                "Capture budget exhausted. Reduce the batch size or relax the constraints.".into(),
            );
        }
        let (video, audio) = sizes(self.source, n);
        if self.blocks == 0 {
            self.first = seconds()?;
        }
        let data = capture(video, audio)?;
        let (cam, mic) = data.split_at(video);
        if !cam.is_empty() {
            self.cam.inspect(cam, false)?
        }
        if !mic.is_empty() {
            self.mic.inspect(mic, true)?
        }
        let Conditioned {
            bytes: out,
            evidence,
        } = condition(cam, mic, self.timing.mask.as_deref(), n)?;
        self.conditioned.inspect(&out)?;
        // Record each physical channel separately, before the timing mix.
        // This catches a replay of either source even if the other changed,
        // or if the same prefix is reused in a different capture size.
        let mut inputs: Vec<(&[u8], usize)> = vec![(&evidence, MIN)];
        if !cam.is_empty() {
            inputs.push((cam, MIN * FRAME_RESIDUALS / 32));
        }
        if !mic.is_empty() {
            // The first 32 KiB span every supported request. Also check
            // subsequent spans, including a final short segment.
            let (aligned, tail) = mic.split_at(mic.len() / 32768 * 32768);
            inputs.push((aligned, 32768));
            if !tail.is_empty() {
                inputs.push((tail, tail.len()));
            }
        }
        ledger(&self.dir, &inputs)?;
        self.commit.update((n as u64).to_be_bytes());
        self.commit.update(Sha256::digest(evidence.as_slice()));
        self.last = seconds()?;
        self.blocks += 1;
        self.delivered += data.len();
        self.usable += out.len();
        Ok(out)
    }
    pub fn receipt(self, bits: u64) -> Receipt {
        let mut channels = self.timing.summary;
        let mut sensors = vec![];
        for (id, raw) in [("camera", &self.cam), ("mic", &self.mic)] {
            if raw.samples > 0 {
                channels.push(raw.summary(id));
                sensors.push(raw.details(id));
            }
        }
        Receipt {
            source: NAME.into(),
            delivered_bytes: self.delivered,
            usable_bytes: self.usable,
            used_bits: bits,
            blocks: self.blocks,
            channels,
            incoming: None,
            local_conditioned: None,
            conditioned: self.conditioned.stats,
            input_commitment: hex::encode(self.commit.finalize()),
            first_response_s: self.first,
            last_response_s: self.last,
            sensors,
        }
    }
}
pub fn validate_record(s: Source, r: &Receipt) -> bool {
    let get = |id: &str| {
        r.channels
            .iter()
            .find(|ch| ch.id == id)
            .map_or(0, |c| c.samples)
    };
    let n = r.usable_bytes;
    let cam = get("camera");
    let mic = get("mic");
    let sizes_ok = match s {
        Source::Local => {
            cam == n * (FRAME_RESIDUALS / 32)
                && mic >= 16384 * r.blocks
                && mic <= 32768 * r.blocks
                && mic >= n / 8
        }
        Source::Camera => cam == n * (FRAME_RESIDUALS / 32) && mic == 0,
        Source::Microphone => mic == n * (AUDIO_RESIDUALS / 32) && n <= MIC_BUDGET && cam == 0,
        Source::Quantum | Source::Hybrid | Source::Rdseed => false,
    };
    r.source == NAME
        && r.incoming.is_none()
        && n <= MAX_CAPTURE
        && n <= max_chunk(s) * r.blocks
        && sizes_ok
        && r.delivered_bytes == cam + 2 * mic
        && r.sensors.iter().map(|h| h.id.as_str()).eq(r
            .channels
            .iter()
            .filter(|c| matches!(c.id.as_str(), "camera" | "mic"))
            .map(|c| c.id.as_str()))
        && r.sensors.iter().all(|h| {
            (3906..=PEAK_LIMIT_PPM).contains(&h.worst_symbol_ppm)
                && (1..RUN_LIMIT).contains(&h.longest_identical)
        })
}
