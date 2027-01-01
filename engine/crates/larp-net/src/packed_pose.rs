//! Lossless second pass over a compact player pose. No previous pose needed.
//! A confirmed template replaces the model, rig and mask with a connection-local
//! key. Frames sent before confirmation always carry their own layout.
//! Replace SXR2 with mode and count, then move the five stamp bytes before
//! the variable-length mask and rotations. Both sections end on a byte boundary.
//! Bits run low first, with zero padding. Translations and clips stay verbatim.
use crate::compact_pose;
use bytes::Bytes;
use std::collections::HashMap;
pub(crate) const TAG: u8 = 0x86;
const RAW_MASK: u8 = 7;
const CODED_TURNS: u8 = 8;
const LIMIT: usize = crate::proto::MAX_POSE + 9;

pub(crate) const TEMPLATE: u8 = 0x87;
/// Confirmed layout, one shared largest component and per-axis bit widths.
pub(crate) const AXES: u8 = 0x8d;
// Full packet with an ID just after the stamp. If it is lost, the next offer is
// independently decodable too. Only the reply needs a reliable stream.
pub(crate) const OFFER: u8 = 0x88;
const MIN_USES: u8 = 5;
pub(crate) const MAX_LAYOUTS: usize = 128;

#[derive(Clone, Copy)]
pub(crate) struct Candidate<'a> {
    pub id: u32,
    layout: &'a [u8],
}

impl<'a> Candidate<'a> {
    // The ID is opaque to the receiver. Only the sender computes it.
    pub fn new(current: &'a [u8]) -> Option<Self> {
        use std::hash::{DefaultHasher, Hasher};
        let layout = layout(current)?;
        let mut h = DefaultHasher::new();
        h.write(layout);
        Some(Self {
            id: h.finish() as u32,
            layout,
        })
    }
}

fn layout(compact: &[u8]) -> Option<&[u8]> {
    let n = u16::from_le_bytes(compact.get(21..23)?.try_into().ok()?) as usize;
    compact.get(13..27 + n.div_ceil(8))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PoseFormat {
    Original,
    Compact,
    Packed,
    Offer,
    Template,
    Axes,
}

// Count uses after feed selection, independently for each receiver. A
// short-lived mask never consumes a permanent slot. Only the counts can
// be forgotten: an offered ID must never change meaning on a connection.
#[derive(Default)]
pub(crate) struct Offers {
    counts: HashMap<u32, u8>,
    sent: HashMap<u32, (Vec<u8>, bool)>,
}
impl Offers {
    pub fn format(&mut self, key: Candidate<'_>) -> PoseFormat {
        use PoseFormat::*;
        if let Some((layout, confirmed)) = self.sent.get(&key.id) {
            if layout != key.layout {
                return Packed;
            }
            return if *confirmed { Template } else { Offer };
        }
        if self.sent.len() >= MAX_LAYOUTS {
            return Packed;
        }
        if self.counts.len() >= MAX_LAYOUTS && !self.counts.contains_key(&key.id) {
            self.counts.clear();
        }
        let uses = self.counts.entry(key.id).or_default();
        *uses += 1;
        if *uses < MIN_USES {
            return Packed;
        }
        self.counts.remove(&key.id);
        self.sent.insert(key.id, (key.layout.to_vec(), false));
        Offer
    }

    pub fn confirm(&mut self, id: u32) {
        if let Some((_, ready)) = self.sent.get_mut(&id) {
            *ready = true;
        }
    }
}

#[derive(Default)]
pub(crate) struct Templates(HashMap<u32, Vec<u8>>);

pub(crate) struct Packet {
    pub bytes: Bytes,
    turns: usize,
}

impl Packet {
    pub fn offer(&self, id: u32) -> Bytes {
        let mut v = Vec::with_capacity(self.bytes.len() + 4);
        v.push(OFFER);
        v.extend_from_slice(&self.bytes[1..30]);
        v.extend(id.to_le_bytes());
        v.extend_from_slice(&self.bytes[30..]);
        v.into()
    }

    pub fn reference(&self, id: u32) -> Bytes {
        let p = &self.bytes;
        let mut v = Vec::with_capacity(19 + p.len() - self.turns);
        v.push(TEMPLATE);
        v.extend_from_slice(&p[1..9]);
        v.push(p[9] & !RAW_MASK);
        v.extend(id.to_le_bytes());
        v.extend_from_slice(&p[25..30]);
        v.extend_from_slice(&p[self.turns..]);
        v.into()
    }
}

// Encode only if every joint omits the same quaternion component and
// the result beats the existing template. Zero bits means exactly 511.
// No reliance on another animation frame or an extra acknowledgement.
pub(crate) fn axes(compact: &[u8], template: &[u8]) -> Option<Bytes> {
    let (start, count) = compact_pose::layout(compact, true)?;
    let end = start + 5 + 4 * count;
    let words = &compact[start + 5..end];
    let largest = words[0] & 3;
    let mut widths = [0usize; 3];
    for chunk in words.chunks_exact(4) {
        if chunk[0] & 3 != largest { return None; }
        let word = u32::from_le_bytes(chunk.try_into().ok()?);
        for (i, width) in widths.iter_mut().enumerate() {
            let v = ((word >> (2 + 10 * i)) & 1023) as i32 - 511;
            if v != 0 {
                *width = (*width).max(33 - (v ^ (v >> 31)).leading_zeros() as usize);
            }
        }
    }
    let size = 21 + (widths.iter().sum::<usize>() * count).div_ceil(8) + compact.len() - end;
    if size >= template.len() { return None; }
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(template.get(..19)?);
    out[0] = AXES;
    out[9] = largest;
    out.push((widths[0] | widths[1] << 4) as u8);
    out.push(widths[2] as u8);
    let mut bits = Bits::new(&mut out);
    for chunk in words.chunks_exact(4) {
        let word = u32::from_le_bytes(chunk.try_into().ok()?);
        for (i, width) in widths.iter().copied().enumerate() {
            if width == 0 { continue; }
            let v = (word >> (2 + 10 * i)) & 1023;
            bits.emit(v - axis_base(width), width);
        }
    }
    bits.end();
    out.extend_from_slice(&compact[end..]);
    Some(out.into())
}

fn axis_base(width: usize) -> u32 {
    match width {
        0 => 511,
        10 => 0,
        _ => 511 - (1 << (width - 1)),
    }
}

struct Bits<'a> {
    data: &'a mut Vec<u8>,
    buf: u32,
    n: usize,
}
impl<'a> Bits<'a> {
    fn new(data: &'a mut Vec<u8>) -> Self {
        Self { data, buf: 0, n: 0 }
    }

