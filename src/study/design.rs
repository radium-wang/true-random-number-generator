//! Randomization designs. All random choices go through Bits::below.
//! Structural validation checks feasibility of a table, never its provenance.
use super::types::{Layout, Rows, StudyConfig};
use crate::{Result, stream::Bits};
use std::collections::{BTreeMap, BTreeSet};

const MAX_ROWS: usize = 100_000;
const MAX_CELLS: usize = 300_000;
const MAX_PAYLOAD: usize = 31 * 1024 * 1024; // Leave 1 MiB for metadata.
const INVALID: &str = "The table does not match the selected design.";

fn check(ok: bool, message: &str) -> Result<()> {
    if ok { Ok(()) } else { Err(message.into()) }
}
fn arg<'a>(c: &'a StudyConfig, key: &str) -> Result<&'a str> {
    c.args
        .get(key)
        .map(String::as_str)
        .ok_or_else(|| format!("Missing parameter: {key}."))
}
fn number(s: &str, name: &str) -> Result<usize> {
    let s = s.trim();
    if s.bytes().all(|x| x.is_ascii_digit())
        && let Ok(v) = s.parse::<usize>()
        && v > 0
    {
        return Ok(v);
    }
    Err(format!("{name} must be a positive whole number."))
}
fn flag(c: &StudyConfig, key: &str) -> Result<bool> {
    match arg(c, key)?.trim() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(format!("{key} must be true or false.")),
    }
}
fn splits(value: &str) -> impl Iterator<Item = &str> {
    value
        .split([',', ':', '\u{ff0c}', '\u{ff1a}'])
        .map(str::trim)
}
fn safe(s: &str) -> Result<&str> {
    let t = s.trim();
    check(
        !t.is_empty()
            && s.len() <= 100
            && !s.chars().any(|c| {
                c.is_control()
                    || matches!(c,
            '\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')
            })
            && !t.starts_with([
                '=', '+', '-', '@', '\u{ff1d}', '\u{ff0b}', '\u{ff0d}', '\u{ff20}',
            ]),
        "Use nonempty IDs and labels of at most 100 bytes, without control characters or spreadsheet formula prefixes.",
    )?;
    Ok(t)
}
fn escaped(s: &str) -> usize {
    s.bytes()
        .map(|b| match b {
            b'"' | b'\\' | b'\n' | b'\r' | b'\t' => 2,
            0..=31 => 6,
            _ => 1,
        })
        .sum()
}
fn width(n: u64) -> u64 {
    u64::from(u64::BITS - (n - 1).leading_zeros())
}

#[derive(Default, Clone, Copy)]
struct Cost {
    min: u64,
    mean: f64,
}
impl Cost {
    fn add(&mut self, n: u64, reps: usize) {
        let bits = width(n);
        self.min += bits * reps as u64;
        self.mean += bits as f64 * 2f64.powi(bits as i32) / n as f64 * reps as f64;
    }
    fn sample(&mut self, n: usize, take: usize, reps: usize) {
        for i in 0..take {
            self.add((n - i) as u64, reps);
        }
    }
}

// A sparse forward Fisher-Yates shuffle only stores displaced positions. This
// also permits a small sample from a large numbered population or planned block.
fn sample(r: &mut impl Bits, n: usize, take: usize) -> Result<Vec<usize>> {
    let mut map = BTreeMap::new();
    let mut out = Vec::with_capacity(take);
    for i in 0..take {
        let j = i + r.below((n - i) as u64)? as usize;
        let x = map.remove(&i).unwrap_or(i);
        out.push(if i == j {
            x
        } else {
            map.insert(j, x).unwrap_or(j)
        });
    }
    Ok(out)
}
fn positions(items: &[String]) -> Result<BTreeMap<String, usize>> {
    let map = items
        .iter()
        .cloned()
        .enumerate()
        .map(|(i, s)| (s, i))
        .collect::<BTreeMap<_, _>>();
    check(
        map.len() == items.len(),
        "IDs and group or category labels must each be unique.",
    )?;
    Ok(map)
}

struct Frame {
    n: usize,
    ids: Vec<String>,
    index: BTreeMap<String, usize>,
    max_bytes: usize,
}
impl Frame {
    fn new(c: &StudyConfig, numbered: bool) -> Result<Self> {
        let raw = arg(c, "ids")?;
        let mut ids = Vec::new();
        if !raw.is_empty() {
            for line in raw.lines() {
                check(
                    ids.len() < MAX_ROWS,
                    "At most 100,000 custom IDs are supported.",
                )?;
                ids.push(safe(line)?.to_owned());
            }
        }
        let n = if numbered {
            check(
                ids.is_empty() || ids.len() == c.count,
                "Enter exactly one unique ID per row, or leave the entire list empty.",
            )?;
            c.count
        } else if ids.is_empty() {
            number(arg(c, "population")?, "Population")?
        } else {
            ids.len()
        };
        let max_bytes = ids
            .iter()
            .map(|s| escaped(s))
            .max()
            .unwrap_or_else(|| n.to_string().len());
        Ok(Self {
            n,
            index: positions(&ids)?,
            ids,
            max_bytes,
        })
    }
    fn id(&self, i: usize) -> String {
        self.ids
            .get(i)
            .cloned()
            .unwrap_or_else(|| (i + 1).to_string())
    }
    fn find(&self, s: &str) -> Result<usize> {
        if self.ids.is_empty() {
            if let Ok(i) = s.parse::<usize>()
                && i > 0
                && i <= self.n
                && s == i.to_string()
            {
                return Ok(i - 1);
            }
        } else if let Some(i) = self.index.get(s) {
            return Ok(*i);
        }
        Err("Unknown ID in the table.".into())
    }
}

