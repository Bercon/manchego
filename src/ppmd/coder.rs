//! What takes the model's intervals: the size of a page alone, or its stream.

use std::sync::LazyLock;

/// Takes the model's intervals: `start` and `size` out of `total`.
pub trait Coder {
    /// whether it reads `start`: the sum of what comes before is work
    const STARTS: bool;
    fn code(&mut self, start: u32, size: u32, total: u32);
    /// out of 1 << 14
    fn code_binary(&mut self, start: u32, size: u32);
}

/// The size alone, in bits.
pub struct Bits {
    log2: &'static [f32],
    pub bits: f64,
}

impl Bits {
    /// With this many already.
    pub fn new(bits: f64) -> Bits {
        static LOG2: LazyLock<Vec<f32>> = LazyLock::new(|| (0..8192).map(|x| (x as f32).log2()).collect());
        Bits { log2: &LOG2, bits }
    }
    fn log(&self, x: u32) -> f32 {
        self.log2.get(x as usize).copied().unwrap_or_else(|| (x as f32).log2())
    }
}

impl Coder for Bits {
    const STARTS: bool = false;
    #[inline]
    fn code(&mut self, _: u32, size: u32, total: u32) {
        self.bits += f64::from(self.log(total) - self.log(size));
    }
    #[inline]
    fn code_binary(&mut self, _: u32, size: u32) {
        self.bits += f64::from(14.0 - self.log(size));
    }
}

/// Subbotin's carryless range coder.
pub struct Range {
    pub low: u32,
    pub range: u32,
    pub out: Vec<u8>,
}

impl Range {
    fn normalize(&mut self) {
        loop {
            if self.low ^ self.low.wrapping_add(self.range) >= 1 << 24 {
                if self.range >= 1 << 15 {
                    return;
                }
                self.range = self.low.wrapping_neg() & ((1 << 15) - 1);
            }
            self.out.push((self.low >> 24) as u8);
            self.range <<= 8;
            self.low <<= 8;
        }
    }
}

impl Coder for Range {
    const STARTS: bool = true;
    fn code(&mut self, start: u32, size: u32, total: u32) {
        self.range /= total;
        self.low = self.low.wrapping_add(start * self.range);
        self.range *= size;
        self.normalize();
    }
    fn code_binary(&mut self, start: u32, size: u32) {
        self.range >>= 14;
        self.low = self.low.wrapping_add(start * self.range);
        self.range *= size;
        self.normalize();
    }
}