    fn emit(&mut self, value: u32, width: usize) {
        self.buf |= value << self.n;
        self.n += width;
        while self.n >= 8 {
            self.data.push(self.buf as u8);
            self.buf >>= 8;
            self.n -= 8;
        }
    }
    fn end(self) {
        if self.n > 0 {
            self.data.push(self.buf as u8);
        }
    }
}

struct Read<'a> {
    bytes: &'a [u8],
    buf: u32,
    n: usize,
}
impl<'a> Read<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            buf: 0,
            n: 0,
        }
    }
    fn next(&mut self, width: usize) -> Option<u32> {
        while self.n < width {
            let (v, rest) = self.bytes.split_first()?;
            self.bytes = rest;
            self.buf |= u32::from(*v) << self.n;
            self.n += 8;
        }
        let v = self.buf & ((1 << width) - 1);
        self.buf >>= width;
        self.n -= width;
        Some(v)
    }
    fn rest(self) -> Option<&'a [u8]> {
        (self.buf == 0).then_some(self.bytes)
    }
}

// Rice-code the number of skipped joints before each set bit.
// A gap of g is (g >> k) zero bits, a one, then its k low bits.
fn write_mask(out: &mut Vec<u8>, mask: &[u8], k: usize) {
    let mut bits = Bits::new(out);
    let mut start = 0;
    for (i, &byte) in mask.iter().enumerate() {
        let mut value = byte;
        while value != 0 {
            let joint = 8 * i + value.trailing_zeros() as usize;
            let gap = joint - start;
            start = joint + 1;
            for _ in 0..gap >> k {
                bits.emit(0, 1)
            }
            bits.emit(1 | (((gap as u32) & ((1 << k) - 1)) << 1), 1 + k);
            value &= value - 1;
        }
    }
    bits.end()
}

