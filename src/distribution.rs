use crate::{
    Result,
    config::{Bounds, Config, FIXED, Kind},
    stream::Bits,
};

pub struct Model {
    pub config: Config,
    pub grid: Bounds,
    table: Vec<f64>,
    masses: Vec<f64>,
    width: f64,
    pub peak_mass: f64,
    // Used only to propose constrained samples. CDF, preview and
    // summaries exposed to callers remain those of the requested model.
    proposal: Option<Box<Model>>,
    // Nonzero only inside a proposal over multiple admissible totals.
    total_tilt: f64,
}

pub struct Sample {
    pub values: Vec<i64>,
    pub attempts: usize,
}

const QUANTILES: u64 = 1 << 52;

/// A strictly ordered split at a cell boundary for concentrated laws.
/// A side confined to one cell requires no bits to sample conditionally.
struct CellSplit {
    cut: u64,
    low: Option<i64>,
    high: Option<i64>,
}

/// A monotone path through all possible counts of upper-side draws.
/// Weights are Binomial(n-1, P(upper)) masses divided by their maximum.
struct HalfPath {
    distance: i64,
    split: Option<CellSplit>,
    weights: Vec<f64>,
    envelope: f64,
}

/// Probability of rounding into one of the grid cells lo..=hi.
/// Boundaries are expressed in 2 * FIXED units until after centering.
fn interval(kind: Kind, g: &Bounds, lo: i64, hi: i64) -> f64 {
    let step = FIXED / i128::from(g.scale);
    let a = (2 * i128::from(lo) - 1) * step;
    let b = (2 * i128::from(hi) + 1) * step;
    match kind {
        Kind::Normal => {
            let sd2 = (2 * g.sd_fixed) as f64;
            let h = (b - a) as f64 / (2.0 * sd2);
            if h <= 1e-3 {
                // Integral of the normal density from z-h to z+h. Using its
                // even Taylor terms avoids subtracting almost equal CDFs.
                let z = (a + b - 2 * g.target2) as f64 / (2.0 * sd2);
                if z.abs() <= 12.0 {
                    let u = z * z;
                    let h2 = h * h;
                    let correction =
                        1.0 + h2 * ((u - 1.0) / 6.0 + h2 * (u * u - 6.0 * u + 3.0) / 120.0);
                    return h
                        * (2.0 / std::f64::consts::PI).sqrt()
                        * libm::exp(-0.5 * u)
                        * correction;
                }
            }
            let left = (a - g.target2) as f64 / (sd2 * std::f64::consts::SQRT_2);
            let right = (b - g.target2) as f64 / (sd2 * std::f64::consts::SQRT_2);
            0.5 * if left >= 0.0 {
                libm::erfc(left) - libm::erfc(right)
            } else if right <= 0.0 {
                libm::erfc(-right) - libm::erfc(-left)
            } else {
                libm::erf(right) - libm::erf(left)
            }
        }
        Kind::Exponential => {
            let a = a.max(0);
            let mu2 = g.target2 as f64;
            libm::exp(-(a as f64) / mu2) * -libm::expm1(-((b - a) as f64) / mu2)
        }
        _ => 0.0,
    }
}

/// The prefix table and weights share one compensated normalization. In
/// particular, a final zero-mass tail cannot receive a phantom CDF interval.
fn normalize(masses: &mut [f64]) -> Result<Vec<f64>> {
    let mut table = Vec::with_capacity(masses.len());
    let mut total = 0.0;
    let mut correction = 0.0;
    for &p in masses.iter() {
        if p != 0.0 {
            let y = p - correction;
            let s = total + y;
            correction = (s - total) - y;
            total = s;
        }
        table.push(total);
    }
    if !total.is_finite() || total <= 0.0 {
        return Err("Cannot normalize the probability table.".into());
    }
    let mut previous = 0.0_f64;
    for (p, v) in masses.iter_mut().zip(&mut table) {
        *p /= total;
        *v = (*v / total).max(previous).min(1.0);
        previous = *v;
    }
    Ok(table)
}

