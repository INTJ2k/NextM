//! Guards for faults in the title itself. The first: a per-frame walk of a list of
//! entries re-reads an entry's pointer at +10h after acting on it and reads
//! through it even when it is gone (read of 0x28 at title+0x1EC8C3D; seen
//! twice in play with other players, 2026-12-08). The guard takes an entry
//! without one down the path the walk already has for a finished entry, which
//! checks every pointer.
//!
//! The patch jumps to a stub in memory of its own, so it stays good after the
//! mod is reloaded; it is made only over the exact bytes it expects.

use std::ffi::c_void;

use larp_mod_api::Mod;
use crate::native_guards as guards;

#[path = "drawable_health.rs"]
mod drawable_health;
pub(crate) fn people_free() -> String { drawable_health::people_free() }
pub(crate) fn admits_drawable(player: bool) -> bool { drawable_health::admits(player) }
/// The same for a person, who takes movements instead.
pub(crate) fn admits_person(player: bool) -> bool { drawable_health::admits_person(player) }
pub(crate) fn people_short() -> bool { drawable_health::people_short() }
pub(super) fn movement_sample() -> Result<String, String> { drawable_health::movement_sample() }
pub(super) fn drawable_sample() -> Result<String, String> { drawable_health::sample() }
pub(super) fn drawables_slots() -> Option<(u32, u32)> { drawable_health::drawables_slots() }

/// `mov rax,[rdi+10h]; mov r12,0FFFFFFFF00000000h; cmp byte [rax+28h],0; js`
const AT: usize = 0x1EC_8C2F;
const EXPECT: [u8; 20] = [0x48, 0x8B, 0x47, 0x10, 0x49, 0xBC, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0x80, 0x78, 0x28, 0x00, 0x0F, 0x88];
/// The bytes replaced: those four instructions.
const LEN: usize = 24;
/// Where the walk lets an entry go, and where it moves to the next one.
const FINISHED: usize = 0x1EC_8C47;
const NEXT: usize = 0x1EC_8D53;

/// The head of the filter's walk over the seats (`mov rcx,[r14+8]; call;
/// cmp ebx,eax; jnb`), and what follows the walk.
const SEAT_AT: usize = 0x4AA_D563;
const SEAT_EXPECT: [u8; 17] = [0x49, 0x8B, 0x4E, 0x08, 0xE8, 0x14, 0x8D, 0x30, 0x00, 0x39, 0xC3, 0x0F, 0x83, 0x8A, 0x00, 0x00, 0x00];
const SEAT_DONE: usize = 0x4AA_D5FE;

/// A per-part update (`push rsi; push rdi; sub rsp,78h`, two register
/// saves) that reads through the part's pointer at +1180h without looking:
/// a read of 0x64 at title+0x506E177 (2026-12-09, with another player).
const PART_AT: usize = 0x506_E0A0;
const PART_EXPECT: [u8; 18] = [0x56, 0x57, 0x48, 0x83, 0xEC, 0x78, 0xC5, 0xF8, 0x29, 0x7C, 0x24, 0x60, 0xC5, 0xF8, 0x29, 0x74, 0x24, 0x50];

/// Another that reads through the same pointer at +1180h without looking
/// (`push r15; push r14; push rsi; push rdi; push rbp; push rbx; sub
/// rsp,0D8h`): a read of 0 at title+0x5CAEB72 (2026-12-09, many clones).
const PLACE_AT: usize = 0x5CA_E950;
const PLACE_EXPECT: [u8; 15] = [0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0xD8, 0x00, 0x00, 0x00];

/// A getter (`mov rax,[rcx+68h]; vmovss xmm0,[rax+40h]; ret`, then padding)
/// called with no object in a ped's update: a read of 0x68 at
/// title+0x4E3FA80, the commonest fault with other players' people about
/// (2026-12-09).
const GET_AT: usize = 0x4E3_FA80;
const GET_EXPECT: [u8; 16] = [0x48, 0x8B, 0x41, 0x68, 0xC5, 0xFA, 0x10, 0x40, 0x40, 0xC3, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC];

/// A per-frame flip of two buffers resets the one it moves to, and deletes that buffer's object
/// at +18h through its vtable (`mov rcx,[rsi+18h]; test; jz; mov rax,[rcx]; mov edx,1; call
/// [rax]`). Sometimes the object is already torn down: its vtable is then an abstract base's,
/// whose first entry is the title's stop (`ud2` at title+0x21B9C40), and the game ends (in a
/// tour of fast teleports, 2026-12-18; the same stop as the teleport fault of build 187).
const FLIP_AT: usize = 0x9B_2AF4;
/// Up to the delete's `call [rax]` (at +11h), which stays the title's own: the stub never calls,
/// so nothing of ours is ever on the stack under the destructor.
const FLIP_BYTES: [u8; 17] = [0x48, 0x8B, 0x4E, 0x18, 0x48, 0x85, 0xC9, 0x74, 0x0A, 0x48, 0x8B, 0x01, 0xBA, 0x01, 0x00, 0x00, 0x00];
/// The title's `call [rax]` right after them, and what follows it (the slot is cleared there).
const FLIP_CALL: [u8; 2] = [0xFF, 0x10];
/// The title's stop, and its bytes (`ud2`).
const STOP_AT: usize = 0x21B_9C40;
const STOP_BYTES: [u8; 2] = [0x0F, 0x0B];

/// The flip's delete, skipped for an object whose first vtable entry is the stop (it is gone
/// already, or going; the slot is cleared after as before). Otherwise it goes back to the title's
/// own call (`call_at`) with the same registers; `after`: right after that call.
fn flip(call_at: usize, after: usize, stop: usize) -> Vec<u8> {
    let mut v = vec![
        0x48, 0x8B, 0x4E, 0x18, // mov rcx, [rsi+18h]
        0x48, 0x85, 0xC9, // test rcx, rcx
        0x74, 0x25, // jz skip
        0x48, 0x8B, 0x01, // mov rax, [rcx]
        0x49, 0xB8, // mov r8, stop
    ];
    v.extend_from_slice(&(stop as u64).to_le_bytes());
    v.extend_from_slice(&[
        0x4C, 0x39, 0x00, // cmp [rax], r8
        0x74, 0x13, // je skip
        0xBA, 0x01, 0x00, 0x00, 0x00, // mov edx, 1
    ]);
    v.extend_from_slice(&jump(call_at)); // to the title's call [rax]
    v.extend_from_slice(&jump(after)); // skip:
    v
}

const EXECUTE_READWRITE: u32 = 0x40;
const COMMIT_RESERVE: u32 = 0x3000;

#[cfg_attr(windows, link(name = "kernel32"))]
unsafe extern "win64" {
    fn Sleep(ms: u32);
    fn VirtualAlloc(at: *const c_void, len: usize, kind: u32, protect: u32) -> *mut u8;
    fn VirtualProtect(at: *const u8, len: usize, protect: u32, old: *mut u32) -> i32;
    fn FlushInstructionCache(process: isize, at: *const u8, len: usize) -> i32;
    fn VirtualFree(at: *mut u8, len: usize, kind: u32) -> i32;
}

