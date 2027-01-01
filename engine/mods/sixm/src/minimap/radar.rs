//! Takes the game's own minimap away while FasterMP's stands in its place, and gives it back.
//!
//! The title's HUD is a list of components, each with rules that say every time whether it shows.
//! This lets the title find its answer for one of them, keeps that answer ([`would_show`]: so
//! FasterMP's map goes and comes with everything that hides the game's, the player's own HUD
//! setting among it) and sets "hidden" in its place. Nothing else is touched, so letting go
//! gives the title's own answer back. The bytes of the three functions relied on are checked
//! first: on another build of the title nothing is touched, and FasterMP's map is drawn over the
//! game's instead.
//!
//! That component [`COMPONENT`] is the minimap is a fact from a comment of AmericasM's client
//! (docs/dev/attribution.md), not from the title's code, and was not tried in the game yet.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use larp_mod_api::Mod;

use crate::crashfix::{jump, previous_state};

/// The minimap's place in the HUD manager's list.
pub(super) const COMPONENT: usize = 34;
/// How many places the list has.
pub(super) const COMPONENTS: usize = 0x7d;
/// The HUD manager's pointer (as in money_hud.rs), and its list of components.
const HUD_MANAGER: usize = 0x78a_eed0;
const LIST: usize = 0x20;
/// A component's state now, and the one it has with no rule saying otherwise. 2 and 8 are
/// hidden ([`TELL`] tests for 0x0A), 1 and 4 shown.
const STATE: usize = 4;
const DEFAULT: usize = 8;
const HIDDEN: usize = 0x0a;

/// Evaluates a component's rules (`rcx`) and sets its state: `push` x7, `sub rsp, 20h`,
/// `mov edi, [rcx+8]`, `movzx r14d, word [rcx+18h]`.
const EVALUATE: usize = 0x4dd_a0f0;
const EVALUATE_HEAD: [u8; 23] = [
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20, 0x8b,
    0x79, 0x08, 0x44, 0x0f, 0xb7, 0x71, 0x18,
];
/// The pushes and the `sub`: whole instructions that can run anywhere.
const STOLEN: usize = 15;
/// Sets a component's state (`rcx`, `edx`): `cmp [rcx+4], edx; je; mov [rcx+4], edx; ret`.
const SET: usize = 0x1_6fa0;
const SET_CODE: [u8; 9] = [0x39, 0x51, 0x04, 0x74, 0x03, 0x89, 0x51, 0x04, 0xc3];
/// In the function that tells the HUD of a change: `test byte [rdi+4], 0Ah`.
const TELL: usize = 0x8_ee9a;
const TELL_CODE: [u8; 4] = [0xf6, 0x47, 0x04, 0x0a];