/// The minimum is a necessary budget for one successful attempt. The
/// estimate only sizes the initial read and may grow through refills.
#[derive(Clone, Copy)]
struct BitCost {
    minimum: u64,
    estimate: f64,
}

impl BitCost {
    fn fixed(n: u64) -> Self {
        Self {
            minimum: n,
            estimate: n as f64,
        }
    }
    fn below(size: u64) -> Self {
        let k = u64::BITS - (size - 1).leading_zeros();
        Self {
            minimum: u64::from(k),
            estimate: f64::from(k) * (1_u64 << k) as f64 / size as f64,
        }
    }
    fn plus(self, other: Self) -> Self {
        Self {
            minimum: self.minimum + other.minimum,
            estimate: self.estimate + other.estimate,
        }
    }
    fn times(self, n: usize) -> Self {
        Self {
            minimum: self.minimum * n as u64,
            estimate: self.estimate * n as f64,
        }
    }
    fn shuffle(n: usize) -> Self {
        (2..=n).fold(Self::fixed(0), |sum, k| sum.plus(Self::below(k as u64)))
    }
    fn attempts(mut self, count: f64) -> Self {
        self.estimate *= count;
        self
    }
}

impl Model {
    pub fn new(config: Config) -> Result<Self> {
        let grid = config.bounds()?;
        let kind = config.distribution;
        let (lo, hi) = (grid.lo, grid.hi);
        let mut width = 1.0;
        let mut table = vec![];
        let mut masses = vec![];
        let mut peak = lo;
        match kind {
            Kind::Uniform => {}
            Kind::Normal | Kind::Exponential => {
                width = interval(kind, &grid, lo, hi);
                if !width.is_finite() || width <= 0.0 {
                    return Err(
                        "Interval probability is too small at this precision. Widen the interval."
                            .into(),
                    );
                }
                if kind == Kind::Normal {
                    let step = FIXED / i128::from(grid.scale);
                    peak = ((grid.target2 + step).div_euclid(2 * step) as i64).clamp(lo, hi);
                } else {
                    peak = (lo + 1).min(hi);
                }
            }
            Kind::Binomial | Kind::Poisson => {
                let trials = config.trials as i128;
                let n = trials as f64;
                let poisson = kind == Kind::Poisson;
                let odds = if poisson {
                    0.0
                } else {
                    // Avoid cancellation for success probabilities near one.
                    grid.target2 as f64 / (2 * trials * FIXED - grid.target2) as f64
                };
                peak = if poisson {
                    (grid.target2 / (2 * FIXED)) as i64
                } else {
                    ((trials + 1) * grid.target2 / (2 * trials * FIXED)) as i64
                }
                .clamp(lo, hi);
                let ratio = |k: i64| {
                    if poisson {
                        grid.mu / k as f64
                    } else {
                        (n + 1.0 - k as f64) * odds / (k as f64)
                    }
                };
                // Normalize around the mode to avoid factorial overflow and small-tail underflow.
                masses = vec![0.; (hi - lo + 1) as usize];
                masses[(peak - lo) as usize] = 1.;
                for k in peak + 1..=hi {
                    let i = (k - lo) as usize;
                    masses[i] = masses[i - 1] * ratio(k);
                }
                for k in (lo..peak).rev() {
                    let i = (k - lo) as usize;
                    masses[i] = masses[i + 1] / ratio(k + 1);
                }
                table = normalize(&mut masses)?;
            }
        }
        let mut m = Self {
            config,
            grid,
            table,
            masses,
            width,
            peak_mass: 0.0,
            proposal: None,
            total_tilt: 0.0,
        };
        m.peak_mass = if kind == Kind::Uniform {
            1.0 / (hi - lo + 1) as f64
        } else {
            ((peak - 2).max(lo)..=(peak + 2).min(hi))
                .map(|k| m.mass(k))
                .fold(0.0, f64::max)
        };
        if !m.peak_mass.is_finite() || m.peak_mass <= 0.0 || m.peak_mass >= 1.0 - 1.0e-14 {
            return Err("Only one outcome has resolvable probability. Increase precision or adjust the distribution.".into());
        }
        m.check_effective_support()?;
        m.proposal = m.conditioned_proposal()?.map(Box::new);
        if m.config.source == crate::config::Source::Microphone
            && m.minimum_bits() > crate::physical::MIC_BUDGET as u64 * 8
        {
            return Err("Microphone-only capture would take too long. Reduce the count or include the camera.".into());
        }
        Ok(m)
    }

