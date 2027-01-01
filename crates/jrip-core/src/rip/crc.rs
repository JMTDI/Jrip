//! Prefix CRCs over a sample stream, so any sub-range CRC can be derived without re-reading.

use crc32fast::Hasher;

use crate::disc::BYTES_PER_SAMPLE;

/// The CRC of bytes appended after `len` bytes, applied to `crc`.
fn shift(crc: u32, len: u64) -> u32 {
    let mut h = Hasher::new_with_initial(crc);
    h.combine(&Hasher::new_with_initial_len(0, len));
    h.finalize()
}

struct Window {
    start: u64,
    /// Inclusive.
    end: u64,
    crcs: Vec<u32>,
}

/// Records CRC32 of the first `n` samples for every `n` inside the requested windows.
pub struct PrefixCrc {
    windows: Vec<Window>,
    current: usize,
    position: u64,
    hasher: Hasher,
}

impl PrefixCrc {
    /// `windows` are inclusive sample-position ranges; overlapping ones are merged.
    pub fn new(mut windows: Vec<(u64, u64)>) -> Self {
        windows.sort_unstable();
        let mut merged: Vec<(u64, u64)> = Vec::new();
        for (start, end) in windows {
            match merged.last_mut() {
                Some(last) if start <= last.1 + 1 => last.1 = last.1.max(end),
                _ => merged.push((start, end)),
            }
        }
        PrefixCrc {
            windows: merged
                .into_iter()
                .map(|(start, end)| Window {
                    start,
                    end,
                    crcs: Vec::new(),
                })
                .collect(),
            current: 0,
            position: 0,
            hasher: Hasher::new(),
        }
    }

    fn record(&mut self) {
        while self
            .windows
            .get(self.current)
            .is_some_and(|w| w.end < self.position)
        {
            self.current += 1;
        }
        if let Some(window) = self.windows.get_mut(self.current)
            && self.position >= window.start
            && window.start + window.crcs.len() as u64 == self.position
        {
            window.crcs.push(self.hasher.clone().finalize());
        }
    }

    /// Feeds whole samples.
    pub fn update(&mut self, mut data: &[u8]) {
        debug_assert_eq!(data.len() % BYTES_PER_SAMPLE, 0);
        while !data.is_empty() {
            self.record();
            let remaining = (data.len() / BYTES_PER_SAMPLE) as u64;
            let take = match self.windows.get(self.current) {
                Some(w) if self.position >= w.start => 1,
                Some(w) => (w.start - self.position).min(remaining),
                None => remaining,
            };
            let bytes = take as usize * BYTES_PER_SAMPLE;
            self.hasher.update(&data[..bytes]);
            self.position += take;
            data = &data[bytes..];
        }
        self.record();
    }

    fn prefix(&self, n: u64) -> Option<u32> {
        let i = self.windows.partition_point(|w| w.end < n);
        let window = self.windows.get(i).filter(|w| w.start <= n)?;
        window.crcs.get((n - window.start) as usize).copied()
    }

    /// CRC32 of samples `a..b`; both ends must lie inside a window.
    pub fn range(&self, a: u64, b: u64) -> Option<u32> {
        if b < a {
            return None;
        }
        let bytes = (b - a) * BYTES_PER_SAMPLE as u64;
        Some(self.prefix(b)? ^ shift(self.prefix(a)?, bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_match_direct_crc() {
        let data: Vec<u8> = (0..4000u32).map(|i| (i * 7 % 251) as u8).collect();
        let mut crc = PrefixCrc::new(vec![(0, 10), (300, 320), (315, 330), (990, 1000)]);
        for chunk in data.chunks(52) {
            crc.update(chunk);
        }
        for (a, b) in [(0, 1000), (3, 317), (310, 990), (9, 10), (329, 999), (0, 0)] {
            assert_eq!(
                crc.range(a, b),
                Some(crc32fast::hash(&data[a as usize * 4..b as usize * 4])),
                "{a}..{b}"
            );
        }
        assert_eq!(crc.range(100, 300), None);
    }
}