// Low three bits select the mask. Width zero keeps the original raw or
// centre-biased code. Widths 1..9 use a fixed signed width about 511 (bit
// three set) or a one-bit escape to the original ten bits (bit three clear).
fn rotation_mode(data: &[u8]) -> u8 {
    let count = data.len() / 4;
    let mut hist = [0usize; 11];
    let mut centred = 2 * count;
    for q in data.chunks_exact(4) {
        let w = u32::from_le_bytes(q.try_into().unwrap());
        for shift in [2, 12, 22] {
            let x = ((w >> shift) & 1023) as i32 - 511;
            // Bits for the signed value, excluding redundant sign extension.
            let width = 33 - (x ^ (x >> 31)).leading_zeros() as usize;
            hist[width.min(10)] += 1;
            centred += match x {
                0 => 1,
                -16..=15 => 7,
                _ => 12,
            };
        }
    }
    let mut best = (data.len(), 0u8);
    best = best.min((centred.div_ceil(8), CODED_TURNS));
    let mut fits = 0;
    for (width, freq) in hist.iter().enumerate().take(10).skip(1) {
        fits += freq;
        let (bits, mode) = if fits == 3 * count {
            (fits * width, CODED_TURNS)
        } else {
            (3 * count + fits * width + (3 * count - fits) * 10, 0)
        };
        best = best.min(((bits + 2 * count).div_ceil(8), (width as u8) << 4 | mode));
        if fits == 3 * count {
            break;
        }
    }
    best.1
}

fn write_turns(out: &mut Vec<u8>, data: &[u8], mode: u8) {
    if mode == 0 {
        out.extend_from_slice(data);
        return;
    }
    let width = usize::from(mode >> 4);
    let mut bits = Bits::new(out);
    for q in data.chunks_exact(4) {
        let w = u32::from_le_bytes(q.try_into().unwrap());
        bits.emit(w & 3, 2);
        for shift in [2, 12, 22] {
            let x = (w >> shift) & 1023;
            if width == 0 {
                match x {
                    511 => bits.emit(0, 1),
                    495..=526 => bits.emit(1 | ((x - 495) << 2), 7),
                    _ => bits.emit(3 | (x << 2), 12),
                }
            } else {
                let offset = x.wrapping_sub(511 - (1 << (width - 1)));
                if mode & CODED_TURNS != 0 {
                    bits.emit(offset, width);
                } else if offset < (1 << width) {
                    bits.emit(offset << 1, width + 1);
                } else {
                    bits.emit((x << 1) | 1, 11);
                }
            }
        }
    }
    bits.end()
}

pub(crate) fn encode(b: &[u8]) -> Option<Packet> {
    if b.first() != Some(&compact_pose::TAG) {
        return None;
    }
    let (start, count) = compact_pose::layout(b, true)?;
    let n = u16::from_le_bytes([b[21], b[22]]) as usize;
    let k = (n / count).ilog2().min(6) as usize;
    let mut out = Vec::with_capacity(b.len());
    out.push(TAG);
    out.extend_from_slice(&b[1..9]);
    out.extend([k as u8, u8::try_from(count).ok()?]);
    out.extend_from_slice(&b[13..27]);
    out.extend_from_slice(&b[start..start + 5]);

    // Either section may be cheaper to send as is.
    let mask = &b[27..start];
    let base = out.len();
    write_mask(&mut out, mask, k);
    if out.len() - base >= mask.len() {
        out[9] = RAW_MASK;
        out.truncate(base);
        out.extend_from_slice(mask);
    }
    let end = start + 5 + count * 4;
    let words = &b[start + 5..end];
    let turns = out.len();
    let mode = rotation_mode(words);
    out[9] |= mode;
    write_turns(&mut out, words, mode);
    out.extend_from_slice(&b[end..]);
    Some(Packet {
        bytes: out.into(),
        turns,
    })
}

// Install only after the entire packet decodes. Duplicate offers still
// carry a fresh pose, but one reliable confirmation per entry suffices.
pub(crate) fn decode(
    b: &[u8],
    table: &mut Templates,
) -> Option<((u32, u32, Vec<u8>), Option<u32>)> {
    let compact = expand(b, table)?;
    let pose = compact_pose::unpack(&compact)?;
    let ack = if b[0] == OFFER && table.0.len() < MAX_LAYOUTS {
        let id = u32::from_le_bytes(b.get(30..34)?.try_into().ok()?);
        (!table.0.contains_key(&id)).then_some(id)
    } else {
        None
    };
    if let Some(id) = ack {
        table.0.insert(id, layout(&compact)?.to_vec());
    }
    Some((pose, ack))
}

