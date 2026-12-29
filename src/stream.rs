use crate::Result;
use zeroize::Zeroizing;

pub trait Bits {
    fn bits(&mut self, width: u32) -> Result<u64>;
    fn below(&mut self, n: u64) -> Result<u64> {
        if n == 0 {
            return Err("Empty sampling interval.".into());
        }
        if n == 1 {
            return Ok(0);
        }
        let width = u64::BITS - (n - 1).leading_zeros();
        for _ in 0..256 {
            let x = self.bits(width)?;
            if x < n {
                return Ok(x);
            }
        }
        Err("Too many consecutive rejections. Sampling stopped.".into())
    }
    /// One of the 2^52 exactly representable midpoints in (0,1).
    fn open(&mut self) -> Result<f64> {
        Ok((self.bits(52)? as f64 + 0.5) / 4_503_599_627_370_496.0)
    }
}

pub trait Fill {
    fn more(&mut self) -> Result<Zeroizing<Vec<u8>>>;
}
pub struct Reader<F> {
    pub provider: F,
    buf: Zeroizing<Vec<u8>>,
    cursor: usize,
    pub used: u64,
}
impl<F: Fill> Reader<F> {
    pub fn new(provider: F) -> Self {
        Self {
            provider,
            buf: Zeroizing::new(Vec::new()),
            cursor: 0,
            used: 0,
        }
    }
}
impl<F: Fill> Bits for Reader<F> {
    fn bits(&mut self, width: u32) -> Result<u64> {
        if width > 64 {
            return Err("Requested too many bits in one draw.".into());
        }
        let mut result = 0_u64;
        let mut left = width;
        while left > 0 {
            if self.cursor / 8 >= self.buf.len() {
                self.buf = self.provider.more()?;
                self.cursor = 0;
                if self.buf.is_empty() {
                    return Err("The physical source returned no data.".into());
                }
            }
            let available = 8 - (self.cursor % 8) as u32;
            let take = left.min(available);
            let octet = self.buf[self.cursor / 8];
            let part = (u64::from(octet) >> (available - take)) & ((1 << take) - 1);
            result = (result << take) | part;
            self.cursor += take as usize;
            self.used += u64::from(take);
            left -= take;
        }
        Ok(result)
    }
}
