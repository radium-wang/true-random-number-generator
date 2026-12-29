use crate::{
    Result,
    config::{Config, FIXED, Source, fixed, format_units},
    direct,
    distribution::Model,
    health::Health,
    physical,
    record::Receipt,
    source::{Feed, HYBRID_NAME},
    stream::Reader,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Summary {
    pub min: String,
    pub max: String,
    pub mean: f64,
    pub sd: Option<f64>,
    pub target: f64,
    pub deviation: f64,
    pub distinct: usize,
    pub sum_units: String,
    pub dkw_d: Option<f64>,
    pub dkw_limit: Option<f64>,
    pub distribution_status: String,
    pub histogram: Vec<usize>,
}
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    pub version: u32,
    pub created: u64,
    pub config: Config,
    pub values: Vec<String>,
    pub receipt: Receipt,
    pub attempts: usize,
    pub summary: Summary,
    pub checksum: String,
}
pub fn summarize(m: &Model, values: &[i64]) -> Result<Summary> {
    let c = &m.config;
    let g = &m.grid;
    if values.is_empty() || values.len() != c.count {
        return Err("Incorrect number of values.".into());
    }
    if values.iter().any(|&v| v < g.lo || v > g.hi) {
        return Err("A value is outside the specified bounds.".into());
    }
    let total = values.iter().map(|&x| i128::from(x)).sum::<i128>();
    if g.sum.is_some_and(|(a, b)| !(a..=b).contains(&total)) {
        return Err("The sample mean violates the constraint.".into());
    }
    let n = c.count as f64;
    let count = c.count as i128;
    let mean = crate::config::decimal_ratio(total, count * i128::from(g.scale));
    // Subtract before conversion. Even a one-tick excess in a long batch can
    // disappear if the two large means are separately rounded to f64.
    let delta = 2 * total * (FIXED / i128::from(g.scale)) - count * g.target2;
    let deviation = delta.abs() as f64 / (2 * FIXED * count) as f64;
    let sd = if c.count > 1 {
        let ss = values
            .iter()
            .map(|&v| {
                let delta = (i128::from(v) * c.count as i128 - total) as f64 / n / g.scale as f64;
                delta * delta
            })
            .sum::<f64>();
        Some((ss / (n - 1.)).sqrt())
    } else {
        None
    };
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let lo = sorted[0];
    let hi = sorted[c.count - 1];
    let span = hi - lo + 1;
    let bins = span.min(24) as usize;
    let mut histogram = vec![0; bins];
    let mut max_d = 0.0_f64;
    let mut distinct = 0;
    let mut i = 0;
    while i < c.count {
        let value = sorted[i];
        let mut j = i + 1;
        while j < c.count && sorted[j] == value {
            j += 1;
        }
        histogram[((value - lo) as u64 * bins as u64 / span as u64) as usize] += j - i;
        max_d = max_d
            .max((m.cdf(value - 1) - i as f64 / n).abs())
            .max((m.cdf(value) - j as f64 / n).abs());
        i = j;
        distinct += 1;
    }
    let limit = (2000_f64.ln() / (2.0 * n)).sqrt();
    let status = if g.sum.is_some() {
        "constrained"
    } else if c.count < 30 {
        "small"
    } else if max_d > limit {
        "review"
    } else {
        "consistent"
    };
    let tested = matches!(status, "consistent" | "review");
    Ok(Summary {
        min: format_units(lo, c.decimals),
        max: format_units(hi, c.decimals),
        mean,
        sd,
        target: g.target,
        deviation,
        sum_units: total.to_string(),
        distinct,
        dkw_d: tested.then_some(max_d),
        dkw_limit: tested.then_some(limit),
        distribution_status: status.into(),
        histogram,
    })
}

