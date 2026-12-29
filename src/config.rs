use crate::Result;
use serde::{Deserialize, Serialize};

pub const FIXED: i128 = 1_000_000_000_000;
const MAGNITUDE: i128 = 10_000_000_000_000;
pub const MAX_COUNT: usize = 100_000;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Uniform,
    Normal,
    Poisson,
    Exponential,
    Binomial,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    #[default]
    Local,
    Camera,
    Microphone,
    Quantum,
    Hybrid,
    Rdseed,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub distribution: Kind,
    pub count: usize,
    pub decimals: u32,
    pub lower: String,
    pub upper: String,
    pub mean: String,
    pub sd: String,
    pub radius: String,
    pub trials: usize,
    pub probability: String,
    pub tolerance: String,
    pub source: Source,
    pub timing: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            distribution: Kind::Uniform,
            count: 20,
            decimals: 0,
            lower: "1".into(),
            upper: "100".into(),
            mean: "50".into(),
            sd: "8".into(),
            radius: String::new(),
            trials: 20,
            probability: "0.3".into(),
            tolerance: String::new(),
            source: Source::Local,
            timing: true,
        }
    }
}
/// A fixed-point parser keeps decimal constraints independent of floating point.
pub fn fixed(raw: &str, name: &str) -> Result<i128> {
    let s = raw.trim();
    let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
    let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
    if digits.is_empty()
        || (whole.is_empty() && part.is_empty())
        || whole.len() > 14
        || part.len() > 12
        || !whole
            .bytes()
            .chain(part.bytes())
            .all(|v| v.is_ascii_digit())
    {
        return Err(format!(
            "{name} must be a decimal with up to 12 fractional digits."
        ));
    }
    let a = if whole.is_empty() {
        0
    } else {
        whole
            .parse::<i128>()
            .map_err(|_| format!("Invalid {name}."))?
    };
    let b = if part.is_empty() {
        0
    } else {
        part.parse::<i128>()
            .map_err(|_| format!("Invalid {name}."))?
    };
    let value = a * FIXED + b * 10_i128.pow(12 - part.len() as u32);
    Ok(if s.starts_with('-') { -value } else { value })
}
pub fn format_units(x: i64, decimals: u32) -> String {
    if decimals == 0 {
        return x.to_string();
    }
    let y = x.unsigned_abs();
    let den = 10_u64.pow(decimals);
    let sign = if x < 0 { "-" } else { "" };
    format!(
        "{sign}{}.{:0width$}",
        y / den,
        y % den,
        width = decimals as usize
    )
}
fn ceil(a: i128, b: i128) -> i128 {
    -(-a).div_euclid(b)
}
// Here the integer quotient and the denominator are smaller than 2^53.
// Splitting them avoids rounding a much larger fixed-point numerator first.
pub(crate) fn decimal_ratio(num: i128, den: i128) -> f64 {
    (num / den) as f64 + (num % den) as f64 / den as f64
}
fn unit(v: i128) -> Result<i64> {
    if v.abs() > MAGNITUDE {
        return Err("The scaled value is too large. Reduce the precision or range.".into());
    }
    Ok(v as i64)
}
pub struct Bounds {
    pub lo: i64,
    pub hi: i64,
    pub scale: i64,
    pub mu: f64,
    pub sd: f64,
    pub p: f64,
    pub target: f64,
    /// Twice the exact target in units of 10^-12, including half-grid midpoints.
    pub target2: i128,
    /// Exact standard deviation in units of 10^-12 for a normal distribution.
    pub sd_fixed: i128,
    pub sum: Option<(i128, i128)>,
}
impl Config {
    pub fn bounds(&self) -> Result<Bounds> {
        use Kind::*;
        if self.count == 0 || self.count > MAX_COUNT {
            return Err("Count must be between 1 and 100,000.".into());
        }
        if self.decimals > 9 {
            return Err("Choose between 0 and 9 decimal places.".into());
        }
        if matches!(self.distribution, Poisson | Binomial) && self.decimals != 0 {
            return Err("Poisson and binomial counts require 0 decimal places.".into());
        }
        let scale = 10_i64.pow(self.decimals);
        let grid = FIXED / i128::from(scale);
        let mut sd_fixed = 0;
        let mut p = 0.0;
        let mut lo: i128;
        let mut hi: i128;
        let target2: i128;
        let radius = if self.radius.trim().is_empty() {
            None
        } else {
            let r = fixed(&self.radius, "Radius")?;
            if r <= 0 {
                return Err("Radius must be positive.".into());
            }
            Some(r)
        };
        let m = if self.distribution == Binomial
            || (self.distribution == Uniform && radius.is_none())
        {
            0
        } else {
            fixed(&self.mean, "Mean")?
        };
        let mu = decimal_ratio(m, FIXED);
        match self.distribution {
            Uniform => {
                let (a, b) = if let Some(r) = radius {
                    (m - r, m + r)
                } else {
                    (
                        fixed(&self.lower, "Lower bound")?,
                        fixed(&self.upper, "Upper bound")?,
                    )
                };
                if a >= b {
                    return Err("Upper bound must exceed the lower bound.".into());
                }
                lo = ceil(a, grid);
                hi = b.div_euclid(grid);
                target2 = a + b;
            }
            Normal => {
                let s = fixed(&self.sd, "Standard deviation")?;
                if s <= 0 {
                    return Err("Normal standard deviation must be positive.".into());
                }
                sd_fixed = s;
                // A 52-bit open-interval uniform cannot reach a ten-sigma tail.
                lo = (m - 10 * s).div_euclid(grid) - 1;
                hi = ceil(m + 10 * s, grid) + 1;
                target2 = m * 2;
            }
            Poisson => {
                if m <= 0 || m > 100_000 * FIXED {
                    return Err("Poisson mean must be positive and at most 100,000.".into());
                }
                lo = 0;
                hi = (mu + 16.0 * mu.sqrt() + 50.0).ceil() as i128;
                target2 = m * 2;
            }
            Exponential => {
                if m <= 0 {
                    return Err("Exponential mean must be positive.".into());
                }
                lo = 0;
                hi = ceil(40 * m, grid) + 1;
                target2 = m * 2;
            }
            Binomial => {
                let pf = fixed(&self.probability, "Success probability")?;
                if self.trials == 0 || self.trials > 100_000 || pf <= 0 || pf >= FIXED {
                    return Err(
                        "Use 1 to 100,000 trials and a probability strictly between 0 and 1."
                            .into(),
                    );
                }
                p = pf as f64 / FIXED as f64;
                lo = 0;
                hi = self.trials as i128;
                target2 = 2 * pf * self.trials as i128;
            }
        }
        if self.distribution != Uniform
            && let Some(r) = radius
        {
            lo = lo.max(ceil(target2 - 2 * r, 2 * grid));
            hi = hi.min((target2 + 2 * r).div_euclid(2 * grid));
        }
        if hi <= lo {
            return Err(
                "Fewer than two values fit the interval. Increase the range or precision.".into(),
            );
        }
        let (lo, hi) = (unit(lo)?, unit(hi)?);
        let sum = if self.tolerance.trim().is_empty() {
            None
        } else {
            let t = fixed(&self.tolerance, "Mean tolerance")?;
            if t < 0 {
                return Err("Mean tolerance cannot be negative.".into());
            }
            let n = self.count as i128;
            let a = ceil((target2 - 2 * t) * n, 2 * grid).max(n * i128::from(lo));
            let b = ((target2 + 2 * t) * n)
                .div_euclid(2 * grid)
                .min(n * i128::from(hi));
            if a > b {
                return Err("No attainable mean at this precision and count. Increase precision or tolerance.".into());
            }
            if a == b && (n == 1 || a == n * i128::from(lo) || b == n * i128::from(hi)) {
                return Err(
                    "The constraints permit only one outcome. Random sampling is impossible."
                        .into(),
                );
            }
            Some((a, b))
        };
        Ok(Bounds {
            lo,
            hi,
            scale,
            mu,
            sd: decimal_ratio(sd_fixed, FIXED),
            p,
            target: decimal_ratio(target2, 2 * FIXED),
            target2,
            sd_fixed,
            sum,
        })
    }
}
