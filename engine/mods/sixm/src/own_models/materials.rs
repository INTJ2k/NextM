//! See-through named models: the material a server gives a model ([`sixm_script::model_material`])
//! put on the model's private shader as a draw bucket.
//!
//! Every named model is a private copy of one template drawable with one shader
//! (pictures.rs `diffuse`: the shader at drawable +0x8B0). That shader draws in the opaque bucket,
//! so a picture's alpha is never looked at: tree cards show as solid slabs and decals as black
//! squares. The game sorts what it draws into buckets by the shader's bucket byte and its bucket
//! mask, and a drawable is offered to a bucket's pass only when its own mask has that bucket's bit.
//! A `cutout` model goes to bucket 3, the one the game draws with its "deferredalphaclip"
//! technique group (texels under alpha 0.5 are dropped). A `blend` one goes to bucket 1, where the
//! game mixes it with what is behind it by its alpha: window panes of alpha 96/255 showed as
//! smooth tinted glass there (seen in the game 2026-12-23; at bucket 3 they were fine dots).
//! Bucket 2 (decals) is drawn by the plain "deferred" group, which never looks at alpha.
//!
//! The offsets (shader +0x38 the bucket, +0x3C the u16 mask `0x7F00 | 1 << bucket`, its high byte
//! as the template has it; drawable +0x80 the drawable's mask, 0x7F01 for an opaque one) were
//! confirmed in the title's memory on 2026-12-21, and a converted sector drew its tree cards with
//! leaves and gaps. So this is ON by default; `SIXM_ALPHA_PARTS=0` (or `off`) or
//! `models alpha off` turns it off, `probe` only reads. Every write first proves the template's
//! stock values are where they're expected: bucket 0, shader mask 0x7F01, drawable mask low byte
//! 0x01. Anything else is refused and counted, never written. `probe` reports what the first
//! model's shader and drawable hold.
#![forbid(unsafe_code)]

use sixm_script::model_material::Material;
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

/// The shader's draw bucket (u8) and bucket mask (u16), from the shader's start.
pub(super) const SHADER_BUCKET: usize = 0x38;
pub(super) const SHADER_MASK: usize = 0x3C;
/// The drawable's own bucket mask (u32), from the drawable's start.
pub(super) const DRAWABLE_MASK: usize = 0x80;
/// The template's stock values.
const STOCK_BUCKET: u8 = 0;
const STOCK_MASK: u16 = 0x7F01;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode { Off, Probe, On }

static MODE: AtomicU8 = AtomicU8::new(u8::MAX);

fn from_env() -> Mode {
    match std::env::var("SIXM_ALPHA_PARTS").as_deref() {
        Ok("0") | Ok("off") => Mode::Off,
        Ok("probe") => Mode::Probe,
        _ => Mode::On,
    }
}

pub(super) fn mode() -> Mode {
    match MODE.load(Relaxed) {
        0 => Mode::Off,
        1 => Mode::Probe,
        2 => Mode::On,
        _ => {
            let m = from_env();
            set_mode(m);
            m
        }
    }
}

pub(super) fn set_mode(m: Mode) {
    MODE.store(match m { Mode::Off => 0, Mode::Probe => 1, Mode::On => 2 }, Relaxed);
}

/// The bucket each see-through material draws in: cutout 3, the alpha-clipped one, and blend 1,
/// the one mixed by alpha; `SIXM_ALPHA_BUCKETS=cutout:3,blend:3` changes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Buckets { pub cutout: u8, pub blend: u8 }

pub(super) const DEFAULT_BUCKETS: Buckets = Buckets { cutout: 3, blend: 1 };

impl Buckets {
    pub(super) fn parse(text: &str) -> Option<Buckets> {
        let mut b = DEFAULT_BUCKETS;
        for item in text.split(',').filter(|s| !s.trim().is_empty()) {
            let (name, n) = item.trim().split_once(':')?;
            let n: u8 = n.trim().parse().ok().filter(|n| (1..8).contains(n))?;
            match name.trim() {
                "cutout" => b.cutout = n,
                "blend" => b.blend = n,
                _ => return None,
            }
        }
        Some(b)
    }
    fn of(self, m: Material) -> Option<u8> {
        match m {
            Material::Opaque => None,
            Material::Cutout => Some(self.cutout),
            Material::Blend => Some(self.blend),
        }
    }
}

pub(super) fn buckets() -> Buckets {
    static B: OnceLock<Buckets> = OnceLock::new();
    *B.get_or_init(|| std::env::var("SIXM_ALPHA_BUCKETS").ok().and_then(|t| Buckets::parse(&t))
        .unwrap_or(DEFAULT_BUCKETS))
}

/// Each key's material, as its server sent it (only the see-through ones are kept).
static WANTED: Mutex<BTreeMap<u64, Material>> = Mutex::new(BTreeMap::new());

pub(super) fn register(key: u64, m: Material) {
    let mut w = WANTED.lock().unwrap_or_else(|e| e.into_inner());
    if m == Material::Opaque { w.remove(&key); } else { w.insert(key, m); }
}

pub(super) fn of(key: u64) -> Material {
    WANTED.lock().unwrap_or_else(|e| e.into_inner()).get(&key).copied().unwrap_or_default()
}

pub(super) fn keys() -> Vec<u64> {
    WANTED.lock().unwrap_or_else(|e| e.into_inner()).keys().copied().collect()
}

