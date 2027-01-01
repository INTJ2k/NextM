//! Server -> receiver only, for receivers that agreed to [`COMPACT_STATE`].
//! A player's or object's state without the fields that hold their default
//! (no weapon, no car, no aim...): a set of bits says which follow. Lossless:
//! [`unpack`] gives back the very bytes [`pack`] was given, so receivers read
//! the same state as before. Each packet stands alone.
//!
//! When both peers support independent brief states, the relay quantizes
//! movement while preserving the entire sequence number and model in every
//! datagram. Losing or reordering another state cannot change how this one
//! decodes.
//!
//! [`COMPACT_STATE`]: crate::world::COMPACT_STATE
use crate::proto::Datagram;

const STATE: u8 = 0x82;
const OBJECT: u8 = 0x83;
/// The legacy tags of [`Datagram::State`] and [`Datagram::Object`].
const LEGACY: [u8; 2] = [1, 3];
/// The legacy fixed part; what follows it (extensions) is copied as it is.
const FIXED: usize = 95;
/// Kept always: who, seq, time, place, heading. Then health and flags.
const HEAD: std::ops::Range<usize> = 1..29;
const HEALTH_FLAGS: std::ops::Range<usize> = 45..49;
/// The rest of the fixed part: where it starts, how long, its default byte.
const OPTIONAL: [(usize, usize, u8); 10] = [
    (29, 4, 0),    // speed
    (33, 12, 0),   // velocity
    (49, 8, 0),    // weapon
    (57, 8, 0),    // vehicle
    (65, 8, 0),    // model
    (73, 4, 0),    // pitch
    (77, 4, 0),    // roll
    (81, 1, 0x80), // seat: NO_SEAT
    (82, 12, 0),   // aim
    (94, 1, 0),    // doors
];
const KNOWN: u16 = (1 << OPTIONAL.len()) - 1;
/// Longer than any legacy state the decoder takes (its extensions included).
const LIMIT: usize = 256;

/// The compact form of a legacy state or object datagram; `None` if it is
/// not one this can take back exactly.
pub(crate) fn pack(b: &[u8]) -> Option<Vec<u8>> {
    let tag = match *b.first()? {
        1 => STATE,
        3 => OBJECT,
        _ => return None,
    };
    if b.len() < FIXED || b.len() > LIMIT {
        return None;
    }
    Datagram::decode(b)?;
    let mut out = Vec::with_capacity(b.len());
    out.push(tag);
    out.extend_from_slice(&b[HEAD]);
    out.extend_from_slice(&b[HEALTH_FLAGS]);
    let mut present = 0u16;
    let at = out.len();
    out.extend_from_slice(&[0, 0]);
    for (i, &(start, len, default)) in OPTIONAL.iter().enumerate() {
        let field = &b[start..start + len];
        if field.iter().any(|&x| x != default) {
            present |= 1 << i;
            out.extend_from_slice(field);
        }
    }
    out[at..at + 2].copy_from_slice(&present.to_le_bytes());
    out.extend_from_slice(&b[FIXED..]);
    Some(out)
}

/// The legacy bytes of a compact state; `None` for anything else.
pub(crate) fn unpack(b: &[u8]) -> Option<Vec<u8>> {
    let legacy = match *b.first()? {
        STATE => LEGACY[0],
        OBJECT => LEGACY[1],
        _ => return None,
    };
    if b.len() > LIMIT {
        return None;
    }
    let head = HEAD.len() + HEALTH_FLAGS.len();
    let present = u16::from_le_bytes(b.get(1 + head..3 + head)?.try_into().ok()?);
    if present & !KNOWN != 0 {
        return None;
    }
    let mut out = vec![0u8; FIXED];
    out[0] = legacy;
    out[HEAD].copy_from_slice(b.get(1..1 + HEAD.len())?);
    out[HEALTH_FLAGS].copy_from_slice(b.get(1 + HEAD.len()..1 + head)?);
    let mut at = 3 + head;
    for (i, &(start, len, default)) in OPTIONAL.iter().enumerate() {
        if present & (1 << i) != 0 {
            out[start..start + len].copy_from_slice(b.get(at..at + len)?);
            at += len;
        } else {
            out[start..start + len].fill(default);
        }
    }
    out.extend_from_slice(&b[at..]);
    Datagram::decode(&out)?;
    Some(out)
}

/// The brief tags of a state and of an object.
const BRIEF: [u8; 2] = [0x89, 0x8a];
// Same movement precision as BRIEF, with a variable-width integer header.
// Omitted bytes are always zero, never inferred from an earlier state.
const SHORT: [u8; 2] = [0x8b, 0x8c];
const ID8: u16 = 1 << 11;
const SEQ16: u16 = 1 << 12;
const MS24: u16 = 1 << 13;
const MODEL_SHIFT: usize = 14;

/// Which of a brief state's parts follow its bits.
const B_SPEED: u16 = 1;
const B_VELOCITY: u16 = 2;
const B_WEAPON: u16 = 4;
const B_VEHICLE: u16 = 8;
/// The count's high 16 bits and the model.
const B_ANCHOR: u16 = 16;
const B_PITCH: u16 = 32;
const B_ROLL: u16 = 64;
const B_SEAT: u16 = 128;
const B_AIM: u16 = 256;
const B_DOORS: u16 = 512;
/// The place as three floats: some axis is past [`NEAR`] steps.
const B_FAR: u16 = 1024;
const B_KNOWN: u16 = 2047;
/// Flags and mandatory model and sequence data.
const BITS: std::ops::Range<usize> = 11..13;
const ANCHOR: std::ops::Range<usize> = 13..23;
/// Position step in metres and heading step in degrees.
const PLACE_STEP: f32 = 1.0 / 256.0;
const HEADING_STEP: f32 = 360.0 / 65536.0;
const SPEEDS: f32 = 100.0;
/// The most steps a place takes in 24 bits: 32.8 km.
const NEAR: i32 = (1 << 23) - 1;
fn i16_at(b: &[u8], at: usize) -> i16 {
    i16::from_le_bytes([b[at], b[at + 1]])
}

