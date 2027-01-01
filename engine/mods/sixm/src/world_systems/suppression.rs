//! Specific stock actions that the story's named world systems don't cover.
//!
//! On the supported image, the shared refueling code registers action C2D59376,
//! and story000 sends relationship help with rule CC2F1CA2. The identifiers
//! come from LeonidaPedia's script reference. Street rental prompts and
//! purchases share a vehicle eligibility check. Each patch checks the
//! relevant instructions against the running title.

use larp_mod_api::Mod;
use std::mem::offset_of;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy)]
enum Feature {
    Refuel,
    Relationship,
    Rentals,
}

const REFUEL: u32 = 0xC2D5_9376;
const RELATIONSHIP_LEVEL_CHANGED: u32 = 0xCC2F_1CA2;
const ACTION: usize = 0x16F_7D50;
const HELP: usize = 0x2F7_1E10;
// The action lookup has a normal null return when no action can be added.
// Relocate the overwritten conditional jump to that same path.
const ACTION_ENTRY: &[u8] = &[
    0x56, 0x48, 0x83, 0xec, 0x20, 0xf6, 0x81, 0xa8, 0, 0, 0, 1, 0x75, 0x2e,
];
const ACTION_REFUSED: &[u8] = &[0x31, 0xc0, 0x48, 0x83, 0xc4, 0x20, 0x5e, 0xc3];
const HELP_ENTRY: &[u8] = &[
    0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x48, 0x4c, 0x89, 0xce, 0x4d, 0x89, 0xc6,
];
// After testing the vehicle's rental flag, the title checks if it has
// already been rented. The prompt and the purchase both use this decision.
const RENTAL_CHECK: usize = 0x10_1212;
const RENTAL_ENTRY: &[u8] = &[
    0x84, 0xc0, 0x74, 0x0b, 0x89, 0xf9, 0xe8, 0x73, 0xca, 0xc8, 0, 0x84, 0xc0, 0x74, 0x0d,
];
const RENTAL_REFUSED: &[u8] = &[
    0x31, 0xff, 0x89, 0xf8, 0x48, 0x83, 0xc4, 0x28, 0x5b, 0x5d, 0x5f, 0x5e, 0xc3,
];
const RENTAL_CLASSIFY: usize = 0x10_122e;
const RENTAL_ALREADY_USED: usize = 0xd8_dc90;

#[repr(C)]
#[derive(Default)]
struct Gate {
    enabled: AtomicUsize,
    matched: AtomicUsize,
}

const MARK_MATCH: [u8; 7] = [
    0xf0,
    0x49,
    0x0f,
    0xba,
    0x6b,
    offset_of!(Gate, matched) as u8,
    0,
];
static FUEL_GATE: OnceLock<Option<&'static Gate>> = OnceLock::new();
static RELATIONSHIP_GATE: OnceLock<Option<&'static Gate>> = OnceLock::new();
static RENTAL_GATE: OnceLock<Option<&'static Gate>> = OnceLock::new();

impl Feature {
    fn address(self) -> usize {
        match self {
            Self::Refuel => ACTION,
            Self::Relationship => HELP,
            Self::Rentals => RENTAL_CHECK,
        }
    }

    fn entry(self) -> &'static [u8] {
        match self {
            Self::Refuel => ACTION_ENTRY,
            Self::Relationship => HELP_ENTRY,
            Self::Rentals => RENTAL_ENTRY,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Refuel => "stock Refuel action",
            Self::Relationship => "relationship-decline notification",
            Self::Rentals => "stock vehicle rentals",
        }
    }

    fn slot(self) -> &'static OnceLock<Option<&'static Gate>> {
        match self {
            Self::Refuel => &FUEL_GATE,
            Self::Relationship => &RELATIONSHIP_GATE,
            Self::Rentals => &RENTAL_GATE,
        }
    }
}

