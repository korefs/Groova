//! A single live MPEG-TS program. Each audio frame carries the clock (26 ms
//! apart), so a TV can buffer and start without a file length or an index.

const VIDEO: u16 = 0x100;
const AUDIO: u16 = 0x101;
const PMT: u16 = 0x1000;

#[derive(Default)]
pub(super) struct Transport {
    pat: u8,
    pmt: u8,
    audio: u8,
    video: u8,
    pub bytes: Vec<u8>,
}

impl Transport {
    pub fn tables(&mut self) {
        // Program 1, H.264 video (0x1b), MPEG-1 audio (0x03), PCR on audio.
        table(&mut self.bytes, 0, &mut self.pat, &[0, 0xb0, 13, 0, 1, 0xc1, 0, 0, 0, 1, 0xf0, 0]);
        table(&mut self.bytes, PMT, &mut self.pmt, &[
            2, 0xb0, 23, 0, 1, 0xc1, 0, 0, 0xe1, 1, 0xf0, 0,
            0x1b, 0xe1, 0, 0xf0, 0, 3, 0xe1, 1, 0xf0, 0,
        ]);
    }

    /// Times are 90 kHz ticks, with half a second of decode headroom.
    pub fn frame(&mut self, data: &[u8], ticks: u64, video: bool, key: bool) {
        let (pid, stream, counter) = if video { (VIDEO, 0xe0, &mut self.video) } else { (AUDIO, 0xc0, &mut self.audio) };
        let len = if video { 0 } else { data.len() + 8 };
        let pts = ticks + 45_000;
        let header = [
            0, 0, 1, stream, (len >> 8) as u8, len as u8, 0x84, 0x80, 5,
            0x21 | ((pts >> 29) as u8 & 14), (pts >> 22) as u8, (pts >> 14) as u8 | 1,
            (pts >> 7) as u8, (pts << 1) as u8 | 1,
        ];
        let mut first = true;
        let mut rest = data;
        while !rest.is_empty() {
            let clock = first && !video;
            let random = first && key;
            let required = if clock { 8 } else if random { 2 } else { 0 };
            let prefix = if first { header.len() } else { 0 };
            let padding = required.max(184usize.saturating_sub(prefix + rest.len()));
            let packet = packet(&mut self.bytes, pid, counter, first);
            if padding > 0 {
                packet[3] |= 0x20;
                packet[4] = (padding - 1) as u8;
                if padding >= 2 {
                    packet[5] = if clock { 0x10 } else if random { 0x40 } else { 0 };
                }
                if clock {
                    packet[6..10].copy_from_slice(&((ticks >> 1) as u32).to_be_bytes());
                    packet[10] = ((ticks as u8) << 7) | 0x7e;
                    packet[11] = 0;
                }
            }
            let payload = &mut packet[4 + padding..];
            if first {
                payload[..prefix].copy_from_slice(&header);
                first = false;
            }
            let take = payload.len() - prefix;
            payload[prefix..].copy_from_slice(&rest[..take]);
            rest = &rest[take..];
        }
    }
}

fn packet<'a>(out: &'a mut Vec<u8>, pid: u16, counter: &mut u8, first: bool) -> &'a mut [u8] {
    let offset = out.len();
    out.resize(offset + 188, 0xff);
    let p = &mut out[offset..];
    p[..4].copy_from_slice(&[0x47, (pid >> 8) as u8 | if first { 0x40 } else { 0 }, pid as u8, 0x10 | *counter]);
    *counter = (*counter + 1) & 15;
    p
}

fn table(out: &mut Vec<u8>, pid: u16, counter: &mut u8, section: &[u8]) {
    let packet = packet(out, pid, counter, true);
    packet[4] = 0;
    packet[5..5 + section.len()].copy_from_slice(section);
    let mut crc = u32::MAX;
    for &byte in section {
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            crc = (crc << 1) ^ if crc >> 31 == 1 { 0x04c11db7 } else { 0 };
        }
    }
    packet[5 + section.len()..9 + section.len()].copy_from_slice(&crc.to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_and_continuity_across_packet_boundaries() {
        let mut ts = Transport::default();
        for size in [1, 169, 170, 171, 183, 184, 185, 354, 5000] {
            ts.frame(&vec![7; size], 0, true, false);
        }
        let mut recovered = vec![];
        for (i, p) in ts.bytes.as_chunks::<188>().0.iter().enumerate() {
            assert_eq!(p[3] & 15, (i & 15) as u8);
            let start = if p[3] & 32 != 0 { 5 + p[4] as usize } else { 4 };
            let payload = if p[1] & 64 != 0 {
                recovered.push(0);
                &p[start + 14..]
            } else { &p[start..] };
            assert!(payload.iter().all(|&b| b == 7));
            *recovered.last_mut().unwrap() += payload.len();
        }
        assert_eq!(recovered, [1, 169, 170, 171, 183, 184, 185, 354, 5000]);
    }
}
