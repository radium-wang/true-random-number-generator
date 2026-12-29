//! Two-stage sampling. Draw every latent mean before any conditional outcomes.
//! Never redraw a less convenient mean or select an outcome by a goodness-of-fit score.
use super::types::{Layout, Rows, StudyConfig};
use crate::{
    Result,
    batch::summarize,
    config::{Config, FIXED, Kind, fixed, format_units},
    distribution::Model,
    stream::Bits,
};

pub struct MeanPlan {
    cfg: StudyConfig,
    groups: usize,
    by_row: bool,
    means: Model,
    layout: Layout,
}

fn fixed_string(value: i128, places: u32) -> String {
    let divisor = 10_i128.pow(places);
    let x = value.abs();
    let sign = if value < 0 { "-" } else { "" };
    let s = format!(
        "{sign}{}.{:0width$}",
        x / divisor,
        x % divisor,
        width = places as usize
    );
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}
fn grid_units(s: &str, d: u32) -> Result<i64> {
    let x = fixed(s, "sample")?;
    let step = FIXED / 10_i128.pow(d);
    let unit = i64::try_from(x / step).map_err(|_| "Sample outside representable range")?;
    if format_units(unit, d) != s {
        return Err("Noncanonical value or wrong precision".into());
    }
    Ok(unit)
}
fn group_average(values: &[i64], d: u32) -> String {
    let sum: i128 = values.iter().map(|&k| i128::from(k)).sum();
    let n = values.len() as i128;
    let scaled = (sum.abs() * 10_i128.pow(15 - d) + n / 2) / n;
    fixed_string(scaled * sum.signum(), 15)
}
fn response(c: &StudyConfig, mu: &str, by_row: bool) -> Result<Model> {
    let mut cfg = Config {
        count: if by_row { 1 } else { c.count },
        mean: mu.into(),
        decimals: c.decimals,
        ..Default::default()
    };
    if !by_row {
        cfg.tolerance = c.text("tolerance")?.into();
    }
    cfg.distribution = match c.text("response")? {
        "normal" => {
            cfg.sd = c.text("sd")?.into();
            Kind::Normal
        }
        "uniform" => {
            cfg.radius = c.text("radius")?.into();
            if cfg.radius.is_empty() {
                return Err("Provide a positive half-width".into());
            }
            Kind::Uniform
        }
        "exponential" => Kind::Exponential,
        "poisson" => Kind::Poisson,
        "bernoulli" => {
            cfg.trials = 1;
            cfg.probability = mu.into();
            Kind::Binomial
        }
        _ => return Err("Unsupported within-group distribution".into()),
    };
    Model::new(cfg)
}

// Sum floor((a*i + b)/m) for 0 <= i < count. Euclidean reduction
// handles large grids without iterating over every possible mean. The
// caller reduces the slope and initial phase modulo the output step.
// With at most 2*10^13 + 1 parent cells and m <= 10^12, all products fit i128.
fn floor_sum(mut count: i128, mut m: i128, mut a: i128, mut b: i128) -> i128 {
    let mut result = 0;
    loop {
        result += count * (count - 1) / 2 * a.div_euclid(m);
        result += count * b.div_euclid(m);
        a = a.rem_euclid(m);
        b = b.rem_euclid(m);
        let top = a * count + b;
        if top < m {
            return result;
        }
        count = top / m;
        b = top % m;
        std::mem::swap(&mut a, &mut m);
    }
}

fn compatible_grid(lo: i128, hi: i128, step: i128, n: i128, unit: i128, tol: i128) -> bool {
    if tol < 0 {
        return false;
    }
    // One observation needs two attainable values. With multiple
    // observations even a single target sum can have many permutations.
    let required = if n == 1 { 2 } else { 1 };
    let radius = n * tol;
    let width = 2 * radius + 1;
    if width >= required * unit {
        return true;
    }
    if width <= (required - 1) * unit {
        return false;
    }
    // Each closed interval now contains either required or required-1
    // multiples of unit. Count those multiples over the actual parent grid.
    let count = (hi - lo) / step + 1;
    let a = (step * n).rem_euclid(unit);
    let b = (lo * n).rem_euclid(unit);
    let right = floor_sum(count, unit, a, b + radius);
    let left = floor_sum(count, unit, a, b - radius - 1);
    right - left == required * count
}