fn f32_at(b: &[u8], at: usize) -> f32 {
    f32::from_le_bytes(b[at..at + 4].try_into().expect("four bytes"))
}

/// `v` in steps of `1 / per`, or `None` past `most` (or not a number).
fn steps(v: f32, per: f32, most: f32) -> Option<i32> {
    (v.abs() <= most).then(|| (v * per).round() as i32)
}

/// Quantize only fields that fit. The relay falls back to compact otherwise.
pub(crate) fn brief(b: &[u8]) -> Option<Vec<u8>> {
    let tag = match *b.first()? {
        1 => BRIEF[0],
        3 => BRIEF[1],
        _ => return None,
    };
    if b.len() < FIXED || b.len() > LIMIT {
        return None;
    }
    Datagram::decode(b)?;
    let place: [i32; 3] = [
        steps(f32_at(b, 13), 256.0, 1e6)?,
        steps(f32_at(b, 17), 256.0, 1e6)?,
        steps(f32_at(b, 21), 256.0, 1e6)?,
    ];
    let heading = f32_at(b, 25);
    if !(0.0..=360.0).contains(&heading) {
        return None;
    }
    let speed = steps(f32_at(b, 29), SPEEDS, 327.67)?.clamp(-32767, 32767) as i16;
    let mut velocity = [0i16; 3];
    for (i, v) in velocity.iter_mut().enumerate() {
        *v = steps(f32_at(b, 33 + 4 * i), SPEEDS, 327.67)?.clamp(-32767, 32767) as i16;
    }
    // Keep both tilt angles exact for the vehicle and seat sync path.
    if [73, 77]
        .into_iter()
        .any(|at| !(0.0..=180.0).contains(&f32_at(b, at).abs()))
    {
        return None;
    }
    let mut out = Vec::with_capacity(b.len());
    out.push(tag);
    out.extend_from_slice(&b[1..7]); // who, the count's low bits
    out.extend_from_slice(&b[9..13]); // time
    let mut bits = B_ANCHOR;
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&b[7..9]);
    out.extend_from_slice(&b[65..73]);
    if place.iter().any(|q| q.abs() > NEAR) {
        bits |= B_FAR;
        out.extend_from_slice(&b[13..25]);
    } else {
        for q in place {
            out.extend_from_slice(&q.to_le_bytes()[..3]);
        }
    }
    out.extend_from_slice(&((heading / HEADING_STEP).round().min(65535.0) as u16).to_le_bytes());
    out.extend_from_slice(&b[45..49]); // health, flags
    if speed != 0 {
        bits |= B_SPEED;
        out.extend_from_slice(&speed.to_le_bytes());
    }
    if velocity != [0; 3] {
        bits |= B_VELOCITY;
        for v in velocity {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    for (bit, at, len, default) in [
        (B_WEAPON, 49, 8, 0),
        (B_VEHICLE, 57, 8, 0),
        (B_PITCH, 73, 4, 0),
        (B_ROLL, 77, 4, 0),
        (B_SEAT, 81, 1, 0x80),
        (B_AIM, 82, 12, 0),
        (B_DOORS, 94, 1, 0),
    ] {
        if b[at..at + len].iter().any(|&x| x != default) {
            bits |= bit;
            out.extend_from_slice(&b[at..at + len]);
        }
    }
    out.extend_from_slice(&b[FIXED..]);
    out[BITS].copy_from_slice(&bits.to_le_bytes());
    Some(out)
}

// Encode once per source state, even when the audience mixes formats.
pub(crate) fn short(brief: &[u8]) -> Option<Vec<u8>> {
    let tag = SHORT[BRIEF.iter().position(|t| Some(t) == brief.first())?];
    let full = brief.get(ANCHOR)?;
    let mut bits = u16::from_le_bytes(brief[BITS].try_into().ok()?);
    if bits & B_ANCHOR == 0 || bits & !B_KNOWN != 0 { return None; }
    let model = &full[2..];
    let width = [1, 2, 4, 8].into_iter().position(|n| model[n..].iter().all(|&b| b == 0))?;
    bits |= (width as u16) << MODEL_SHIFT;
    if brief[2..5] == [0; 3] { bits |= ID8; }
    if full[..2] == [0; 2] { bits |= SEQ16; }
    if brief[10] == 0 { bits |= MS24; }
    let mut out = Vec::with_capacity(brief.len());
    out.push(tag);
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(if bits & ID8 != 0 { &brief[1..2] } else { &brief[1..5] });
    out.extend_from_slice(&brief[5..7]);
    if bits & SEQ16 == 0 { out.extend_from_slice(&full[..2]); }
    out.extend_from_slice(if bits & MS24 != 0 { &brief[7..10] } else { &brief[7..11] });
    out.extend_from_slice(&model[..1 << width]);
    out.extend_from_slice(&brief[ANCHOR.end..]);
    Some(out)
}

fn take<'a>(b: &'a [u8], at: &mut usize, n: usize) -> Option<&'a [u8]> {
    let part = b.get(*at..*at + n)?;
    *at += n;
    Some(part)
}

