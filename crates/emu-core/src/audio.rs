//! Shared audio types.

/// A single audio sample in `-1.0..=1.0` range.
pub type Sample = f32;

/// Interleaved stereo sample buffer.
pub struct AudioBuffer {
    pub samples: Vec<Sample>,
}

impl AudioBuffer {
    pub fn new() -> Self {
        AudioBuffer {
            samples: Vec::new(),
        }
    }

    pub fn push(&mut self, left: Sample, right: Sample) {
        self.samples.push(left);
        self.samples.push(right);
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn clear(&mut self) {
        self.samples.clear();
    }

    /// Drop the oldest samples so at most `max_samples` values remain.
    /// Cores call this on drain to bound the backlog of a caller that never
    /// consumes audio.
    pub fn keep_newest(&mut self, max_samples: usize) {
        if self.samples.len() > max_samples {
            let excess = self.samples.len() - max_samples;
            self.samples.drain(..excess);
        }
    }
}

impl Default for AudioBuffer {
    fn default() -> Self {
        Self::new()
    }
}