    fn uniform_grid(&self) -> bool {
        self.config.distribution == Kind::Uniform && self.table.is_empty()
    }

    /// On sum(x_i) == T exponential tilting multiplies every tuple by
    /// exp(lambda*T)/Z^n. A range of T therefore needs the reverse factor,
    /// applied by draw_total or accept_total. Never apply the tilt alone.
    fn conditioned_proposal(&self) -> Result<Option<Self>> {
        let Some((a, b)) = self.grid.sum else {
            return Ok(None);
        };
        if self.exact_pair().is_some() {
            return Ok(None);
        }
        let n = self.config.count as i128;
        let lo = i128::from(self.grid.lo);
        let hi = i128::from(self.grid.hi);
        let first = lo.max(a - (n - 1) * hi);
        let last = hi.min(b - (n - 1) * lo);
        // Never crop a tail to fit this optimization. Every feasible cell
        // must be in the table, otherwise use the original sampler.
        if last - first + 1 > 8192 {
            return Ok(None);
        }
        let mut masses: Vec<f64> = (first..=last).map(|k| self.mass(k as i64)).collect();
        let norm = masses.iter().sum::<f64>();
        if !norm.is_finite() || norm <= 0.0 {
            return Err("No representable mass at the specified sum. Increase tolerance.".into());
        }
        let mean = masses
            .iter()
            .enumerate()
            .map(|(i, &p)| i as f64 * p)
            .sum::<f64>()
            / norm;
        let variance = masses
            .iter()
            .enumerate()
            .map(|(i, &p)| (i as f64 - mean).powi(2) * p)
            .sum::<f64>()
            / norm;
        let center = mean.clamp(
            (a - n * first) as f64 / n as f64,
            (b - n * first) as f64 / n as f64,
        );
        if (center - mean).powi(2) * n as f64 <= 4.0 * variance {
            return Ok(None);
        }
        let logs: Vec<f64> = masses.iter().map(|p| p.ln()).collect();
        // Translate in grid units, then subtract the largest log-weight
        // before exponentiation. The weighted mean increases with lambda.
        let evaluate = |lambda: f64, out: &mut [f64]| -> f64 {
            let mut max = f64::NEG_INFINITY;
            for (i, (v, log_p)) in out.iter_mut().zip(&logs).enumerate() {
                *v = log_p + lambda * (i as f64 - center);
                max = max.max(*v);
            }
            let mut slope = 0.0;
            for (i, p) in out.iter_mut().enumerate() {
                *p = libm::exp(*p - max);
                slope += *p * (i as f64 - center);
            }
            slope
        };
        let (mut l, mut h) = (-1536.0, 1536.0);
        if evaluate(l, &mut masses) >= 0.0 || evaluate(h, &mut masses) <= 0.0 {
            return Err(
                "Requested sum is outside the numerical support. Adjust precision or tolerance."
                    .into(),
            );
        }
        for _ in 0..72 {
            let mid = 0.5 * (l + h);
            if evaluate(mid, &mut masses) < 0.0 {
                l = mid;
            } else {
                h = mid;
            }
        }
        let lambda = 0.5 * (l + h);
        evaluate(lambda, &mut masses);
        let table = normalize(&mut masses)?;
        let mut peak_mass = 0.0_f64;
        for (&p, log_p) in masses.iter().zip(&logs) {
            if !p.is_finite() || (p == 0.0 && log_p.is_finite()) {
                return Err(
                    "Conditional weights exceed numerical precision. Increase tolerance.".into(),
                );
            }
            peak_mass = peak_mass.max(p);
        }
        if peak_mass >= 1.0 - 1e-14 {
            return Err(
                "The mean constraint concentrates too much probability. Increase tolerance.".into(),
            );
        }
        let mut grid = self.config.bounds()?;
        grid.lo = first as i64;
        grid.hi = last as i64;
        let proposal = Self {
            config: self.config.clone(),
            grid,
            table,
            masses,
            width: 1.0,
            peak_mass,
            proposal: None,
            total_tilt: if a == b { 0.0 } else { lambda },
        };
        proposal.check_effective_support()?;
        Ok(Some(proposal))
    }

