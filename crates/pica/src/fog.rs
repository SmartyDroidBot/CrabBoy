//! Fog after the texture combiners (3dbrew, "GPU/Internal Registers":
//! `GPUREG_TEXENV_UPDATE_BUFFER` bits 0-2 and 16, `GPUREG_FOG_*`).
//!
//! Mode 1 is linear fog: `f = clamp(slope * depth + offset, 0, 1)` with the
//! slope and offset in `fixed1.4.11`. Mode 5 reads the same factor from the
//! 128-entry fog LUT: entry bits 13-23 hold the value in `fixed0.0.11` and
//! bits 0-12 the difference to the next entry in `fixed1.1.11`. In both modes
//! RGB becomes `f * colour + (1 - f) * FOG_COLOR`; alpha is unchanged, and
//! with Z flip set the depth is `1 - depth`. Gas (mode 7) and the remaining
//! modes are not modelled and leave the colour untouched.

use crate::regs as reg;

/// The 128-entry fog LUT written through `FOG_LUT_INDEX` and
/// `FOG_LUT_DATA0..7`. The index advances on every data write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FogLut {
    entries: [u32; 128],
}

impl Default for FogLut {
    fn default() -> Self {
        FogLut { entries: [0; 128] }
    }
}

/// Sign-extend the low `bits` of `value`.
fn sign_extend(value: u32, bits: u32) -> i32 {
    let shift = 32 - bits;
    ((value << shift) as i32) >> shift
}

impl FogLut {
    /// Write one entry (the index wraps at 128).
    pub fn write(&mut self, index: u32, value: u32) {
        self.entries[(index & 0x7F) as usize] = value;
    }

    /// The raw word of entry `index`.
    pub fn entry(&self, index: usize) -> u32 {
        self.entries[index & 0x7F]
    }

    /// The fog factor as Q11 (0..=2048) for a 24-bit depth.
    fn factor_q11(&self, depth: u32) -> i64 {
        // Map depth 0..1 onto the 127 intervals between the 128 entries.
        let position = depth.min(0xFF_FFFF) as u64 * 127;
        let index = (position >> 24) as usize;
        let frac = (position & 0xFF_FFFF) as i64;
        let entry = self.entries[index.min(126)];
        let value = ((entry >> 13) & 0x7FF) as i64;
        let difference = sign_extend(entry & 0x1FFF, 13) as i64;
        value + ((difference * frac) >> 24)
    }
}

/// The fog unit of one draw.
#[derive(Clone, Copy, Debug)]
pub struct Fog {
    mode: u32,
    z_flip: bool,
    colour: [u8; 3],
    /// `fixed1.4.11` signed.
    slope: i32,
    offset: i32,
}

/// Convert a Q11 factor in 0..=2048 to Q8 in 0..=256.
fn q11_to_q8(factor: i64) -> u32 {
    let clamped = factor.clamp(0, 2048);
    ((clamped * 256 + 1024) >> 11) as u32
}

impl Fog {
    pub fn new(regs: &[u32]) -> Self {
        let config = regs[reg::TEXENV_UPDATE_BUFFER as usize];
        let colour_word = regs[reg::FOG_COLOR as usize];
        let slope = sign_extend(regs[reg::FOG_LINEAR_SLOPE as usize] & 0xFFFF, 16);
        let offset = sign_extend(regs[reg::FOG_LINEAR_OFFSET as usize] & 0xFFFF, 16);
        Fog {
            mode: config & 7,
            z_flip: config >> 16 & 1 != 0,
            colour: [
                colour_word as u8,
                (colour_word >> 8) as u8,
                (colour_word >> 16) as u8,
            ],
            slope,
            offset,
        }
    }

    /// The fog mode (`0` off, `1` linear, `5` LUT, `7` gas).
    pub fn mode(&self) -> u32 {
        self.mode
    }