/// Read any individual negotiated format without looking at previous packets.
pub(crate) fn read_any(b: &[u8]) -> Option<Vec<u8>> {
    if matches!(*b.first()?, STATE | OBJECT) {
        return unpack(b);
    }
    expand(b, |out| Datagram::decode(out).map(|_| out.to_vec()))
}

fn place_coord(q: &[u8]) -> f32 {
    let signed = i32::from_le_bytes([q[0], q[1], q[2], if q[2] & 0x80 != 0 { 0xff } else { 0 }]);
    signed as f32 * PLACE_STEP
}

fn expand<T>(b: &[u8], consume: impl FnOnce(&[u8]) -> Option<T>) -> Option<T> {
    if b.len() > LIMIT { return None; }
    let tag = *b.first()?;
    if !SHORT.contains(&tag) && !BRIEF.contains(&tag) { return None; }
    let mut out = [0u8; FIXED + LIMIT];
    let (bits, mut at) = if let Some(i) = SHORT.iter().position(|&t| t == tag) {
        out[0] = LEGACY[i];
        let bits = u16::from_le_bytes(b.get(1..3)?.try_into().ok()?);
        let mut at = 3;
        for (start, width) in [
            (1, if bits & ID8 != 0 { 1 } else { 4 }),
            (5, if bits & SEQ16 != 0 { 2 } else { 4 }),
            (9, if bits & MS24 != 0 { 3 } else { 4 }),
            (65, 1 << (bits >> MODEL_SHIFT)),
        ] {
            out[start..start + width].copy_from_slice(take(b, &mut at, width)?);
        }
        (bits & B_KNOWN, at)
    } else {
        out[0] = LEGACY[BRIEF.iter().position(|&t| t == tag)?];
        let bits = u16::from_le_bytes(b.get(BITS)?.try_into().ok()?);
        if bits & !B_KNOWN != 0 { return None; }
        let full = b.get(ANCHOR)?;
        out[1..7].copy_from_slice(&b[1..7]);
        out[7..9].copy_from_slice(&full[..2]);
        out[9..13].copy_from_slice(&b[7..11]);
        out[65..73].copy_from_slice(&full[2..]);
        (bits, ANCHOR.end)
    };
    // Neither format depends on prior packets or a previous owner.
    if bits & B_ANCHOR == 0 { return None; }
    if bits & B_FAR != 0 {
        out[13..25].copy_from_slice(take(b, &mut at, 12)?);
    } else {
        for (i, q) in take(b, &mut at, 9)?.chunks_exact(3).enumerate() {
            out[13 + 4 * i..17 + 4 * i].copy_from_slice(&place_coord(q).to_le_bytes());
        }
    }
    let heading = take(b, &mut at, 2)?;
    out[25..29].copy_from_slice(
        &(f32::from(u16::from_le_bytes([heading[0], heading[1]])) * HEADING_STEP).to_le_bytes(),
    );
    out[45..49].copy_from_slice(take(b, &mut at, 4)?);
    if bits & B_SPEED != 0 {
        out[29..33]
            .copy_from_slice(&(f32::from(i16_at(take(b, &mut at, 2)?, 0)) / SPEEDS).to_le_bytes());
    }
    if bits & B_VELOCITY != 0 {
        let v = take(b, &mut at, 6)?;
        for i in 0..3 {
            out[33 + 4 * i..37 + 4 * i]
                .copy_from_slice(&(f32::from(i16_at(v, 2 * i)) / SPEEDS).to_le_bytes());
        }
    }
    for (bit, start, len) in [(B_WEAPON, 49, 8), (B_VEHICLE, 57, 8)] {
        if bits & bit != 0 {
            out[start..start + len].copy_from_slice(take(b, &mut at, len)?);
        }
    }
    out[81] = 0x80;
    for (bit, start, len) in [
        (B_PITCH, 73, 4),
        (B_ROLL, 77, 4),
        (B_SEAT, 81, 1),
        (B_AIM, 82, 12),
        (B_DOORS, 94, 1),
    ] {
        if bits & bit != 0 {
            out[start..start + len].copy_from_slice(take(b, &mut at, len)?);
        }
    }
    let tail = b.get(at..)?;
    let end = FIXED + tail.len();
    out[FIXED..end].copy_from_slice(tail);
    consume(&out[..end])
}

// Player motion only. Every group starts with a zeroed row, so a
// missing or reordered datagram never changes another packet's meaning.
pub(crate) const GROUP: u8 = 0x8e;
pub(crate) const GROUP_LIMIT: usize = 1080;
pub(crate) const GROUP_COUNT: usize = 30;
const ROW: usize = 64;

pub(crate) struct Group {
    bytes: Vec<u8>,
    previous: [u8; ROW],
    masks: [u8; 8],
    width: usize,
}

impl Default for Group {
    fn default() -> Self {
        Self { bytes: Vec::new(), previous: [0; ROW], masks: [0; 8], width: 0 }
    }
}