/// `jmp [rip]` to `to`.
pub(crate) fn jump(to: usize) -> [u8; 14] {
    let mut j = [0xFF, 0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    j[6..].copy_from_slice(&(to as u64).to_le_bytes());
    j
}

pub fn apply(m: &Mod) {
    // Whatever its loader calls the image: each guard goes only over the
    // exact bytes it expects.
    let Some(base) = crate::pool::title_if_there() else {
        return m.log(&format!("crashfix: another build of the title; no guards ({})", crate::pool::why_not_title()));
    };
    crate::car_count::probe_startup_pools(m, base, "crashfix_apply");
    crate::car_count::apply_pool_raise(m, base);
    let mut entry = vec![
        0x49, 0xBC, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, // mov r12, 0FFFFFFFF00000000h
        0x48, 0x8B, 0x47, 0x10, // mov rax, [rdi+10h]
        0x48, 0x85, 0xC0, // test rax, rax
        0x74, 0x06, // jz finished
        0x80, 0x78, 0x28, 0x00, // cmp byte [rax+28h], 0
        0x78, 0x0E, // js next
    ];
    entry.extend_from_slice(&jump(base + FINISHED));
    entry.extend_from_slice(&jump(base + NEXT));
    patch(m, "list walk", base + AT, &EXPECT, LEN, &entry);

    // GET_CLOSEST_VEHICLE's filter looks at who is in each vehicle, and
    // faults on some (no seat list, or a seat it can't read). The look is
    // skipped: sixm checks the seats itself.
    patch(m, "vehicle search", base + SEAT_AT, &SEAT_EXPECT, SEAT_EXPECT.len(), &jump(base + SEAT_DONE));

    patch(m, "part update", base + PART_AT, &PART_EXPECT, PART_EXPECT.len(), &guard_part(base + PART_AT, &PART_EXPECT));
    let get = [
        0x48, 0x85, 0xC9, // test rcx, rcx
        0x74, 0x13, // jz none
        0x48, 0x8B, 0x41, 0x68, // mov rax, [rcx+68h]
        0x48, 0x85, 0xC0, // test rax, rax
        0x74, 0x0A, // jz none
        0xC5, 0xFA, 0x10, 0x40, 0x40, // vmovss xmm0, [rax+40h]
        0xC3, // ret
        0x90, 0x90, 0x90, 0x90, // (none is at +24)
        0xC5, 0xF8, 0x57, 0xC0, // vxorps xmm0, xmm0, xmm0
        0xC3, // ret
    ];
    patch(m, "empty getter", base + GET_AT, &GET_EXPECT, GET_EXPECT.len(), &get);
    patch(m, "part place", base + PLACE_AT, &PLACE_EXPECT, PLACE_EXPECT.len(), &guard_part(base + PLACE_AT, &PLACE_EXPECT));
    patch(m, "vehicle update lookup", base + guards::VEHICLE_AT, &guards::VEHICLE_BYTES, guards::VEHICLE_BYTES.len(),
        &guards::vehicle(base + guards::VEHICLE_AT + guards::VEHICLE_BYTES.len(), base + 0x35F_650E));
    // Setup can leave a partial allocation. Take the original failure path,
    // which releases any owned record/array and resets the update state.
    patch(m, "update allocation", base + guards::SETUP_AT, &guards::SETUP_BYTES, guards::SETUP_BYTES.len(),
        &guards::setup(base + guards::SETUP_AT + guards::SETUP_BYTES.len(), base + 0x153_75A8));
    // Recheck after the intervening title helper as well.
    patch(m, "update record", base + guards::RECORD_AT, &guards::RECORD_BYTES, guards::RECORD_BYTES.len(),
        &guards::record(base + guards::RECORD_AT + guards::RECORD_BYTES.len(), base + 0x153_75A8));
    patch(m, "update array", base + guards::ARRAY_AT, &guards::ARRAY_BYTES, guards::ARRAY_BYTES.len(),
        &guards::array(base + guards::ARRAY_AT + guards::ARRAY_BYTES.len(), base + 0x153_74E7));
    patch(m, "update array scan", base + guards::ARRAY_SCAN_AT, &guards::ARRAY_SCAN_BYTES, guards::ARRAY_SCAN_BYTES.len(),
        &guards::array_scan(base + guards::ARRAY_SCAN_AT + guards::ARRAY_SCAN_BYTES.len(), base + 0x153_74E7));
    // The early exit also depends on the original completed stack prologue,
    // not just the displaced call instructions. Refuse a modified frame.
    let boundary_frame=code(base+guards::BOUNDARY_PROLOGUE_AT, guards::BOUNDARY_PROLOGUE.len());
    if boundary_frame==guards::BOUNDARY_PROLOGUE {
        patch(m, "vehicle update boundary", base + guards::BOUNDARY_AT, &guards::BOUNDARY_BYTES, guards::BOUNDARY_BYTES.len(),
            &guards::boundary(base + guards::BOUNDARY_AT + guards::BOUNDARY_BYTES.len(), base + 0x4DA_0DF0, base + 0x4FC_FF50, base + 0x4E4_F2E0));
    } else {
        m.log("crashfix: vehicle update boundary: prologue changed; no guard");
    }
    patch(m, "vehicle later consumer", base + guards::SECOND_VEHICLE_AT, &guards::SECOND_VEHICLE_BYTES, guards::SECOND_VEHICLE_BYTES.len(),
        &guards::second_vehicle(base + guards::SECOND_VEHICLE_AT + guards::SECOND_VEHICLE_BYTES.len(), base + 0x388_9FCE, base + 0x4DA_0DF0));
    patch(m, "vehicle motion boundary", base + guards::MOTION_ENTRY_AT, &guards::MOTION_ENTRY_BYTES, guards::MOTION_ENTRY_BYTES.len(),
        &guards::motion_entry(base + guards::MOTION_ENTRY_AT + guards::MOTION_ENTRY_BYTES.len(), base + 0x4DA_0DF0));
    patch(m, "vehicle motion consumer", base + guards::MOTION_AT, &guards::MOTION_BYTES, guards::MOTION_BYTES.len(),
        &guards::motion(base + guards::MOTION_AT + guards::MOTION_BYTES.len(), base + 0x3D0_3966, base + 0x4DA_0DF0));
    patch(m, "vehicle part set", base + guards::PARTS_AT, &guards::PARTS_BYTES, guards::PARTS_BYTES.len(),
        &guards::parts(base + guards::PARTS_AT + guards::PARTS_BYTES.len()));
    patch(m, "vehicle collision target", base + guards::COLLISION_AT, &guards::COLLISION_BYTES, guards::COLLISION_BYTES.len(),
        &guards::collision(base + guards::COLLISION_AT + guards::COLLISION_BYTES.len(), base + 0x505_AC46, base + 0x4DA_0DF0));
    let steer_entry = code(base + guards::STEER_ENTRY_AT, guards::STEER_ENTRY.len());
    let steer_exit = code(base + guards::STEER_EXIT_AT, guards::STEER_EXIT.len());
    if steer_entry == guards::STEER_ENTRY && steer_exit == guards::STEER_EXIT {
        patch(m, "vehicle part physics", base + guards::STEER_AT, &guards::STEER_BYTES, guards::STEER_BYTES.len(),
            &guards::steer(base + guards::STEER_AT + guards::STEER_BYTES.len(), base + guards::STEER_EXIT_AT));
    } else {
        m.log("crashfix: vehicle part physics: frame changed; no guard");
    }
    let link_gone = code(base + guards::LINK_GONE, guards::LINK_GONE_BYTES.len());
    if link_gone == guards::LINK_GONE_BYTES {
        patch(m, "linked object", base + guards::LINK_AT, &guards::LINK_BYTES, guards::LINK_BYTES.len(),
            &guards::link(base + guards::LINK_AT + guards::LINK_BYTES.len(), base + guards::LINK_GONE));
    } else {
        m.log("crashfix: linked object: the way out changed; no guard");
    }
    let no_ground = code(base + guards::GROUND_NONE, guards::GROUND_NONE_BYTES.len());
    if no_ground == guards::GROUND_NONE_BYTES {
        patch(m, "ground check", base + guards::GROUND_AT, &guards::GROUND_BYTES, guards::GROUND_BYTES.len(),
            &guards::ground(base + guards::GROUND_AT + guards::GROUND_BYTES.len(), base + guards::GROUND_NONE));
    } else {
        m.log("crashfix: ground check: the way out changed; no guard");
    }
    patch(m, "world unload", base + guards::DESTROY_AT, &guards::DESTROY_BYTES, guards::DESTROY_BYTES.len(),
        &guards::destroy(base + guards::DESTROY_AT + guards::DESTROY_BYTES.len(), base + guards::REGISTERED));
    later_guards(base, &|what, at, bytes, stub| patch(m, what, at, bytes, bytes.len(), stub));
    // Keep the original missing-contact continuation: it writes the loop's
    // zero vector, then runs the normal per-part cleanup and next iteration.
    let empty_contact = code(base + guards::CONTACT_EMPTY, guards::CONTACT_EMPTY_BYTES.len());
    let contact_args = code(base + guards::CONTACT_ARGS_AT, guards::CONTACT_ARGS.len());
    let contact_zero = code(base + guards::CONTACT_ZERO_AT, guards::CONTACT_ZERO.len());
    if empty_contact == guards::CONTACT_EMPTY_BYTES
        && contact_args == guards::CONTACT_ARGS && contact_zero == guards::CONTACT_ZERO {
        patch(m, "vehicle contact surface", base + guards::CONTACT_AT,
            &guards::CONTACT_BYTES, guards::CONTACT_BYTES.len(),
            &guards::contact(base + guards::CONTACT_AT + guards::CONTACT_BYTES.len(),
                base + guards::CONTACT_EMPTY, base + 0x26_E850));
    } else {
        m.log("crashfix: vehicle contact surface: context changed; no guard");
    }
}

// #209: a type-4 task can outlive its movement. Reject that clone at
// dispatch, BEFORE allocating either object. The ordinary default returns
// no clone; never construct a partial one or overwrite its failure flag.
const CLONE: usize = 0x19E_3406;
const CLONE_HEAD: [u8; 18] = [
    0x8B, 0x81, 0x28, 1, 0, 0, 0x48, 0x89, 0xCE, // eax = kind; rsi = this
    0x83, 0xF8, 2, 0x0F, 0x85, 0xBA, 0, 0, 0, // cmp eax,2; jne dispatch
];
const NO_CLONE: usize = 0x19E_34C3;
const DISPATCH: usize = 0x19E_34D2;

fn clone_context(base: usize) -> bool {
    let matches = |at: usize, bytes: &[u8]| {
        let mut got = vec![0; bytes.len()];
        crate::pool::copy(base + at, &mut got) && got == bytes
    };
    matches(CLONE - 6, &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x28])
        && matches(NO_CLONE, &[0x48, 0x89, 0xF8, 0x48, 0x83, 0xC4, 0x28, 0x5F, 0x5E, 0xC3])
        && matches(DISPATCH, &[0x31, 0xFF, 0x83, 0xC0, 0xFD, 0x83, 0xF8, 0x2B, 0x77, 0xE7])
        && matches(0x19E_353E, &[
            0xE8, 0xCD, 0x94, 0x92, 0xFF, 0x48, 0x85, 0xC0, 0x74, 0x86,
            0x48, 0x8B, 0x96, 0x48, 1, 0, 0, 0x48, 0x89, 0xC1, 0x48, 0x89, 0xC7,
            0xE8, 0xC6, 0xCE, 0xB0, 1,
        ])
}

fn clone_guard(base: usize) -> Vec<u8> {
    let mut stub = CLONE_HEAD[..9].to_vec();
    stub.extend_from_slice(&[
        0x83, 0xF8, 4, 0x75, 26, // other kind: original comparison
        0x48, 0x83, 0xBE, 0x48, 1, 0, 0, 0, // cmp qword [rsi+148h],0
        0x75, 16, // present: original comparison
        0x31, 0xFF, // edi = 0 as on the default path
    ]);
    stub.extend_from_slice(&jump(base + NO_CLONE));
    stub.extend_from_slice(&[0x83, 0xF8, 2, 0x75, 14]);
    stub.extend_from_slice(&jump(base + CLONE + CLONE_HEAD.len()));
    stub.extend_from_slice(&jump(base + DISPATCH));
    stub
}

/// A task gives its entity a part of 0x13A0 bytes (title+0x8FDFA0) taken
/// from the pool at title+0x99AAEE8, whose size is the game's setting
/// 0x77541B22. With its free list empty the title stops (int3 at
/// title+0xF97708; 2026-12-19, one player alone, driving, 9 s after getting
/// into a parked car). The task already goes on without the part when it
/// still finds none afterwards, so an empty list now gives none: the
/// function's own way out with nothing (title+0xF9771F), before anything is
/// taken or written. `cmp eax,1FFFEh; je stop; mov rbx,[rdx+28h]`, inside
/// the take's retry loop, which comes back to the jump's first byte.
const COMPONENT_AT: usize = 0xF9_7642;
const COMPONENT_BYTES: [u8; 15] = [0x3D, 0xFE, 0xFF, 1, 0, 0x0F, 0x84, 0xBB, 0, 0, 0, 0x48, 0x8B, 0x5A, 0x28];
/// `xor ebx,ebx; jmp` to `mov rax,rbx`, the frame given back and `ret`.
const COMPONENT_NONE: usize = 0xF9_771F;
const COMPONENT_NONE_BYTES: [u8; 4] = [0x31, 0xDB, 0xEB, 0xD6];
const COMPONENT_RETURN: [u8; 15] = [0x48, 0x89, 0xD8, 0x48, 0x83, 0xC4, 0x20, 0x5B, 0x5F, 0x5E, 0x41, 0x5E, 0x41, 0x5F, 0xC3];

fn component_guard(base: usize) -> Vec<u8> {
    let mut stub = vec![0x3D, 0xFE, 0xFF, 1, 0, 0x75, 14]; // cmp eax,1FFFEh; jne take
    stub.extend_from_slice(&jump(base + COMPONENT_NONE));
    stub.extend_from_slice(&COMPONENT_BYTES[11..]); // take: mov rbx,[rdx+28h]
    stub.extend_from_slice(&jump(base + COMPONENT_AT + COMPONENT_BYTES.len()));
    stub
}

/// The guards that count how often they take over, each a u64 in a page of
/// our own (see [`hit_page`]): what `mod sixm guards` shows, and what goes to
/// the server as `ev=guard_hits`. Their order is their place in the page.
pub(crate) const HITS: [(&str, &str); 17] = [
    ("owner_map", "owner map: a job waited for another at the same map"),
    ("part_link", "vehicle part: its entity went during the update (title+24F5759)"),
    ("part_kind", "vehicle part: its entity went during the update (title+24F5438)"),
    ("part_near", "vehicle part: its entity went during the update (title+24F4FD5)"),
    ("task_link", "person's motion task: its link was to a freed object (title+9F2500)"),
    ("task_link2", "person's motion task: its link was to a freed object (title+A7B72F)"),
    ("part_rank", "ranked parts: more parts than the frame's list holds (title+388B7C5)"),
    ("record_owner", "person's record: its owner went (title+4EFD38F)"),
    ("update_handle", "object update: its handle went during the update (title+821440)"),
    ("body_link", "body physics: its link went during the step (title+4E28686)"),
    ("gone_target", "target check: the target went before it was read (title+574D9A)"),
    ("bone_target", "bone target: the entity or its link went (title+167D27)"),
    ("teardown_set", "person teardown: the task had no owner (title+50E0BEB)"),
    ("teardown_clear", "person teardown: the owner went before the clear (title+50E0BD0)"),
    ("owner_match", "person teardown: a listener was asked about no owner (title+4E6E536)"),
    ("submit", "scene list: no processor for an item (title+C473E5)"),
    ("car_record", "vehicle update: its record went (title+4FE1A18)"),
];
const OWNER_MAP: usize = 0;
const PART_LINK: usize = 1;
const PART_KIND: usize = 2;
const PART_NEAR: usize = 3;
const TASK_LINK: usize = 4;
const TASK_TWIN: usize = 5;
const PART_RANK: usize = 6;
const RECORD_OWNER: usize = 7;
const UPDATE_HANDLE: usize = 8;
const BODY_LINK: usize = 9;
const GONE_TARGET: usize = 10;
const BONE_TARGET: usize = 11;
const TEARDOWN_SET: usize = 12;
const TEARDOWN_CLEAR: usize = 13;
const OWNER_MATCH: usize = 14;
const SUBMIT: usize = 15;
const CAR_RECORD: usize = 16;
/// Where in the page the owner map's lock is (after the counters).
const OWNER_MAP_LOCK: usize = 0x800;
/// The page's address, for a reload of the mod: guards put in by an earlier
/// load stay, and so do their counters and lock.
const HIT_PAGE: &str = "SIXM_GUARD_HITS";