struct Layer {
    label: String,
    members: Vec<usize>,
    len: usize,
}
impl Layer {
    fn at(&self, i: usize) -> usize {
        self.members.get(i).copied().unwrap_or(i)
    }
    fn contains(&self, i: usize) -> bool {
        self.members.is_empty() || self.members.binary_search(&i).is_ok()
    }
}
fn layers(c: &StudyConfig, n: usize) -> Result<Vec<Layer>> {
    let data = arg(c, "strata")?;
    if data.is_empty() {
        return Ok(vec![Layer {
            label: "All".to_owned(),
            members: vec![],
            len: n,
        }]);
    }
    check(
        n <= MAX_ROWS,
        "Stratification supports up to 100,000 labeled IDs.",
    )?;
    let mut order = BTreeMap::new();
    let mut out: Vec<Layer> = Vec::new();
    let mut count = 0;
    for (i, line) in data.lines().enumerate() {
        check(i < n, "Too many stratum labels.")?;
        let name = safe(line)?;
        let j = *order.entry(name).or_insert_with(|| {
            out.push(Layer {
                label: name.to_owned(),
                members: vec![],
                len: 0,
            });
            out.len() - 1
        });
        out[j].members.push(i);
        out[j].len += 1;
        count += 1;
    }
    check(
        count == n,
        "Enter one stratum label per ID in input order, or leave all strata empty.",
    )?;
    Ok(out)
}

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}
const RANGE: &str = "Weights are too large or too precise. Simplify their common ratio.";
// Convert decimal weights to one integer scale, reduce exactly, and only then
// impose the u64 bound required by Bits::below. Zero-weight categories stay empty.
pub(super) fn weights(raw: &str, integer: bool, expected: usize) -> Result<Vec<u64>> {
    let mut parts = Vec::new();
    let mut scale = 0;
    for s in splits(raw) {
        check(
            parts.len() < expected,
            "The number of weights must match the labels.",
        )?;
        let (a, b) = s.split_once('.').unwrap_or((s, ""));
        check(
            !(a.is_empty() && b.is_empty())
                && (!integer || !s.contains('.'))
                && a.bytes().chain(b.bytes()).all(|x| x.is_ascii_digit()),
            if integer {
                "Group ratios must be positive whole numbers."
            } else {
                "Use nonnegative decimal weights."
            },
        )?;
        let a = if a.is_empty() { "0" } else { a };
        let b = b.trim_end_matches('0');
        let v = format!("{a}{b}").parse::<u128>().map_err(|_| RANGE)?;
        check(!integer || v != 0, "Every group ratio must be positive.")?;
        check(b.len() <= 38, RANGE)?;
        parts.push((v, b.len() as u32));
        scale = scale.max(b.len() as u32);
    }
    check(
        parts.len() == expected,
        "The number of weights must match the labels.",
    )?;
    let mut w = Vec::with_capacity(expected);
    let mut divisor = 0;
    for (v, d) in parts {
        let x = v.checked_mul(10u128.pow(scale - d)).ok_or(RANGE)?;
        divisor = gcd(divisor, x);
        w.push(x);
    }
    check(
        w.iter().filter(|&&x| x > 0).count() >= 2,
        "Use at least two labels with positive weight.",
    )?;
    w.into_iter()
        .map(|x| u64::try_from(x / divisor).map_err(|_| RANGE.to_string()))
        .collect()
}