impl Group {
    // Keep short headers aligned across one- and four-byte player IDs.
    // Bounds are checked before consuming a queued state.
    pub(crate) fn push(&mut self, b: &[u8], limit: usize) -> bool {
        if b.first() != Some(&SHORT[0]) || !(7..=ROW + 1).contains(&b.len()) {
            return false;
        }
        let mut row = [0; ROW];
        let mut bits = u16::from_le_bytes([b[1], b[2]]);
        let len = if bits & ID8 != 0 {
            if b.len() + 2 > ROW {
                return false;
            }
            bits &= !ID8;
            row[..2].copy_from_slice(&bits.to_le_bytes());
            row[2] = b[3];
            row[6..b.len() + 2].copy_from_slice(&b[4..]);
            b.len() + 2
        } else {
            row[..b.len() - 1].copy_from_slice(&b[1..]);
            b.len() - 1
        };
        if self.bytes.is_empty() {
            self.bytes.reserve(limit.min(GROUP_LIMIT));
            self.bytes.extend_from_slice(&[GROUP, 0]);
        }
        let at = self.bytes.len();
        if self.bytes[1] as usize >= GROUP_COUNT {
            return false;
        }
        // A high bit reuses the previous width. Low bits mark blocks
        // with a new mask. Wider rows keep the literal header.
        let reuse = len == self.width && len <= 56;
        let mut masks = [0u8; 8];
        self.bytes.push(if reuse { 0x80 } else { len as u8 });
        for (block, chunk) in row[..len].chunks(8).enumerate() {
            let mut mask = 0u8;
            for (i, &v) in chunk.iter().enumerate() {
                mask |= u8::from(v != self.previous[block * 8 + i]) << i;
            }
            masks[block] = mask;
            if !reuse || mask != self.masks[block] {
                if reuse { self.bytes[at] |= 1 << block; }
                self.bytes.push(mask);
            }
            while mask != 0 {
                self.bytes.push(chunk[mask.trailing_zeros() as usize]);
                mask &= mask - 1;
            }
        }
        if self.bytes.len() > limit.min(GROUP_LIMIT) {
            self.bytes.truncate(at);
            return false;
        }
        self.previous = row;
        self.width = len;
        self.masks = masks;
        self.bytes[1] += 1;
        true
    }

    pub(crate) fn finish(self) -> bytes::Bytes {
        self.bytes.into()
    }
}

// Most rows in a crowd are movement without extensions. Read those directly,
// without expanding a short row into a full wire packet and parsing that again.
// Any other layout (including a shot counter or boarding phase) uses the full
// decoder. Group rows always use a four-byte player ID.
fn motion_row(row: &[u8]) -> Option<(u32, crate::proto::PlayerState)> {
    let bits = u16::from_le_bytes(row.get(1..3)?.try_into().ok()?);
    let fields = bits & B_KNOWN;
    if fields & !(B_SPEED | B_VELOCITY) != B_ANCHOR || bits & ID8 != 0 {
        return None;
    }
    let seq_width = if bits & SEQ16 != 0 { 2 } else { 4 };
    let ms_width = if bits & MS24 != 0 { 3 } else { 4 };
    let model_width = 1 << (bits >> MODEL_SHIFT);
    let base = 7 + seq_width + ms_width + model_width;
    let speed_bytes = if fields & B_SPEED != 0 { 2 } else { 0 };
    let velocity_bytes = if fields & B_VELOCITY != 0 { 6 } else { 0 };
    if row.len() != base + 15 + speed_bytes + velocity_bytes { return None; }

    let mut at = 3;
    let id = u32::from_le_bytes(take(row, &mut at, 4)?.try_into().ok()?);
    let mut seq = [0; 4];
    let mut time = [0; 4];
    let mut model = [0; 8];
    seq[..seq_width].copy_from_slice(take(row, &mut at, seq_width)?);
    time[..ms_width].copy_from_slice(take(row, &mut at, ms_width)?);
    model[..model_width].copy_from_slice(take(row, &mut at, model_width)?);
    let mut pos = [0.0; 3];
    for v in &mut pos {
        let q = take(row, &mut at, 3)?;
        *v = place_coord(q);
    }
    let heading = u16::from_le_bytes(take(row, &mut at, 2)?.try_into().ok()?) as f32 * HEADING_STEP;
    let health = i16_at(row, at);
    let flags = i16_at(row, at + 2) as u16;
    at += 4;
    let mut speed = 0.0;
    if speed_bytes != 0 {
        speed = f32::from(i16_at(row, at)) / SPEEDS;
        at += 2;
    }
    let mut velocity = [0.0; 3];
    if velocity_bytes != 0 {
        for v in &mut velocity {
            *v = f32::from(i16_at(row, at)) / SPEEDS;
            at += 2;
        }
    }
    Some((id, crate::proto::PlayerState {
        seq: u32::from_le_bytes(seq), time: u32::from_le_bytes(time),
        model: u64::from_le_bytes(model), pos, heading, speed, velocity,
        health, flags, ..Default::default()
    }))
}

// A literal length and masks or a repeated width and selected new masks.
// Recover and validate the entire packet before applying any movement.
#[derive(Default)]
pub(crate) struct GroupReader(Vec<(u32, crate::proto::PlayerState)>);

impl GroupReader {
    pub(crate) fn read(&mut self, b: &[u8]) -> Option<&[(u32, crate::proto::PlayerState)]> {
        self.0.clear();
        decode_rows(b, &mut self.0)?;
        Some(&self.0)
    }
}

#[cfg(test)]
pub(crate) fn read_group(b: &[u8]) -> Option<Vec<(u32, crate::proto::PlayerState)>> {
    let mut reader = GroupReader::default();
    reader.read(b)?;
    Some(reader.0)
}