pub(super) fn wanted() -> usize {
    WANTED.lock().unwrap_or_else(|e| e.into_inner()).len()
}

/// What one model's shader and drawable hold now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Seen { pub bucket: u8, pub mask: u16, pub drawable_mask: u32 }

/// The writes that give a model of material `m` its bucket: (bucket, shader mask, drawable mask).
/// None when it already has them; an error when what is there isn't the template's stock look.
pub(super) fn plan(seen: Seen, m: Material, b: Buckets) -> Result<Option<Seen>, &'static str> {
    let Some(bucket) = b.of(m) else { return Ok(None) };
    let want = Seen {
        bucket,
        mask: (seen.mask & 0xFF00) | (1 << bucket),
        drawable_mask: (seen.drawable_mask & !0xFF) | (1 << bucket),
    };
    if seen == want {
        return Ok(None);
    }
    if seen.bucket != STOCK_BUCKET || seen.mask != STOCK_MASK {
        return Err("shader bucket isn't the template's stock one");
    }
    if seen.drawable_mask & 0xFFFF != u32::from(STOCK_MASK) {
        return Err("drawable bucket mask isn't the template's stock one");
    }
    Ok(Some(want))
}

/// Every offset in a drawable's first `len` bytes that holds the stock mask 0x7F01 as a u32: what
/// `probe` reports, to find the drawable's mask live if +0x80 isn't it.
pub(super) fn mask_candidates(bytes: &[u8]) -> Vec<usize> {
    bytes.chunks_exact(4).enumerate()
        .filter(|(_, w)| u32::from_le_bytes([w[0], w[1], w[2], w[3]]) & 0xFFFF == u32::from(STOCK_MASK))
        .map(|(i, _)| i * 4).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const STOCK: Seen = Seen { bucket: 0, mask: 0x7F01, drawable_mask: 0x7F01 };

    #[test]
    fn see_through_models_go_to_their_bucket_and_only_from_the_stock_look() {
        let b = Buckets { cutout: 3, blend: 2 };
        assert_eq!(plan(STOCK, Material::Opaque, b), Ok(None));
        let cut = plan(STOCK, Material::Cutout, b).unwrap().unwrap();
        assert_eq!(cut, Seen { bucket: 3, mask: 0x7F08, drawable_mask: 0x7F08 });
        assert_eq!(plan(cut, Material::Cutout, b), Ok(None), "done once");
        let blend = plan(STOCK, Material::Blend, b).unwrap().unwrap();
        assert_eq!((blend.bucket, blend.mask, blend.drawable_mask), (2, 0x7F04, 0x7F04));
        // The drawable's mask keeps its other bits.
        let high = Seen { drawable_mask: 0x1_7F01, ..STOCK };
        assert_eq!(plan(high, Material::Cutout, b).unwrap().unwrap().drawable_mask, 0x1_7F08);
        // Anything but the template's stock look is never written.
        assert!(plan(Seen { bucket: 1, ..STOCK }, Material::Cutout, b).is_err());
        assert!(plan(Seen { mask: 0x7F02, ..STOCK }, Material::Cutout, b).is_err());
        assert!(plan(Seen { drawable_mask: 0x1234, ..STOCK }, Material::Cutout, b).is_err());
        // A cutout model later sent as blend: what's there is no longer stock, refused.
        assert!(plan(cut, Material::Blend, b).is_err());
        // By default a blend model is mixed by its alpha, not clipped.
        let glass = plan(STOCK, Material::Blend, DEFAULT_BUCKETS).unwrap().unwrap();
        assert_eq!((glass.bucket, glass.mask, glass.drawable_mask), (1, 0x7F02, 0x7F02));
    }

    #[test]
    fn buckets_and_mask_candidates() {
        assert_eq!(Buckets::parse(""), Some(DEFAULT_BUCKETS));
        assert_eq!(DEFAULT_BUCKETS, Buckets { cutout: 3, blend: 1 }, "leaves clipped, glass mixed");
        assert_eq!(Buckets::parse("blend:1"), Some(Buckets { cutout: 3, blend: 1 }));
        assert_eq!(Buckets::parse("cutout:4, blend:1"), Some(Buckets { cutout: 4, blend: 1 }));
        for bad in ["cutout:0", "cutout:8", "glass:1", "cutout", "blend:x"] {
            assert_eq!(Buckets::parse(bad), None, "{bad}");
        }
        let mut bytes = vec![0u8; 0x100];
        bytes[0x80..0x84].copy_from_slice(&0x7F01u32.to_le_bytes());
        bytes[0x40..0x44].copy_from_slice(&0x2_7F01u32.to_le_bytes());
        assert_eq!(mask_candidates(&bytes), [0x40, 0x80]);
    }

    #[test]
    fn materials_are_kept_per_key_and_opaque_ones_not_at_all() {
        register(0x5a5a_0000_0000_00a1, Material::Cutout);
        register(0x5a5a_0000_0000_00a2, Material::Opaque);
        assert_eq!(of(0x5a5a_0000_0000_00a1), Material::Cutout);
        assert_eq!(of(0x5a5a_0000_0000_00a2), Material::Opaque);
        register(0x5a5a_0000_0000_00a1, Material::Opaque);
        assert_eq!(of(0x5a5a_0000_0000_00a1), Material::Opaque);
    }
}