/// The page of counters (and locks) of the counting guards, made once per
/// game; 0 if there is none.
fn hit_page() -> usize {
    if let Some(at) = std::env::var(HIT_PAGE).ok().and_then(|v| usize::from_str_radix(&v, 16).ok()) {
        return at;
    }
    // SAFETY: memory of our own, zeroed, for as long as the game runs.
    let at = unsafe { VirtualAlloc(std::ptr::null(), 0x1000, COMMIT_RESERVE, 4) } as usize;
    if at != 0 {
        // SAFETY: Windows' environment block has a lock of its own; only the
        // mod's load (one thread) and its tests write this name.
        unsafe { std::env::set_var(HIT_PAGE, format!("{at:x}")) };
    }
    at
}

/// Each counting guard's hits so far (none: no page, or no guard in yet).
pub(crate) fn hits() -> [u64; HITS.len()] {
    let mut out = [0; HITS.len()];
    if let Some(at) = std::env::var(HIT_PAGE).ok().and_then(|v| usize::from_str_radix(&v, 16).ok()) {
        for (i, n) in out.iter_mut().enumerate() {
            // SAFETY: the page made by `hit_page`, never given back.
            *n = unsafe { ((at + 8 * i) as *const u64).read_volatile() };
        }
    }
    out
}

/// What changed since `seen`: a line for the log for each guard that took
/// over for the first time, and the `ev=` line for the server when any count
/// went up.
fn news(seen: &[u64], now: &[u64]) -> (Vec<String>, Option<String>) {
    let first = HITS.iter().zip(seen.iter().zip(now))
        .filter(|(_, (was, is))| **was == 0 && **is > 0)
        .map(|((_, what), (_, is))| format!("crashfix: {what} ({is} so far; logged once)"))
        .collect();
    let event = (seen.iter().zip(now).any(|(was, is)| is > was)).then(|| {
        let counts: Vec<String> = HITS.iter().zip(now).map(|((key, _), n)| format!("{key}={n}")).collect();
        format!("ev=guard_hits {} build={}", counts.join(" "), crate::update::BUILD)
    });
    (first, event)
}

/// Every half minute: the guards that took over since, to the log (once per
/// guard) and to the server.
pub(crate) fn tick(m: &Mod) {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static SEEN: Mutex<Option<(Instant, [u64; HITS.len()])>> = Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.as_ref().is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(30)) {
        return;
    }
    let was = seen.map_or([0; HITS.len()], |(_, s)| s);
    let now = hits();
    let (first, event) = news(&was, &now);
    *seen = Some((Instant::now(), now));
    drop(seen);
    for line in first {
        m.log(&line);
    }
    if let Some(line) = event {
        crate::stats::event(line);
    }
}

/// `mod sixm guards`: how often each counting guard took over this game.
pub(crate) fn report() -> String {
    let now = hits();
    let mut out = String::from("crash guards that count (this game, since it started):");
    for ((_, what), n) in HITS.iter().zip(now) {
        out.push_str(&format!("\n  {n:>6}  {what}"));
    }
    out
}

/// Found from crash reports on 2026-12-12; each at its own place in
/// `native_guards.rs`.
fn later_guards(base: usize, put: &dyn Fn(&str, usize, &[u8], &[u8])) {
    if clone_context(base) {
        put("missing movement", base + CLONE, &CLONE_HEAD, &clone_guard(base));
    }
    if code(base + COMPONENT_NONE, 4) == COMPONENT_NONE_BYTES
        && code(base + COMPONENT_NONE - 0x26, COMPONENT_RETURN.len()) == COMPONENT_RETURN
    {
        put("full component pool", base + COMPONENT_AT, &COMPONENT_BYTES, &component_guard(base));
    }
    let after = |at: usize, bytes: &[u8]| base + at + bytes.len();
    // SAFETY: memory of our own, zeroed, for as long as the game runs.
    let locks = unsafe { VirtualAlloc(std::ptr::null(), guards::CONTACTS_LOCKS * 4, COMMIT_RESERVE, 4) } as usize;
    if locks != 0 {
        put("contacts given back", base + guards::CONTACTS_AT, &guards::CONTACTS_BYTES,
            &guards::contacts(after(guards::CONTACTS_AT, &guards::CONTACTS_BYTES), base + guards::CONTACTS_FIRST, locks, Sleep as *const () as usize));
    }
    let page = hit_page();
    let at = |site: usize, bytes: &[u8]| code(base + site, bytes.len()) == bytes;
    if page != 0 && at(guards::OWNER_JOB_MAP.0, &guards::OWNER_JOB_MAP.1) && at(guards::OWNER_READ_MAP.0, &guards::OWNER_READ_MAP.1) {
        // Both under one lock, or neither.
        let (lock, waits) = (page + OWNER_MAP_LOCK, page + 8 * OWNER_MAP);
        let job = code(base + guards::OWNER_JOB_AT, guards::OWNER_JOB_BYTES.len());
        let read = code(base + guards::OWNER_READ_AT, guards::OWNER_READ_BYTES.len());
        let ours = |now: &[u8], bytes: &[u8]| now == bytes || now.starts_with(&[0xFF, 0x25]);
        if ours(&job, &guards::OWNER_JOB_BYTES) && ours(&read, &guards::OWNER_READ_BYTES) {
            put("owner map", base + guards::OWNER_JOB_AT, &guards::OWNER_JOB_BYTES,
                &guards::serial(&guards::OWNER_JOB_BYTES, after(guards::OWNER_JOB_AT, &guards::OWNER_JOB_BYTES), lock, Sleep as *const () as usize, waits));
            put("owner map reader", base + guards::OWNER_READ_AT, &guards::OWNER_READ_BYTES,
                &guards::serial(&guards::OWNER_READ_BYTES, after(guards::OWNER_READ_AT, &guards::OWNER_READ_BYTES), lock, Sleep as *const () as usize, waits));
        }
    }
    if page != 0 && at(guards::PART_LINK_OTHER, &guards::PART_LINK_OTHER_BYTES) {
        put("part entity", base + guards::PART_LINK_AT, &guards::PART_LINK_BYTES,
            &guards::part_link(after(guards::PART_LINK_AT, &guards::PART_LINK_BYTES), base + guards::PART_LINK_OTHER, page + 8 * PART_LINK));
    }
    if page != 0 && at(guards::PART_KIND_OTHER, &guards::PART_KIND_OTHER_BYTES) {
        put("part entity kind", base + guards::PART_KIND_AT, &guards::PART_KIND_BYTES,
            &guards::part_kind(after(guards::PART_KIND_AT, &guards::PART_KIND_BYTES), base + guards::PART_KIND_OTHER, page + 8 * PART_KIND));
    }
    if page != 0 && at(guards::PART_NEAR_NONE, &guards::PART_NEAR_NONE_BYTES) {
        put("part entity nearby", base + guards::PART_NEAR_AT, &guards::PART_NEAR_BYTES,
            &guards::part_near(after(guards::PART_NEAR_AT, &guards::PART_NEAR_BYTES), base + guards::PART_NEAR_NONE,
                base + guards::PART_NEAR_LOOKUP, page + 8 * PART_NEAR));
    }
    // A stale link to a person's task: its vtable checked before its type
    // check is called. Only with the title's stop in place, as the ranges
    // and the stop are this build's.
    if page != 0 && at(STOP_AT, &STOP_BYTES) {
        let range = |(from, to): (usize, usize)| (base + from, base + to);
        for (site, bytes, none, none_bytes, counter) in [
            (guards::TASK_AT, &guards::TASK_BYTES, guards::TASK_NONE, &guards::TASK_NONE_BYTES, TASK_LINK),
            (guards::TWIN_AT, &guards::TWIN_BYTES, guards::TWIN_NONE, &guards::TWIN_NONE_BYTES, TASK_TWIN),
        ] {
            let call_at = after(site, bytes);
            if at(none, none_bytes) && code(call_at, guards::TASK_CALL.len()) == guards::TASK_CALL {
                put(if counter == TASK_LINK { "task link" } else { "task link twin" }, base + site, bytes,
                    &guards::task_link(call_at, base + none, range(guards::TITLE_RDATA), range(guards::TITLE_CODE),
                        base + STOP_AT, page + 8 * counter));
            }
        }
    }
    // Parts ranked past the list's room: not ranked. Only in the frame the
    // guard reads the list's ends from.
    if page != 0 && at(guards::RANK_NEXT, &guards::RANK_NEXT_BYTES) && at(guards::RANK_FRAME.0, &guards::RANK_FRAME.1)
        && at(guards::RANK_LIST.0, &guards::RANK_LIST.1)
    {
        put("ranked parts", base + guards::RANK_AT, &guards::RANK_BYTES,
            &guards::rank(after(guards::RANK_AT, &guards::RANK_BYTES), base + guards::RANK_NEXT, page + 8 * PART_RANK));
    }
    if page != 0 && at(guards::RECORD_OWNER_NONE, &guards::RECORD_OWNER_NONE_BYTES) {
        put("record owner", base + guards::RECORD_OWNER_AT, &guards::RECORD_OWNER_BYTES,
            &guards::record_owner(after(guards::RECORD_OWNER_AT, &guards::RECORD_OWNER_BYTES), base + guards::RECORD_OWNER_NONE,
                page + 8 * RECORD_OWNER));
    }
    if page != 0 && at(guards::HANDLE_END, &guards::HANDLE_END_BYTES) {
        put("update handle", base + guards::HANDLE_AT, &guards::HANDLE_BYTES,
            &guards::handle(base + guards::HANDLE_END, page + 8 * UPDATE_HANDLE));
    }
    if page != 0 {
        reread_guards(base, page, put);
        teardown_guards(base, page, put);
        if at(guards::SUBMIT_NONE, &guards::SUBMIT_NONE_BYTES) {
            put("scene list processor", base + guards::SUBMIT_AT, &guards::SUBMIT_BYTES,
                &guards::submit(after(guards::SUBMIT_AT, &guards::SUBMIT_BYTES), base + guards::SUBMIT_NONE, page + 8 * SUBMIT));
        }
        if at(guards::CAR_RECORD_NONE, &guards::CAR_RECORD_NONE_BYTES) {
            put("vehicle record", base + guards::CAR_RECORD_AT, &guards::CAR_RECORD_BYTES,
                &guards::car_record(after(guards::CAR_RECORD_AT, &guards::CAR_RECORD_BYTES), base + guards::CAR_RECORD_NONE,
                    page + 8 * CAR_RECORD));
        }
    }
    put("held object", base + guards::HELD_AT, &guards::HELD_BYTES,
        &guards::held(after(guards::HELD_AT, &guards::HELD_BYTES)));
    put("vehicle piece", base + guards::PIECE_AT, &guards::PIECE_BYTES,
        &guards::piece(after(guards::PIECE_AT, &guards::PIECE_BYTES), base + guards::PIECE_OTHER));
    put("missing list", base + guards::LIST_AT, &guards::LIST_BYTES,
        &guards::list(after(guards::LIST_AT, &guards::LIST_BYTES), base + guards::LIST_EMPTY));
    if code(base + guards::PERSON_END, guards::PERSON_END_BYTES.len()) == guards::PERSON_END_BYTES {
        put("person's part", base + guards::PERSON_AT, &guards::PERSON_BYTES,
            &guards::person(after(guards::PERSON_AT, &guards::PERSON_BYTES), base + guards::PERSON_END));
    }
    put("model part", base + guards::MODEL_PART_AT, &guards::MODEL_PART_BYTES,
        &guards::model_part(after(guards::MODEL_PART_AT, &guards::MODEL_PART_BYTES), base + guards::MODEL_PART_SKIP));
    put("driver's animation", base + guards::SUBJECT_AT, &guards::SUBJECT_BYTES,
        &guards::subject(after(guards::SUBJECT_AT, &guards::SUBJECT_BYTES), base + guards::SUBJECT_NONE, base + guards::SUBJECT_OTHER));
    put("handbrake", base + guards::HANDBRAKE_AT, &guards::HANDBRAKE_BYTES,
        &guards::handbrake(after(guards::HANDBRAKE_AT, &guards::HANDBRAKE_BYTES), base + guards::HANDBRAKE_FIRST));
    put("vehicle controls", base + guards::CONTROL_AT, &guards::CONTROL_BYTES,
        &guards::nothing(&guards::CONTROL_BYTES, after(guards::CONTROL_AT, &guards::CONTROL_BYTES)));
    put("blip lookup", base + guards::BLIP_AT, &guards::BLIP_BYTES,
        &guards::nothing(&guards::BLIP_BYTES, after(guards::BLIP_AT, &guards::BLIP_BYTES)));
    let call_at = after(FLIP_AT, &FLIP_BYTES);
    if code(base + STOP_AT, STOP_BYTES.len()) == STOP_BYTES && code(call_at, FLIP_CALL.len()) == FLIP_CALL {
        put("frame flip", base + FLIP_AT, &FLIP_BYTES, &flip(call_at, call_at + FLIP_CALL.len(), base + STOP_AT));
    }
    let none = code(base + guards::MODEL_FLAGS_NONE, guards::MODEL_FLAGS_NONE_BYTES.len());
    if none == guards::MODEL_FLAGS_NONE_BYTES {
        put("missing model info", base + guards::MODEL_FLAGS_AT, &guards::MODEL_FLAGS_BYTES,
            &guards::model_flags(after(guards::MODEL_FLAGS_AT, &guards::MODEL_FLAGS_BYTES),
                base + guards::MODEL_FLAGS_NONE, base + guards::MODEL_INFO));
    }
    if code(base + guards::KIND_NONE, guards::KIND_NONE_BYTES.len()) == guards::KIND_NONE_BYTES {
        put("part of a kind", base + guards::KIND_AT, &guards::KIND_BYTES,
            &guards::kind(after(guards::KIND_AT, &guards::KIND_BYTES), base + guards::KIND_NONE, base + guards::KIND_LOOKUP));
    }
    for (what, at, whole, gone) in guards::ROWS {
        // All of it as it was read, as the guard runs all of it.
        if code(base + at, whole.len()) == whole {
            // The 18th byte is the end of the last whole instruction in the one with a longer mask.
            let head = guards::ROW_HEAD + usize::from(whole[4] == 0x81);
            put(what, base + at, &whole[..head], &guards::row(whole, base + at + whole.len(), base + gone));
        }
    }
    let end = code(base + guards::FIGHT_END, guards::FIGHT_END_BYTES.len()) == guards::FIGHT_END_BYTES;
    let nothing = code(base + guards::FIGHT_NONE, guards::FIGHT_NONE_BYTES.len()) == guards::FIGHT_NONE_BYTES;
    if end && nothing {
        // The update's own checks first: the placing's guard leads back to them.
        put("fight after placing", base + guards::FIGHT_PLACED_AT, &guards::FIGHT_PLACED_BYTES,
            &guards::fight_placed(after(guards::FIGHT_PLACED_AT, &guards::FIGHT_PLACED_BYTES),
                base + guards::FIGHT_UNPLACED, base + guards::FIGHT_END));
        put("fight update", base + guards::FIGHT_STEP_AT, &guards::FIGHT_STEP_BYTES,
            &guards::fight(&guards::FIGHT_STEP_BYTES, after(guards::FIGHT_STEP_AT, &guards::FIGHT_STEP_BYTES), base + guards::FIGHT_END));
        put("fight placing", base + guards::FIGHT_AT, &guards::FIGHT_BYTES,
            &guards::fight(&guards::FIGHT_BYTES, after(guards::FIGHT_AT, &guards::FIGHT_BYTES), base + guards::FIGHT_NONE));
    }
}