fn decode_rows(b: &[u8], frames: &mut Vec<(u32, crate::proto::PlayerState)>) -> Option<()> {
    if b.first() != Some(&GROUP) || b.len() > GROUP_LIMIT {
        return None;
    }
    let n = usize::from(*b.get(1)?);
    if !(2..=GROUP_COUNT).contains(&n) {
        return None;
    }
    frames.reserve(n);
    let mut row = [0u8; ROW + 1];
    row[0] = SHORT[0];
    let mut at = 2;
    let mut len = 0usize;
    let mut masks = [0u8; 8];
    for _ in 0..n {
        let header = take(b, &mut at, 1)?[0];
        let reuse = header & 0x80 != 0;
        if reuse {
            if len == 0 || len > 56 || (header & 0x7f) >> len.div_ceil(8) != 0 {
                return None;
            }
        } else {
            len = usize::from(header);
            if !(6..=ROW).contains(&len) {
                return None;
            }
        }
        for (block, chunk) in row[1..=len].chunks_mut(8).enumerate() {
            if !reuse || header & (1 << block) != 0 {
                masks[block] = take(b, &mut at, 1)?[0];
            }
            let mut mask = masks[block];
            while mask != 0 {
                let i = mask.trailing_zeros() as usize;
                *chunk.get_mut(i)? = take(b, &mut at, 1)?[0];
                mask &= mask - 1;
            }
        }
        row[len + 1..].fill(0);
        if u16::from_le_bytes([row[1], row[2]]) & ID8 != 0 {
            return None;
        }
        if let Some(frame) = motion_row(&row[..=len]) {
            frames.push(frame);
            continue;
        }
        let (Datagram::State { from, state }, None) = expand(&row[..=len], Datagram::decode_relay)? else {
            return None;
        };
        frames.push((from, state));
    }
    (at == b.len()).then_some(())
}

/// How a receiver takes states.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Form {
    Legacy,
    Compact,
    Brief,
    Short,
}