fn rental_stub(at: usize, state: usize) -> Vec<u8> {
    let refused = crate::crashfix::jump(at + RENTAL_ENTRY.len());
    let base = at - RENTAL_CHECK;
    // The preceding call returns the rental flag in AL. The original paths
    // use neither R10 nor R11 before another call or return.
    let mut code = vec![0x49, 0xbb]; // mov r11,state (also read by previous_state)
    code.extend(state.to_le_bytes());
    code.extend([0x84, 0xc0, 0x75, 14]); // skip refusal if the vehicle has the rental flag
    code.extend(refused);
    code.extend([0x49, 0x83, 0x3b, 0, 0x74, 21]); // when disabled, run the original check
    code.extend(MARK_MATCH);
    code.extend(refused);
    code.extend([0x89, 0xf9, 0x49, 0xbb]); // mov ecx,edi; mov r11,callee
    code.extend((base + RENTAL_ALREADY_USED).to_le_bytes());
    code.extend([0x41, 0xff, 0xd3, 0x84, 0xc0, 0x74, 14]); // call r11; classify unused rentals
    code.extend(refused);
    code.extend(crate::crashfix::jump(base + RENTAL_CLASSIFY));
    code
}

fn stub(at: usize, state: usize, feature: Feature) -> Vec<u8> {
    let (register, key) = match feature {
        Feature::Refuel => (0xfa, REFUEL), // edx: interaction action definition
        Feature::Relationship => (0xf9, RELATIONSHIP_LEVEL_CHANGED), // ecx: help rule
        Feature::Rentals => return rental_stub(at, state),
    };
    let mut code = vec![0x49, 0xbb]; // mov r11,state
    code.extend(state.to_le_bytes());
    code.extend([0x49, 0x83, 0x3b, 0, 0x74, 18, 0x81, register]); // disabled: jump to original
    code.extend(key.to_le_bytes());
    code.extend([0x75, 10]); // different key: jump to original
    code.extend(MARK_MATCH);
    code.extend([0x31, 0xc0, 0xc3]); // return null or skip the help request
    match feature {
        Feature::Refuel => {
            code.extend(&ACTION_ENTRY[..12]);
            code.extend([0x74, 14]); // original JE fall-through, skipping the absolute jump
            code.extend(crate::crashfix::jump(at + 0x3c));
        }
        Feature::Relationship => code.extend(HELP_ENTRY),
        Feature::Rentals => unreachable!(),
    }
    code.extend(crate::crashfix::jump(at + feature.entry().len()));
    code
}

fn install(m: &Mod, feature: Feature) -> Option<&'static Gate> {
    let base = crate::pool::title()?;
    let offset = feature.address();
    let at = base + offset;
    let build = |state| stub(at, state, feature);
    if let Some(state) = crate::crashfix::previous_state(at, 2, build) {
        return Some(state);
    }
    let continuation = match feature {
        Feature::Refuel => {
            crate::pool::matches_code(offset + 0x3c, ACTION_REFUSED)
                && crate::pool::matches_code(offset + ACTION_ENTRY.len(), &[0x48, 0x8b, 0x05])
        }
        Feature::Relationship => {
            crate::pool::matches_code(offset + HELP_ENTRY.len(), &[0x89, 0xd3, 0x89, 0xcf])
        }
        Feature::Rentals => {
            crate::pool::matches_code(offset + RENTAL_ENTRY.len(), RENTAL_REFUSED)
                && crate::pool::matches_code(
                    RENTAL_CLASSIFY,
                    &[0x48, 0x8b, 0x0d, 0xeb, 0x20, 0x1e, 0x09],
                )
                && crate::pool::matches_code(
                    RENTAL_ALREADY_USED,
                    &[0xba, 0x2f, 0, 0, 0, 0xe9, 0x86, 0x82, 0xfd, 0xff],
                )
                && crate::pool::matches_code(0xd6_5f10, &[0xba, 0x2e, 0, 0, 0, 0xe9, 0x06, 0, 0, 0])
                && crate::pool::matches_code(
                    0x1d5_22a4,
                    &[
                        0xe8, 0x57, 0xef, 0x3a, 0xfe, 0x41, 0x0f, 0xb6, 0x0f, 0x84, 0xc0,
                    ],
                )
                && crate::pool::matches_code(
                    0x5d9_6ce2,
                    &[
                        0xe8, 0x19, 0xa5, 0x36, 0xfa, 0x84, 0xc0, 0x75, 0x16, 0x80, 0x7c, 0x24,
                        0x43, 1,
                    ],
                )
        }
    };
    if !continuation || !crate::pool::matches_code(offset, feature.entry()) {
        m.log(&format!(
            "empty world: {} unavailable on this title",
            feature.label()
        ));
        return None;
    }
    let state = Box::leak(Box::new(Gate::default()));
    let code = build(std::ptr::from_ref(state) as usize);
    let status = crate::crashfix::install(
        feature.label(),
        at,
        feature.entry(),
        feature.entry().len(),
        &code,
    );
    m.log(&format!(
        "empty world: {} filter: {status}",
        feature.label()
    ));
    (status == "the guard is in").then_some(state)
}