/// Links read again after they were checked (#945, by TideOPL): each goes in
/// only if the function's own way for a missing link is as expected too, and
/// counts in the page of [`hit_page`], which outlives a reload of the mod.
fn reread_guards(base: usize, page: usize, put: &dyn Fn(&str, usize, &[u8], &[u8])) {
    let after = |at: usize, bytes: &[u8]| base + at + bytes.len();
    let there = |at: usize, bytes: &[u8]| code(base + at, bytes.len()) == bytes;
    if there(guards::BODY_LINK_NONE, &guards::BODY_LINK_NONE_BYTES) {
        put("body link", base + guards::BODY_LINK_AT, &guards::BODY_LINK_BYTES,
            &guards::body_link(after(guards::BODY_LINK_AT, &guards::BODY_LINK_BYTES), base + guards::BODY_LINK_NONE, page + 8 * BODY_LINK));
    }
    if there(guards::TARGET_OUT, &guards::TARGET_OUT_BYTES) {
        put("gone target", base + guards::TARGET_AT, &guards::TARGET_BYTES,
            &guards::target(after(guards::TARGET_AT, &guards::TARGET_BYTES), base + guards::TARGET_OUT,
                base + guards::TARGET_RESOLVE, page + 8 * GONE_TARGET));
    }
    if there(guards::BONE_TARGET_NONE, &guards::BONE_TARGET_NONE_BYTES) {
        put("bone target", base + guards::BONE_TARGET_AT, &guards::BONE_TARGET_BYTES,
            &guards::bone_target(after(guards::BONE_TARGET_AT, &guards::BONE_TARGET_BYTES), base + guards::BONE_TARGET_NONE,
                base + guards::BONE_TARGET_LOOKUP, page + 8 * BONE_TARGET));
    }
}

/// A person's task teardown (`title+0x20EAF0`, reached during task abort,
/// `SET_ENTITY_COORDS` and ped/component destruction) writes a link at
/// `[owner+0x88]` through `0x50E0BE0` on entry and clears it through
/// `0x50E0BD0` on exit, with no null check on `owner = [task+0x20]` in either.
/// Seen 2026-12-19 on a remote copy seated in a car: a write of 0x88 at
/// `title+0x50E0BEB` with `rcx=0` (#913, #945, by TideOPL).
///
/// Site 1 (`0x20EAFE`, 16 bytes): `mov rcx,[rdx+20h]; mov rsi,rdx; lea
/// rdx,[rdi+28h]; call 0x50E0BE0`. With a null owner the whole step is skipped:
/// the stub returns from `0x20EAF0`. The rest of the body reads the same owner
/// again by other routes (the virtual call at `0x20EB3E` lands in `0x2137D0`,
/// which faulted at `title+0x2137E4` reading `[rdx+20h]`). The original body
/// always faulted at its first use of a null owner, so returning changes
/// nothing on a path that worked; what is left undone is the parent being told
/// about a task that has already lost its owner.
const TEARDOWN_SET_AT: usize = 0x20_EAFE;
const TEARDOWN_SET_BYTES: [u8; 16] = [
    0x48, 0x8B, 0x4A, 0x20, 0x48, 0x89, 0xD6, 0x48, 0x8D, 0x57, 0x28, 0xE8, 0xD2, 0x20, 0xED, 0x04,
];
/// The function's prologue, which the early return of site 1 undoes:
/// `push r15; push r14; push rsi; push rdi; push rbx; sub rsp,20h; mov rdi,rcx`.
const TEARDOWN_ENTRY_AT: usize = 0x20_EAF0;
const TEARDOWN_ENTRY_BYTES: [u8; 14] = [
    0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xCF,
];
/// `add rsp,20h; pop rbx; pop rdi; pop rsi; pop r14; pop r15; ret`.
const TEARDOWN_RETURN: [u8; 12] = [0x48, 0x83, 0xC4, 0x20, 0x5B, 0x5F, 0x5E, 0x41, 0x5E, 0x41, 0x5F, 0xC3];
const TEARDOWN_SET_HELPER: usize = 0x50E_0BE0;
/// `lea rax,[rdx+8]; test rdx,rdx; cmove rax,rdx; mov [rcx+88h],rax; ret`.
const TEARDOWN_SET_HELPER_BYTES: [u8; 19] = [
    0x48, 0x8D, 0x42, 0x08, 0x48, 0x85, 0xD2, 0x48, 0x0F, 0x44, 0xC2,
    0x48, 0x89, 0x81, 0x88, 0x00, 0x00, 0x00, 0xC3,
];
/// Site 2 (`0x20EB98`, 20 bytes, also the exact target of the `je` at `0x20EBD7`):
/// `mov rcx,[rsi+20h]; add rsp,20h; pop rbx; pop rdi; pop rsi; pop r14; pop r15; jmp 0x50E0BD0`.
const TEARDOWN_CLEAR_AT: usize = 0x20_EB98;
const TEARDOWN_CLEAR_BYTES: [u8; 20] = [
    0x48, 0x8B, 0x4E, 0x20, 0x48, 0x83, 0xC4, 0x20, 0x5B, 0x5F,
    0x5E, 0x41, 0x5E, 0x41, 0x5F, 0xE9, 0x24, 0x20, 0xED, 0x04,
];
const TEARDOWN_CLEAR_HELPER: usize = 0x50E_0BD0;
/// `mov qword [rcx+88h],0; ret`.
const TEARDOWN_CLEAR_HELPER_BYTES: [u8; 12] = [
    0x48, 0xC7, 0x81, 0x88, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC3,
];
/// Site 3, the other teardown branch: `0x5301FC0` hands the same task's owner
/// to each listener, and two listener kinds ask `0x5302110` whether they
/// match; it passes the owner as `r8` to `0x519FAE0` (a jump to `0x4E6E530`),
/// which reads `[r8+78h]` (fault at `title+0x4E6E536`, `r8=0`, 2026-12-20).
/// The whole 40-byte function is replaced by the same code plus a null check
/// on `r8`: a null owner answers "no match", as a missing listener does.
const OWNER_MATCH_AT: usize = 0x530_2110;
/// `push rsi; sub rsp,20h; test rdx,rdx; je no; mov sil,1; test rcx,rcx; je done;
/// mov rdx,r8; call 0x519FAE0; test al,al; jne done; no: xor esi,esi;
/// done: mov eax,esi; add rsp,20h; pop rsi; ret`.
const OWNER_MATCH_BYTES: [u8; 40] = [
    0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x85, 0xD2, 0x74, 0x14, 0x40, 0xB6, 0x01, 0x48, 0x85, 0xC9,
    0x74, 0x0E, 0x4C, 0x89, 0xC2, 0xE8, 0xB6, 0xD9, 0xE9, 0xFF, 0x84, 0xC0, 0x75, 0x02, 0x31, 0xF6,
    0x89, 0xF0, 0x48, 0x83, 0xC4, 0x20, 0x5E, 0xC3,
];
const OWNER_MATCH_CALLEE: usize = 0x519_FAE0;

/// `mov rax,counter; lock inc qword [rax]`: only on a way out that sets RAX
/// itself or returns nothing.
fn bump(v: &mut Vec<u8>, counter: usize) {
    v.extend_from_slice(&[0x48, 0xB8]);
    v.extend_from_slice(&(counter as u64).to_le_bytes());
    v.extend_from_slice(&[0xF0, 0x48, 0xFF, 0x00]);
}

/// Site 1: `rsi = rdx`, `rcx = [rdx+20h]`, and the helper (`0x50E0BE0`) with
/// `rdx = [rdi+28h]` only for an owner; otherwise counted, and a return from
/// the function (see [`TEARDOWN_SET_AT`]). The call goes on at `resume`.
fn teardown_set(resume: usize, helper: usize, counter: usize) -> Vec<u8> {
    let mut v = vec![
        0x48, 0x89, 0xD6, // mov rsi, rdx
        0x48, 0x8B, 0x4A, 0x20, // mov rcx, [rdx+20h]
        0x48, 0x85, 0xC9, // test rcx, rcx
        0x74, 0, // jz none
    ];
    let jz = v.len() - 1;
    v.extend_from_slice(&[0x48, 0x8D, 0x57, 0x28]); // lea rdx, [rdi+28h]
    // call [rip+2]; jmp +8: the caller's shadow space and alignment kept.
    v.extend_from_slice(&[0xFF, 0x15, 0x02, 0x00, 0x00, 0x00, 0xEB, 0x08]);
    v.extend_from_slice(&(helper as u64).to_le_bytes());
    v.extend_from_slice(&jump(resume));
    v[jz] = u8::try_from(v.len() - (jz + 1)).expect("short guard branch");
    bump(&mut v, counter);
    v.extend_from_slice(&TEARDOWN_RETURN);
    v
}