    // Sum of reverse weights, with the largest equal to one. This affects
    // only the choice of rejection strategy and the initial source request.
    fn effective_width(&self, width: i128) -> f64 {
        let t = self.total_tilt.abs();
        if t == 0.0 {
            return width as f64;
        }
        (libm::expm1(-t * width as f64) / libm::expm1(-t)).clamp(1.0, width as f64)
    }

    /// Bernoulli(exp(-z)). Split off powers of two so even a weight far
    /// below the smallest positive float is not silently rounded to zero.
    /// The residual probability is in [1/2, 1].
    fn exponential_coin(r: &mut impl Bits, z: f64) -> Result<bool> {
        if z == 0.0 {
            return Ok(true);
        }
        let log2 = std::f64::consts::LN_2;
        let mut zeros = (z / log2).floor() as u64;
        let residual = (zeros as f64).mul_add(-log2, z).max(0.0);
        while zeros > 0 {
            let take = zeros.min(64);
            if r.bits(take as u32)? != 0 {
                return Ok(false);
            }
            zeros -= take;
        }
        Ok(r.open()? < libm::exp(-residual))
    }

    fn accept_total(&self, r: &mut impl Bits, sum: i128, a: i128, b: i128) -> Result<bool> {
        let distance = if self.total_tilt < 0.0 {
            b - sum
        } else {
            sum - a
        };
        Self::exponential_coin(r, self.total_tilt.abs() * distance as f64)
    }

    fn total_block(&self, width: i128) -> u64 {
        let t = self.total_tilt.abs();
        if t == 0.0 {
            return width as u64;
        }
        ((std::f64::consts::LN_2 / t).ceil() as u64).clamp(1, width as u64)
    }