impl MeanPlan {
    pub fn new(c: &StudyConfig) -> Result<Self> {
        let groups = c.int("groups")?;
        let rows = groups
            .checked_mul(c.count)
            .filter(|n| (1..=100_000).contains(n))
            .ok_or("Use 1 to 100,000 observations across all groups")?;
        let by_row = c.text("scope")? == "row";
        let draws = if by_row { rows } else { groups };
        let d = c.int("mean_decimals")?;
        if d > 9 {
            return Err("Mean decimals must be between 0 and 9".into());
        }
        let d = d as u32;
        let (l, h) = (c.text("mean_low")?, c.text("mean_high")?);
        let lo = fixed(l, "Lowest mean")?;
        let hi = fixed(h, "Highest mean")?;
        let step = FIXED / 10_i128.pow(d);
        if lo >= hi || lo % step != 0 || hi % step != 0 {
            return Err("Provide increasing mean bounds that lie on the mean decimal grid".into());
        }
        let mut parent = Config {
            lower: l.into(),
            upper: h.into(),
            count: draws,
            decimals: d,
            ..Default::default()
        };
        if c.text("mean_law")? == "normal" {
            parent.distribution = Kind::Normal;
            parent.mean = fixed_string((lo + hi) / 2, 12);
            parent.radius = fixed_string((hi - lo) / 2, 12);
            parent.sd = c.text("mean_sd")?.into();
        }
        let means = Model::new(parent)?;
        if by_row && !c.text("tolerance")?.is_empty() {
            return Err("An observation-specific mean cannot also be a group target".into());
        }
        if !by_row && !c.text("tolerance")?.is_empty() {
            let tol = fixed(c.text("tolerance")?, "Mean tolerance")?;
            let n = c.count as i128;
            let out_step = FIXED / 10_i128.pow(c.decimals);
            if !compatible_grid(lo, hi, step, n, out_step, tol) {
                return Err("At least one possible mean leaves too few attainable outcomes. Increase output precision, change group size or allow a larger tolerance.".into());
            }
        }
        // A center on the output grid can be more concentrated than two
        // fractional endpoints. Reject a collapsed interior law up front.
        // Both grids are decimal, so the coarser grid is a subset of the finer.
        let out_step = FIXED / 10_i128.pow(c.decimals);
        let aligned = -(-lo).div_euclid(out_step) * out_step;
        if aligned > lo && aligned < hi && step < out_step {
            response(c, &fixed_string(aligned, 12), by_row)?;
        }
        let first = response(c, l, by_row)?;
        let last = response(c, h, by_row)?;
        if c.text("response")? == "poisson"
            && (last.grid.hi as usize + 1).saturating_mul(draws) > 30_000_000
        {
            return Err("Too many distinct Poisson rate tables. Reduce the maximum mean or the number of mean draws.".into());
        }
        // The unconditional inverse CDF consumes 52 physical bits per
        // observation. For a uniform response the number of grid points can
        // vary with the center. Use the smallest possible grid as a bound.
        // A conditional path depends on the actual center and may save bits.
        let bits_per_value = if c.text("response")? == "uniform" {
            let cells = if step >= out_step {
                first.grid.hi - first.grid.lo + 1
            } else {
                (2 * fixed(c.text("radius")?, "Radius")? / out_step).max(2) as i64
            };
            u64::from(64 - ((cells - 1) as u64).leading_zeros())
        } else {
            52
        };
        let response_bits = if c.text("tolerance")?.is_empty() {
            bits_per_value * rows as u64
        } else {
            // A two-value fixed sum shuffles all n positions. A half-path
            // shuffles n-1 and draws at least one 52-bit decision. Every other
            // path draws at least n-1 values. This bound holds for every center.
            let shuffle = (2..=c.count)
                .map(|k| u64::from(64 - ((k - 1) as u64).leading_zeros()))
                .sum::<u64>();
            let prefix = (c.count - 1) as u64 * bits_per_value;
            shuffle.min(prefix).max(1) * groups as u64
        };
        let minimum_bits = means.minimum_bits() + response_bits;
        let bits =
            first.minimum_bits().max(last.minimum_bits()) * (draws as u64) + means.minimum_bits();
        let estimate_bytes = ((bits as f64
            * if c.text("tolerance")?.is_empty() {
                1.45
            } else {
                3.0
            }
            / 8.0)
            .ceil() as usize
            + 512)
            .clamp(2048, 524288);
        let scope = if by_row {
            "A fresh mean is drawn for each observation. The marginal distribution is a mixture."
        } else {
            "Each group draws its own mean. Observations in a group share that random parameter and may be correlated."
        };
        let rule = if c.text("tolerance")?.is_empty() {
            "Sample means are free to fluctuate."
        } else {
            "Each group is sampled conditional on its mean tolerance."
        };
        let layout = Layout {
            columns: [
                "group",
                "observation",
                "mean_parameter",
                "value",
                "sample_mean",
            ]
            .map(String::from)
            .into(),
            rows,
            description: format!(
                "{scope} {rule} Repeated means are allowed. Sample means are rounded to 15 decimal places."
            ),
            minimum_bits,
            estimate_bytes,
        };
        Ok(Self {
            cfg: c.clone(),
            groups,
            by_row,
            means,
            layout,
        })
    }
    pub fn preview(&self) -> Layout {
        self.layout.clone()
    }
    pub fn draw(&self, r: &mut impl Bits) -> Result<Rows> {
        let centers = self
            .means
            .sample(r)?
            .values
            .into_iter()
            .map(|x| format_units(x, self.means.config.decimals))
            .collect::<Vec<_>>();
        let mut rows = Vec::with_capacity(self.layout.rows);
        let c = &self.cfg;
        for g in 0..self.groups {
            let index = |i: usize| if self.by_row { g * c.count + i } else { g };
            let values = if self.by_row {
                (0..c.count)
                    .map(|i| Ok(response(c, &centers[index(i)], true)?.sample(r)?.values[0]))
                    .collect::<Result<Vec<_>>>()?
            } else {
                response(c, &centers[g], false)?.sample(r)?.values
            };
            let avg = group_average(&values, c.decimals);
            for (i, v) in values.into_iter().enumerate() {
                rows.push(vec![
                    (g + 1).to_string(),
                    (i + 1).to_string(),
                    centers[index(i)].clone(),
                    format_units(v, c.decimals),
                    avg.clone(),
                ]);
            }
        }
        Ok(rows)
    }
    pub fn validate(&self, rows: &[Vec<String>]) -> Result<()> {
        let c = &self.cfg;
        if rows.len() != self.layout.rows || rows.iter().any(|row| row.len() != 5) {
            return Err("Incorrect random-means table dimensions".into());
        }
        for (g, block) in rows.chunks_exact(c.count).enumerate() {
            let mut values = Vec::with_capacity(c.count);
            for (i, row) in block.iter().enumerate() {
                let mid = grid_units(&row[2], self.means.config.decimals)?;
                if row[0] != (g + 1).to_string()
                    || row[1] != (i + 1).to_string()
                    || !(self.means.grid.lo..=self.means.grid.hi).contains(&mid)
                    || (!self.by_row && row[2] != block[0][2])
                {
                    return Err("Inconsistent index or latent mean".into());
                }
                let x = grid_units(&row[3], c.decimals)?;
                if self.by_row {
                    summarize(&response(c, &row[2], true)?, &[x])?;
                }
                values.push(x);
            }
            if !self.by_row {
                summarize(&response(c, &block[0][2], false)?, &values)?;
            }
            let avg = group_average(&values, c.decimals);
            if block.iter().any(|r| r[4] != avg) {
                return Err("Group sample mean does not match the reported values".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finite_range_and_incompatible_extension() {
        assert!(compatible_grid(20, 40, 10, 3, 100, 14));
        assert!(!compatible_grid(20, 50, 10, 3, 100, 14));
        assert!(compatible_grid(-40, -20, 10, 3, 100, 14));
        assert!(!compatible_grid(-50, -20, 10, 3, 100, 14));
        assert!(compatible_grid(
            -10_000_000_000_000,
            10_000_000_000_000,
            1,
            10,
            10,
            0
        ));
        assert!(!compatible_grid(
            -10_000_000_000_000,
            10_000_000_000_000,
            1,
            9,
            10,
            0
        ));
    }
    #[test]
    fn grid_test_agrees_with_explicit_enumeration() {
        for n in 1_i128..=7 {
            for unit in [1_i128, 2, 5, 10, 19, 100] {
                for step in [1, 2, 3, 10, 35] {
                    for lo in [-55, -6, 0, 1, 4, 9] {
                        for size in [2, 3, 5, 17] {
                            let hi = lo + (size - 1) * step;
                            for tol in 0..=20 {
                                let brute = (0..size).all(|i| {
                                    let phase = (lo + i * step) * n;
                                    let start = -(-(phase - n * tol)).div_euclid(unit);
                                    let end = (phase + n * tol).div_euclid(unit);
                                    end - start + 1 >= if n == 1 { 2 } else { 1 }
                                });
                                assert_eq!(compatible_grid(lo, hi, step, n, unit, tol), brute);
                            }
                        }
                    }
                }
            }
        }
    }
}