    /// Apply fog to a colour; `depth` is the 24-bit depth-map output.
    pub fn apply(&self, colour: [u8; 4], depth: u32, lut: &FogLut) -> [u8; 4] {
        let depth = if self.z_flip {
            0xFF_FFFF - depth.min(0xFF_FFFF)
        } else {
            depth.min(0xFF_FFFF)
        };
        let factor_q8 = match self.mode {
            // Linear fog: slope and offset are Q11, depth is Q24.
            1 => {
                let factor_q11 = ((self.slope as i64 * depth as i64) >> 24) + self.offset as i64;
                q11_to_q8(factor_q11)
            }
            // Fog LUT.
            5 => q11_to_q8(lut.factor_q11(depth)),
            // Off, gas and reserved modes: nothing changes.
            _ => return colour,
        };
        if factor_q8 == 256 {
            return colour;
        }
        let blend = |channel: u8, fog: u8| -> u8 {
            let c = channel as u32 * factor_q8;
            let f = fog as u32 * (256 - factor_q8);
            ((c + f + 128) >> 8).min(255) as u8
        };
        [
            blend(colour[0], self.colour[0]),
            blend(colour[1], self.colour[1]),
            blend(colour[2], self.colour[2]),
            colour[3],
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn regs_with(config: u32, colour: u32, slope: u16, offset: u16) -> Vec<u32> {
        let mut regs = vec![0u32; reg::COUNT];
        regs[reg::TEXENV_UPDATE_BUFFER as usize] = config;
        regs[reg::FOG_COLOR as usize] = colour;
        regs[reg::FOG_LINEAR_SLOPE as usize] = slope as u32;
        regs[reg::FOG_LINEAR_OFFSET as usize] = offset as u32;
        regs
    }

    #[test]
    fn fog_disabled_leaves_the_colour_alone() {
        let fog = Fog::new(&regs_with(0, 0, 2048, 0));
        assert_eq!(fog.mode(), 0);
        assert_eq!(
            fog.apply([200, 100, 50, 255], 0x80_0000, &FogLut::default()),
            [200, 100, 50, 255]
        );
    }

    #[test]
    fn linear_fog_blends_by_depth_and_keeps_alpha() {
        // f = depth, fog colour red (R in bits 0-7): near fragments are fog,
        // far ones keep their colour (f = 1).
        let fog = Fog::new(&regs_with(1, 0x00_00_FF, 2048, 0));
        let lut = FogLut::default();
        assert_eq!(fog.apply([200, 100, 50, 0x7F], 0, &lut), [255, 0, 0, 0x7F]);
        assert_eq!(
            fog.apply([200, 100, 50, 0x7F], 0x80_0000, &lut),
            [228, 50, 25, 0x7F]
        );
        assert_eq!(
            fog.apply([200, 100, 50, 0x7F], 0xFF_FFFF, &lut),
            [200, 100, 50, 0x7F]
        );
    }

    #[test]
    fn linear_fog_offset_and_z_flip_work() {
        // f = depth + 0.5 with fog colour 0.
        let fog = Fog::new(&regs_with(1, 0, 2048, 1024));
        let lut = FogLut::default();
        // depth 0: f = 0.5 -> half the colour.
        assert_eq!(
            fog.apply([200, 200, 200, 255], 0, &lut),
            [100, 100, 100, 255]
        );
        // Z flip: depth 0 becomes 1 -> f = 1.5 clamped to 1.
        let flipped = Fog::new(&regs_with(1 | 1 << 16, 0, 2048, 1024));
        assert_eq!(
            flipped.apply([200, 200, 200, 255], 0, &lut),
            [200, 200, 200, 255]
        );
        // Negative slope (-0.5): f = 0.5 - 0.5 * depth, so the far fragment
        // is fully fogged.
        let neg = Fog::new(&regs_with(1, 0, 0xFC00, 1024));
        assert_eq!(
            neg.apply([200, 200, 200, 255], 0xFF_FFFF, &lut),
            [0, 0, 0, 255]
        );
    }

    #[test]
    fn fog_lut_uses_values_and_interpolates_differences() {
        let mut lut = FogLut::default();
        // Entry 0: full value (2047 in fixed0.0.11), difference -0.5 to the
        // next entry (fixed1.1.11).
        lut.write(0, (0x7FFu32 << 13) | ((-1024i32) as u32 & 0x1FFF));
        // Entry 1: value 0.0, no further difference.
        lut.write(1, 0);
        let fog = Fog::new(&regs_with(5, 0, 0, 0));
        // Depth 0: factor 1 -> unchanged.
        assert_eq!(fog.apply([200, 100, 50, 255], 0, &lut), [200, 100, 50, 255]);
        // Depth 1: the reached entries are zero -> full fog colour (0).
        assert_eq!(
            fog.apply([200, 100, 50, 255], 0xFF_FFFF, &lut),
            [0, 0, 0, 255]
        );
        // Halfway through the first interval: 1.0 + (-0.5 * 0.5) = 0.75.
        let mid = (0xFF_FFFF / 127) / 2;
        assert_eq!(
            fog.apply([200, 200, 200, 255], mid, &lut),
            [150, 150, 150, 255]
        );
    }

    #[test]
    fn the_lut_index_wraps() {
        let mut lut = FogLut::default();
        lut.write(128, 0x1234_5678);
        assert_eq!(lut.entry(0), 0x1234_5678);
    }

    #[test]
    fn gas_mode_leaves_the_colour_unchanged() {
        let fog = Fog::new(&regs_with(7, 0, 2048, 0));
        assert_eq!(
            fog.apply([1, 2, 3, 4], 0x40_0000, &FogLut::default()),
            [1, 2, 3, 4]
        );
    }
}