/// The component held hidden (0 for none), the state it is given, and the state the title's own
/// rules last asked for it (0 before they did).
type Held = [AtomicUsize; 3];
static HOOK: OnceLock<Option<(usize, &'static Held)>> = OnceLock::new();

/// The state that hides a component with the default state `default`.
fn hidden(default: u32) -> u32 {
    match default {
        4 | 8 => 8,
        _ => 2,
    }
}

/// Where the moved instructions are in the stub.
const MOVED: usize = 15;

fn stub(base: usize, held: usize) -> Vec<u8> {
    let mut code = vec![0x48, 0xb8]; // mov rax, held
    code.extend(held.to_le_bytes());
    code.extend([0x48, 0x3b, 0x08]); // cmp rcx, [rax]
    code.extend([0x74, (STOLEN + 14) as u8]); // je held
    code.extend(&EVALUATE_HEAD[..STOLEN]);
    code.extend(jump(base + EVALUATE + STOLEN));
    // held: the title's own answer first, with the stack as a call needs it.
    code.push(0x51); // push rcx
    code.extend([0x48, 0x83, 0xec, 0x20]); // sub rsp, 20h
    code.push(0xe8); // call MOVED
    let next = code.len() + 4;
    code.extend((MOVED as i32 - next as i32).to_le_bytes());
    code.extend([0x48, 0x83, 0xc4, 0x20]); // add rsp, 20h
    code.push(0x59); // pop rcx
    code.extend([0x48, 0xb8]); // mov rax, held
    code.extend(held.to_le_bytes());
    code.extend([0x8b, 0x51, STATE as u8]); // mov edx, [rcx+4]
    code.extend([0x89, 0x50, 0x10]); // mov [rax+10h], edx
    code.extend([0x8b, 0x50, 0x08]); // mov edx, [rax+8]
    code.extend(jump(base + SET));
    code
}

fn install(m: &Mod) -> Option<(usize, &'static Held)> {
    let base = crate::pool::title()?;
    if let Some(held) = previous_state(base + EVALUATE, 2, |held| stub(base, held)) {
        return Some((base, held));
    }
    let same = |at: usize, code: &[u8]| {
        let mut there = vec![0; code.len()];
        crate::pool::copy(base + at, &mut there) && there == code
    };
    if !same(EVALUATE, &EVALUATE_HEAD) || !same(SET, &SET_CODE) || !same(TELL, &TELL_CODE) {
        m.log("minimap: this build of the game draws its HUD another way; its own minimap stays under ours");
        return None;
    }
    // Kept for the life of the process, like the code that reads it.
    let held: &'static Held = Box::leak(Box::new([const { AtomicUsize::new(0) }; 3]));
    let code = stub(base, std::ptr::from_ref(held) as usize);
    let status = crate::crashfix::install(
        "minimap",
        base + EVALUATE,
        &EVALUATE_HEAD[..STOLEN],
        STOLEN,
        &code,
    );
    m.log(&format!("minimap: the game's own: {status}"));
    (status == "the guard is in").then_some((base, held))
}

fn word<const N: usize>(at: usize) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    crate::pool::copy(at, &mut bytes).then_some(bytes)
}

fn component(base: usize, slot: usize) -> Option<usize> {
    let pointer = |at| {
        word::<8>(at)
            .map(usize::from_le_bytes)
            .filter(|p| *p > 0x1_0000)
    };
    let node = pointer(pointer(base + HUD_MANAGER)? + LIST + slot.min(COMPONENTS - 1) * 8)?;
    crate::pool::readable(node, 0x20).then_some(node)
}

/// Hides component `slot` of the game's HUD until [`give_back`]: false when that can't be done
/// here (another build of the title, or no HUD yet).
pub(super) fn hide(m: &Mod, slot: usize) -> bool {
    let Some((base, held)) = *HOOK.get_or_init(|| install(m)) else {
        return false;
    };
    let Some(node) = component(base, slot) else {
        held[0].store(0, Ordering::Release);
        return false;
    };
    if held[0].load(Ordering::Relaxed) != node {
        held[0].store(0, Ordering::Release);
        let Some(default) = word::<4>(node + DEFAULT).map(u32::from_le_bytes) else {
            return false;
        };
        held[1].store(hidden(default) as usize, Ordering::Release);
        held[2].store(0, Ordering::Release);
        held[0].store(node, Ordering::Release);
    }
    true
}

/// Whether the game would show the component now held hidden, by its own rules. `None` while none
/// is held or its rules have not been asked since.
pub(super) fn would_show() -> Option<bool> {
    let (_, held) = (*HOOK.get()?)?;
    let own = held[2].load(Ordering::Acquire);
    (held[0].load(Ordering::Acquire) != 0 && own != 0).then_some(own & HIDDEN == 0)
}

/// The game's own rules say again whether it shows.
pub(super) fn give_back() {
    if let Some(Some((_, held))) = HOOK.get() {
        held[0].store(0, Ordering::Release);
    }
}

