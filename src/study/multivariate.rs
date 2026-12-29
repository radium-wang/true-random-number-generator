//! Multivariate simulations driven by the same non-recycling physical bit reader.
use super::{
    design, extra,
    types::{Layout, Rows, StudyConfig},
};
use crate::{
    Result,
    config::{Config, FIXED, Kind, fixed, format_units},
    distribution::Model,
    stream::Bits,
};

enum Scheme {
    Correlated { mu: Vec<f64>, factor: Vec<Vec<f64>> },
    Composition(Vec<f64>),
    Counts { trials: usize, cumulative: Vec<u64> },
    Independent(Box<Model>),
}
pub struct MultiPlan {
    layout: Layout,
    decimals: u32,
    scheme: Scheme,
}

fn vector(s: &str) -> Result<Vec<f64>> {
    let v = s
        .split(',')
        .map(|t| {
            t.trim()
                .parse::<f64>()
                .ok()
                .filter(|x| x.is_finite())
                .ok_or_else(|| "Use finite numbers separated by commas".to_string())
        })
        .collect::<Result<Vec<_>>>()?;
    if !(2..=32).contains(&v.len()) {
        return Err("Use between 2 and 32 components".into());
    }
    Ok(v)
}

fn factor(text: &str, sd: &[f64]) -> Result<Vec<Vec<f64>>> {
    let n = sd.len();
    let a = text.lines().map(vector).collect::<Result<Vec<_>>>()?;
    if a.len() != n || a.iter().any(|v| v.len() != n) {
        return Err("The correlation matrix must be square and match the means".into());
    }
    let mut l = vec![vec![0.; n]; n];
    for i in 0..n {
        if a[i][i] != 1. {
            return Err("The correlation matrix must have ones on its diagonal".into());
        }
        for j in 0..=i {
            if a[i][j].abs() > 1. || a[i][j] != a[j][i] {
                return Err("Correlations must be symmetric and in [-1, 1]".into());
            }
            let v = a[i][j] - (0..j).map(|k| l[i][k] * l[j][k]).sum::<f64>();
            l[i][j] = if i == j {
                if v <= 1e-12 {
                    return Err(
                        "The correlation matrix must be positive definite and well conditioned"
                            .into(),
                    );
                }
                v.sqrt()
            } else {
                v / l[j][j]
            };
        }
    }
    for (row, s) in l.iter_mut().zip(sd) {
        for k in row {
            *k *= s;
        }
    }
    Ok(l)
}

// Component bounds use the full numerical envelope of the gamma sampler.
// If every possible share stays strictly inside the same nearest-integer
// cell and those integers sum to the target, largest remainders must always
// produce that one vector. Reject this setting before acquiring any input.
fn constant_composition(shapes: &[f64], units: f64) -> bool {
    let ranges = shapes
        .iter()
        .map(|&a| extra::gamma_range(a))
        .collect::<Vec<_>>();
    let mut total = 0_i64;
    let padding = 128.0 * f64::EPSILON * units;
    for (i, &(lo, hi)) in ranges.iter().enumerate() {
        let mut min_other = 0.;
        let mut max_other = 0.;
        for (j, &(low, high)) in ranges.iter().enumerate() {
            if j != i {
                min_other += low;
                max_other += high;
            }
        }
        let lower = lo / (lo + max_other) * units - padding;
        let upper = hi / (hi + min_other) * units + padding;
        if lower.round() != upper.round() {
            return false;
        }
        total += lower.round() as i64;
    }
    total == units as i64
}