struct Groups {
    labels: Vec<String>,
    index: BTreeMap<String, usize>,
    mass: Vec<u64>,
    ends: Vec<u64>,
    total: u64,
}
impl Groups {
    fn new(c: &StudyConfig, allocation: bool) -> Result<Self> {
        let text = arg(c, "labels")?;
        let mut labels = Vec::new();
        let list: Box<dyn Iterator<Item = &str> + '_> = if text.contains('\n') {
            Box::new(text.lines())
        } else {
            Box::new(text.split([',', '\u{ff0c}']))
        };
        for s in list {
            check(labels.len() < MAX_ROWS, "Too many categories.")?;
            labels.push(safe(s)?.to_owned());
        }
        let index = positions(&labels)?;
        let mass = weights(
            arg(c, if allocation { "ratio" } else { "weights" })?,
            allocation,
            labels.len(),
        )?;
        let mut total = 0u64;
        let mut ends = Vec::new();
        for x in &mass {
            total = total.checked_add(*x).ok_or(RANGE)?;
            ends.push(total);
        }
        Ok(Self {
            labels,
            index,
            mass,
            ends,
            total,
        })
    }
    fn max_bytes(&self) -> usize {
        self.labels.iter().map(|x| escaped(x)).max().unwrap_or(0)
    }
    fn ticket(&self, t: u64) -> String {
        self.labels[self.ends.partition_point(|&x| x <= t)].clone()
    }
    fn draw(&self, r: &mut impl Bits) -> Result<String> {
        Ok(self.ticket(r.below(self.total)?))
    }
    fn group(&self, name: &str) -> Result<usize> {
        self.index
            .get(name)
            .copied()
            .filter(|&i| self.mass[i] > 0)
            .ok_or_else(|| "Unknown or zero-weight group.".into())
    }
    fn check_size(&self, size: usize) -> Result<()> {
        check(
            (size as u64).is_multiple_of(self.total),
            "The total or each block size must be a multiple of the sum of the reduced group ratios.",
        )
    }
    fn fixed(&self, r: &mut impl Bits, n: usize, k: usize) -> Result<Vec<String>> {
        let scale = n as u64 / self.total;
        Ok(sample(r, n, k)?
            .into_iter()
            .map(|x| self.ticket(x as u64 / scale))
            .collect())
    }
    fn verify_block<'a>(&self, n: usize, values: impl Iterator<Item = &'a str>) -> Result<()> {
        let scale = n as u64 / self.total;
        let mut seen = BTreeMap::new();
        for s in values {
            let j = self.group(s)?;
            let entry = seen.entry(j).or_insert(0u64);
            *entry += 1;
            check(
                *entry <= self.mass[j] * scale,
                "Group counts exceed the planned quota.",
            )?;
        }
        // When n slots have been filled, these upper bounds imply equality.
        Ok(())
    }
}

enum Scheme {
    Sample {
        frame: Frame,
        replace: bool,
        bootstrap: bool,
    },
    Stratified {
        frame: Frame,
        layers: Vec<Layer>,
    },
    Categorical(Groups),
    Allocation {
        frame: Frame,
        groups: Groups,
        balance: bool,
    },
    Blocked {
        frame: Frame,
        groups: Groups,
        layers: Vec<Layer>,
        blocks: Vec<usize>,
    },
    Factorial {
        levels: Vec<usize>,
        combinations: usize,
    },
    Lhs {
        places: usize,
        grid: u64,
    },
}

pub struct DesignPlan {
    layout: Layout,
    count: usize,
    scheme: Scheme,
}

fn size(rows: usize, cols: usize) -> Result<()> {
    check(
        (1..=MAX_ROWS).contains(&rows) && cols > 0 && cols <= MAX_CELLS / rows,
        "Reduce the design to at most 100,000 rows and 300,000 cells.",
    )
}
fn product(a: usize, b: usize) -> Result<usize> {
    a.checked_mul(b)
        .filter(|&x| x <= MAX_ROWS)
        .ok_or_else(|| "The design exceeds 100,000 rows.".into())
}
fn names(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|x| x.to_string()).collect()
}
fn edge(i: usize, n: usize, grid: u64) -> u64 {
    (i as u64 * grid).div_ceil(n as u64)
}