/// Site 2: the title's epilogue (`mov rcx,[rsi+20h]; add rsp,20h; pop ...`),
/// then the helper (`0x50E0BD0`) only for an owner; otherwise counted, and
/// a return.
fn teardown_clear(helper: usize, counter: usize) -> Vec<u8> {
    let mut v = TEARDOWN_CLEAR_BYTES[..15].to_vec();
    v.extend_from_slice(&[0x48, 0x85, 0xC9, 0x74, 0]); // test rcx, rcx; jz none
    let jz = v.len() - 1;
    v.extend_from_slice(&jump(helper));
    v[jz] = u8::try_from(v.len() - (jz + 1)).expect("short guard branch");
    bump(&mut v, counter);
    v.push(0xC3); // ret
    v
}

/// Site 3: [`OWNER_MATCH_BYTES`] with `test r8,r8` before the call; a null
/// owner is counted and answers 0.
fn owner_match(callee: usize, counter: usize) -> Vec<u8> {
    let mut v = vec![
        0x56, // push rsi
        0x48, 0x83, 0xEC, 0x20, // sub rsp, 20h
        0x48, 0x85, 0xD2, // test rdx, rdx
        0x74, 0, // jz no
        0x40, 0xB6, 0x01, // mov sil, 1
        0x48, 0x85, 0xC9, // test rcx, rcx
        0x74, 0, // jz done
        0x4D, 0x85, 0xC0, // test r8, r8
        0x74, 0, // jz null
        0x4C, 0x89, 0xC2, // mov rdx, r8
        0xFF, 0x15, 0x02, 0x00, 0x00, 0x00, 0xEB, 0x08, // call [rip+2]; jmp +8
    ];
    let (jz_no, jz_done, jz_null) = (9, 17, 22);
    v.extend_from_slice(&(callee as u64).to_le_bytes());
    v.extend_from_slice(&[0x84, 0xC0, 0x75, 0]); // test al, al; jnz done
    let jnz_done = v.len() - 1;
    let no = v.len();
    v.extend_from_slice(&[0x31, 0xF6]); // xor esi, esi
    let done = v.len();
    v.extend_from_slice(&[0x89, 0xF0, 0x48, 0x83, 0xC4, 0x20, 0x5E, 0xC3]); // mov eax,esi; add rsp,20h; pop rsi; ret
    let null = v.len();
    bump(&mut v, counter);
    v.extend_from_slice(&[0xEB, 0]); // jmp no
    let jmp_no = v.len() - 1;
    let short = |from: usize, to: usize| (to as isize - (from as isize + 1)) as i8 as u8;
    v[jz_no] = short(jz_no, no);
    v[jz_done] = short(jz_done, done);
    v[jz_null] = short(jz_null, null);
    v[jnz_done] = short(jnz_done, done);
    v[jmp_no] = short(jmp_no, no);
    v
}

/// The three teardown sites, each on its own: one refused or already in
/// never keeps another out, and a later load puts in only what is missing
/// (`install` leaves a site that is already ours alone). Their counters are
/// in the page of [`hit_page`], the same after a reload, so a stub of an
/// earlier load still counts where [`hits`] reads.
fn teardown_guards(base: usize, page: usize, put: &dyn Fn(&str, usize, &[u8], &[u8])) {
    let there = |at: usize, bytes: &[u8]| code(base + at, bytes.len()) == bytes;
    if there(TEARDOWN_ENTRY_AT, &TEARDOWN_ENTRY_BYTES) && there(TEARDOWN_SET_HELPER, &TEARDOWN_SET_HELPER_BYTES) {
        put("ped teardown link set", base + TEARDOWN_SET_AT, &TEARDOWN_SET_BYTES,
            &teardown_set(base + TEARDOWN_SET_AT + TEARDOWN_SET_BYTES.len(), base + TEARDOWN_SET_HELPER, page + 8 * TEARDOWN_SET));
    }
    if there(TEARDOWN_CLEAR_HELPER, &TEARDOWN_CLEAR_HELPER_BYTES) {
        put("ped teardown link clear", base + TEARDOWN_CLEAR_AT, &TEARDOWN_CLEAR_BYTES,
            &teardown_clear(base + TEARDOWN_CLEAR_HELPER, page + 8 * TEARDOWN_CLEAR));
    }
    put("ped teardown owner match", base + OWNER_MATCH_AT, &OWNER_MATCH_BYTES,
        &owner_match(base + OWNER_MATCH_CALLEE, page + 8 * OWNER_MATCH));
}

/// A stub for a function at `at` that returns 0 when its part has no pointer
/// at +1180h, and else runs its first instructions (`head`) and goes on.
fn guard_part(at: usize, head: &[u8]) -> Vec<u8> {
    let mut stub = vec![
        0x48, 0x83, 0xB9, 0x80, 0x11, 0x00, 0x00, 0x00, // cmp qword [rcx+1180h], 0
        0x75, 0x03, // jnz on
        0x31, 0xC0, // xor eax, eax
        0xC3, // ret
    ];
    stub.extend_from_slice(head);
    stub.extend_from_slice(&jump(at + head.len()));
    stub
}

/// Whether `at` holds nothing but our own jump to a copy of `stub`, which
/// runs the replaced instructions itself: for whoever checks a function's
/// first bytes before calling it. Compared with what is there and not with
/// what this run put there, as the guard may be an earlier load's.
pub(crate) fn leads_to(at: usize, stub: &[u8]) -> bool {
    let mut head = [0; 14];
    if !crate::pool::copy(at, &mut head) || head[..6] != jump(0)[..6] { return false; }
    let to = usize::from_le_bytes([head[6], head[7], head[8], head[9], head[10], head[11], head[12], head[13]]);
    let mut there = vec![0; stub.len()];
    crate::pool::copy(to, &mut there) && there == stub
}

/// Recover process-lifetime state after a DLL reload, once the whole guard matches.
pub(crate) fn previous_state<T>(
    at: usize,
    state_offset: usize,
    build: impl FnOnce(usize) -> Vec<u8>,
) -> Option<&'static T> {
    let mut head = [0; 14];
    if !crate::pool::copy(at, &mut head) || head[..6] != jump(0)[..6] {
        return None;
    }
    let entry = usize::from_le_bytes(head[6..].try_into().ok()?);
    let mut pointer = [0; size_of::<usize>()];
    if !crate::pool::copy(entry.checked_add(state_offset)?, &mut pointer) {
        return None;
    }
    let state = usize::from_le_bytes(pointer);
    if state <= 0x10000
        || !state.is_multiple_of(std::mem::align_of::<T>())
        || !leads_to(at, &build(state))
        || !crate::pool::readable(state, size_of::<T>())
    {
        return None;
    }
    // SAFETY: the verified guard references the same state type leaked by its installer.
    Some(unsafe { &*(state as *const T) })
}

/// Whether the lookup of a vehicle's control (`guards::CONTROL_AT`) is the
/// title's own, behind the guard [`apply`] puts in front of it.
pub(crate) fn control_guarded(base: usize) -> bool {
    let at = base + guards::CONTROL_AT;
    leads_to(at, &guards::nothing(&guards::CONTROL_BYTES, at + guards::CONTROL_BYTES.len()))
}

/// The `len` bytes at `at`, or none if they can't all be read: the title was
/// known by a few of its functions, and another mapping may stop short.
fn code(at: usize, len: usize) -> Vec<u8> {
    let mut bytes = vec![0; len];
    if crate::pool::copy(at, &mut bytes) { bytes } else { Vec::new() }
}

/// Puts a jump to `stub` over the `len` bytes at `at`, which start `expect`.
fn patch(m: &Mod, what: &str, at: usize, expect: &[u8], len: usize, stub: &[u8]) {
    m.log(&format!("crashfix: {what}: {}", install(what, at, expect, len, stub)));
}

/// The same; what came of it.
pub(crate) fn install(what: &str, at: usize, expect: &[u8], len: usize, stub: &[u8]) -> String {
    install_with(what, at, expect, len, stub, &mut |_, _| true)
}

/// [`install`], with `ready(stub, true)` called once the stub is in place and before the jump to it
/// is written: `false` stops there and nothing is published. If the jump then isn't written after
/// all, `ready(stub, false)` undoes what the first call did, and the stub's memory is freed.
pub(crate) fn install_with(
    what: &str,
    at: usize,
    expect: &[u8],
    len: usize,
    stub: &[u8],
    ready: &mut dyn FnMut(usize, bool) -> bool,
) -> String {
    let now = code(at, len);
    if now.is_empty() {
        return "the code can't be read; no guard".into();
    }
    let at = at as *mut u8;
    if now[..2] == [0xFF, 0x25] {
        return "the guard is already in".into();
    }
    if now[..expect.len()] != *expect {
        return "the code is not as expected; no guard".into();
    }
    // SAFETY: new memory of our own, large enough for the stub; then `len`
    // bytes of the title's code, checked above, made writable and put back.
    unsafe {
        let mem = VirtualAlloc(std::ptr::null(), stub.len(), COMMIT_RESERVE, EXECUTE_READWRITE);
        if mem.is_null() {
            return "no memory for the guard".into();
        }
        std::ptr::copy_nonoverlapping(stub.as_ptr(), mem, stub.len());
        let mut over = vec![0x90u8; len];
        over[..14].copy_from_slice(&jump(mem as usize));
        let original=now.to_vec();
        if FlushInstructionCache(-1,mem,stub.len())==0 {
            VirtualFree(mem,0,0x8000);
            return "could not flush the stub; no guard".into();
        }
        let mut old=0;
        if VirtualProtect(mem,stub.len(),0x20,&mut old)==0 {
            VirtualFree(mem,0,0x8000);
            return "could not protect the stub; no guard".into();
        }
        if !ready(mem as usize, true) {
            VirtualFree(mem,0,0x8000);
            return "refused before it was published; no guard".into();
        }
        // From here on the allocation lives for the process once the jump is in.
        // Already-patched entries may belong to someone else. Never follow
        // those jumps or infer their extent from the current build.
        let tag = match what {
            "list walk" => "guard_walk",
            "vehicle search" => "guard_seats",
            "part update" => "guard_part",
            "empty getter" => "guard_getter",
            "part place" => "guard_place",
            "vehicle update lookup" => "guard_vehicle",
            "update allocation" => "guard_setup",
            "update record" => "guard_record",
            "update array" => "guard_array",
            "update array scan" => "guard_scan",
            "vehicle update boundary" => "guard_boundary",
            "vehicle later consumer" => "guard_later",
            "vehicle motion boundary" => "guard_motionentry",
            "vehicle motion consumer" => "guard_motion",
            "vehicle part set" => "guard_parts",
            "vehicle collision target" => "guard_collision",
            "vehicle part physics" => "guard_steer",
            "linked object" => "guard_link",
            "ground check" => "guard_ground",
            "world unload" => "guard_destroy",
            "vehicle contact surface" => "guard_contact",
            "contacts given back" => "guard_contacts",
            "missing movement" => "guard_movement",
            "full component pool" => "guard_components",
            "held object" => "guard_held",
            "vehicle piece" => "guard_piece",
            "missing list" => "guard_list",
            "person's part" => "guard_person",
            "model part" => "guard_model",
            "driver's animation" => "guard_subject",
            "handbrake" => "guard_brake",
            "vehicle controls" => "guard_control",
            "blip lookup" => "guard_blip",
            "missing model info" => "guard_modelinfo",
            "part of a kind" => "guard_kind",
            "thing's table" => "guard_row",
            "thing's table (2)" => "guard_row2",
            "thing's table (3)" => "guard_row3",
            "thing's table (4)" => "guard_row4",
            "fight after placing" => "guard_fightafter",
            "fight update" => "guard_fightstep",
            "fight placing" => "guard_fight",
            "pause" => "guard_pause",
            "crash camera" => "guard_crashcam",
            "game prompts" => "guard_prompts",
            "game's bounds" => "guard_bounds",
            "own models" => "guard_models",
            "frame flip" => "guard_flip",
            "owner map" => "guard_ownermap",
            "owner map reader" => "guard_ownermapread",
            "part entity" => "guard_partlink",
            "part entity kind" => "guard_partkind",
            "part entity nearby" => "guard_partnear",
            "task link" => "guard_tasklink",
            "task link twin" => "guard_tasktwin",
            "ranked parts" => "guard_rank",
            "record owner" => "guard_recordowner",
            "update handle" => "guard_handle",
            "body link" => "guard_bodylink",
            "gone target" => "guard_target",
            "bone target" => "guard_bonetarget",
            "ped teardown link set" => "guard_linkset",
            "ped teardown link clear" => "guard_linkclear",
            "ped teardown owner match" => "guard_linkowner",
            "scene list processor" => "guard_submit",
            _ => "guard",
        };
        if let Err(fault)=crate::code_patch::replace(at,&original,&over) {
            // The patcher says whether it wrote, never a read back: an unreadable site would read
            // as "not ours" and free a stub that the jump still reaches.
            if !fault.written {
                ready(mem as usize, false);
                VirtualFree(mem,0,0x8000);
                return format!("{}; nothing published", fault.reason);
            }
            // Written before a final protection/cache failure: the stub stays for the process.
            crate::crash_place::register_code(tag, mem as usize, stub.len());
            return fault.reason.into();
        }
        crate::crash_place::register_code(tag, mem as usize, stub.len());
    }
    "the guard is in".into()
}