impl Form {
    /// Each newer encoding requires every underlying capability.
    pub(crate) fn of(bits: u32, brief: bool, short: bool) -> Self {
        match (bits & crate::world::COMPACT_STATE != 0, brief, short) {
            (false, _, _) => Form::Legacy,
            (true, false, _) => Form::Compact,
            (true, true, false) => Form::Brief,
            (true, true, true) => Form::Short,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{DriverInputs, PlayerState, VehicleLights, flags};

    fn on_foot() -> PlayerState {
        PlayerState {
            seq: 7,
            time: 1234,
            model: 42,
            health: 200,
            heading: 93.5,
            speed: 3.25,
            velocity: [1.5, -2.0, 0.0],
            pos: [-1200.5, 3400.25, 31.0],
            flags: flags::RUNNING,
            ..Default::default()
        }
    }

    fn motion(from: u32, state: PlayerState) -> Vec<u8> {
        short(&brief(&Datagram::State { from, state }.encode()).unwrap()).unwrap()
    }

    #[test]
    fn grouped_motion_matches_the_full_decoder_and_reuses_only_storage() {
        let mut reader = GroupReader::default();
        for model in [0, 255, 256, 0x1_0000, u64::MAX] {
            for seq in [0, 65535, 65536, u32::MAX] {
                for time in [0, 0xff_ffff, u32::MAX] {
                    let mut packet = Group::default();
                    let mut expected = Vec::new();
                    for id in 256..260 {
                        let s = PlayerState {
                            seq, time, model, pos: [-32767.99, -0.01, 32767.0],
                            health: -5, flags: flags::RUNNING,
                            speed: if id & 1 != 0 { -3.42 } else { 0.0 },
                            velocity: if id & 2 != 0 { [1.77, -0.51, 3.1] } else { [0.0; 3] },
                            ..on_foot()
                        };
                        let raw = motion(id, s);
                        let Some(Datagram::State { state, .. }) =
                            Datagram::decode(&read_any(&raw).unwrap()) else { unreachable!() };
                        assert_eq!(motion_row(&raw), Some((id, state)));
                        assert!(packet.push(&raw, GROUP_LIMIT));
                        expected.push((id, state));
                    }
                    let packet = packet.finish();
                    assert_eq!(reader.read(&packet).unwrap(), expected);
                    assert!(reader.read(&packet[..packet.len() - 1]).is_none());
                    assert_eq!(reader.read(&packet).unwrap(), expected);
                }
            }
        }
        let s = PlayerState { shot_count: Some(1), ..on_foot() };
        assert!(motion_row(&motion(256, s)).is_none());
    }

    #[test]
    fn clock_and_short_movement_are_distinct_even_with_both_vehicle_extensions() {
        use crate::boarding::{Boarding, Phase};
        let tag = crate::net_clock::TAG;
        assert!(![&LEGACY[..], &BRIEF, &SHORT, &[STATE, OBJECT, GROUP]].concat().contains(&tag));
        let echo = Datagram::Echo { nonce: crate::net_clock::ASK, sent_micros: 100 }.encode();
        let reply = crate::net_clock::answer(&echo, 300).unwrap();
        assert!(read_any(&reply).is_none());
        let car = PlayerState {
            vehicle: 123, seat: 0, seat_parent: 7,
            flags: flags::IN_VEHICLE | flags::AIMING | flags::SHOOTING,
            vehicle_damage: Some([0.5, 12.0, 65_536.0]),
            aim: [10.0, 1.0, 2.0],
            boarding: Some(Boarding { phase: Phase::Leave, car: 7, seat: 0, start: 1100 }),
            ..on_foot()
        };
        let full = Datagram::State { from: 33, state: car }.encode();
        let brief = brief(&full).unwrap();
        let short = short(&brief).unwrap();
        for packet in [pack(&full).unwrap(), brief, short] {
            assert!(crate::net_clock::decode(&packet).is_none());
            let Some(Datagram::State { state, .. }) = Datagram::decode(&read_any(&packet).unwrap()) else {
                panic!("vehicle state was lost");
            };
            assert_eq!(state.vehicle_damage, car.vehicle_damage);
            assert_eq!(state.boarding, car.boarding);
            assert_eq!(state.aim, car.aim);
        }
    }

    #[test]
    fn independent_groups_keep_short_precision_across_mixed_headers_and_loss() {
        let mut packets = Vec::new();
        let mut expected = Vec::new();
        for phase in 0..3u32 {
            let mut packet = Group::default();
            let mut want = Vec::new();
            for (i, id) in [1, 255, 256, 70000, u32::MAX].into_iter().enumerate() {
                let state = PlayerState {
                    seq: [0, 65535, 65536, u32::MAX, 1][i],
                    time: [0, 0xffffff, 0x1000000, u32::MAX, phase][i],
                    model: [42, 255, 65535, u32::MAX as u64, u64::MAX][i],
                    health: 199 - phase as i16,
                    pos: [-11.23, 126.02, 4.5],
                    weapon: if i == 1 { u64::MAX } else { 0 },
                    ..on_foot()
                };
                let b = motion(id, state);
                assert!(packet.push(&b, GROUP_LIMIT));
                want.push(Datagram::decode_relay(&read_any(&b).unwrap()).unwrap().0);
            }
            expected.push(want);
            packets.push(packet.finish());
        }
        // Lose the middle packet, replay the last one and reorder.
        for i in [2, 2, 0] {
            let got: Vec<_> = read_group(&packets[i])
                .unwrap()
                .into_iter()
                .map(|(from, state)| Datagram::State { from, state })
                .collect();
            assert_eq!(got, expected[i]);
        }
    }

    #[test]
    fn group_reuses_masks_only_within_one_packet_and_rolls_back_failed_rows() {
        let a = motion(1, on_foot());
        let b = motion(2, on_foot());
        let mut g = Group::default();
        assert!(g.push(&a, GROUP_LIMIT));
        assert!(g.push(&b, GROUP_LIMIT));
        let before = g.bytes.len();
        assert!(!g.push(&b, before));
        assert!(g.push(&a, GROUP_LIMIT));
        // The ID changes again. Only a header and the new ID byte are needed.
        assert_eq!(&g.bytes[before..], &[0x80, 1]);
        let mut bytes = g.finish().to_vec();
        let ids: Vec<_> = read_group(&bytes).unwrap().into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, [1, 2, 1]);
        bytes[before] = 0xc0; // block outside this short row
        assert!(read_group(&bytes).is_none());
        bytes[2] = 0x80; // no previous row
        assert!(read_group(&bytes).is_none());
    }

    #[test]
    fn group_rejects_partial_packets_and_stays_inside_the_send_budget() {
        let b = motion(1, on_foot());
        let mut g = Group::default();
        assert!(!g.push(&b, 2));
        assert!(!g.push(&[GROUP; 20], GROUP_LIMIT));
        for _ in 0..GROUP_COUNT {
            assert!(g.push(&b, GROUP_LIMIT));
        }
        assert!(!g.push(&b, GROUP_LIMIT));
        let bytes = g.finish();
        assert_eq!(read_group(&bytes).unwrap().len(), GROUP_COUNT);
        for cut in 0..bytes.len() {
            assert!(read_group(&bytes[..cut]).is_none());
        }
        for (index, value) in [(0, 1), (1, 1), (1, 31), (2, 0), (2, 65)] {
            let mut bad = bytes.to_vec();
            bad[index] = value;
            assert!(read_group(&bad).is_none());
        }
        let mut trailing = bytes.to_vec();
        trailing.push(0);
        assert!(read_group(&trailing).is_none());
        trailing.resize(GROUP_LIMIT + 1, 0);
        assert!(read_group(&trailing).is_none());
    }

    #[test]
    fn gives_back_the_same_bytes() {
        let foot = on_foot();
        let armed = PlayerState {
            weapon: 0x1234_5678_9abc_def0,
            aim: [1.0, 2.0, -3.0],
            ..foot
        };
        let still = PlayerState {
            speed: 0.0,
            velocity: [0.0; 3],
            ..foot
        };
        let negative_zero = PlayerState {
            speed: -0.0,
            ..foot
        };
        let car = PlayerState {
            vehicle: 99,
            seat: -1,
            seat_parent: 5,
            flags: flags::IN_VEHICLE | flags::DRIVER,
            pitch: 2.5,
            roll: -1.0,
            doors: 3,
            driver_inputs: Some(DriverInputs {
                steer: 0.2,
                throttle: 0.45,
                ..Default::default()
            }),
            lights: Some(VehicleLights { flags: 1, siren: 2 }),
            ..foot
        };
        for s in [
            foot,
            armed,
            still,
            negative_zero,
            car,
            PlayerState::default(),
        ] {
            for d in [
                Datagram::State { from: 9, state: s },
                Datagram::Object { id: 11, state: s },
            ] {
                let legacy = d.encode();
                let compact = pack(&legacy).unwrap();
                assert!(
                    compact.len() <= legacy.len() + 2,
                    "{} {}",
                    compact.len(),
                    legacy.len()
                );
                assert_eq!(unpack(&compact).unwrap(), legacy);
                assert_eq!(
                    Datagram::decode(&unpack(&compact).unwrap()),
                    Datagram::decode(&legacy)
                );
            }
        }
    }

    #[test]
    fn on_foot_is_much_smaller() {
        let legacy = Datagram::State {
            from: 9,
            state: on_foot(),
        }
        .encode();
        let compact = pack(&legacy).unwrap();
        assert_eq!((legacy.len(), compact.len()), (95, 59));
    }

    #[test]
    fn refuses_what_it_does_not_know() {
        assert!(pack(&[2; 17]).is_none());
        assert!(
            unpack(
                &Datagram::State {
                    from: 1,
                    state: on_foot()
                }
                .encode()
            )
            .is_none()
        );
        let compact = pack(
            &Datagram::State {
                from: 1,
                state: on_foot(),
            }
            .encode(),
        )
        .unwrap();
        for i in 0..compact.len() {
            assert!(unpack(&compact[..i]).is_none(), "{i}");
        }
        let mut unknown = compact.clone();
        unknown[34] |= 0x80;
        assert!(unpack(&unknown).is_none());
        let mut long = compact;
        long.resize(LIMIT + 1, 0);
        assert!(unpack(&long).is_none());
    }

    fn state_of(d: Option<Datagram>) -> PlayerState {
        match d {
            Some(Datagram::State { state, .. } | Datagram::Object { state, .. }) => state,
            other => panic!("{other:?}"),
        }
    }

    /// Real-range states, brief and back, with full model and sequence:
    /// each quantity within its step, all else as it was, far under what
    /// the idle filter calls still (idle.rs: 2 cm, 0.5 degrees, 0.05 m/s).
    #[test]
    fn brief_states_come_back_within_their_steps() {
        let mut seed = 0x2545_f491_u32;
        let mut next = |lo: f32, hi: f32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            lo + (hi - lo) * (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        let (mut place, mut angle, mut speed) = (0f32, 0f32, 0f32);
        for i in 0..4000u32 {
            let reach = if i % 10 == 0 { 99_000.0 } else { 32_000.0 };
            let mut s = PlayerState {
                seq: i.wrapping_mul(40_503),
                time: i * 50,
                model: 0x1234_5678_9abc_def0 ^ u64::from(i % 3),
                health: 200,
                flags: flags::RUNNING,
                pos: [
                    next(-reach, reach),
                    next(-reach, reach),
                    next(-200.0, 2000.0),
                ],
                heading: if i % 50 == 0 {
                    359.999
                } else {
                    next(0.0, 360.0)
                },
                speed: next(-300.0, 300.0),
                velocity: [next(-170.0, 170.0), next(-170.0, 170.0), next(-30.0, 30.0)],
                ..Default::default()
            };
            if i % 3 == 0 {
                s.vehicle = 99;
                s.seat = -1;
                s.flags = flags::IN_VEHICLE | flags::DRIVER;
                s.pitch = next(-180.0, 180.0);
                s.roll = if i % 30 == 0 {
                    -180.0
                } else {
                    next(-180.0, 180.0)
                };
                s.doors = 5;
                s.driver_inputs = Some(DriverInputs {
                    steer: 0.2,
                    throttle: 0.45,
                    ..Default::default()
                });
                s.lights = Some(VehicleLights { flags: 1, siren: 2 });
            } else if i % 3 == 1 {
                s.weapon = 0x1111_2222_3333_4444;
                s.aim = [next(-500.0, 500.0), next(-500.0, 500.0), 31.25];
                s.flags |= flags::AIMING;
                s.armour = Some(50.0);
            }
            let d = if i % 2 == 0 {
                Datagram::State { from: 9, state: s }
            } else {
                Datagram::Object { id: 11, state: s }
            };
            let legacy = d.encode();
            let sent = state_of(Datagram::decode(&legacy));
            let whole = brief(&legacy).expect("fits");
            assert!(whole.len() < pack(&legacy).unwrap().len());
            let got = state_of(Datagram::decode(&read_any(&whole).unwrap()));
            for a in 0..3 {
                place = place.max((got.pos[a] - sent.pos[a]).abs());
                speed = speed.max((got.velocity[a] - sent.velocity[a]).abs());
            }
            speed = speed.max((got.speed - sent.speed).abs());
            angle = angle.max((got.heading - sent.heading).abs());
            let rest = PlayerState {
                pos: got.pos,
                heading: got.heading,
                speed: got.speed,
                velocity: got.velocity,
                ..sent
            };
            assert_eq!(got, rest, "{i}");
        }
        assert!(place <= PLACE_STEP / 2.0 + 1e-6, "{place}");
        assert!(angle <= HEADING_STEP + 1e-6, "{angle}");
        assert!(speed <= 0.005 + 1e-4, "{speed}");
        assert!(
            place <= 0.002 && angle <= 0.01,
            "a tenth of idle.rs's 2 cm and a fiftieth of its 0.5 degrees"
        );
    }

    #[test]
    fn a_running_player_is_brief() {
        let legacy = Datagram::State {
            from: 9,
            state: on_foot(),
        }
        .encode();
        let whole = brief(&legacy).unwrap();
        assert_eq!(
            (legacy.len(), pack(&legacy).unwrap().len(), whole.len()),
            (95, 59, 46)
        );
        let car = Datagram::Object {
            id: 3,
            state: PlayerState {
                vehicle: 99,
                pitch: 2.5,
                roll: -1.0,
                ..on_foot()
            },
        }
        .encode();
        assert_eq!(
            (
                car.len(),
                pack(&car).unwrap().len(),
                brief(&car).unwrap().len()
            ),
            (95, 75, 62)
        );
    }

    #[test]
    fn brief_refuses_what_it_does_not_fit_or_know() {
        for bad in [
            PlayerState {
                heading: 360.5,
                ..on_foot()
            },
            PlayerState {
                speed: 400.0,
                ..on_foot()
            },
            PlayerState {
                velocity: [0.0, f32::NAN, 0.0],
                ..on_foot()
            },
            PlayerState {
                roll: 190.0,
                ..on_foot()
            },
        ] {
            assert!(
                brief(
                    &Datagram::State {
                        from: 1,
                        state: bad
                    }
                    .encode()
                )
                .is_none()
            );
        }
        assert!(brief(&[2; 17]).is_none());
        let whole = brief(
            &Datagram::State {
                from: 1,
                state: on_foot(),
            }
            .encode(),
        )
        .unwrap();
        for i in 0..whole.len() {
            assert!(read_any(&whole[..i]).is_none(), "truncated at {i}");
        }
        assert!(unpack(&whole).is_none());
        let mut unknown = whole.clone();
        unknown[BITS.end - 1] |= 0x80;
        assert!(read_any(&unknown).is_none());
        let mut short = whole;
        short[BITS.start] &= !(B_ANCHOR as u8);
        assert!(read_any(&short).is_none());
        short.drain(ANCHOR);
        assert!(read_any(&short).is_none());
    }

    #[test]
    fn reordered_and_lost_model_updates_do_not_change_later_states() {
        // An old packet arriving after the first five updates used to
        // overwrite the learned model for the next nineteen states.
        for object in [false, true] {
            let packet = |seq: u32| {
                let model = if seq == 1 { 42 } else { 77 };
                let state = PlayerState {
                    seq,
                    model,
                    ..on_foot()
                };
                let data = if object {
                    Datagram::Object { id: 3, state }
                } else {
                    Datagram::State { from: 3, state }
                };
                brief(&data.encode()).unwrap()
            };
            let mut reordered: Vec<_> = (1..=35).collect();
            let first = reordered.remove(0);
            reordered.insert(5, first);
            let mut lost = vec![1];
            lost.extend(7..=35);
            for seq in reordered.into_iter().chain(lost) {
                let got = state_of(Datagram::decode(&read_any(&packet(seq)).unwrap()));
                assert_eq!((got.seq, got.model), (seq, if seq == 1 { 42 } else { 77 }));
            }
        }
    }

    #[test]
    fn independent_states_preserve_wrap_restart_and_handoff() {
        for seq in [65535, 65536, u32::MAX, 0, 400_000, 3] {
            for model in [0, u64::MAX, 42] {
                let state = PlayerState {
                    seq,
                    model,
                    ..on_foot()
                };
                let bytes = brief(&Datagram::Object { id: 3, state }.encode()).unwrap();
                let got = state_of(Datagram::decode(&read_any(&bytes).unwrap()));
                assert_eq!((got.seq, got.model), (seq, model));
            }
        }
    }

    #[test]
    fn short_states_require_opt_in_and_decode_exactly_like_brief() {
        let feature = crate::world::COMPACT_STATE;
        assert_eq!(Form::of(0, true, true), Form::Legacy);
        assert_eq!(Form::of(feature, false, true), Form::Compact);
        assert_eq!(Form::of(feature, true, false), Form::Brief);
        assert_eq!(Form::of(feature, true, true), Form::Short);
        for id in [0, 255, 256, u32::MAX] {
            for seq in [u32::MAX, 0, 65536, 65535] {
                for time in [0, 0xff_ffff, 0x100_0000, u32::MAX] {
                    for model in [u64::MAX, 0, 255, 256, 65535, 65536, 0xffff_ffff, 1 << 32] {
                        let state = PlayerState { seq, time, model, ..on_foot() };
                        for packet in [Datagram::State { from: id, state: state.clone() },
                                       Datagram::Object { id, state }] {
                            let original = brief(&packet.encode()).unwrap();
                            let small = short(&original).unwrap();
                            assert!(small.len() <= original.len());
                            let decoded = read_any(&small).unwrap();
                            assert_eq!(decoded, read_any(&original).unwrap());
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn shortened_header_never_accepts_partial_or_unanchored_states() {
        let datagram = Datagram::State { from: 17, state: PlayerState {
            model: 42, seq: 150, time: 5000, speed: 7., health: 200, velocity: [0., 7., 0.],
            seat: crate::NO_SEAT, ..Default::default()
        }};
        let old = brief(&datagram.encode()).unwrap();
        let mut packet = short(&old).unwrap();
        assert_eq!(old.len() - packet.len(), 13);
        for n in 0..packet.len() {
            assert!(read_any(&packet[..n]).is_none(), "truncated at {n}");
        }
        packet[1] &= !(B_ANCHOR as u8);
        assert!(read_any(&packet).is_none());
    }

    /// The receiver and crowd meter decode both forms.
    #[test]
    fn the_meter_reads_any_state() {
        let legacy = Datagram::State {
            from: 9,
            state: on_foot(),
        }
        .encode();
        let whole = brief(&legacy).unwrap();
        for b in [pack(&legacy).unwrap(), whole] {
            assert!(
                matches!(Datagram::decode(&read_any(&b).unwrap()), Some(Datagram::State { from: 9, state }) if state.time == 1234)
            );
        }
    }
}