fn checksum(b: &Batch) -> Result<String> {
    let fields = (
        &b.version,
        &b.created,
        &b.config,
        &b.values,
        &b.receipt,
        &b.attempts,
        &b.summary,
    );
    let mut h = Sha256::new();
    h.update(b"TRNG/receipt/v1");
    h.update(serde_json::to_vec(&fields).map_err(|e| e.to_string())?);
    Ok(hex::encode(h.finalize()))
}
pub fn generate(config: Config) -> Result<Batch> {
    let m = Model::new(config)?;
    let mut bits = Reader::new(Feed::new(&m.config, m.estimate_bytes())?);
    let sample = m.sample(&mut bits)?;
    let receipt = bits.provider.receipt(bits.used);
    let summary = summarize(&m, &sample.values)?;
    let values = sample
        .values
        .into_iter()
        .map(|x| format_units(x, m.config.decimals))
        .collect();
    let mut b = Batch {
        version: 1,
        created: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "System clock unavailable.")?
            .as_secs(),
        config: m.config,
        values,
        receipt,
        attempts: sample.attempts,
        summary,
        checksum: String::new(),
    };
    b.checksum = checksum(&b)?;
    verify(&b)?;
    Ok(b)
}
fn valid_health(h: &Health, bytes: usize) -> bool {
    h.bits == bytes as u64 * 8
        && h.ones > 0
        && h.ones < h.bits
        && h.transitions > 0
        && h.transitions < h.bits
        && (1..64).contains(&h.longest_run)
        && h.worst_1024_deviation <= 120
        && h.ones.abs_diff(h.bits / 2) <= h.bits / 1024 * u64::from(h.worst_1024_deviation)
        && (h.transitions + 1) * u64::from(h.longest_run) >= h.bits
        && h.transitions <= 2 * h.ones.min(h.bits - h.ones)
}
pub(crate) fn valid_receipt(c: &Config, r: &Receipt) -> bool {
    let q = matches!(c.source, Source::Quantum | Source::Rdseed);
    let mut expected = Vec::new();
    if c.timing {
        expected.extend(["cpu", "memory", "cached_read"]);
    }
    if matches!(c.source, Source::Local | Source::Hybrid | Source::Camera) {
        expected.push("camera");
    }
    if matches!(
        c.source,
        Source::Local | Source::Hybrid | Source::Microphone
    ) {
        expected.push("mic");
    }
    if !(1..=96).contains(&r.blocks)
        || r.usable_bytes < r.blocks * 2048
        || r.usable_bytes > r.blocks * direct::MAX_CHUNK
        || !r.usable_bytes.is_multiple_of(2048)
        || !r.channels.iter().map(|ch| ch.id.as_str()).eq(expected)
        || r.used_bits == 0
        || r.used_bits > r.usable_bytes as u64 * 8
        || r.first_response_s == 0
        || r.last_response_s == 0
        || r.input_commitment.len() != 64
        || !r.input_commitment.bytes().all(|b| b.is_ascii_hexdigit())
        || !valid_health(&r.conditioned, r.usable_bytes)
    {
        return false;
    }
    for s in &r.channels {
        if s.changes > s.samples || s.levels > s.samples || (s.samples > 0 && s.levels == 0) {
            return false;
        }
        if matches!(s.id.as_str(), "camera" | "mic") {
            if !s.included || s.levels < 3 || s.levels > 256 || s.changes < 64 {
                return false;
            }
        } else if s.samples > 1024
            || s.changes >= s.samples.max(1)
            || s.levels > s.changes + 1
            || s.included != (s.samples == 1024 && s.changes >= 16 && s.levels >= 2)
        {
            return false;
        }
    }
    if c.source == Source::Hybrid {
        if r.source != HYBRID_NAME
            || r.delivered_bytes < r.usable_bytes
            || !r
                .incoming
                .as_ref()
                .is_some_and(|h| valid_health(h, r.usable_bytes))
            || !r
                .local_conditioned
                .as_ref()
                .is_some_and(|h| valid_health(h, r.usable_bytes))
        {
            return false;
        }
        let mut local = r.clone();
        local.delivered_bytes -= r.usable_bytes;
        local.source = physical::NAME.into();
        local.incoming = None;
        physical::validate_record(Source::Local, &local)
    } else if r.local_conditioned.is_some() {
        false
    } else if q {
        let mixed = r.channels.iter().any(|s| s.included);
        r.source
            == (if c.source == Source::Rdseed {
                direct::CPU_NAME
            } else {
                direct::ENDPOINT
            })
            && r.sensors.is_empty()
            && r.delivered_bytes <= 32 * 1024 * 1024
            && r.delivered_bytes == r.usable_bytes * (1 + usize::from(mixed))
            && r.incoming.as_ref().is_some_and(|h| {
                valid_health(h, r.delivered_bytes) && (mixed || h == &r.conditioned)
            })
    } else {
        physical::validate_record(c.source, r)
    }
}
pub fn verify(b: &Batch) -> Result<()> {
    if b.version != 1 || b.checksum != checksum(b)? {
        return Err("Unknown batch version or checksum mismatch.".into());
    }
    let m = Model::new(b.config.clone())?;
    if b.values.len() != b.config.count
        || !valid_receipt(&b.config, &b.receipt)
        || b.receipt.used_bits < m.minimum_bits()
        || b.attempts == 0
        || b.attempts > 4096
        || (m.grid.sum.is_none() && b.attempts != 1)
    {
        return Err("Inconsistent source or sampling record.".into());
    }
    let mut values = Vec::with_capacity(b.config.count);
    for v in &b.values {
        let x = fixed(v, "Value")?;
        let q = i64::try_from(x * i128::from(m.grid.scale) / FIXED)
            .map_err(|_| "Value out of range.")?;
        if format_units(q, b.config.decimals) != *v {
            return Err("Value does not match the requested precision.".into());
        }
        values.push(q);
    }
    let summary = summarize(&m, &values)?;
    if summary != b.summary {
        return Err("The summary does not match the recorded values.".into());
    }
    Ok(())
}