fn expand(b: &[u8], table: &Templates) -> Option<Vec<u8>> {
    if b.len() < 19 || b.len() > LIMIT || b[9] >> 4 > 9 {
        return None;
    }
    let width = usize::from(b[9] >> 4);
    let mut out = Vec::with_capacity(LIMIT);
    out.push(compact_pose::TAG);
    out.extend_from_slice(&b[1..9]);
    out.extend_from_slice(b"SXR2");
    let (count, mut rest) = match b[0] {
        TAG | OFFER if b.len() >= 30 => {
            let (count, remaining) = read_layout(&mut out, b)?;
            out.extend_from_slice(&b[25..30]);
            (count, remaining)
        }
        TEMPLATE | AXES if b[0] == AXES || b[9] & RAW_MASK == 0 => {
            let id = u32::from_le_bytes(b[10..14].try_into().ok()?);
            let layout = table.0.get(&id)?;
            let n = usize::from(u16::from_le_bytes([layout[8], layout[9]]));
            let count = compact_pose::mask_count(n, &layout[14..])?;
            out.extend_from_slice(layout);
            out.extend_from_slice(&b[14..19]);
            (count, &b[19..])
        }
        _ => return None,
    };
    if b[0] == AXES {
        if b[9] > 3 || rest.len() < 2 { return None; }
        let widths = [rest[0] & 15, rest[0] >> 4, rest[1]].map(usize::from);
        if widths.iter().any(|&w| w > 10) { return None; }
        let mut bits = Read::new(&rest[2..]);
        for _ in 0..count {
            let mut word = u32::from(b[9]);
            for (i, w) in widths.iter().copied().enumerate() {
                let v = axis_base(w) + bits.next(w)?;
                if v == 1023 { return None; }
                word |= v << (2 + 10 * i);
            }
            out.extend(word.to_le_bytes());
        }
        rest = bits.rest()?;
    } else if width != 0 || b[9] & CODED_TURNS != 0 {
        let mut bits = Read::new(rest);
        for _ in 0..count {
            let mut word = bits.next(2)?;
            for shift in [2, 12, 22] {
                let x = if width != 0 {
                    if b[9] & CODED_TURNS != 0 || bits.next(1)? == 0 {
                        511 - (1 << (width - 1)) + bits.next(width)?
                    } else {
                        bits.next(10)?
                    }
                } else if bits.next(1)? == 0 {
                    511
                } else if bits.next(1)? == 0 {
                    495 + bits.next(5)?
                } else {
                    bits.next(10)?
                };
                word |= x << shift;
            }
            out.extend(word.to_le_bytes());
        }
        rest = bits.rest()?;
    } else {
        out.extend_from_slice(rest.get(..4 * count)?);
        rest = &rest[4 * count..];
    }
    if out.len() + rest.len() > LIMIT {
        return None;
    }
    out.extend_from_slice(rest);
    Some(out)
}