fn composition(shapes: &[f64], units: i64, r: &mut impl Bits) -> Result<Vec<i64>> {
    let raw = shapes
        .iter()
        .map(|&a| extra::gamma(a, r))
        .collect::<Result<Vec<_>>>()?;
    let total = raw.iter().sum::<f64>();
    if !(total.is_finite() && total > 0.) {
        return Err("Could not normalize the gamma variates".into());
    }
    let scaled = raw
        .iter()
        .map(|x| x / total * units as f64)
        .collect::<Vec<_>>();
    let mut bins = scaled.iter().map(|x| x.floor() as i64).collect::<Vec<_>>();
    let mut order = (0..bins.len()).collect::<Vec<_>>();
    order.sort_by(|&a, &b| scaled[b].fract().total_cmp(&scaled[a].fract()));
    let remainder = units - bins.iter().sum::<i64>();
    if !(0..=bins.len() as i64).contains(&remainder) {
        return Err("Composition rounding failed".into());
    }
    for &k in &order[..remainder as usize] {
        bins[k] += 1;
    }
    Ok(bins)
}
impl MultiPlan {
    pub fn new(c: &StudyConfig) -> Result<Self> {
        let scale = 10_f64.powi(c.decimals as i32);
        let (scheme, dims, cost, estimate, description) = match c.kind.as_str() {
            "mv_normal" => {
                let mu = vector(c.text("means")?)?;
                let sd = vector(c.text("sds")?)?;
                if mu.len() != sd.len() {
                    return Err("Supply one standard deviation per mean".into());
                }
                for (&m, &s) in mu.iter().zip(&sd) {
                    if s <= 0.
                        || (m.abs() + 64. * s) * scale > 1.0e13
                        || ((m - 8. * s) * scale).round() == ((m + 8. * s) * scale).round()
                    {
                        return Err("Every column needs a positive, distinguishable spread within the numeric range".into());
                    }
                }
                let f = factor(c.text("correlation")?, &sd)?;
                let d = mu.len();
                (
                    Scheme::Correlated { mu, factor: f },
                    d,
                    d as u64 * 52,
                    d as f64 * 52.,
                    "Correlations describe the continuous population before rounding. Sample correlations fluctuate.",
                )
            }
            "dirichlet" => {
                let a = vector(c.text("alpha")?)?;
                if a.iter().any(|x| !(0.1..=1e6).contains(x)) || c.decimals == 0 {
                    return Err(
                        "Use concentrations in [0.1, 1000000] and at least one decimal place"
                            .into(),
                    );
                }
                if constant_composition(&a, scale) {
                    return Err("Only one composition can be displayed at this precision. Increase decimal places or adjust the concentrations.".into());
                }
                let d = a.len();
                let bits = a.iter().copied().map(extra::gamma_bits).sum::<u64>();
                (
                    Scheme::Composition(a),
                    d,
                    bits,
                    bits as f64 * 1.2,
                    "Normalized gamma draws. Largest-remainder rounding keeps each row at exactly one. Small shares can round to zero.",
                )
            }
            "multinomial" => {
                let trials = c.int("trials")?;
                if !(1..=1_000_000).contains(&trials) || trials * c.count > 5_000_000 {
                    return Err(
                        "Supply 1 to 1,000,000 trials and at most 5,000,000 trials overall".into(),
                    );
                }
                let s = c.text("weights")?;
                let d = s.split(',').count();
                if !(2..=32).contains(&d) {
                    return Err("Use 2 to 32 comma-separated positive weights".into());
                }
                let w = design::weights(s, false, d)?;
                if w.contains(&0) {
                    return Err("Multinomial weights must be positive".into());
                }
                let mut sum = 0_u64;
                let mut cumulative = Vec::with_capacity(d);
                for k in w {
                    sum = sum
                        .checked_add(k)
                        .ok_or("Reduce the precision of the weights")?;
                    cumulative.push(sum);
                }
                let bits = 64 - (sum - 1).leading_zeros();
                let minimum = u64::from(bits) * trials as u64;
                let estimate = minimum as f64 * 2f64.powi(bits as i32) / sum as f64;
                (
                    Scheme::Counts { trials, cumulative },
                    d,
                    minimum,
                    estimate,
                    "Each row contains counts in input order. The row total equals the number of trials.",
                )
            }
            "matrix" => {
                let d = c.int("columns")?;
                if !(1..=128).contains(&d) {
                    return Err("Use 1 to 128 columns".into());
                }
                let m = Model::new(Config {
                    distribution: if c.text("law")? == "normal" {
                        Kind::Normal
                    } else {
                        Kind::Uniform
                    },
                    count: d,
                    decimals: c.decimals,
                    mean: c.text("mean")?.into(),
                    sd: c.text("sd")?.into(),
                    lower: c.text("low")?.into(),
                    upper: c.text("high")?.into(),
                    ..Default::default()
                })?;
                let minimum = m.minimum_bits();
                (
                    Scheme::Independent(Box::new(m)),
                    d,
                    minimum,
                    minimum as f64 * 1.35,
                    "The same marginal law applies to every cell. Values are sampled separately.",
                )
            }
            _ => return Err("Unknown multivariate task".into()),
        };
        if c.count * dims > 300_000 {
            return Err("Use at most 300,000 cells in one matrix".into());
        }
        let layout = Layout {
            rows: c.count,
            columns: (1..=dims).map(|i| format!("x{i}")).collect(),
            description: description.into(),
            minimum_bits: cost * c.count as u64,
            estimate_bytes: (estimate * c.count as f64 / 8.).ceil() as usize + 512,
        };
        Ok(Self {
            layout,
            decimals: c.decimals,
            scheme,
        })
    }
    pub fn preview(&self) -> Layout {
        self.layout.clone()
    }
    pub fn draw(&self, r: &mut impl Bits) -> Result<Rows> {
        let mut rows = Vec::with_capacity(self.layout.rows);
        let d = self.layout.columns.len();
        let scale = 10_i64.pow(self.decimals);
        for _ in 0..self.layout.rows {
            let v = match &self.scheme {
                Scheme::Correlated { mu, factor } => {
                    let z = (0..d)
                        .map(|_| extra::normal(r))
                        .collect::<Result<Vec<_>>>()?;
                    mu.iter()
                        .zip(factor)
                        .map(|(&m, row)| {
                            ((m + row.iter().zip(&z).map(|(a, b)| a * b).sum::<f64>())
                                * scale as f64)
                                .round() as i64
                        })
                        .collect()
                }
                Scheme::Composition(a) => composition(a, scale, r)?,
                Scheme::Counts { trials, cumulative } => {
                    let mut counts = vec![0; d];
                    for _ in 0..*trials {
                        let t = r.below(cumulative[d - 1])?;
                        counts[cumulative.partition_point(|&x| x <= t)] += 1;
                    }
                    counts
                }
                Scheme::Independent(m) => m.sample(r)?.values,
            };
            rows.push(
                v.into_iter()
                    .map(|v| format_units(v, self.decimals))
                    .collect(),
            );
        }
        Ok(rows)
    }
    pub fn validate(&self, rows: &[Vec<String>]) -> Result<()> {
        let scale = 10_i64.pow(self.decimals);
        if rows.len() != self.layout.rows {
            return Err("Incorrect matrix height".into());
        }
        for row in rows {
            if row.len() != self.layout.columns.len() {
                return Err("Incorrect matrix width".into());
            }
            let mut sum = 0i128;
            for (j, s) in row.iter().enumerate() {
                let k = i64::try_from(fixed(s, "Cell")? / (FIXED / i128::from(scale)))
                    .map_err(|_| "Invalid cell")?;
                if format_units(k, self.decimals) != *s {
                    return Err("Incorrect matrix cell precision".into());
                }
                sum += i128::from(k);
                let valid = match &self.scheme {
                    Scheme::Counts { trials, .. } => k >= 0 && k as usize <= *trials,
                    Scheme::Composition(_) => (0..=scale).contains(&k),
                    Scheme::Independent(m) => (m.grid.lo..=m.grid.hi).contains(&k),
                    Scheme::Correlated { mu, factor } => {
                        (k as f64 / scale as f64 - mu[j]).abs()
                            <= 9. * factor[j].iter().map(|x| x.abs()).sum::<f64>()
                                + 0.51 / scale as f64
                    }
                };
                if !valid {
                    return Err("Matrix cell is outside its expected range".into());
                }
            }
            match &self.scheme {
                Scheme::Counts { trials, .. } if sum != *trials as i128 => {
                    return Err("Trial count mismatch".into());
                }
                Scheme::Composition(_) if sum != i128::from(scale) => {
                    return Err("Compositions must sum to one".into());
                }
                _ => (),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_decimal_compositions_are_detected_without_drawing() {
        assert!(constant_composition(&[1e6, 1e6], 10.));
        assert!(constant_composition(&[1e6, 0.1], 10.));
        assert!(!constant_composition(&[1e6, 1e6], 1_000_000.));
        assert!(!constant_composition(&[2., 3., 5.], 10.));
        assert!(!constant_composition(&[1e6, 1e6, 1e6], 10.));
    }
}