/// Installs all sites or none. Every site is validated and every stub is
/// allocated, flushed, and marked executable before any title byte is patched.
/// If a patch fails before writing, previously patched sites are rolled back.
pub(crate) fn install_batch(sites: &[(&str, usize, &[u8], usize, &[u8])]) -> Result<(), String> {
    if sites.is_empty() {
        return Ok(());
    }
    let mut originals = Vec::with_capacity(sites.len());
    for &(what, at, expect, len, _) in sites {
        if len < 14 || expect.len() > len {
            return Err(format!("{what}: invalid patch length {len}"));
        }
        let now = code(at, len);
        if now.is_empty() {
            return Err(format!("{what}: code unreadable at 0x{at:x}"));
        }
        if now[..2] == [0xFF, 0x25] {
            return Err(format!("{what}: already patched at 0x{at:x}"));
        }
        if now[..expect.len()] != *expect {
            return Err(format!("{what}: bytes mismatch at 0x{at:x}"));
        }
        originals.push(now);
    }

    let mut stubs: Vec<(*mut u8, usize)> = Vec::with_capacity(sites.len());
    let mut overs: Vec<Vec<u8>> = Vec::with_capacity(sites.len());
    // SAFETY: allocates private RWX stub memory, copies stub bytes, flushes
    // icache, and drops protection to RX before any jump points to it.
    unsafe {
        for &(what, _, _, len, stub) in sites {
            let mem = VirtualAlloc(std::ptr::null(), stub.len(), COMMIT_RESERVE, EXECUTE_READWRITE);
            if mem.is_null() {
                for (m, _) in stubs {
                    VirtualFree(m, 0, 0x8000);
                }
                return Err(format!("{what}: VirtualAlloc failed for stub"));
            }
            std::ptr::copy_nonoverlapping(stub.as_ptr(), mem, stub.len());
            if FlushInstructionCache(-1, mem, stub.len()) == 0 {
                VirtualFree(mem, 0, 0x8000);
                for (m, _) in stubs {
                    VirtualFree(m, 0, 0x8000);
                }
                return Err(format!("{what}: FlushInstructionCache failed"));
            }
            let mut old = 0;
            if VirtualProtect(mem, stub.len(), 0x20, &mut old) == 0 {
                VirtualFree(mem, 0, 0x8000);
                for (m, _) in stubs {
                    VirtualFree(m, 0, 0x8000);
                }
                return Err(format!("{what}: VirtualProtect RX failed"));
            }
            let mut over = vec![0x90u8; len];
            over[..14].copy_from_slice(&jump(mem as usize));
            stubs.push((mem, stub.len()));
            overs.push(over);
        }

        let mut patched = 0usize;
        for (idx, &(what, at, _, _, _)) in sites.iter().enumerate() {
            match crate::code_patch::replace(at as *mut u8, &originals[idx], &overs[idx]) {
                Ok(()) => {
                    patched += 1;
                }
                Err(fault) => {
                    if fault.written {
                        patched += 1;
                    }
                    // Roll back every site that may have been written.
                    let mut keep_stubs = vec![false; stubs.len()];
                    for j in (0..patched).rev() {
                        let (_, at_j, _, _, _) = sites[j];
                        if crate::code_patch::replace(at_j as *mut u8, &overs[j], &originals[j]).is_err() {
                            keep_stubs[j] = true;
                        }
                    }
                    for (j, (mem, slen)) in stubs.into_iter().enumerate() {
                        if keep_stubs[j] {
                            crate::crash_place::register_code("guard_pool_raise", mem as usize, slen);
                        } else {
                            VirtualFree(mem, 0, 0x8000);
                        }
                    }
                    return Err(format!("{what}: {}", fault.reason));
                }
            }
        }
        for (mem, slen) in stubs {
            crate::crash_place::register_code("guard_pool_raise", mem as usize, slen);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The teardown stubs run in-process with a null and a real owner (#913/#945).
    #[test]
    fn the_teardown_link_guard_matches_disassembly_and_runs_both_paths() {
        use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
        use std::sync::Mutex;
        let set_rel = i32::from_le_bytes(TEARDOWN_SET_BYTES[12..16].try_into().unwrap()) as isize;
        assert_eq!((TEARDOWN_SET_AT + 16) as isize + set_rel, TEARDOWN_SET_HELPER as isize);
        let clear_rel = i32::from_le_bytes(TEARDOWN_CLEAR_BYTES[16..20].try_into().unwrap()) as isize;
        assert_eq!((TEARDOWN_CLEAR_AT + 20) as isize + clear_rel, TEARDOWN_CLEAR_HELPER as isize);
        // The early return undoes exactly the prologue checked before the patch.
        assert_eq!(TEARDOWN_ENTRY_AT + TEARDOWN_ENTRY_BYTES.len(), TEARDOWN_SET_AT);
        assert_eq!(&TEARDOWN_ENTRY_BYTES[7..11], &[0x48, 0x83, 0xEC, 0x20]);
        assert_eq!(&TEARDOWN_RETURN[..11], &TEARDOWN_CLEAR_BYTES[4..15]);

        static SET_CALLS: AtomicU64 = AtomicU64::new(0);
        static SET_ARGS: Mutex<(usize, usize)> = Mutex::new((0, 0));
        static CLEAR_CALLS: AtomicU64 = AtomicU64::new(0);
        static CLEAR_ARG: AtomicUsize = AtomicUsize::new(0);
        extern "win64" fn fake_set(rcx: usize, rdx: usize) {
            SET_CALLS.fetch_add(1, Ordering::SeqCst);
            *SET_ARGS.lock().unwrap() = (rcx, rdx);
        }
        extern "win64" fn fake_clear(rcx: usize) {
            CLEAR_CALLS.fetch_add(1, Ordering::SeqCst);
            CLEAR_ARG.store(rcx, Ordering::SeqCst);
        }
        let c1 = AtomicU64::new(0);
        let c2 = AtomicU64::new(0);
        // SAFETY: an executable page of our own with the function's prologue and epilogue.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 4096, COMMIT_RESERVE, EXECUTE_READWRITE);
            assert!(!page.is_null());
            let set_stub = teardown_set(page as usize + 0x100, fake_set as *const () as usize, c1.as_ptr() as usize);
            let clear_stub = teardown_clear(fake_clear as *const () as usize, c2.as_ptr() as usize);
            // Site 1: the title's prologue, the stub; resume: return rsi, epilogue.
            let mut w1 = TEARDOWN_ENTRY_BYTES.to_vec();
            w1.extend_from_slice(&set_stub);
            page.copy_from_nonoverlapping(w1.as_ptr(), w1.len());
            let resume1 = [0x48u8, 0x89, 0xF0, 0x48, 0x83, 0xC4, 0x20, 0x5B, 0x5F, 0x5E, 0x41, 0x5E, 0x41, 0x5F, 0xC3];
            page.add(0x100).copy_from_nonoverlapping(resume1.as_ptr(), resume1.len());
            // Site 2: prologue; mov rsi,rdx; the stub (epilogue and tail jump or ret).
            let mut w2 = vec![0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xD6];
            w2.extend_from_slice(&clear_stub);
            page.add(0x200).copy_from_nonoverlapping(w2.as_ptr(), w2.len());
            let run1: extern "win64" fn(usize, usize) -> usize = std::mem::transmute(page);
            let run2: extern "win64" fn(usize, usize) = std::mem::transmute(page.add(0x200));

            let obj = [0u64; 16];
            let mut no_owner = [0u64; 8];
            let mut owner = [0u64; 8];
            owner[4] = 0x1234_5678_9ABC_DEF0; // +0x20
            // No owner: returns from the function itself, never at `resume`.
            assert_ne!(run1(obj.as_ptr() as usize, no_owner.as_mut_ptr() as usize), no_owner.as_ptr() as usize);
            assert_eq!((c1.load(Ordering::SeqCst), SET_CALLS.load(Ordering::SeqCst)), (1, 0));
            assert_eq!(run1(obj.as_ptr() as usize, owner.as_mut_ptr() as usize), owner.as_ptr() as usize);
            assert_eq!((c1.load(Ordering::SeqCst), SET_CALLS.load(Ordering::SeqCst)), (1, 1));
            assert_eq!(*SET_ARGS.lock().unwrap(), (0x1234_5678_9ABC_DEF0, obj.as_ptr() as usize + 0x28));

            run2(obj.as_ptr() as usize, no_owner.as_mut_ptr() as usize);
            assert_eq!((c2.load(Ordering::SeqCst), CLEAR_CALLS.load(Ordering::SeqCst)), (1, 0));
            run2(obj.as_ptr() as usize, owner.as_mut_ptr() as usize);
            assert_eq!((c2.load(Ordering::SeqCst), CLEAR_CALLS.load(Ordering::SeqCst)), (1, 1));
            assert_eq!(CLEAR_ARG.load(Ordering::SeqCst), 0x1234_5678_9ABC_DEF0);
            assert_ne!(VirtualFree(page, 0, 0x8000), 0);
        }
    }

    #[test]
    fn the_owner_match_guard_is_the_titles_function_plus_a_null_check() {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::sync::Mutex;
        let rel = i32::from_le_bytes(OWNER_MATCH_BYTES[22..26].try_into().unwrap()) as isize;
        assert_eq!((OWNER_MATCH_AT + 26) as isize + rel, OWNER_MATCH_CALLEE as isize);
        static CALLS: AtomicU64 = AtomicU64::new(0);
        static ARGS: Mutex<(usize, usize)> = Mutex::new((0, 0));
        static ANSWER: AtomicU64 = AtomicU64::new(0);
        extern "win64" fn callee(rcx: usize, rdx: usize) -> u64 {
            CALLS.fetch_add(1, Ordering::SeqCst);
            *ARGS.lock().unwrap() = (rcx, rdx);
            0xABCD_EF00 | ANSWER.load(Ordering::SeqCst) // only `al` counts
        }
        let count = AtomicU64::new(0);
        let stub = owner_match(callee as *const () as usize, count.as_ptr() as usize);
        // SAFETY: an executable page of our own holding only the stub.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 4096, COMMIT_RESERVE, EXECUTE_READWRITE);
            assert!(!page.is_null());
            page.copy_from_nonoverlapping(stub.as_ptr(), stub.len());
            let run: extern "win64" fn(usize, usize, usize) -> u32 = std::mem::transmute(page);
            assert_eq!(run(1, 0, 3) & 0xFF, 0, "no second argument: no");
            assert_eq!(run(0, 2, 3) & 0xFF, 1, "no first: yes without asking");
            assert_eq!(CALLS.load(Ordering::SeqCst), 0);
            assert_eq!(run(1, 2, 0) & 0xFF, 0, "no owner: no, never passed on");
            assert_eq!((count.load(Ordering::SeqCst), CALLS.load(Ordering::SeqCst)), (1, 0));
            ANSWER.store(1, Ordering::SeqCst);
            assert_eq!(run(0x11, 0x22, 0x33) & 0xFF, 1);
            assert_eq!(*ARGS.lock().unwrap(), (0x11, 0x33));
            ANSWER.store(0, Ordering::SeqCst);
            assert_eq!(run(0x11, 0x22, 0x33) & 0xFF, 0);
            assert_eq!((count.load(Ordering::SeqCst), CALLS.load(Ordering::SeqCst)), (1, 2));
            assert_ne!(VirtualFree(page, 0, 0x8000), 0);
        }
    }

    /// The review points of #945: a site refused never keeps the others out,
    /// a second load puts in only what is missing and leaves the earlier
    /// stubs (and their counters) as they are.
    #[test]
    fn teardown_sites_go_in_on_their_own_and_a_second_load_adds_only_the_missing_one() {
        use std::cell::RefCell;
        let len = OWNER_MATCH_AT + 0x1000;
        // SAFETY: memory of our own standing in for the title; only bytes are
        // written and compared, nothing in it is run.
        unsafe {
            let base = VirtualAlloc(std::ptr::null(), len, COMMIT_RESERVE, EXECUTE_READWRITE);
            assert!(!base.is_null());
            let put_bytes = |at: usize, bytes: &[u8]| base.add(at).copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
            put_bytes(TEARDOWN_ENTRY_AT, &TEARDOWN_ENTRY_BYTES);
            put_bytes(TEARDOWN_SET_AT, &TEARDOWN_SET_BYTES);
            put_bytes(TEARDOWN_SET_HELPER, &TEARDOWN_SET_HELPER_BYTES);
            put_bytes(TEARDOWN_CLEAR_AT, &TEARDOWN_CLEAR_BYTES);
            put_bytes(OWNER_MATCH_AT, &OWNER_MATCH_BYTES);
            // The clear helper is not as expected: site 2 stays out.
            put_bytes(TEARDOWN_CLEAR_HELPER, &[0x90; 12]);
            let b = base as usize;
            let results = RefCell::new(Vec::new());
            let put = |what: &str, at: usize, bytes: &[u8], stub: &[u8]| {
                results.borrow_mut().push((what.to_owned(), install(what, at, bytes, bytes.len(), stub)));
            };
            let page = 0x7000_0000; // never run here
            teardown_guards(b, page, &put);
            let got = results.take();
            assert_eq!(got.iter().map(|(w, r)| (w.as_str(), r.as_str())).collect::<Vec<_>>(), [
                ("ped teardown link set", "the guard is in"),
                ("ped teardown owner match", "the guard is in"),
            ]);
            let set_jump = code(b + TEARDOWN_SET_AT, 14);
            // A second load, with the helper as expected now.
            put_bytes(TEARDOWN_CLEAR_HELPER, &TEARDOWN_CLEAR_HELPER_BYTES);
            teardown_guards(b, page, &put);
            let got = results.take();
            assert_eq!(got.iter().map(|(w, r)| (w.as_str(), r.as_str())).collect::<Vec<_>>(), [
                ("ped teardown link set", "the guard is already in"),
                ("ped teardown link clear", "the guard is in"),
                ("ped teardown owner match", "the guard is already in"),
            ]);
            // The earlier stub stays, with the counter it was given.
            assert_eq!(code(b + TEARDOWN_SET_AT, 14), set_jump);
            assert!(leads_to(b + TEARDOWN_SET_AT,
                &teardown_set(b + TEARDOWN_SET_AT + 16, b + TEARDOWN_SET_HELPER, page + 8 * TEARDOWN_SET)));
            assert!(leads_to(b + TEARDOWN_CLEAR_AT, &teardown_clear(b + TEARDOWN_CLEAR_HELPER, page + 8 * TEARDOWN_CLEAR)));
            assert_ne!(VirtualFree(base, 0, 0x8000), 0);
        }
    }

    #[test]
    fn every_counting_guard_has_its_own_slot_below_the_lock() {
        assert!(HITS.len() * 8 <= OWNER_MAP_LOCK);
        assert_eq!(HITS[BODY_LINK].0, "body_link");
        assert_eq!(HITS[GONE_TARGET].0, "gone_target");
        assert_eq!(HITS[BONE_TARGET].0, "bone_target");
        assert_eq!(HITS[TEARDOWN_SET].0, "teardown_set");
        assert_eq!(HITS[TEARDOWN_CLEAR].0, "teardown_clear");
        assert_eq!(HITS[OWNER_MATCH].0, "owner_match");
        assert_eq!(HITS[SUBMIT].0, "submit");
        assert_eq!(HITS[CAR_RECORD].0, "car_record");
    }

    #[test]
    fn the_flip_skips_a_torn_down_object_and_otherwise_uses_the_titles_own_call() {
        let (call, after) = (0x1111_2222_3333_4444, 0x1111_2222_3333_4446);
        let v = flip(call, after, 0xAAAA_BBBB_CCCC_DDDD);
        let skip = v.len() - 14;
        // Both skips land on the jump past the call.
        assert_eq!((v[7], 9 + v[8] as usize), (0x74, skip));
        assert_eq!(&v[22..25], &[0x4C, 0x39, 0x00]);
        assert_eq!((v[25], 27 + v[26] as usize), (0x74, skip));
        assert_eq!(&v[14..22], &0xAAAA_BBBB_CCCC_DDDDu64.to_le_bytes());
        assert_eq!(&v[skip..], &jump(after));
        // Else the title's own call, with edx set as the replaced bytes did; the stub has no call.
        assert_eq!(&v[27..32], &FLIP_BYTES[12..]);
        assert_eq!(&v[32..skip], &jump(call));
        assert!(!v.windows(2).any(|w| w == FLIP_CALL), "no call in the stub");
        assert_eq!(&v[..4], &FLIP_BYTES[..4]);
        assert!(FLIP_BYTES.len() >= 14, "room for the jump");
    }

    #[test]
    fn a_guard_is_logged_once_and_the_server_hears_of_every_rise() {
        let none = [0; HITS.len()];
        assert_eq!(news(&none, &none), (vec![], None));
        let mut one = none;
        one[OWNER_MAP] = 3;
        let (first, event) = news(&none, &one);
        assert_eq!(first.len(), 1);
        assert!(first[0].contains("owner map") && first[0].contains("3 so far"), "{first:?}");
        let event = event.unwrap();
        assert!(event.starts_with("ev=guard_hits owner_map=3"), "{event}");
        assert!(event.chars().all(|c| c.is_ascii_graphic() || c == ' '), "one plain line: {event}");
        // Up again: the server hears, the log doesn't.
        let mut more = one;
        more[OWNER_MAP] = 5;
        let (first, event) = news(&one, &more);
        assert!(first.is_empty());
        assert!(event.unwrap().contains("owner_map=5"));
        assert_eq!(news(&more, &more), (vec![], None));
        assert!(HITS.len() * 8 <= OWNER_MAP_LOCK, "the counters stay clear of the lock");
        let keys: std::collections::HashSet<_> = HITS.iter().map(|(k, _)| *k).collect();
        assert_eq!(keys.len(), HITS.len());
    }

    #[test]
    fn an_empty_component_pool_gives_none_and_otherwise_the_take_goes_on() {
        let base = 0x1_0000_0000;
        let v = component_guard(base);
        assert!(COMPONENT_BYTES.len() >= 14, "room for the jump");
        assert_eq!(&v[..5], &COMPONENT_BYTES[..5], "the same comparison");
        assert_eq!((v[5], 7 + v[6] as usize), (0x75, 21), "taken: past the way out");
        assert_eq!(&v[7..21], &jump(base + COMPONENT_NONE));
        assert_eq!(&v[21..25], &COMPONENT_BYTES[11..]);
        assert_eq!(&v[25..], &jump(base + COMPONENT_AT + COMPONENT_BYTES.len()));
    }

    #[test]
    fn a_site_that_cannot_be_read_gets_no_guard() {
        // Two pages kept, one of them there: a mapping that stops short.
        // SAFETY: new memory of our own.
        let page = unsafe {
            let at = VirtualAlloc(std::ptr::null(), 0x2000, 0x2000, 1);
            assert!(!at.is_null() && !VirtualAlloc(at.cast(), 0x1000, 0x1000, 4).is_null());
            at as usize
        };
        assert_eq!(code(page, 16), [0; 16]);
        assert!(code(page + 0x1000 - 8, 16).is_empty(), "the end of it isn't there");
        assert_eq!(install("test", page + 0x1000 - 8, &[0; 16], 16, &[0xC3]), "the code can't be read; no guard");
        assert_eq!(install("test", page + 0x1800, &[0; 16], 16, &[0xC3]), "the code can't be read; no guard");
        assert_eq!(install("test", page, &[1; 16], 16, &[0xC3]), "the code is not as expected; no guard");
        // SAFETY: what was reserved above.
        assert_ne!(unsafe { VirtualFree(page as *mut u8, 0, 0x8000) }, 0);
    }

    #[test]
    fn our_own_guard_is_told_from_another_jump() {
        let stub = guards::nothing(&guards::CONTROL_BYTES, 0x1234_5678);
        let other = guards::nothing(&guards::CONTROL_BYTES, 0x1234_5679);
        let guarded = |to: &[u8]| jump(to.as_ptr() as usize);
        assert!(leads_to(guarded(&stub).as_ptr() as usize, &stub));
        assert!(!leads_to(guarded(&other).as_ptr() as usize, &stub));
        assert!(!leads_to(jump(8).as_ptr() as usize, &stub));
        assert!(!leads_to(stub.as_ptr() as usize, &stub));
    }

    /// SAFETY: `len` bytes of the laid out image at `at`.
    unsafe fn file_code(image: *const u8, at: usize, len: usize) -> Vec<u8> {
        unsafe { std::slice::from_raw_parts(image.add(at), len) }.to_vec()
    }

    /// The guards in the title's own code, run: `SIXM_TITLE_IMAGE=<the image
    /// larp keeps> cargo test -p sixm title_image -- --ignored`.
    #[test]
    #[ignore = "needs the title's image"]
    fn guards_run_in_the_title_image() {
        let file = std::fs::read(std::env::var("SIXM_TITLE_IMAGE").unwrap()).unwrap();
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let pe = word(0x3C);
        let (sections, optional) = (word(pe + 6) & 0xFFFF, word(pe + 20) & 0xFFFF);
        // SAFETY: the image laid out in memory of our own; only code that
        // needs nothing else of the title is run, with its helpers emptied.
        unsafe {
            let p = VirtualAlloc(std::ptr::null(), word(pe + 24 + 56), COMMIT_RESERVE, EXECUTE_READWRITE);
            assert!(!p.is_null());
            for i in 0..sections {
                let s = pe + 24 + optional + 40 * i;
                let (va, size, raw) = (word(s + 12), word(s + 16), word(s + 20));
                std::ptr::copy_nonoverlapping(file[raw..raw + size].as_ptr(), p.add(va), size);
            }
            for helper in [0x4E7_1130usize, 0x4EC_6720, 0x4EC_6670, 0x4D9_C130, 0x4B40, 0x4D9_DAB0] {
                p.add(helper).write(0xC3);
            }
            extern "win64" fn fill(to: *mut u8, with: u8, n: usize) {
                // SAFETY: as the title's own call of memset asks.
                unsafe { std::ptr::write_bytes(to, with, n) }
            }
            p.add(0x5F4_0580).copy_from_nonoverlapping(jump(fill as *const () as usize).as_ptr(), 14);
            let base = p as usize;
            later_guards(base, &|what, at, bytes, stub| {
                assert_eq!(install(what, at, bytes, bytes.len(), stub), "the guard is in", "{what}");
            });
            let call = |at: usize, a: usize, b: usize| {
                eprintln!("title+{at:X}");
                let f: extern "win64" fn(usize, usize) -> usize = std::mem::transmute(base + at);
                f(a, b)
            };
            assert!(clone_context(base));
            assert!(leads_to(base + CLONE, &clone_guard(base)));
            // The counting guards whose sites and ways out are this build's.
            let page = hit_page();
            let resume = |at: usize, bytes: &[u8]| base + at + bytes.len();
            assert!(leads_to(base + guards::RANK_AT, &guards::rank(resume(guards::RANK_AT, &guards::RANK_BYTES),
                base + guards::RANK_NEXT, page + 8 * PART_RANK)), "ranked parts");
            // A record with no owner: nothing done, 0, before the owner's lookup.
            let record = [0usize; 4];
            assert_eq!(call(0x4EF_D380, record.as_ptr() as usize, 3), 0);
            assert_eq!(hits()[RECORD_OWNER], 1);
            assert!(leads_to(base + guards::HANDLE_AT, &guards::handle(base + guards::HANDLE_END, page + 8 * UPDATE_HANDLE)), "update handle");
            let mut task = [0u64; 64];
            for kind in [4, 0, 47] {
                task[0x128 / 8] = kind;
                assert_eq!(call(CLONE - 6, task.as_ptr() as usize, 0), 0);
            }
            // In the private test image only, make the two normal destinations
            // return distinct sentinels without touching a pool or calling out.
            for (at, marker) in [(CLONE + CLONE_HEAD.len(), 1u8), (DISPATCH, 2)] {
                let mut end = vec![0xBF, marker, 0, 0, 0]; // mov edi,marker
                end.extend_from_slice(&jump(base + NO_CLONE));
                p.add(at).copy_from_nonoverlapping(end.as_ptr(), end.len());
            }
            task[0x148 / 8] = 1;
            for (kind, answer) in [(4, 2), (2, 1), (3, 2)] {
                task[0x128 / 8] = kind;
                assert_eq!(call(CLONE - 6, task.as_ptr() as usize, 0), answer);
            }
            // The search for a part of a kind: a list that is no list any more.
            let (wrong, mut owner) = ([1u64 << 32, 0xF292_A37C_E42A_5859], [0usize; 16]);
            (owner[3], owner[14]) = (1, wrong.as_ptr() as usize);
            assert_eq!(call(0x11_6200, owner.as_ptr() as usize, 0), 0);
            // A part from a pool with an empty free list: none, and nothing taken.
            let mut parts = [0u32; 16];
            parts[8] = 0x1FFFE;
            (p.add(0x99A_AEE8) as *mut usize).write(parts.as_mut_ptr() as usize);
            let take: extern "win64" fn(usize, usize, u32, usize) -> usize = std::mem::transmute(base + 0xF9_75C0);
            assert_eq!(take(0, 0, 0, 0), 0);
            assert_eq!((parts[4], parts[8]), (0, 0x1FFFE));
            // One free slot (3): taken, its place marked, then none. No slot
            // map for the kind, the part's setup and its owner's call emptied.
            p.add(0xABB_F3B0 + 0x59).write(0xFF);
            p.add(0xF9_8840).write(0xC3);
            let owner_calls = [0, 0, 0, 0, base + 0xF9_7707];
            let owner = [owner_calls.as_ptr() as usize];
            let items = vec![0u8; 4 * 0x13A0];
            let mut next = [0u32; 4];
            next[3] = 0x1FFFE;
            let n = next.as_mut_ptr();
            let mut pool = [items.as_ptr() as usize, 0x13A0 | 4 << 32, 0, 0, 0x1234_0000_0003, n as usize, 0x4000_0000];
            let at = pool.as_mut_ptr() as usize;
            (p.add(0x99A_AEE8) as *mut usize).write(at);
            let read = |off: usize| ((at + off) as *const u64).read_volatile();
            assert_eq!(take(owner.as_ptr() as usize, 0, 0, 0), items.as_ptr() as usize + 3 * 0x13A0);
            assert_eq!((read(0x20), read(0x10) as u32, n.add(3).read_volatile()), (0x1234_0001_FFFE, 1, 0x4001_FFFE));
            assert_eq!(take(owner.as_ptr() as usize, 0, 0, 0), 0);
            assert_eq!((read(0x20), read(0x10) as u32), (0x1234_0001_FFFE, 1));
            assert_eq!(call(guards::HANDBRAKE_AT, 0, 1), 0);
            assert_eq!((call(guards::CONTROL_AT, 0, 5 << 32), call(guards::BLIP_AT, 0, 16)), (0, 0));
            // What an animation works on: none without a context or a number.
            let context = [0usize, 0, 0, 0, 7, 8, 9];
            let c = context.as_ptr() as usize;
            assert_eq!([(0, 0), (0, 2), (c, 0xFFFF_FFFF), (c, 0), (c, 2)].map(|(c, i)| call(guards::SUBJECT_AT, c, i)), [0, 0, 0, 7, 9]);
            p.add(guards::SUBJECT_OTHER).copy_from_nonoverlapping([0xB8u8, 5, 0, 0, 0, 0xC3].as_ptr(), 6); // mov eax,5; ret
            assert_eq!([3, 4].map(|i| call(guards::SUBJECT_AT, c, i)), [5, 5]);
            let nothing = [0usize; 32];
            let mut controls = [0usize; 32];
            controls[2] = nothing.as_ptr() as usize;
            assert_eq!(call(guards::CONTROL_AT, controls.as_ptr() as usize, 5 << 32), 0);

            // A list of three contacts, given back once and then empty.
            let mut entries = [7u8; 3 * 64];
            let mut list = [entries.as_mut_ptr() as usize, 0, 0, 3 << 32, 1 << 32];
            let l = list.as_mut_ptr();
            for _ in 0..2 {
                call(guards::CONTACTS_AT, l as usize, 0);
                assert_eq!((l.read_volatile(), l.add(4).read_volatile()), (0, 0));
            }
            assert_eq!(entries[0x20..0x28], [0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]);

            // What an object holds: destroyed once.
            static DESTROYED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            extern "win64" fn destroy(_: usize, _: u32) {
                DESTROYED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            let table = [0, destroy as *const () as usize];
            let held = [table.as_ptr() as usize];
            let mut object = [0usize; 64];
            object.as_mut_ptr().add(0xC0 / 8).write_volatile(held.as_ptr() as usize);
            for _ in 0..2 {
                call(guards::HELD_AT, object.as_mut_ptr() as usize, 0);
            }
            assert_eq!(DESTROYED.load(std::sync::atomic::Ordering::SeqCst), 1);

            // Into the middle of the two others, in the frames they have.
            let run = |frame: &[u8], at: usize, a: usize| {
                let code = VirtualAlloc(std::ptr::null(), 4096, COMMIT_RESERVE, EXECUTE_READWRITE);
                let bytes = [frame, &jump(base + at)].concat();
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), code, bytes.len());
                eprintln!("into title+{at:X}");
                let f: extern "win64" fn(usize) -> usize = std::mem::transmute(code);
                f(a)
            };
            // push r15..r12,rsi,rdi,rbp,rbx; sub rsp,48h; mov rax,rcx
            let frame = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x48, 0x48, 0x89, 0xC8];
            assert_eq!(run(&frame, guards::LIST_AT, 0), 0);
            let empty = [0usize; 2];
            run(&frame, guards::LIST_AT, empty.as_ptr() as usize);
            // push r15,r14,rsi,rdi,rbx; sub rsp,20h; mov rsi,[rcx+8];
            // mov rcx,[rcx]; xor edi,edi; xor r15d,r15d
            let frame = [
                0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20,
                0x48, 0x8B, 0x71, 8, 0x48, 0x8B, 9, 0x31, 0xFF, 0x45, 0x31, 0xFF,
            ];
            let pass = [0u8; 0x400];
            let door = [0usize, 0, 7];
            for part in [0, door.as_ptr() as usize] {
                let parts = [part];
                let both = [parts.as_ptr() as usize, pass.as_ptr() as usize];
                run(&frame, guards::PIECE_AT, both.as_ptr() as usize);
            }
            // Part 6 of a model: skipped with no model or no list, else found.
            // push rsi; push r15; mov rsi,rcx; mov r15d,6
            let frame = [0x56, 0x41, 0x57, 0x48, 0x89, 0xCE, 0x41, 0xBF, 6, 0, 0, 0];
            let back = [0x41, 0x5F, 0x5E, 0xC3]; // pop r15; pop rsi; ret
            let after = guards::MODEL_PART_AT + guards::MODEL_PART_BYTES.len();
            p.add(after).copy_from_nonoverlapping(back.as_ptr(), back.len());
            let skipped = [&[0xB8, 1, 0, 0, 0][..], &back].concat(); // mov eax,1
            p.add(guards::MODEL_PART_SKIP).copy_from_nonoverlapping(skipped.as_ptr(), skipped.len());
            let (bare, full) = ([0usize; 4], [0usize, 0, 0, 0x10_0000]);
            for (model, part) in [(0, 1), (bare.as_ptr() as usize, 1), (full.as_ptr() as usize, 0x10_0000 + 6 * 0x1B0)] {
                let car = [0, 0, 0, 0, 0, 0, model];
                assert_eq!(run(&frame, guards::MODEL_PART_AT, car.as_ptr() as usize), part);
            }
            // A fighter whose part is there, and one whose part went away
            // midway, in the two functions' own frames and ways out.
            extern "system" fn place(_: usize) {}
            let table = [place as *const () as usize; 12];
            let part = [table.as_ptr() as usize];
            let mut fighter = [0usize; 0x500 / 8];
            let f = fighter.as_mut_ptr();
            // The placing: its pushes, stack and saved registers; mov rdi,rcx.
            let start = [&file_code(p, 0xCF_47A0, 0xCF_480D - 0xCF_47A0)[..], &[0x48, 0x89, 0xCF]].concat();
            let mut on = vec![0x4C, 0x89, 0xC0]; // mov rax,r8; to its end
            on.extend_from_slice(&jump(base + 0xCF_4DE7));
            p.add(guards::FIGHT_AT + guards::FIGHT_BYTES.len()).copy_from_nonoverlapping(on.as_ptr(), on.len());
            // The update: push r14,rsi,rdi,rbx; sub rsp,C8h; mov rsi,rcx;
            // movzx eax,byte [rcx] (the placing's answer).
            let update = [0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0xC8, 0, 0, 0, 0x48, 0x89, 0xCE, 0x0F, 0xB6, 0x01];
            let leave = jump(base + guards::FIGHT_END);
            for (at, what) in [
                (guards::FIGHT_STEP_AT + guards::FIGHT_STEP_BYTES.len(), &[0x48, 0x89, 0xD8, 0x48, 0x29, 0xE0][..]), // rax = rbx-rsp
                (guards::FIGHT_UNPLACED, &[0xB8, 2, 0, 0, 0]), // mov eax,2
                (0x82_1810, &[0x48, 0x89, 0xD0, 0x4C, 0x29, 0xC0]), // rax = rdx-r8
            ] {
                let code = [what, &leave].concat();
                p.add(at).copy_from_nonoverlapping(code.as_ptr(), code.len());
            }
            // No room for a whole sentinel before FIGHT_UNPLACED: hop to 821810.
            p.add(guards::FIGHT_PLACED_AT + guards::FIGHT_PLACED_BYTES.len()).copy_from_nonoverlapping([0xEBu8, 0x44].as_ptr(), 2);
            for there in [true, false] {
                f.add(0x3A0 / 8).write_volatile(if there { part.as_ptr() as usize } else { 0 });
                assert_eq!(run(&start, guards::FIGHT_AT, f as usize), if there { f as usize + 0x210 } else { 0 });
                for answer in [1usize, 0] {
                    f.write_volatile(answer);
                    let step = run(&update, guards::FIGHT_STEP_AT, f as usize);
                    if there { assert_eq!(step, 0x30); }
                    let placed = run(&update, guards::FIGHT_PLACED_AT, f as usize);
                    assert_eq!(placed, match (there, answer) { (true, 1) => 0x30, (true, _) => 2, (false, a) => a });
                }
            }
        }
    }
}