fn read_layout<'a>(out: &mut Vec<u8>, b: &'a [u8]) -> Option<(usize, &'a [u8])> {
    let k = usize::from(b[9] & RAW_MASK);
    let count = usize::from(b[10]);
    let n = u16::from_le_bytes([b[19], b[20]]) as usize;
    let start = 27 + n.div_ceil(8);
    if !(40..=4095).contains(&n) || !(40..=n).contains(&count) || start + 6 * count >= LIMIT {
        return None;
    }
    out.extend_from_slice(&b[11..25]);
    let mut rest = b.get(if b[0] == OFFER { 34 } else { 30 }..)?;
    if k == usize::from(RAW_MASK) {
        let mask = rest.get(..start - 27)?;
        if mask.iter().map(|b| b.count_ones() as usize).sum::<usize>() != count {
            return None;
        }
        out.extend_from_slice(mask);
        rest = &rest[start - 27..];
    } else {
        out.resize(start, 0);
        let mut bits = Read::new(rest);
        let mut idx = 0;
        for _ in 0..count {
            while bits.next(1)? == 0 {
                idx += 1 << k;
                if idx >= n {
                    return None;
                }
            }
            idx += bits.next(k)? as usize;
            if idx >= n {
                return None;
            }
            out[27 + idx / 8] |= 1 << (idx % 8);
            idx += 1;
        }
        rest = bits.rest()?;
    }
    Some((count, rest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{proto::encode_pose, server::crowd_meter::varied_pose};

    fn pose(ms: u32, fight: bool, car: bool) -> Vec<u8> {
        varied_pose(
            ms,
            if fight {
                16
            } else if car {
                4
            } else {
                8
            },
            false,
            None,
        )
    }

    fn pack(c: &[u8]) -> Option<Bytes> {
        Some(encode(c)?.bytes)
    }
    fn unpack(p: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
        decode(p, &mut Templates::default()).map(|(pose, _)| pose)
    }

    #[test]
    fn axes_keep_every_bit_and_need_a_confirmed_layout() {
        let mut savings = 0;
        let mut varied_savings = 0;
        for i in 0..80 {
            let body = if i < 20 {
                crate::server::crowd_meter::pose(i * 45, i % 3 == 0, i % 4 == 0)
            } else {
                varied_pose(i * 45, i as usize, i >= 50, None)
            };
            let c = compact_pose::pack(&encode_pose(7, i, &body)).unwrap();
            let packet = encode(&c).unwrap();
            let short = packet.reference(127);
            let mut table = Templates::default();
            // A different omitted component requires the existing format.
            let mut mixed = c.to_vec();
            let (start, _) = compact_pose::layout(&c, true).unwrap();
            mixed[start + 5] = (mixed[start + 5] & !3) | ((mixed[start + 9] ^ 1) & 3);
            assert!(axes(&mixed, &short).is_none());
            let Some(axis) = axes(&c, &short) else { continue };
            assert!(axis.len() < short.len());
            assert!(decode(&axis, &mut table).is_none());
            decode(&packet.offer(127), &mut table).unwrap();
            assert_eq!(expand(&axis, &table).unwrap(), c);
            assert_eq!(decode(&axis, &mut table), decode(&short, &mut table));
            if i < 20 { savings += short.len() - axis.len(); }
            else { varied_savings += short.len() - axis.len(); }
            let mut bad = axis.to_vec();
            bad[19] = 0xff;
            assert!(decode(&bad, &mut table).is_none());
            for n in 0..axis.len().saturating_sub(70) {
                assert!(decode(&axis[..n], &mut table).is_none());
            }
        }
        assert!(savings > 0 && varied_savings > 0);
    }

    #[test]
    fn preserves_compact_bytes_with_and_without_clips() {
        for ms in [0, 1234, u32::MAX] {
            for (fight, car) in [(true, false), (false, true)] {
                let c = compact_pose::pack(&encode_pose(7, 33, &pose(ms, fight, car))).unwrap();
                let p = pack(&c).unwrap();
                assert!(p.len() < c.len());
                assert_eq!(expand(&p, &Templates::default()).unwrap(), c);
                assert_eq!(unpack(&p).unwrap(), compact_pose::unpack(&c).unwrap());
                let offer = encode(&c).unwrap().offer(123);
                assert_eq!(
                    decode(&offer, &mut Templates::default()),
                    Some((unpack(&p).unwrap(), Some(123)))
                );
                if fight {
                    // Removing the optional clip leaves a valid pose with the same ID.
                    assert_eq!(
                        decode(&offer[..offer.len() - 19], &mut Templates::default())
                            .unwrap()
                            .1,
                        Some(123)
                    );
                }
            }
        }
    }

    #[test]
    fn dense_mask_and_wide_rotations_stay_raw() {
        let mut c = compact_pose::pack(&encode_pose(7, 33, &pose(0, false, false)))
            .unwrap()
            .to_vec();
        c[21..23].copy_from_slice(&80u16.to_le_bytes());
        c.splice(27..97, [255; 10]);
        c[42..42 + 320].fill(0);
        let mut p = pack(&c).unwrap().to_vec();
        assert_eq!(p[9], RAW_MASK);
        assert_eq!(expand(&p, &Templates::default()).unwrap(), c);
        p[30] = 0;
        assert!(unpack(&p).is_none());
    }

    #[test]
    fn rejects_truncated_data_and_invalid_headers() {
        let c = compact_pose::pack(&encode_pose(7, 33, &pose(9, false, false))).unwrap();
        let p = pack(&c).unwrap();
        for i in 0..p.len() {
            assert!(unpack(&p[..i]).is_none());
        }
        for (index, value) in [(0, 0), (9, 160), (10, 39), (10, 255), (20, 16)] {
            let mut bad = p.to_vec();
            bad[index] = value;
            assert!(unpack(&bad).is_none());
        }
        let mut bad = p.to_vec();
        bad[30..].fill(0);
        assert!(unpack(&bad).is_none());
    }

    #[test]
    fn offers_wait_for_reuse_and_recover_after_loss() {
        use PoseFormat::*;
        let mut sent = Offers::default();
        let mut received = Templates::default();
        let c = compact_pose::pack(&encode_pose(7, 1, &pose(123, false, false))).unwrap();
        let key = Candidate::new(&c).unwrap();
        let p = encode(&c).unwrap();
        let offer = p.offer(key.id);
        let short = p.reference(key.id);
        assert_eq!(offer.len(), p.bytes.len() + 4);
        sent.confirm(key.id);
        for _ in 1..MIN_USES {
            assert_eq!(sent.format(key), Packed);
        }
        assert_eq!(sent.format(key), Offer); // dropped
        assert_eq!(sent.format(key), Offer);
        for i in 0..offer.len() {
            assert!(decode(&offer[..i], &mut received).is_none());
        }
        assert!(received.0.is_empty());
        assert_eq!(
            decode(&offer, &mut received),
            Some((compact_pose::unpack(&c).unwrap(), Some(key.id)))
        );
        assert_eq!(decode(&offer, &mut received).unwrap().1, None);
        assert_eq!(sent.format(key), Offer);
        sent.confirm(key.id);
        assert_eq!(sent.format(key), Template);
        assert_eq!(expand(&short, &received).unwrap(), c);
        assert!(unpack(&short).is_none());
        for i in 0..short.len() {
            assert!(decode(&short[..i], &mut received).is_none());
        }
        let other = compact_pose::pack(&encode_pose(7, 2, &varied_pose(0, 2, true, None))).unwrap();
        let collision = Candidate {
            id: key.id,
            layout: layout(&other).unwrap(),
        };
        assert_eq!(sent.format(collision), Packed);
        let duplicate = encode(&other).unwrap().offer(key.id);
        assert_eq!(decode(&duplicate, &mut received).unwrap().1, None);
        assert_eq!(expand(&short, &received).unwrap(), c);
    }

    #[test]
    fn short_lived_masks_do_not_exhaust_templates() {
        use PoseFormat::*;
        let mut sent = Offers::default();
        let mut received = Templates::default();
        for pair in 0..2 * MAX_LAYOUTS {
            let raw = varied_pose(45, 2, true, Some(pair));
            let c = compact_pose::pack(&encode_pose(7, 1, &raw)).unwrap();
            let key = Candidate::new(&c).unwrap();
            assert_eq!(sent.format(key), Packed);
            assert_eq!(sent.format(key), Packed);
        }
        assert!(sent.sent.is_empty() && sent.counts.len() <= MAX_LAYOUTS);
        let c = compact_pose::pack(&encode_pose(7, 2, &pose(0, false, false))).unwrap();
        let p = encode(&c).unwrap();
        for id in 0..MAX_LAYOUTS as u32 {
            let key = Candidate {
                id,
                layout: layout(&c).unwrap(),
            };
            for _ in 0..MIN_USES {
                sent.format(key);
            }
            assert_eq!(sent.format(key), Offer);
            assert_eq!(decode(&p.offer(id), &mut received).unwrap().1, Some(id));
        }
        let id = MAX_LAYOUTS as u32;
        assert_eq!(
            sent.format(Candidate {
                id,
                layout: layout(&c).unwrap()
            }),
            Packed
        );
        assert_eq!(decode(&p.offer(id), &mut received).unwrap().1, None);
    }

    #[test]
    fn adaptive_widths_preserve_all_components_and_escape_outliers() {
        let mut c = compact_pose::pack(&encode_pose(7, 1, &pose(0, true, false)))
            .unwrap()
            .to_vec();
        let (start, count) = compact_pose::layout(&c, true).unwrap();
        for width in 1..=9 {
            for outlier in [false, true] {
                for i in 0..count {
                    let lo = 511 - (1u32 << (width - 1));
                    let hi = lo + (1u32 << width) - 1;
                    let x = if outlier && i == 0 { 1022 } else { lo };
                    let w = (i as u32 & 3) | (x << 2) | (hi << 12) | (lo << 22);
                    let at = start + 5 + 4 * i;
                    c[at..at + 4].copy_from_slice(&w.to_le_bytes());
                }
                let p = pack(&c).unwrap();
                if width == 5 {
                    assert_eq!(p[9] >> 4, width);
                    assert_eq!(p[9] & CODED_TURNS != 0, !outlier);
                }
                assert_eq!(expand(&p, &Templates::default()).unwrap(), c);
                let mut bad = p.to_vec();
                bad[9] |= 0xf0;
                assert!(unpack(&bad).is_none());
            }
        }
    }
}