    // For t=|lambda|, L=ceil(ln(2)/t), propose distance d=kL+j with
    // geometric block k and uniform offset j. Its mass 2^(-k-1)/L times
    // exp(-td + k ln(2)) is proportional to exp(-td). The first L values
    // have weights above 1/2, so each proposal succeeds with probability
    // at least 1/4. If the entire interval fits, omit the block draw.
    fn draw_total(&self, r: &mut impl Bits, a: i128, width: i128) -> Result<i128> {
        let block = self.total_block(width);
        let t = self.total_tilt.abs();
        let spill = (block as f64).mul_add(t, -std::f64::consts::LN_2).max(0.0);
        'retry: for _ in 0..4096 {
            let mut k = 0_u64;
            if block < width as u64 {
                while r.bits(1)? != 0 {
                    k += 1;
                    if k >= 256 {
                        return Err(
                            "Too many consecutive identical bits when selecting a total".into()
                        );
                    }
                    if k * block >= width as u64 {
                        continue 'retry;
                    }
                }
            }
            let j = r.below(block)?;
            let d = i128::from(k * block + j);
            if d < width && Self::exponential_coin(r, (k as f64).mul_add(spill, j as f64 * t))? {
                return Ok(if self.total_tilt < 0.0 {
                    a + width - 1 - d
                } else {
                    a + d
                });
            }
        }
        Err("Too many rejected sum proposals. Sampling stopped.".into())
    }

    fn check_effective_support(&self) -> Result<()> {
        let Some((a, b)) = self.grid.sum else {
            return Ok(());
        };
        // Uniform sampling uses integer rejection, so its entire grid is
        // reachable and Config::bounds already checked its sum constraint.
        if self.uniform_grid() {
            return Ok(());
        }
        // Bits::open draws the midpoints (j + 1/2) / 2^52. A nominal support
        // can include tails far outside the range of the inverse CDF.
        let edge = f64::EPSILON / 2.0;
        let n = self.config.count as i128;
        let min_sum = n * i128::from(self.quantile(edge));
        let max_sum = n * i128::from(self.quantile(1.0 - edge));
        let first = a.max(min_sum);
        let last = b.min(max_sum);
        if first > last || (first == last && (n == 1 || first == min_sum || last == max_sum)) {
            return Err("Fewer than two outcomes can meet the mean constraint. Increase precision or tolerance.".into());
        }
        // Given the exact sum n*k, alternatives to the all-k tuple need at
        // least two non-k draws. A union bound on pairs gives an upper bound
        // on their *conditional* probability after division by P(all k).
        // Use a margin for rounding and the same cutoff as the single draw.
        if a == b && a % n == 0 {
            let p_other = 1.0 - self.mass((a / n) as i64) + 16.0 * f64::EPSILON;
            let n = n as f64;
            let alternatives = 0.5 * n * (n - 1.0) * p_other * p_other;
            let all_equal = 1.0 - n * p_other;
            if alternatives <= 1e-14 * all_equal {
                return Err(
                    "The mean constraint would produce an almost constant batch. Increase precision or tolerance.".into(),
                );
            }
        }
        Ok(())
    }
    pub fn cdf(&self, k: i64) -> f64 {
        let b = &self.grid;
        if k < b.lo {
            return 0.0;
        }
        if k >= b.hi {
            return 1.0;
        }
        if !self.table.is_empty() {
            return self.table[(k - b.lo) as usize];
        }
        match self.config.distribution {
            Kind::Uniform => (k - b.lo + 1) as f64 / (b.hi - b.lo + 1) as f64,
            Kind::Normal | Kind::Exponential => {
                (interval(self.config.distribution, b, b.lo, k) / self.width).clamp(0.0, 1.0)
            }
            _ => unreachable!("discrete CDF always stored"),
        }
    }
    pub fn mass(&self, k: i64) -> f64 {
        let b = &self.grid;
        if k < b.lo || k > b.hi {
            return 0.0;
        }
        if !self.masses.is_empty() {
            return self.masses[(k - b.lo) as usize];
        }
        match self.config.distribution {
            Kind::Uniform => 1.0 / (b.hi - b.lo + 1) as f64,
            Kind::Normal | Kind::Exponential => {
                (interval(self.config.distribution, b, k, k) / self.width).clamp(0.0, 1.0)
            }
            _ => unreachable!("discrete masses always stored"),
        }
    }
    fn one(&self, r: &mut impl Bits) -> Result<i64> {
        let (a, b) = (self.grid.lo, self.grid.hi);
        if self.uniform_grid() {
            return Ok(a + r.below((b - a + 1) as u64)? as i64);
        }
        Ok(self.quantile(r.open()?))
    }

    fn cell_split(&self) -> Option<CellSplit> {
        let median = self.quantile(0.5);
        let left = self.cdf(median - 1);
        let right = self.cdf(median);
        let boundary = if left > 1.0 - right { left } else { right };
        // Count exactly the open-interval midpoints strictly below the CDF.
        let cut = (boundary * QUANTILES as f64 - 0.5).ceil() as u64;
        if cut == 0 || cut >= QUANTILES {
            return None;
        }
        let value = |j: u64| self.quantile((j as f64 + 0.5) / QUANTILES as f64);
        let lo = value(0);
        let hi = value(QUANTILES - 1);
        let l = value(cut - 1);
        let h = value(cut);
        (l < h).then_some(CellSplit {
            cut,
            low: (lo == l).then_some(lo),
            high: (hi == h).then_some(hi),
        })
    }

    fn half_path(&self, width: i128) -> Option<HalfPath> {
        let m = self.config.count - 1;
        if m < 4 {
            return None;
        }
        // Between the two quantiles is probability at least 1/2. The
        // inclusive cell count times peak_mass must cover that probability.
        // Leave a margin for numerical errors and check each pair below.
        let distance = if self.uniform_grid() {
            (self.grid.hi - self.grid.lo + 1) / 2
        } else {
            (0.499 / self.peak_mass).floor() as i64
        };
        // A mass above one half can make two half-quantiles identical.
        // Move the split to the nearest CDF jump and use its actual odds.
        let split = if distance < 1 {
            Some(self.cell_split()?)
        } else {
            None
        };
        let distance = distance.max(1);
        // For a unimodal PMF evaluated on integer points spaced by at least
        // D, the sum is at most p_max + (1-p_max)/D. Keep the largest point.
        // Each other point can be charged to D disjoint cells toward the
        // largest, all of which have at least that point's mass.
        let envelope = (self.peak_mass + (1.0 - self.peak_mass) / distance as f64) * (1.0 + 1e-9);
        let mut weights = vec![0.0; m + 1];
        let low = split.as_ref().map_or(QUANTILES / 2, |s| s.cut);
        let high = QUANTILES - low;
        let mode = ((m as u128 + 1) * u128::from(high) / u128::from(QUANTILES)) as usize;
        weights[mode] = 1.0;
        for j in (0..mode).rev() {
            weights[j] =
                weights[j + 1] * ((j + 1) as f64 * low as f64) / ((m - j) as f64 * high as f64);
        }
        for k in mode + 1..=m {
            weights[k] =
                weights[k - 1] * ((m + 1 - k) as f64 * high as f64) / (k as f64 * low as f64);
        }
        // Compare exact rejection constants before reading any random data.
        let cost = envelope / weights.iter().sum::<f64>();
        if cost >= self.peak_mass || cost * self.effective_width(width) >= 1.0 {
            return None;
        }
        Some(HalfPath {
            distance,
            split,
            weights,
            envelope,
        })
    }

    fn half_pair(&self, r: &mut impl Bits, path: &HalfPath) -> Result<(i64, i64)> {
        if let Some(s) = &path.split {
            let value = |j: u64| self.quantile((j as f64 + 0.5) / QUANTILES as f64);
            let lo = match s.low {
                Some(k) => k,
                None => value(r.below(s.cut)?),
            };
            let hi = match s.high {
                Some(k) => k,
                None => value(s.cut + r.below(QUANTILES - s.cut)?),
            };
            return Ok((lo, hi));
        }
        if self.uniform_grid() {
            let lo = self.grid.lo;
            let size = self.grid.hi - lo + 1;
            // Splitting 2*size equal-probability cells works for odd sizes too.
            let j = r.below(size as u64)? as i64;
            return Ok((lo + j / 2, lo + (j + size) / 2));
        }
        let u = (r.bits(51)? as f64 + 0.5) / QUANTILES as f64;
        Ok((self.quantile(u), self.quantile(u + 0.5)))
    }

    fn shuffle(values: &mut [i64], r: &mut impl Bits) -> Result<()> {
        for j in (1..values.len()).rev() {
            values.swap(j, r.below((j + 1) as u64)? as usize);
        }
        Ok(())
    }

    /// With two consecutive possible values and an exact sum, every
    /// admissible tuple has the same number of each value and the same mass.
    fn exact_pair(&self) -> Option<(i64, usize)> {
        let (a, b) = self.grid.sum?;
        if a != b {
            return None;
        }
        let n = self.config.count as i128;
        let lo = i128::from(self.grid.lo);
        let hi = i128::from(self.grid.hi);
        // A cell outside this range cannot occur with the required sum.
        let first = lo.max(a - (n - 1) * hi);
        let last = hi.min(a - (n - 1) * lo);
        if last != first + 1 {
            return None;
        }
        let high_count = a - n * first;
        (0 < high_count && high_count < n).then_some((first as i64, high_count as usize))
    }

    fn sample_path(
        &self,
        r: &mut impl Bits,
        a: i128,
        width: i128,
        path: HalfPath,
    ) -> Result<Sample> {
        let n = self.config.count;
        let mut pairs = Vec::with_capacity(n - 1);
        for attempts in 1..=4096 {
            let target = self.draw_total(r, a, width)?;
            let mut prefix = 0_i128;
            pairs.clear();
            for _ in 1..n {
                let (lo, hi) = self.half_pair(r, &path)?;
                if hi - lo < path.distance {
                    return Err(
                        "Numerically unstable quantile interval. Conditional sampling stopped."
                            .into(),
                    );
                }
                prefix += i128::from(lo);
                pairs.push((lo, hi));
            }
            // Given k, taking k upper values and randomly permuting the prefix
            // is equivalent to independent side choices conditioned on k.
            // Weight each k by its binomial probability and the PMF of the
            // required final value. One uniform draw chooses k or rejects.
            let pick = r.open()? * path.envelope;
            let mut total = 0.0;
            let mut chosen = None;
            for (k, &weight) in path.weights.iter().enumerate() {
                let x = target - prefix;
                if (i128::from(self.grid.lo)..=i128::from(self.grid.hi)).contains(&x) {
                    total += weight * self.mass(x as i64);
                    if chosen.is_none() && pick < total {
                        chosen = Some((k, x as i64));
                    }
                }
                if let Some(&(lo, hi)) = pairs.get(k) {
                    prefix += i128::from(hi - lo);
                }
            }
            if !total.is_finite() || total > path.envelope {
                return Err(
                    "Conditional probability is outside its numerical bounds. Sampling stopped."
                        .into(),
                );
            }
            if let Some((k, last)) = chosen {
                let mut values = Vec::with_capacity(n);
                for (i, &(lo, hi)) in pairs.iter().enumerate() {
                    values.push(if i < k { hi } else { lo });
                }
                Self::shuffle(&mut values, r)?;
                values.push(last);
                return Ok(Sample { values, attempts });
            }
        }
        Err(
            "The mean constraint is too unlikely. Increase tolerance or reduce the batch size."
                .into(),
        )
    }
    pub fn sample(&self, r: &mut impl Bits) -> Result<Sample> {
        if let Some(proposal) = &self.proposal {
            return proposal.sample(r);
        }
        let n = self.config.count;
        if let Some((lo, high_count)) = self.exact_pair() {
            let mut values = vec![lo; n];
            values[..high_count].fill(lo + 1);
            Self::shuffle(&mut values, r)?;
            return Ok(Sample {
                values,
                attempts: 1,
            });
        }
        let mut values = Vec::with_capacity(n);
        let Some((a, b)) = self.grid.sum else {
            for _ in 0..n {
                values.push(self.one(r)?);
            }
            return Ok(Sample {
                values,
                attempts: 1,
            });
        };
        // For a narrow sum interval we propose a final sum and
        // accept its implied last entry with mass(x)/peak_mass. Every accepted
        // tuple has weight proportional to the original product of masses.
        let width = b - a + 1;
        if let Some(path) = self.half_path(width) {
            return self.sample_path(r, a, width, path);
        }
        let bridge = self.effective_width(width) * self.peak_mass <= 1.0;
        for attempts in 1..=4096 {
            values.clear();
            let mut prefix = 0_i128;
            let mut possible = true;
            for j in 0..n - 1 {
                let x = self.one(r)?;
                values.push(x);
                prefix += i128::from(x);
                let remain = (n - j - 1) as i128;
                if prefix + remain * i128::from(self.grid.lo) > b
                    || prefix + remain * i128::from(self.grid.hi) < a
                {
                    possible = false;
                    break;
                }
            }
            if !possible {
                continue;
            }
            let last = if bridge {
                let sum = self.draw_total(r, a, width)?;
                let x = sum - prefix;
                if x < i128::from(self.grid.lo) || x > i128::from(self.grid.hi) {
                    continue;
                }
                let x = x as i64;
                if !self.uniform_grid() {
                    let prob = self.mass(x) / self.peak_mass;
                    if prob > 1.0 + 1e-8 {
                        return Err(
                            "Insufficient numerical precision for conditional sampling.".into()
                        );
                    }
                    if r.open()? >= prob {
                        continue;
                    }
                }
                x
            } else {
                let x = self.one(r)?;
                let sum = prefix + i128::from(x);
                if !(a..=b).contains(&sum) || !self.accept_total(r, sum, a, b)? {
                    continue;
                }
                x
            };
            values.push(last);
            return Ok(Sample { values, attempts });
        }
        Err(
            "The mean constraint is too unlikely. Increase tolerance or reduce the batch size."
                .into(),
        )
    }

    fn bit_cost(&self) -> BitCost {
        if let Some(proposal) = &self.proposal {
            return proposal.bit_cost();
        }
        let n = self.config.count;
        let draw = if self.uniform_grid() {
            BitCost::below((self.grid.hi - self.grid.lo + 1) as u64)
        } else {
            BitCost::fixed(52)
        };
        let Some((a, b)) = self.grid.sum else {
            return draw.times(n);
        };
        if self.exact_pair().is_some() {
            return BitCost::shuffle(n);
        }
        let width = b - a + 1;
        let block = self.total_block(width);
        let mut target = BitCost::below(block);
        if self.total_tilt != 0.0 {
            let mut w = block as f64;
            if block < width as u64 {
                // A geometric block number takes one bit minimum, two on average.
                target.minimum += 1;
                target.estimate += 2.0;
                w *= 2.0;
            }
            // The favorable endpoint needs no extra coin.
            target.estimate =
                (target.estimate * w + 65.0 * (w - 1.0)) / self.effective_width(width);
        }
        if let Some(path) = self.half_path(width) {
            let pair = if let Some(s) = path.split {
                let mut pair = BitCost::fixed(0);
                if s.low.is_none() {
                    pair = pair.plus(BitCost::below(s.cut));
                }
                if s.high.is_none() {
                    pair = pair.plus(BitCost::below(QUANTILES - s.cut));
                }
                pair
            } else if self.uniform_grid() {
                draw
            } else {
                BitCost::fixed(51)
            };
            // Rejection can require more or fewer trials. Only the accepted
            // prefix needs a permutation.
            return pair
                .times(n - 1)
                .plus(target)
                .plus(BitCost::fixed(52))
                .attempts(3.0)
                .plus(BitCost::shuffle(n - 1));
        }
        if self.effective_width(width) * self.peak_mass <= 1.0 {
            let accept = BitCost::fixed(if self.uniform_grid() { 0 } else { 52 });
            return draw
                .times(n - 1)
                .plus(target)
                .plus(accept)
                .attempts(((n as f64).sqrt() / 2.0).clamp(1.0, 8.0));
        }
        let mut full = draw.times(n);
        if self.total_tilt != 0.0 {
            full.estimate += 65.0;
        }
        full
    }

    /// Necessary bit budget, before any random rejection or source failure.
    pub fn minimum_bits(&self) -> u64 {
        self.bit_cost().minimum
    }

    /// Initial chunk hint only. This value is neither a hard lower nor upper bound.
    pub fn estimate_bytes(&self) -> usize {
        let max = if self.config.source == crate::config::Source::Microphone {
            crate::physical::MIC_BUDGET
        } else {
            524288
        };
        ((self.bit_cost().estimate * 1.15 / 8.0).ceil() as usize + 512).clamp(2048, max)
    }
}