/// The HUD's components with their default and present states, for the console.
pub(super) fn states() -> String {
    let Some(base) = crate::pool::title() else {
        return "another build of the game".into();
    };
    let mut out = String::new();
    for slot in 0..COMPONENTS {
        let Some(node) = component(base, slot) else {
            continue;
        };
        let state = |at| word::<4>(node + at).map_or(0, u32::from_le_bytes);
        out.push_str(&format!("{slot}:{}/{} ", state(DEFAULT), state(STATE)));
    }
    if out.is_empty() {
        "no HUD yet".into()
    } else {
        format!(
            "component:default/now (2 and 8 are hidden): {}",
            out.trim_end()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_components_own_kind_of_hidden_is_used() {
        assert_eq!([1, 2, 4, 8].map(hidden), [2, 2, 8, 8]);
        assert!([1, 2, 4, 8].iter().all(|s| hidden(*s) & 0x0a != 0));
    }

    #[test]
    fn the_stub_leads_to_the_setter_or_back_behind_what_it_replaced() {
        let (base, held) = (0x1_4000_0000usize, 0x4567_0000usize);
        let code = stub(base, held);
        assert_eq!(
            code[2..10],
            held.to_le_bytes(),
            "where a later load finds it"
        );
        let branch = MOVED + code[MOVED - 1] as usize;
        assert_eq!(code[MOVED..MOVED + STOLEN], EVALUATE_HEAD[..STOLEN]);
        assert_eq!(code[MOVED + STOLEN..branch], jump(base + EVALUATE + STOLEN));
        assert_eq!(code[branch], 0x51);
        assert_eq!(code[code.len() - 14..], jump(base + SET));
        const { assert!(STOLEN >= 14, "a jump fits") };
    }

    /// The stub itself, run on components of the test's own.
    #[test]
    #[cfg(all(target_arch = "x86_64", windows))]
    fn only_the_component_held_is_hidden_and_only_while_it_is() {
        use windows_sys::Win32::System::Memory::*;
        let held: Held = [const { AtomicUsize::new(0) }; 3];
        // SAFETY: the page holds the stub with both its ways out led to code of the test's own:
        // the title's setter, and a stand-in for the rest of the evaluation.
        unsafe {
            let page = VirtualAlloc(
                std::ptr::null(),
                4096,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            );
            assert!(!page.is_null());
            let at = page as usize;
            let (setter, own) = (at + 1024, at + 2048);
            let mut code = stub(0, held.as_ptr() as usize);
            let end = code.len();
            code[MOVED + STOLEN..MOVED + STOLEN + 14].copy_from_slice(&jump(own));
            code[end - 14..].copy_from_slice(&jump(setter));
            // The stand-in's answer is the default: mov eax,[rcx+8]; mov [rcx+4],eax;
            // add rsp,20h; pop rbx,rdi,rsi,r12..r15; ret
            let rest = [
                0x8bu8, 0x41, 8, 0x89, 0x41, 4, 0x48, 0x83, 0xc4, 0x20, 0x5b, 0x5f, 0x5e, 0x41,
                0x5c, 0x41, 0x5d, 0x41, 0x5e, 0x41, 0x5f, 0xc3,
            ];
            std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast(), code.len());
            std::ptr::copy_nonoverlapping(SET_CODE.as_ptr(), setter as *mut u8, SET_CODE.len());
            std::ptr::copy_nonoverlapping(rest.as_ptr(), own as *mut u8, rest.len());
            let run: extern "win64" fn(*mut u32) = std::mem::transmute(page);
            let (mut map, mut other) = ([0u32, 0, 1, 0], [0u32, 0, 1, 0]);
            let (map, other) = (map.as_mut_ptr(), other.as_mut_ptr());
            run(map);
            assert_eq!(map.add(1).read(), 1, "nothing held");
            held[1].store(2, Ordering::Relaxed);
            held[0].store(map as usize, Ordering::Relaxed);
            run(map);
            run(other);
            assert_eq!((map.add(1).read(), other.add(1).read()), (2, 1));
            assert_eq!(
                held[2].load(Ordering::Relaxed),
                1,
                "what the title wanted is kept"
            );
            map.add(2).write(8);
            run(map);
            assert_eq!((map.add(1).read(), held[2].load(Ordering::Relaxed)), (2, 8));
            map.add(2).write(1);
            held[0].store(0, Ordering::Relaxed);
            run(map);
            assert_eq!(map.add(1).read(), 1, "the title's own answer again");
            assert_eq!(VirtualFree(page, 0, MEM_RELEASE), 1);
        }
    }
}