impl DesignPlan {
    pub fn new(c: &StudyConfig) -> Result<Self> {
        let count = c.count;
        size(count, 1)?;
        check(c.decimals <= 9, "Use at most nine decimal places.")?;
        let input = c
            .args
            .iter()
            .map(|(k, v)| escaped(k) + escaped(v) + 6)
            .sum::<usize>();
        check(input <= MAX_PAYLOAD, "The input is too large to serialize.")?;
        let mut rows = count;
        let mut cost = Cost::default();
        let (scheme, columns, description, row_bytes) = match c.kind.as_str() {
            "permutation" | "sample" | "bootstrap" => {
                let permutation = c.kind == "permutation";
                let bootstrap = c.kind == "bootstrap";
                let frame = Frame::new(c, permutation)?;
                let replace = bootstrap || (!permutation && flag(c, "replace")?);
                let reps = if bootstrap {
                    number(arg(c, "repeats")?, "Repeats")?
                } else {
                    1
                };
                rows = product(count, reps)?;
                check(
                    replace || count <= frame.n,
                    "A sample without replacement cannot exceed the population.",
                )?;
                if replace {
                    cost.add(frame.n as u64, rows);
                } else {
                    cost.sample(frame.n, count, 1);
                }
                let (columns, note) = if bootstrap {
                    (
                        names(&["repeat", "draw", "id"]),
                        "Each repeat independently resamples the original population with replacement. Count is the number of draws per repeat.",
                    )
                } else if permutation {
                    (
                        names(&["order", "id"]),
                        "A uniform random order of all IDs, each appearing exactly once.",
                    )
                } else if replace {
                    (
                        names(&["draw", "id"]),
                        "Uniform sampling with replacement. IDs may recur.",
                    )
                } else {
                    (
                        names(&["draw", "id"]),
                        "Uniform sampling without replacement. Each selected ID appears once.",
                    )
                };
                let bytes = frame.max_bytes + 12;
                (
                    Scheme::Sample {
                        frame,
                        replace,
                        bootstrap,
                    },
                    columns,
                    note,
                    bytes,
                )
            }
            "stratified_sample" => {
                let frame = Frame::new(c, false)?;
                let layers = layers(c, frame.n)?;
                rows = product(count, layers.len())?;
                for l in &layers {
                    check(
                        count <= l.len,
                        "Count per stratum exceeds the smallest stratum.",
                    )?;
                    cost.sample(l.len, count, 1);
                }
                let bytes = frame.max_bytes
                    + layers.iter().map(|l| escaped(&l.label)).max().unwrap_or(0)
                    + 6;
                (
                    Scheme::Stratified { frame, layers },
                    names(&["stratum", "draw", "id"]),
                    "Count is the number of distinct IDs sampled per stratum. Strata follow their first appearance in the input.",
                    bytes,
                )
            }
            "categorical" => {
                let g = Groups::new(c, false)?;
                cost.add(g.total, count);
                let bytes = g.max_bytes() + 6;
                (
                    Scheme::Categorical(g),
                    names(&["draw", "category"]),
                    "Independent categories with exact relative decimal weights. Zero-weight labels are never selected.",
                    bytes,
                )
            }
            "allocation" => {
                let frame = Frame::new(c, true)?;
                let groups = Groups::new(c, true)?;
                let balance = flag(c, "balance")?;
                let note = if balance {
                    groups.check_size(count)?;
                    cost.sample(count, count, 1);
                    "Group counts exactly follow the reduced ratio. The total must fit whole quotas. Assignment follows the original ID order."
                } else {
                    cost.add(groups.total, count);
                    "Independent weighted assignment in input order. Group counts can vary."
                };
                let bytes = frame.max_bytes + groups.max_bytes();
                (
                    Scheme::Allocation {
                        frame,
                        groups,
                        balance,
                    },
                    names(&["id", "group"]),
                    note,
                    bytes,
                )
            }
            "blocked" => {
                size(count, 5)?;
                let frame = Frame::new(c, true)?;
                let groups = Groups::new(c, true)?;
                let layers = layers(c, count)?;
                let mut blocks = Vec::new();
                let mut seen = BTreeSet::new();
                for s in splits(arg(c, "blocks")?) {
                    let b = number(s, "Block size")?;
                    groups.check_size(b)?;
                    check(
                        seen.insert(b) && blocks.len() < MAX_ROWS,
                        "Choose distinct block sizes, at most 100,000.",
                    )?;
                    blocks.push(b);
                }
                let low = *seen.first().ok_or("Enter at least one block size.")?;
                let high = *seen.last().ok_or("Enter at least one block size.")?;
                if low == high {
                    for l in &layers {
                        if l.len >= low {
                            cost.sample(low, low, l.len / low);
                        }
                        cost.sample(low, l.len % low, 1);
                    }
                } else {
                    // Each full block has exactly one free final draw. Partial
                    // prefixes have none. The first choice in each block costs
                    // at least ceil(log2(number of allowed sizes)) bits.
                    let avg = blocks.iter().map(|&b| b as f64).sum::<f64>() / blocks.len() as f64;
                    let choices = width(blocks.len() as u64);
                    for l in &layers {
                        cost.min +=
                            (l.len - l.len / low) as u64 + l.len.div_ceil(high) as u64 * choices;
                        cost.mean += 1.4
                            * (l.len as f64 * avg.log2().max(1.)
                                + (l.len as f64 / avg).ceil() * choices as f64);
                    }
                }
                let bytes = frame.max_bytes
                    + groups.max_bytes()
                    + layers.iter().map(|l| escaped(&l.label)).max().unwrap_or(0)
                    + 6
                    + high.to_string().len();
                (
                    Scheme::Blocked {
                        frame,
                        groups,
                        layers,
                        blocks,
                    },
                    names(&["id", "stratum", "block", "block_size", "group"]),
                    "In each stratum, choose block sizes uniformly and balance each full block. Keep a random prefix of the final block if short. Block numbers restart per stratum. Block size is the planned size.",
                    bytes,
                )
            }
            "factorial" => {
                let mut levels = Vec::new();
                let mut combinations = 1;
                for s in arg(c, "factors")?.split(['x', 'X', '*', '\u{d7}', ',', '\u{ff0c}']) {
                    let k = number(s, "Factor levels")?;
                    check(k >= 2, "Each factor needs at least two levels.")?;
                    combinations = product(combinations, k)?;
                    levels.push(k);
                }
                rows = product(count, combinations)?;
                let mut cols = names(&["repeat", "order"]);
                cols.extend((1..=levels.len()).map(|i| format!("factor_{i}")));
                size(rows, cols.len())?;
                cost.sample(combinations, combinations, count);
                let bytes = cols.len() * 6;
                (
                    Scheme::Factorial {
                        levels,
                        combinations,
                    },
                    cols,
                    "Count is the number of complete replicates. Each replicate independently shuffles all factor combinations. Levels start at 1.",
                    bytes,
                )
            }
            "lhs" => {
                let dims = number(arg(c, "dimensions")?, "Dimensions")?;
                check(dims <= 1000, "Use at most 1,000 dimensions.")?;
                size(count, dims)?;
                let grid = 10_u64.pow(c.decimals);
                check(
                    grid >= count as u64,
                    "Increase decimal places so every stratum contains a distinct grid point.",
                )?;
                cost.sample(count, count, dims);
                for i in 0..count {
                    cost.add(edge(i + 1, count, grid) - edge(i, count, grid), dims);
                }
                let cols = (1..=dims).map(|i| format!("x{i}")).collect();
                (
                    Scheme::Lhs {
                        places: c.decimals as usize,
                        grid,
                    },
                    cols,
                    "Each column independently visits every equal-width stratum of [0,1) once. Jitter is uniform over the decimal grid points inside that stratum.",
                    dims * (2 + c.decimals as usize),
                )
            }
            _ => return Err("Unknown randomization design.".into()),
        };
        size(rows, columns.len())?;
        check(
            cost.min > 0,
            "This design has only one possible outcome. Increase the number of choices.",
        )?;
        check(
            input + rows * (4 + 3 * columns.len() + row_bytes) <= MAX_PAYLOAD,
            "Shorten the IDs or labels, or reduce the row count to stay within 32 MiB.",
        )?;
        let layout = Layout {
            columns,
            rows,
            description: description.to_string(),
            minimum_bits: cost.min,
            estimate_bytes: (cost.mean.max(cost.min as f64) / 8.).ceil() as usize,
        };
        Ok(Self {
            layout,
            count,
            scheme,
        })
    }
    pub fn preview(&self) -> Layout {
        self.layout.clone()
    }
    pub fn draw(&self, r: &mut impl Bits) -> Result<Rows> {
        let n = self.count;
        let mut rows = Vec::with_capacity(self.layout.rows);
        match &self.scheme {
            Scheme::Sample {
                frame,
                replace,
                bootstrap,
            } => {
                if *replace {
                    for i in 0..self.layout.rows {
                        let id = frame.id(r.below(frame.n as u64)? as usize);
                        let draw = (i % n + 1).to_string();
                        rows.push(if *bootstrap {
                            vec![(i / n + 1).to_string(), draw, id]
                        } else {
                            vec![draw, id]
                        });
                    }
                } else {
                    for (i, j) in sample(r, frame.n, n)?.into_iter().enumerate() {
                        rows.push(vec![(i + 1).to_string(), frame.id(j)]);
                    }
                }
            }
            Scheme::Stratified { frame, layers } => {
                for l in layers {
                    for (i, j) in sample(r, l.len, n)?.into_iter().enumerate() {
                        rows.push(vec![
                            l.label.clone(),
                            (i + 1).to_string(),
                            frame.id(l.at(j)),
                        ]);
                    }
                }
            }
            Scheme::Categorical(groups) => {
                for i in 1..=n {
                    rows.push(vec![i.to_string(), groups.draw(r)?]);
                }
            }
            Scheme::Allocation {
                frame,
                groups,
                balance,
            } => {
                if *balance {
                    for (i, label) in groups.fixed(r, n, n)?.into_iter().enumerate() {
                        rows.push(vec![frame.id(i), label]);
                    }
                } else {
                    for i in 0..n {
                        rows.push(vec![frame.id(i), groups.draw(r)?]);
                    }
                }
            }
            Scheme::Blocked {
                frame,
                groups,
                layers,
                blocks,
            } => {
                rows.resize_with(n, Vec::new);
                for l in layers {
                    let (mut offset, mut block) = (0, 1);
                    while offset < l.len {
                        let planned = blocks[r.below(blocks.len() as u64)? as usize];
                        let k = planned.min(l.len - offset);
                        for (i, label) in groups.fixed(r, planned, k)?.into_iter().enumerate() {
                            let id = l.at(offset + i);
                            rows[id] = vec![
                                frame.id(id),
                                l.label.clone(),
                                block.to_string(),
                                planned.to_string(),
                                label,
                            ];
                        }
                        offset += k;
                        block += 1;
                    }
                }
            }
            Scheme::Factorial {
                levels,
                combinations,
            } => {
                for rep in 1..=n {
                    for (j, mut index) in sample(r, *combinations, *combinations)?
                        .into_iter()
                        .enumerate()
                    {
                        let mut row = vec![rep.to_string(), (j + 1).to_string()];
                        row.resize(levels.len() + 2, String::new());
                        for (v, &base) in row[2..].iter_mut().zip(levels).rev() {
                            *v = (index % base + 1).to_string();
                            index /= base;
                        }
                        rows.push(row);
                    }
                }
            }
            Scheme::Lhs { places, grid } => {
                rows.resize_with(n, || Vec::with_capacity(self.layout.columns.len()));
                for _ in &self.layout.columns {
                    for (row, i) in rows.iter_mut().zip(sample(r, n, n)?) {
                        let lo = edge(i, n, *grid);
                        let v = lo + r.below(edge(i + 1, n, *grid) - lo)?;
                        row.push(format!("0.{v:0places$}"));
                    }
                }
            }
        }
        Ok(rows)
    }