impl Model {
    fn quantile(&self, q: f64) -> i64 {
        let (mut lo, mut hi) = (self.grid.lo, self.grid.hi);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if q < self.cdf(mid) {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        lo
    }
    pub fn preview(&self) -> serde_json::Value {
        let (a, b) = if self.config.distribution == Kind::Uniform {
            (self.grid.lo, self.grid.hi)
        } else {
            (self.quantile(0.0005), self.quantile(0.9995))
        };
        let width = b - a + 1;
        let n = width.clamp(1, 30);
        let probabilities: Vec<f64> = (0..n)
            .map(|i| {
                let r = a + ((i + 1) * width + n - 1) / n - 1;
                let l = a + (i * width + n - 1) / n;
                self.cdf(r) - self.cdf(l - 1)
            })
            .collect();
        let h = if self.grid.sum.is_some() {
            None
        } else {
            Some(-self.peak_mass.log2())
        };
        let mut payload = serde_json::json!({"valid":true,"target":self.grid.target,
            "lower_units":self.grid.lo,"upper_units":self.grid.hi,"scale":self.grid.scale,
            "constrained":self.grid.sum.is_some(),"ideal_min_bits":h,
            "left":crate::config::format_units(a,self.config.decimals),
            "right":crate::config::format_units(b,self.config.decimals),
            "probabilities":probabilities});
        if self.config.distribution == Kind::Uniform {
            payload["choices"] = serde_json::json!(self.grid.hi - self.grid.lo + 1);
        }
        payload
    }
}