pub(crate) fn update(m: &Mod, refuel: bool, relationship: bool, rentals: bool) {
    for (feature, enabled) in [
        (Feature::Refuel, refuel),
        (Feature::Relationship, relationship),
        (Feature::Rentals, rentals),
    ] {
        let slot = feature.slot();
        if enabled {
            if let Some(state) = slot.get_or_init(|| install(m, feature)) {
                // Report the first suppression of a session. This also confirms
                // the live title reached the handler with a matching action.
                if state
                    .matched
                    .compare_exchange(1, 3, Ordering::Relaxed, Ordering::Relaxed)
                    .is_ok()
                {
                    m.log(&format!("empty world: suppressed {}", feature.label()));
                }
                state.enabled.store(1, Ordering::Release);
            }
        } else {
            disable(feature);
        }
    }
}

fn disable(feature: Feature) {
    if let Some(Some(state)) = feature.slot().get() {
        state.enabled.store(0, Ordering::Release);
        state.matched.store(0, Ordering::Relaxed);
    }
}

pub(crate) fn clear() {
    for feature in [Feature::Refuel, Feature::Relationship, Feature::Rentals] {
        disable(feature);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_features_preserve_the_original_path_unless_the_exact_key_matches() {
        let at = 0x1400_0000;
        for (feature, key, register) in [
            (Feature::Refuel, REFUEL, 0xfa),
            (Feature::Relationship, RELATIONSHIP_LEVEL_CHANGED, 0xf9),
        ] {
            let code = stub(at, 0x10000, feature);
            let branch = |at: usize| at + 2 + usize::from(code[at + 1]);
            let original = branch(14);
            assert_eq!(original, branch(22));
            assert_eq!(&code[16..18], &[0x81, register]);
            assert_eq!(&code[18..22], &key.to_le_bytes());
            assert_eq!(&code[original - 3..original], &[0x31, 0xc0, 0xc3]);
            assert!(code.ends_with(&crate::crashfix::jump(at + feature.entry().len())));
            match feature {
                Feature::Refuel => {
                    assert_eq!(&code[original..original + 12], &ACTION_ENTRY[..12]);
                    assert_eq!(&code[original + 12..original + 14], &[0x74, 14]);
                    assert_eq!(
                        &code[original + 14..original + 28],
                        &crate::crashfix::jump(at + 0x3c)
                    );
                }
                Feature::Relationship => {
                    assert_eq!(&code[original..original + HELP_ENTRY.len()], HELP_ENTRY)
                }
                Feature::Rentals => unreachable!(),
            }
        }
    }

    #[test]
    fn rental_guard_uses_native_result_paths_and_keeps_the_disabled_check() {
        let base: usize = 0x1400_0000;
        let at = base + RENTAL_CHECK;
        let code = stub(at, 0x10000, Feature::Rentals);
        let refused = crate::crashfix::jump(at + RENTAL_ENTRY.len());
        assert_eq!(&code[10..14], &[0x84, 0xc0, 0x75, 14]);
        assert_eq!(&code[14..28], &refused);
        assert_eq!(&code[28..34], &[0x49, 0x83, 0x3b, 0, 0x74, 21]);
        assert_eq!(&code[34..41], &MARK_MATCH);
        assert_eq!(&code[41..55], &refused);
        assert_eq!(&code[55..59], &[0x89, 0xf9, 0x49, 0xbb]);
        assert_eq!(&code[59..67], &(base + RENTAL_ALREADY_USED).to_le_bytes());
        assert_eq!(&code[67..74], &[0x41, 0xff, 0xd3, 0x84, 0xc0, 0x74, 14]);
        assert_eq!(&code[74..88], &refused);
        assert_eq!(&code[88..], &crate::crashfix::jump(base + RENTAL_CLASSIFY));
    }
}