    pub fn validate(&self, rows: &[Vec<String>]) -> Result<()> {
        let n = self.count;
        check(
            rows.len() == self.layout.rows
                && rows.iter().all(|row| {
                    row.len() == self.layout.columns.len() && row.iter().all(|v| v.len() <= 100)
                }),
            INVALID,
        )?;
        match &self.scheme {
            Scheme::Sample {
                frame,
                replace,
                bootstrap,
            } => {
                let mut seen = BTreeSet::new();
                for (i, row) in rows.iter().enumerate() {
                    let start = usize::from(*bootstrap);
                    check(!bootstrap || row[0] == (i / n + 1).to_string(), INVALID)?;
                    check(row[start] == (i % n + 1).to_string(), INVALID)?;
                    let j = frame.find(&row[start + 1])?;
                    check(
                        *replace || seen.insert(j),
                        "A sample without replacement contains a duplicate ID.",
                    )?;
                }
            }
            Scheme::Stratified { frame, layers } => {
                let mut seen = BTreeSet::new();
                for (l, batch) in layers.iter().zip(rows.chunks_exact(n)) {
                    for (i, row) in batch.iter().enumerate() {
                        let j = frame.find(&row[2])?;
                        check(
                            row[0] == l.label
                                && row[1] == (i + 1).to_string()
                                && l.contains(j)
                                && seen.insert(j),
                            "Check stratum membership, sample order and duplicate IDs.",
                        )?;
                    }
                }
            }
            Scheme::Categorical(groups) => {
                for (i, row) in rows.iter().enumerate() {
                    check(row[0] == (i + 1).to_string(), INVALID)?;
                    groups.group(&row[1])?;
                }
            }
            Scheme::Allocation {
                frame,
                groups,
                balance,
            } => {
                for (i, row) in rows.iter().enumerate() {
                    check(row[0] == frame.id(i), INVALID)?;
                    if !balance {
                        groups.group(&row[1])?;
                    }
                }
                if *balance {
                    groups.verify_block(n, rows.iter().map(|row| row[1].as_str()))?;
                }
            }
            Scheme::Blocked {
                frame,
                groups,
                layers,
                blocks,
            } => {
                let options = blocks.iter().copied().collect::<BTreeSet<_>>();
                for l in layers {
                    let (mut offset, mut block) = (0, 1);
                    while offset < l.len {
                        let planned = number(&rows[l.at(offset)][3], "Block size")?;
                        check(options.contains(&planned), "Unplanned block size.")?;
                        let k = planned.min(l.len - offset);
                        for j in offset..offset + k {
                            let id = l.at(j);
                            let row = &rows[id];
                            check(
                                row[0] == frame.id(id)
                                    && row[1] == l.label
                                    && row[2] == block.to_string()
                                    && row[3] == planned.to_string(),
                                "Check ID order, strata and block boundaries.",
                            )?;
                        }
                        groups.verify_block(
                            planned,
                            (offset..offset + k).map(|j| rows[l.at(j)][4].as_str()),
                        )?;
                        offset += k;
                        block += 1;
                    }
                }
            }
            Scheme::Factorial {
                levels,
                combinations,
            } => {
                for (rep, batch) in rows.chunks_exact(*combinations).enumerate() {
                    let mut seen = vec![false; *combinations];
                    for (i, row) in batch.iter().enumerate() {
                        check(
                            row[0] == (rep + 1).to_string() && row[1] == (i + 1).to_string(),
                            INVALID,
                        )?;
                        let mut index = 0;
                        for (v, &k) in row[2..].iter().zip(levels) {
                            let level = number(v, "Factor level")?;
                            check(
                                level <= k && v == &level.to_string(),
                                "Factor level out of range.",
                            )?;
                            index = index * k + (level - 1);
                        }
                        check(
                            !seen[index],
                            "A combination appears twice in one replicate.",
                        )?;
                        seen[index] = true;
                    }
                }
            }
            Scheme::Lhs { places, grid } => {
                for j in 0..self.layout.columns.len() {
                    let mut seen = vec![false; n];
                    for row in rows {
                        let digits = row[j].strip_prefix("0.").ok_or(INVALID)?;
                        check(
                            digits.len() == *places && digits.bytes().all(|b| b.is_ascii_digit()),
                            INVALID,
                        )?;
                        let v = digits.parse::<u64>().map_err(|_| INVALID)?;
                        let i = (v * n as u64 / grid) as usize;
                        check(
                            i < n && !seen[i],
                            "Each column must visit each stratum exactly once.",
                        )?;
                        seen[i] = true;
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fixed tickets exercise known branches, including rejection and exhaustion.
    // These are finite test fixtures and cannot be selected by the application.
    #[derive(Default)]
    struct Tape<'a> {
        words: &'a [u64],
        used: u64,
    }
    impl Bits for Tape<'_> {
        fn bits(&mut self, w: u32) -> Result<u64> {
            let (&v, tail) = self.words.split_first().ok_or("End of tape")?;
            self.words = tail;
            assert!(w > 0 && (w == 64 || v < 1u64 << w));
            self.used += u64::from(w);
            Ok(v)
        }
    }
    fn cfg(kind: &str, n: usize, args: &[(&str, &str)]) -> StudyConfig {
        StudyConfig {
            kind: kind.into(),
            count: n,
            decimals: 6,
            args: args
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            ..StudyConfig::default()
        }
    }
    fn run(plan: &DesignPlan, words: &[u64]) -> Rows {
        let mut tape = Tape { words, used: 0 };
        let rows = plan.draw(&mut tape).unwrap();
        assert!(tape.used >= plan.preview().minimum_bits && plan.preview().minimum_bits > 0);
        assert!(plan.preview().estimate_bytes as u64 * 8 >= plan.preview().minimum_bits);
        plan.validate(&rows).unwrap();
        assert!(plan.validate(&rows[1..]).is_err());
        rows
    }
    #[test]
    fn every_three_id_permutation_has_one_ticket_path() {
        let plan = DesignPlan::new(&cfg("permutation", 3, &[("ids", "")])).unwrap();
        let mut seen = BTreeSet::new();
        for a in 0..3 {
            for b in 0..2 {
                assert!(seen.insert(run(&plan, &[a, b])));
            }
        }
        assert_eq!(seen.len(), 6);
        assert_eq!(run(&plan, &[3, 2, 1]), run(&plan, &[2, 1]));
        assert!(plan.draw(&mut Tape::default()).is_err());
        assert!(
            plan.draw(&mut Tape {
                words: &[3; 256],
                used: 0
            })
            .is_err()
        );
        let mut bad = run(&plan, &[0, 0]);
        bad[0][1] = bad[1][1].clone();
        assert!(plan.validate(&bad).is_err());
    }
    #[test]
    fn custom_ids_and_replacement_are_explicit() {
        let mut c = cfg(
            "sample",
            2,
            &[
                ("ids", "\u{7532},1\r\nB\"2\r\n007\r\n"),
                ("replace", "false"),
                ("population", "999"),
            ],
        );
        let p = DesignPlan::new(&c).unwrap();
        let mut rows = run(&p, &[0, 0]);
        assert_eq!(rows[0][1], "\u{7532},1");
        assert_eq!(rows[1][1], "B\"2");
        rows[0][1] = "7".into();
        assert!(p.validate(&rows).is_err());
        c.count = 4;
        assert!(DesignPlan::new(&c).is_err());
        c.args.insert("replace".into(), "true".into());
        let q = DesignPlan::new(&c).unwrap();
        let repeats = run(&q, &[2; 4]);
        assert!(repeats.iter().all(|r| r[1] == "007"));
    }
    #[test]
    fn bootstrap_draws_reuse_the_original_frame() {
        let p = DesignPlan::new(&cfg(
            "bootstrap",
            3,
            &[("population", "2"), ("ids", ""), ("repeats", "2")],
        ))
        .unwrap();
        let mut v = run(&p, &[0, 0, 1, 1, 1, 1]);
        assert_eq!(v[2], ["1", "3", "2"]);
        assert_eq!(v[3], ["2", "1", "2"]);
        v[3][1] = "4".into();
        assert!(p.validate(&v).is_err());
    }
    #[test]
    fn stratified_sampling_preserves_first_seen_order_and_membership() {
        let mut c = cfg(
            "stratified_sample",
            2,
            &[
                ("population", "5"),
                ("ids", ""),
                ("strata", "Z\nA\nZ\nA\nZ"),
            ],
        );
        let p = DesignPlan::new(&c).unwrap();
        let mut v = run(&p, &[2, 0, 1]);
        assert_eq!(v[0], ["Z", "1", "5"]);
        assert_eq!(v[2], ["A", "1", "4"]);
        v[2][2] = "1".into();
        assert!(p.validate(&v).is_err());
        c.count = 3;
        assert!(DesignPlan::new(&c).is_err());
        c.args.insert("strata".into(), "Z\n\nA\nB\nA".into());
        assert!(DesignPlan::new(&c).is_err());
    }
    #[test]
    fn decimal_weights_are_exact_at_zero_and_at_boundaries() {
        let p = DesignPlan::new(&cfg(
            "categorical",
            3,
            &[("labels", "a,b,c"), ("weights", "0.10,.0,0.2000")],
        ))
        .unwrap();
        let mut v = run(&p, &[0, 1, 2]);
        assert_eq!(
            v.iter().map(|r| r[1].as_str()).collect::<Vec<_>>(),
            ["a", "c", "c"]
        );
        v[1][1] = "b".into();
        assert!(p.validate(&v).is_err());
        let q = DesignPlan::new(&cfg(
            "categorical",
            2,
            &[("labels", "x,y"), ("weights", "18446744073709551614,1")],
        ))
        .unwrap();
        let rows = run(&q, &[u64::MAX - 2, u64::MAX - 1]);
        assert_eq!(rows[0][1], "x");
        assert_eq!(rows[1][1], "y");
        for s in [
            "0,0",
            "1,0",
            "1,.",
            "-1,2",
            "1,inf",
            "1.0.0,1",
            "1e-4,2",
            "18446744073709551615,1",
        ] {
            assert!(
                DesignPlan::new(&cfg("categorical", 1, &[("labels", "x,y"), ("weights", s)]))
                    .is_err()
            );
        }
    }
    #[test]
    fn balanced_and_independent_assignment_have_distinct_constraints() {
        let mut c = cfg(
            "allocation",
            6,
            &[
                ("ids", ""),
                ("ratio", "4:2"),
                ("labels", "A,B"),
                ("balance", "true"),
            ],
        );
        let plan = DesignPlan::new(&c).unwrap();
        let mut rows = run(&plan, &[0; 5]);
        assert_eq!(rows.iter().filter(|r| r[1] == "A").count(), 4);
        rows[0][1] = "B".into();
        assert!(plan.validate(&rows).is_err());
        c.count = 5;
        assert!(DesignPlan::new(&c).is_err());
        c.args.insert("balance".into(), "false".into());
        assert!(
            run(&DesignPlan::new(&c).unwrap(), &[2; 5])
                .iter()
                .all(|r| r[1] == "B")
        );
    }
    #[test]
    fn uneven_interleaved_strata_get_independent_blocks_and_truncated_prefixes() {
        let c = cfg(
            "blocked",
            9,
            &[
                ("ids", ""),
                ("labels", "A,B"),
                ("ratio", "1,1"),
                ("blocks", "2,4"),
                ("strata", "N\nS\nN\nS\nN\nS\nN\nS\nN"),
            ],
        );
        let p = DesignPlan::new(&c).unwrap();
        // N: size 4 then a one-item prefix of size 2. S: two blocks of size 2.
        let mut v = run(&p, &[1, 0, 0, 0, 0, 1, 0, 1, 0, 1]);
        assert_eq!(v[0], ["1", "N", "1", "4", "A"]);
        assert_eq!(v[8], ["9", "N", "2", "2", "B"]);
        assert_eq!(v[1], ["2", "S", "1", "2", "B"]);
        v[1][4] = "A".into();
        assert!(p.validate(&v).is_err());
        v[1][4] = "B".into();
        v[8][2] = "1".into();
        assert!(p.validate(&v).is_err());
    }
    #[test]
    fn last_block_prefix_cannot_exceed_full_quota() {
        let p = DesignPlan::new(&cfg(
            "blocked",
            3,
            &[
                ("ids", ""),
                ("labels", "A,B"),
                ("ratio", "1,1"),
                ("blocks", "4"),
                ("strata", ""),
            ],
        ))
        .unwrap();
        let mut v = run(&p, &[0; 3]);
        v[2][4] = "A".into();
        assert!(p.validate(&v).is_err());
    }
    #[test]
    fn factorial_contains_every_combination_once_in_each_replicate() {
        let p = DesignPlan::new(&cfg("factorial", 2, &[("factors", "2\u{d7}3x2")])).unwrap();
        let mut v = run(&p, &[0; 22]);
        assert_eq!(v.len(), 24);
        assert_eq!(v[11], ["1", "12", "2", "3", "2"]);
        assert_eq!(v[12], ["2", "1", "1", "1", "1"]);
        v[0][4] = "2".into();
        assert!(p.validate(&v).is_err());
    }
    #[test]
    fn grid_strata_are_half_open_even_when_grid_size_is_not_divisible_by_count() {
        let mut c = cfg("lhs", 3, &[("dimensions", "2")]);
        c.decimals = 1;
        let p = DesignPlan::new(&c).unwrap();
        let mut v = run(&p, &[0, 0, 3, 0, 2, 2, 1, 0, 1, 2]);
        assert_eq!(v[0][0], "0.3");
        assert_eq!(v[1][0], "0.4");
        assert_eq!(v[2][0], "0.9");
        for invalid in ["0.0", "0.40", "0.+", "1.0", "0.3"] {
            v[1][0] = invalid.into();
            assert!(p.validate(&v).is_err());
        }
        c.count = 11;
        assert!(DesignPlan::new(&c).is_err());
    }
    #[test]
    fn rejects_formula_prefixes_controls_duplicates_and_oversize_fields() {
        for s in [
            "A\nA",
            "A\n A ",
            "A\n =2+2",
            "A\n@f",
            "A\n+3",
            "A\n-3",
            "A\n\tB",
            "A\n\u{feff}B",
            "A\n\u{200b}=1",
            "A\nB\rC",
            "A\nB\u{2028}C",
        ] {
            assert!(DesignPlan::new(&cfg("permutation", 2, &[("ids", s)])).is_err());
        }
        let long = format!("A\n{}", "\u{7532}".repeat(34));
        assert!(DesignPlan::new(&cfg("permutation", 2, &[("ids", &long)])).is_err());
        let labels = format!("{},B", "\\".repeat(100));
        let ids = format!("{}\n{}", "a".repeat(100), "b".repeat(100));
        let strata = format!("{}\n{}", "\\".repeat(100), "\\".repeat(100));
        assert!(
            DesignPlan::new(&cfg(
                "blocked",
                2,
                &[
                    ("labels", &labels),
                    ("ids", &ids),
                    ("strata", &strata),
                    ("ratio", "1,1"),
                    ("blocks", "2")
                ]
            ))
            .is_ok()
        );
    }
    #[test]
    fn deterministic_or_oversized_plans_are_rejected_before_reading_bits() {
        for c in [
            cfg("permutation", 1, &[("ids", "")]),
            cfg(
                "bootstrap",
                100_000,
                &[("ids", ""), ("population", "9"), ("repeats", "2")],
            ),
            cfg("factorial", 1, &[("factors", "100000x100000")]),
            cfg("factorial", 1, &[("factors", "2x0")]),
            cfg("lhs", 100_000, &[("dimensions", "4")]),
            cfg(
                "blocked",
                2,
                &[
                    ("labels", "A,B"),
                    ("ids", ""),
                    ("strata", ""),
                    ("ratio", "2,1"),
                    ("blocks", "2"),
                ],
            ),
            cfg(
                "stratified_sample",
                1,
                &[("population", "2"), ("ids", ""), ("strata", "x\ny")],
            ),
        ] {
            assert!(DesignPlan::new(&c).is_err());
        }
    }
}
