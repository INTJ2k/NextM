//! Empty-world HUD visibility for the supported title.
//! The cash, bank, health, stamina and focus layouts follow neocromicon's
//! KeepMyHUD v1.0.1 (https://github.com/neocromicon/KeepMyHUD), MIT.
//! See KEEPMYHUD-LICENSE for its notice.
use crate::crashfix::previous_state;
use larp_mod_api::Mod;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

const DISPATCH: usize = 0x4dda160;
const ENTRY: [u8; 32] = [
    0x48, 0x8b, 0x01, 0x4c, 0x8d, 0x05, 0x36, 0, 0, 0, 0x48, 0x8b, 0x40, 0x38, 0x4c, 0x39, 0xc0,
    0x0f, 0x84, 0x29, 0, 0, 0, 0x4c, 0x8d, 0x05, 0x12, 1, 0, 0, 0x4c, 0x39,
];
const STOLEN: usize = 17;
const OR_VTABLE: usize = 0x61b0e60;
const HUD_MANAGER: usize = 0x78aeed0;

/// The rules the hook answers for, in pairs: their class, and the answer that
/// hides the part. Most parts have a rule that shows them (made false); the
/// weapon's has only one that hides it (made true). [`Rules`] is in this order.
const TABLES: [(usize, bool); 6] = [
    (OR_VTABLE, false),
    (MAP_VTABLE, false),
    (OR_VTABLE, false),
    (OR_VTABLE, false),
    (MAP_VTABLE, false),
    (OR_VTABLE, true),
];
/// The rules answered for now; 0 where there is none.
type Rules = [AtomicUsize; TABLES.len() * 2];

static HOOK: OnceLock<Option<(usize, &'static Rules)>> = OnceLock::new();

fn read<const N: usize>(at: usize) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    crate::pool::copy(at, &mut bytes).then_some(bytes)
}

fn ptr(at: usize) -> Option<usize> {
    let pointer = usize::from_le_bytes(read(at)?);
    (pointer > 0x10000).then_some(pointer)
}

/// The rule that shows a HUD component, by its place in the component's list.
fn show_rule(
    base: usize,
    manager: usize,
    slot: u32,
    count: u16,
    show: usize,
    vtable: usize,
) -> Option<usize> {
    let node = ptr(manager + 0x20 + slot as usize * 8)?;
    if u32::from_le_bytes(read(node + 8)?) != 8
        || u32::from_le_bytes(read(node + 0xc)?) != slot
        || u16::from_le_bytes(read(node + 0x18)?) != count
    {
        return None;
    }
    let rule = ptr(ptr(node + 0x10)? + show * 8)?;
    let predicate = ptr(rule + 8)?;
    (u32::from_le_bytes(read(rule)?) == 4 && ptr(predicate)? == base + vtable).then_some(predicate)
}

fn predicate(
    base: usize,
    manager: usize,
    slot: u32,
    count: u16,
    show: usize,
    children: u16,
) -> Option<usize> {
    let predicate = show_rule(base, manager, slot, count, show, OR_VTABLE)?;
    (u16::from_le_bytes(read(predicate + 0x10)?) == children).then_some(predicate)
}

/// The rule that hides a component the game otherwise shows (its only one).
fn hide_rule(base: usize, manager: usize, slot: u32, children: u16) -> Option<usize> {
    let node = ptr(manager + 0x20 + slot as usize * 8)?;
    if u32::from_le_bytes(read(node + 8)?) != 1
        || u32::from_le_bytes(read(node + 0xc)?) != slot
        || u16::from_le_bytes(read(node + 0x18)?) != 1
    {
        return None;
    }
    let rule = ptr(ptr(node + 0x10)?)?;
    let hide = ptr(rule + 8)?;
    (u32::from_le_bytes(read(rule)?) == 2
        && ptr(hide)? == base + OR_VTABLE
        && u16::from_le_bytes(read(hide + 0x10)?) == children)
        .then_some(hide)
}

const MAP_VTABLE: usize = 0x61a71e0;

fn map_show(base: usize, manager: usize, slot: u32, count: u16) -> Option<usize> {
    let node = ptr(manager + 0x20 + slot as usize * 8)?;
    if u32::from_le_bytes(read(node + 8)?) != 2
        || u32::from_le_bytes(read(node + 12)?) != slot
        || u16::from_le_bytes(read(node + 24)?) != count
    {
        return None;
    }
    let rules = ptr(node + 16)?;
    let rule = ptr(rules + (count as usize - 1) * 8)?;
    let show = ptr(rule + 8)?;
    (u32::from_le_bytes(read(rule)?) == 1 && ptr(show)? == base + MAP_VTABLE).then_some(show)
}

fn stub(base: usize, slots: usize) -> Vec<u8> {
    let mut code = vec![0x48, 0x8b, 0x01]; // mov rax, [rcx]
    for (index, (table, answer)) in TABLES.into_iter().enumerate() {
        code.extend([0x49, 0xb8]);
        code.extend((base + table).to_le_bytes());
        code.extend([0x4c, 0x39, 0xc0, 0x75, 26]); // skip this pair on vtable mismatch
        code.extend([0x49, 0xb8]);
        code.extend((slots + index * 16).to_le_bytes());
        code.extend([0x49, 0x3b, 0x08, 0x74, 6]); // first pointer matches
        code.extend([0x49, 0x3b, 0x48, 8, 0x75, 5]); // skip the answer on second mismatch
        code.extend([0x31, 0xc0, 0xb0, answer as u8, 0xc3]); // xor eax,eax; mov al,answer; ret
    }

    // Reproduce the stolen instructions, relocating the RIP-relative LEA.
    code.extend([0x49, 0xb8]); // original: mov r8, original LEA target
    code.extend((base + DISPATCH + 10 + 0x36).to_le_bytes());
    code.extend(&ENTRY[10..STOLEN]);
    code.extend(crate::crashfix::jump(base + DISPATCH + STOLEN));
    code
}

fn install(m: &Mod) -> Option<(usize, &'static Rules)> {
    let base = crate::pool::title()?;
    let at = base + DISPATCH;
    // First predicate pair begins with an immediate pointer to slots[0].
    if let Some(slots) = previous_state(at, 20, |slots| stub(base, slots)) {
        return Some((base, slots));
    }
    if read::<32>(at)? != ENTRY {
        m.log("empty world: money HUD dispatch does not match this title build");
        return None;
    }
    // Process-lifetime storage, like the title guard that reads it.
    let slots = Box::leak(Box::new([const { AtomicUsize::new(0) }; TABLES.len() * 2]));
    let code = stub(base, slots.as_ptr() as usize);
    let status = crate::crashfix::install("money HUD", at, &ENTRY[..STOLEN], STOLEN, &code);
    m.log(&format!("empty world: money HUD: {status}"));
    (status == "the guard is in").then_some((base, slots))
}

/// The parts of an empty world this HUD hides; all off outside one.
#[derive(Clone, Copy, Default)]
pub(crate) struct Parts {
    /// The game's cash and bank (BuckMe) on the HUD and the map.
    pub cash: bool,
    /// The map's story tabs.
    pub tabs: bool,
    /// Selected story notification feeds.
    pub feeds: bool,
    /// The focus bar, with focus off.
    pub focus: bool,
    /// The stamina bar: nothing drains stamina, or a resource hides it.
    pub unlimited: bool,
    /// The health bar, when a resource hides it (never by an empty world).
    pub health: bool,
    /// The wanted stars, when a resource hides them.
    pub wanted: bool,
    /// The outfit, face and weapon the police know, beside the stars.
    pub badges: bool,
    /// The weapon in the hand with its rounds, when a resource hides them.
    pub weapon: bool,
}

/// NextM: who keeps the game's stamina and focus bars and its money away
/// (`hud.hide_bars`): nothing but the picture changes, stamina still runs out.
static BARS: std::sync::Mutex<std::collections::BTreeSet<String>> = std::sync::Mutex::new(std::collections::BTreeSet::new());

pub(crate) fn hide_bars(owner: &str, on: bool) {
    let mut bars = BARS.lock().unwrap_or_else(|e| e.into_inner());
    if on { bars.insert(owner.into()); } else { bars.remove(owner); }
}

fn with_bars(mut parts: Parts) -> Parts {
    if !BARS.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
        parts.cash = true;
        parts.focus = true;
        parts.unlimited = true;
    }
    parts
}

/// Which of them were found in this title's HUD: cash, bank, stamina, focus.
pub(crate) fn bars_found() -> [bool; 4] {
    match HOOK.get() {
        Some(Some((_, s))) => [0, 1, 4, 5].map(|i: usize| s[i].load(Ordering::Acquire) != 0),
        _ => [false; 4],
    }
}

pub(crate) fn update(m: &Mod, parts: Parts) {
    let parts = with_bars(parts);
    // On every server: the hook that also sees the game's HUD come and go.
    story_widgets::watch(m);
    story_widgets::apply_names();
    let rules = parts.cash
        || parts.focus
        || parts.unlimited
        || parts.health
        || parts.wanted
        || parts.badges
        || parts.weapon;
    if !(rules || parts.tabs || parts.feeds) {
        clear();
        return;
    }
    story_widgets::update(m, parts.tabs, parts.feeds);
    if !rules {
        if let Some(Some((_, slots))) = HOOK.get() {
            slots
                .iter()
                .for_each(|slot| slot.store(0, Ordering::Release));
        }
        return;
    }
    let Some((base, slots)) = *HOOK.get_or_init(|| install(m)) else {
        return;
    };
    let manager = ptr(base + HUD_MANAGER);
    let cash_manager = manager.filter(|_| parts.cash);
    // KeepMyHUD v1.0.1's cash and bank node layouts on this title build.
    let cash = cash_manager.and_then(|manager| predicate(base, manager, 5, 1, 0, 14));
    let bank = cash_manager.and_then(|manager| predicate(base, manager, 7, 2, 1, 13));
    slots[0].store(cash.unwrap_or(0), Ordering::Release);
    slots[1].store(bank.unwrap_or(0), Ordering::Release);
    let map_cash = cash_manager.and_then(|manager| map_show(base, manager, 120, 1));
    let map_bank = cash_manager.and_then(|manager| map_show(base, manager, 121, 2));
    slots[2].store(map_cash.unwrap_or(0), Ordering::Release);
    slots[3].store(map_bank.unwrap_or(0), Ordering::Release);
    let stamina = manager
        .filter(|_| parts.unlimited)
        .and_then(|mgr| predicate(base, mgr, 63, 3, 2, 11));
    let focus = manager
        .filter(|_| parts.focus)
        .and_then(|mgr| predicate(base, mgr, 60, 3, 2, 9));
    slots[4].store(stamina.unwrap_or(0), Ordering::Release);
    slots[5].store(focus.unwrap_or(0), Ordering::Release);
    let health = manager
        .filter(|_| parts.health)
        .and_then(|mgr| predicate(base, mgr, 62, 2, 1, 10));
    slots[6].store(health.unwrap_or(0), Ordering::Release);
    let wanted = manager
        .filter(|_| parts.wanted)
        .and_then(|mgr| predicate(base, mgr, 37, 3, 2, 3));
    slots[7].store(wanted.unwrap_or(0), Ordering::Release);
    let badges = manager
        .filter(|_| parts.badges)
        .and_then(|mgr| show_rule(base, mgr, 96, 3, 2, MAP_VTABLE));
    slots[8].store(badges.unwrap_or(0), Ordering::Release);
    // Found on this title build by hiding one component at a time in the game: 37, 96 and 38.
    let weapon = manager
        .filter(|_| parts.weapon)
        .and_then(|mgr| hide_rule(base, mgr, 38, 30));
    slots[10].store(weapon.unwrap_or(0), Ordering::Release);
}

/// Whether the game's own HUD shows: the one its D-pad down (or the key a
/// keyboard runner sends as it) toggles, and that hides itself about 11 s
/// later. `None` where it can't be read: the hook is not in on this title
/// build, or the game has not made that HUD yet since FasterMP loaded.
pub(crate) fn hud_visible() -> Option<bool> {
    story_widgets::hud_visible()
}

/// NextM: `hud.hide`: the widgets of the game's HUD a resource keeps away, by
/// the hash of their names. Given back when it stops or fails to start.
pub(crate) fn hide(owner: &str, names: Vec<u32>) -> Result<(), String> {
    story_widgets::hide(owner, names)
}

pub(crate) fn release(owner: &str) {
    let _ = story_widgets::hide(owner, Vec::new());
    hide_bars(owner, false);
}

/// Whether widgets can be hidden: the hook is in on this title build.
pub(crate) fn can_hide() -> bool {
    story_widgets::hooked()
}

/// NextM: while on, the names of the widgets the game shows are kept for [`seen`].
pub(crate) fn scan(on: bool) {
    story_widgets::scan(on);
}

/// The names kept since the last call.
pub(crate) fn seen() -> Vec<u32> {
    story_widgets::seen()
}

pub(crate) fn clear() {
    story_widgets::clear();
    if let Some(Some((_, slots))) = HOOK.get() {
        for slot in *slots {
            slot.store(0, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_stay_away_while_any_resource_asks() {
        let off = |p: Parts| !(p.cash || p.focus || p.unlimited);
        assert!(off(with_bars(Parts::default())));
        hide_bars("a", true);
        hide_bars("b", true);
        hide_bars("a", false);
        let p = with_bars(Parts::default());
        assert!(p.cash && p.focus && p.unlimited && !p.tabs && !p.feeds);
        release("b");
        assert!(off(with_bars(Parts::default())));
    }

    #[test]
    fn stub_branches_to_hide_or_the_relocated_dispatch() {
        let base = 0x1234_0000;
        let code = stub(base, 0x4567_0000);
        let target = |at: usize| at + 2 + code[at + 1] as usize;
        const PAIR: usize = 41;
        for (pair, (_, answer)) in TABLES.into_iter().enumerate() {
            let offset = pair * PAIR;
            let hide = target(offset + 31);
            assert_eq!(
                &code[hide..hide + 5],
                &[0x31, 0xc0, 0xb0, answer as u8, 0xc3]
            );
            assert_eq!(target(offset + 16), hide + 5);
            assert_eq!(target(offset + 37), hide + 5);
        }
        let original = target((TABLES.len() - 1) * PAIR + 16);
        assert_eq!(
            &code[original + 2..original + 10],
            &(base + DISPATCH + 0x40).to_le_bytes()
        );
        assert_eq!(&code[original + 10..original + 17], &ENTRY[10..STOLEN]);
        assert_eq!(
            &code[original + 17..],
            &crate::crashfix::jump(base + DISPATCH + STOLEN)
        );
    }
}

#[test]
#[cfg(all(target_arch = "x86_64", windows))]
fn the_hook_answers_only_for_the_rules_it_holds() {
    use windows_sys::Win32::System::Memory::*;

    let rules: Rules = [const { AtomicUsize::new(0) }; TABLES.len() * 2];
    // SAFETY: the page holds the stub cut off before it goes to the title, and
    // the mock rules cover its one read (their class).
    unsafe {
        let page = VirtualAlloc(
            std::ptr::null(),
            4096,
            MEM_COMMIT | MEM_RESERVE,
            PAGE_EXECUTE_READWRITE,
        );
        assert!(!page.is_null());
        let mut code = stub(0, rules.as_ptr() as usize);
        code.truncate(3 + TABLES.len() * 41);
        code.extend([0xb8, 7, 0, 0, 0, 0xc3]); // the title's own answer
        std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast(), code.len());
        let run: extern "win64" fn(*const usize) -> u32 = std::mem::transmute(page);
        for (index, slot) in rules.iter().enumerate() {
            let (class, answer) = TABLES[index / 2];
            let (held, other) = ([class], [class]);
            assert_eq!(run(held.as_ptr()), 7, "no part hidden");
            slot.store(held.as_ptr() as usize, Ordering::Relaxed);
            assert_eq!(run(held.as_ptr()), answer as u32);
            assert_eq!(run(other.as_ptr()), 7, "another rule of the class");
            slot.store(0, Ordering::Relaxed);
        }
        assert_eq!(VirtualFree(page, 0, MEM_RELEASE), 1);
    }
}

// Filter the map's tab items as the UI propagates effective visibility.
// Never edit the tab list or change its indices (Map is index 1).
mod story_widgets {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Mutex;
    use std::sync::atomic::AtomicU32;

    const SHOW: usize = 0x66a2e0;
    const PROLOGUE: [u8; 14] = [
        0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0xba, 1, 0, 0, 0, 0x48, 0x89, 0xce,
    ];
    const TAB_VTABLE: usize = 0x6314590;
    const MAP: u32 = 0x8646b488;
    const MAP_TAB: u32 = 0xd156a1b4;
    const MAP_INDEX: u8 = 1;
    // PRE_Tab_Characters, PRE_Tab_Brief, PRE_Tab_Progress
    const STORY: [u32; 3] = [0xd2a7c3ca, 0xa31aca91, 0xe3d2ac98];
    // Case-sensitive widget names from the title's HUD layouts.
    const FEEDS: &[u32] = &[
        0xc600e536, // GRD_Notification_Feed_Simple
        0xe13eea0d, // PRE_NotificationBar
        0x8283fafc, // PAN_Notification_Bar
        0xb5bae680, // SP_Notification_Prompts
        0x09f2acea, // STACK_ToastFeed
        0xf16ea512, // PAN_HelpFeedChannel
        0x4131888e, // PAN_MissionNameFeed
        0x56e09b8f, // PAN_CentralFeedChannel
        0xca87a4ac, // PRE_CinematicTickerFeed
        0x32b03e86, // PRE_DefaultTickerFeed
        0x212bf62d, // SP_TickerFeedChannel
    ];
    // The widget the game's HUD toggle shows and hides: on while its byte at
    // 0x155 is 1, fading by its opacity at 0x157 (0 to 100). The byte goes to
    // 0 only once a fade out has ended; a fast second press can even fade it
    // out and in again with the byte left at 1. So it counts as going from
    // the moment its opacity falls, and as coming while it rises.
    const HUD: u32 = 0x0359e1e9;
    const HUD_ON: usize = 0x155;
    const OPACITY: usize = 0x157;
    const NAME: usize = 0x134;
    /// [filter: bit 0 the story tabs hidden, bit 5 ([`FEEDS_ON`]) the story
    /// feeds hidden, bits 1-4 what was suppressed; the last widget named
    /// `HUD` that the game showed].
    /// NextM adds [`NAMES`] names to hide (0: none) and the table of a scan (0: off).
    static STATE: OnceLock<Option<&'static [AtomicUsize; SLOTS]>> = OnceLock::new();
    const NAMES: usize = 14;
    const SCAN: usize = 2 + NAMES;
    const SLOTS: usize = SCAN + 1;
    const SEEN: usize = 1024;
    static TABLE: [AtomicU32; SEEN] = [const { AtomicU32::new(0) }; SEEN];
    static HIDDEN: Mutex<BTreeMap<String, Vec<u32>>> = Mutex::new(BTreeMap::new());

    fn hidden() -> std::sync::MutexGuard<'static, BTreeMap<String, Vec<u32>>> {
        HIDDEN.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn all(claims: &BTreeMap<String, Vec<u32>>) -> BTreeSet<u32> {
        claims.values().flatten().copied().filter(|n| *n != 0).collect()
    }

    pub(super) fn hide(owner: &str, names: Vec<u32>) -> Result<(), String> {
        {
            let mut claims = hidden();
            let mut next = claims.clone();
            if names.is_empty() { next.remove(owner); } else { next.insert(owner.into(), names); }
            if all(&next).len() > NAMES {
                return Err(format!("at most {NAMES} widgets can be hidden"));
            }
            *claims = next;
        }
        apply_names();
        Ok(())
    }

    /// What is to be hidden now, for the hook to read.
    pub(super) fn apply_names() {
        let Some(Some(state)) = STATE.get() else { return };
        let names = all(&hidden());
        let mut names = names.into_iter();
        for slot in &state[2..2 + NAMES] {
            slot.store(names.next().unwrap_or(0) as usize, Ordering::Release);
        }
    }

    pub(super) fn hooked() -> bool {
        matches!(STATE.get(), Some(Some(_)))
    }

    pub(super) fn scan(on: bool) {
        let Some(Some(state)) = STATE.get() else { return };
        state[SCAN].store(if on { TABLE.as_ptr() as usize } else { 0 }, Ordering::Release);
    }

    pub(super) fn seen() -> Vec<u32> {
        let mut list: Vec<u32> = TABLE.iter().map(|n| n.swap(0, Ordering::AcqRel)).filter(|n| *n != 0).collect();
        list.sort_unstable();
        list
    }
    static SELECTION: OnceLock<bool> = OnceLock::new();
    const TABS_ON: usize = 1;
    const FEEDS_ON: usize = 32;

    // Tab registration can select the layout's default even when it is hidden.
    // The shoulder buttons instead look for an enabled, visible tab.
    const REGISTER: usize = 0x2a2f968;
    const REGISTER_HEAD: [u8; 17] = [
        0x8b, 0x96, 0x3c, 3, 0, 0, // mov edx,[rsi+33Ch] (selected index)
        0x83, 0xfa, 0xff, 0x74, 0x24, // cmp edx,-1; je first
        0x8b, 0x8e, 0x38, 3, 0, 0, // mov ecx,[rsi+338h] (default index)
    ];
    const FIRST: usize = 0x2a2f997;
    const SELECT: usize = 0x2a2f9c1;
    const INACTIVE: usize = 0x2a2f9f9;

    struct Registration {
        first: usize,
        next: usize,
        select: usize,
        inactive: usize,
    }

    impl Registration {
        fn at(base: usize) -> Self {
            Self {
                first: base + FIRST,
                next: base + REGISTER + REGISTER_HEAD.len(),
                select: base + SELECT,
                inactive: base + INACTIVE,
            }
        }

        fn stub(&self, state: usize, vtable: usize) -> Vec<u8> {
            fn branch(code: &mut Vec<u8>, op: u8) -> usize {
                code.extend([0x0f, op, 0, 0, 0, 0]);
                code.len() - 4
            }
            fn land(code: &mut [u8], branch: usize, target: usize) {
                code[branch..branch + 4]
                    .copy_from_slice(&i32::try_from(target - branch - 4).unwrap().to_le_bytes());
            }

            // RSI is the tab bar, RDI the registering item, and EAX its index.
            // The preceding registration call clobbers R10/R11. None of the
            // original continuations reads either before the next call or return.
            let mut code = vec![0x49, 0xba]; // mov r10, state
            code.extend(state.to_le_bytes());
            code.extend(&REGISTER_HEAD[..6]);
            code.extend([0x41, 0xf6, 0x02, TABS_ON as u8]); // test byte [r10], TABS_ON
            let disabled = branch(&mut code, 0x84);
            code.extend([0x49, 0xba]); // mov r10, vtable
            code.extend(vtable.to_le_bytes());
            code.extend([0x4c, 0x39, 0x17]); // cmp [rdi],r10
            let other_class = branch(&mut code, 0x85);
            code.extend([0x81, 0xbf, 0x80, 0, 0, 0]); // cmp dword [rdi+80h], map app
            code.extend(MAP.to_le_bytes());
            let other_app = branch(&mut code, 0x85);
            code.extend([0x44, 0x8b, 0x97, 0x34, 1, 0, 0]); // mov r10d,[rdi+134h]
            code.extend([0x41, 0x81, 0xfa]); // cmp r10d, Map widget name
            code.extend(MAP_TAB.to_le_bytes());
            let other_tab = branch(&mut code, 0x85);
            code.extend([0x83, 0xf8, MAP_INDEX]); // cmp eax,1
            let other_index = branch(&mut code, 0x85);
            code.extend([0x39, 0xc2]); // cmp edx,eax
            let already_selected = branch(&mut code, 0x84);
            code.extend(crate::crashfix::jump(self.select));

            let check_story = code.len();
            land(&mut code, other_tab, check_story);
            for name in STORY {
                code.extend([0x41, 0x81, 0xfa]); // cmp r10d, story widget name
                code.extend(name.to_le_bytes());
                code.extend([0x75, 14]); // continue on mismatch
                code.extend(crate::crashfix::jump(self.inactive));
            }

            let original = code.len();
            for entry in [
                disabled,
                other_class,
                other_app,
                other_index,
                already_selected,
            ] {
                land(&mut code, entry, original);
            }
            code.extend(&REGISTER_HEAD[6..9]); // cmp edx,-1
            code.extend([0x75, 14]);
            code.extend(crate::crashfix::jump(self.first));
            code.extend(&REGISTER_HEAD[11..]); // load the configured default
            code.extend(crate::crashfix::jump(self.next));
            code
        }
    }

    fn stub(base: usize, state: usize) -> Vec<u8> {
        // RAX and RDX are overwritten by the original function.
        let mut code = vec![0x48, 0xba]; // mov rdx, state
        code.extend(state.to_le_bytes());
        // On every server: the HUD widget is remembered where the game shows it.
        code.extend([0x81, 0xb9, 0x34, 1, 0, 0]); // cmp dword [rcx+0x134], HUD
        code.extend(HUD.to_le_bytes());
        code.extend([0x75, 4]); // jne past the store
        code.extend([0x48, 0x89, 0x4a, 8]); // mov [rdx+8], rcx
        // NextM: names kept for a scan, then those a resource hides.
        code.extend([0x8b, 0x81, 0x34, 1, 0, 0]); // mov eax, [rcx+0x134]
        code.extend([0x85, 0xc0, 0x0f, 0x84]); // test eax, eax; jz past all this
        let nameless = code.len();
        code.extend([0; 4]);
        code.extend([0x41, 0x50, 0x41, 0x51]); // push r8; push r9
        code.extend([0x4c, 0x8b, 0x82]); // mov r8, [rdx+SCAN*8]
        code.extend((SCAN as u32 * 8).to_le_bytes());
        code.extend([0x4d, 0x85, 0xc0, 0x74, 14]); // test r8, r8; jz past the store
        code.extend([0x41, 0x89, 0xc1, 0x41, 0x81, 0xe1]); // mov r9d, eax; and r9d, SEEN-1
        code.extend((SEEN as u32 - 1).to_le_bytes());
        code.extend([0x43, 0x89, 0x04, 0x88]); // mov [r8+r9*4], eax
        code.extend([0x41, 0x59, 0x41, 0x58]); // pop r9; pop r8
        let first = code.len();
        let hide = first + NAMES * 8 + 2;
        for i in 0..NAMES {
            code.extend([0x3b, 0x82]); // cmp eax, [rdx+(2+i)*8]
            code.extend(((2 + i as u32) * 8).to_le_bytes());
            let after = code.len() + 2;
            code.extend([0x74, i8::try_from(hide - after).unwrap() as u8]);
        }
        code.extend([0xeb, 3, 0x31, 0xc0, 0xc3]); // jmp on; hide: return false
        let on = code.len();
        code[nameless..nameless + 4].copy_from_slice(&((on - nameless - 4) as i32).to_le_bytes());
        // The feeds only while an empty world hides them.
        code.extend([0x48, 0xf7, 0x02, FEEDS_ON as u8, 0, 0, 0, 0x0f, 0x84]); // test [rdx]; jz tabs
        let no_feeds = code.len();
        code.extend([0; 4]);
        // Compare only the native widget name. FasterMP NUI has a separate renderer.
        code.extend([0x8b, 0x81, 0x34, 1, 0, 0]);
        for name in FEEDS {
            code.push(0x3d);
            code.extend(name.to_le_bytes());
            code.extend([0x75, 8, 0xf0, 0x48, 0x83, 0x0a, 16, 0x31, 0xc0, 0xc3]);
        }
        let tabs = code.len();
        code[no_feeds..no_feeds + 4].copy_from_slice(&((tabs - no_feeds - 4) as i32).to_le_bytes());
        // The story tabs only while an empty world hides them.
        code.extend([0x48, 0xf7, 0x02, TABS_ON as u8, 0, 0, 0, 0x0f, 0x84]); // test [rdx]; jz original
        let inactive = code.len();
        code.extend([0; 4]);
        code.extend([0x48, 0xb8]);
        code.extend((base + TAB_VTABLE).to_le_bytes());
        code.extend([0x48, 0x39, 0x01, 0x75, 0]);
        let other_class = code.len() - 1;
        code.extend([0x81, 0xb9, 0x80, 0, 0, 0]);
        code.extend(MAP.to_le_bytes());
        code.extend([0x75, 0]);
        let other_app = code.len() - 1;
        code.extend([0x8b, 0x81, 0x34, 1, 0, 0]); // widget name
        for (index, name) in STORY.into_iter().enumerate() {
            code.push(0x3d);
            code.extend(name.to_le_bytes());
            code.extend([0x75, 8]); // skip this item's bit and return
            code.extend([0xf0, 0x48, 0x83, 0x0a, 2 << index]); // lock or [rdx], bit
            code.extend([0x31, 0xc0, 0xc3]);
        }
        let original = code.len();
        code[inactive..inactive + 4]
            .copy_from_slice(&((original - inactive - 4) as i32).to_le_bytes());
        for branch in [other_class, other_app] {
            code[branch] = i8::try_from(original - branch - 1).unwrap() as u8;
        }
        code.extend(PROLOGUE);
        code.extend(crate::crashfix::jump(base + SHOW + PROLOGUE.len()));
        code
    }

    fn install(m: &Mod) -> Option<&'static [AtomicUsize; SLOTS]> {
        let base = crate::pool::title()?;
        if let Some(state) = previous_state(base + SHOW, 2, |state| stub(base, state)) {
            return Some(state);
        }
        if !crate::pool::matches_code(SHOW + PROLOGUE.len(), &[0xc6, 0x81, 0x55, 1, 0, 0, 1]) {
            m.log("empty world: map tab visibility layout mismatch");
            return None;
        }
        let state = Box::leak(Box::new([const { AtomicUsize::new(0) }; SLOTS]));
        let code = stub(base, state.as_ptr() as usize);
        let status =
            crate::crashfix::install("map tabs", base + SHOW, &PROLOGUE, PROLOGUE.len(), &code);
        m.log(&format!("empty world: map tabs: {status}"));
        (status == "the guard is in").then_some(state)
    }

    fn install_selection(m: &Mod, state: &AtomicUsize) -> bool {
        let Some(base) = crate::pool::title() else {
            return false;
        };
        let registration = Registration::at(base);
        let focus_stub = |state| registration.stub(state, base + TAB_VTABLE);
        // Selection and visibility both read the same TABS_ON bit.
        if let Some(previous) = previous_state(base + REGISTER, 2, focus_stub) {
            return std::ptr::eq(state, previous);
        }
        if ![
            (REGISTER, REGISTER_HEAD.as_slice()),
            (
                REGISTER + REGISTER_HEAD.len(),
                &[0x85, 0xd2, 0x41, 0x0f, 0x9f, 0xc0],
            ),
            (FIRST, &[0x80, 0xbf, 0x53, 1, 0, 0, 1]),
            (
                SELECT,
                &[
                    0x48, 0x89, 0xf1, 0x89, 0xc2, 0x89, 0xc5, 0xe8, 0x73, 0xf6, 0xff, 0xff,
                ],
            ),
            (
                INACTIVE,
                &[
                    0x48, 0x8d, 0x54, 0x24, 0x28, 0x48, 0x8d, 0x0d, 0x6b, 0x7e, 0x8e, 3,
                ],
            ),
        ]
        .iter()
        .all(|&(at, code)| crate::pool::matches_code(at, code))
        {
            m.log("empty world: map tab selection layout mismatch");
            return false;
        }
        let status = crate::crashfix::install(
            "map tab selection",
            base + REGISTER,
            &REGISTER_HEAD,
            REGISTER_HEAD.len(),
            &focus_stub(std::ptr::from_ref(state) as usize),
        );
        m.log(&format!("empty world: map tab selection: {status}"));
        status == "the guard is in"
    }

    /// The hook in, on every server, as soon as the title is there.
    pub(super) fn watch(m: &Mod) {
        STATE.get_or_init(|| install(m));
    }

    pub(super) fn hud_visible() -> Option<bool> {
        let state = (*STATE.get()?)?;
        let widget = state[1].load(Ordering::Acquire);
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let (on, opacity) = read_widget(widget)?;
        let before = last.filter(|l| l.0 == widget).map(|l| (l.1, l.2));
        let visible = follow(before, on, opacity);
        *last = Some((widget, opacity, visible));
        Some(visible)
    }

    /// The widget, its opacity and what was said of it at the last read.
    static LAST: std::sync::Mutex<Option<(usize, u8, bool)>> = std::sync::Mutex::new(None);

    /// The HUD widget's on byte and opacity, when `widget` is still the one
    /// named `HUD` (the game may have made it again elsewhere since).
    pub(super) fn read_widget(widget: usize) -> Option<(bool, u8)> {
        if widget == 0 || u32::from_le_bytes(read(widget + NAME)?) != HUD {
            return None;
        }
        let b = read::<3>(widget + HUD_ON)?;
        Some((b[0] != 0, b[OPACITY - HUD_ON]))
    }

    /// Whether the HUD shows, from its on byte and opacity and the last read
    /// of the same widget (`(opacity, said)`): off, or fading out, is hidden;
    /// fading in is shown; a steady opacity keeps what was said.
    pub(super) fn follow(before: Option<(u8, bool)>, on: bool, opacity: u8) -> bool {
        match before {
            _ if !on => false,
            None => true,
            Some((was, _)) if opacity > was => true,
            Some((was, _)) if opacity < was => false,
            Some((_, said)) => said,
        }
    }

    pub(super) fn update(m: &Mod, tabs: bool, feeds: bool) {
        if !(tabs || feeds) {
            clear();
            return;
        }
        if let Some(state) = STATE.get_or_init(|| install(m)) {
            let state = &state[0];
            // Leave the stock tabs usable if registration cannot be corrected.
            let hide_tabs = tabs && *SELECTION.get_or_init(|| install_selection(m, state));
            let on = if hide_tabs { TABS_ON } else { 0 } | if feeds { FEEDS_ON } else { 0 };
            let previous = state
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |v| {
                    Some(v & !(TABS_ON | FEEDS_ON) | on)
                })
                .unwrap_or_default();
            static REPORTED: AtomicUsize = AtomicUsize::new(0);
            if previous == 0 {
                REPORTED.store(0, Ordering::Relaxed);
            } else if previous != REPORTED.swap(previous, Ordering::Relaxed) && previous & 30 != 0 {
                m.log(&format!(
                    "empty world: map tabs suppressed mask={:03b}, notification feed suppressed={}",
                    (previous >> 1) & 7,
                    previous & 16 != 0
                ));
            }
        }
    }

    /// The filter off; the HUD widget stays known.
    pub(super) fn clear() {
        if let Some(Some(state)) = STATE.get() {
            state[0].store(0, Ordering::Release);
        }
    }

    #[cfg(windows)]
    #[test]
    #[cfg(windows)]
    fn map_registration_skips_the_hidden_default_and_selects_map() {
        use windows_sys::Win32::System::Memory::*;

        let state = AtomicUsize::new(0);
        let mut bar = [0u8; 0x340];
        let mut widget = [0u8; 0x140];
        widget[..8].copy_from_slice(&TAB_VTABLE.to_le_bytes());
        widget[0x80..0x84].copy_from_slice(&MAP.to_le_bytes());
        bar[0x33c..0x340].copy_from_slice(&(-1i32).to_le_bytes());

        // SAFETY: the wrapper provides the original registers. All jump targets
        // are in this allocation and the mock objects cover the reads.
        unsafe {
            let page = VirtualAlloc(
                std::ptr::null(),
                4096,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            );
            assert!(!page.is_null());
            let base = page as usize;
            let paths = Registration {
                first: base + 0x300,
                next: base + 0x310,
                select: base + 0x320,
                inactive: base + 0x330,
            };
            // Save RSI/RDI, then copy arguments into the title's live registers.
            let mut code = vec![
                0x56, 0x57, 0x48, 0x89, 0xce, 0x48, 0x89, 0xd7, 0x44, 0x89, 0xc0,
            ];
            code.extend(paths.stub(std::ptr::from_ref(&state) as usize, TAB_VTABLE));
            assert!(code.len() < 0x300);
            std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast(), code.len());
            let returns: &[(usize, &[u8])] = &[
                (0x300, &[0xb8, 10, 0, 0, 0]), // first registration
                (0x310, &[0x89, 0xc8]),        // original active path returns default index
                (0x320, &[0x8d, 0x40, 20]),    // select the registered index
                (0x330, &[0x8d, 0x40, 30]),    // keep the registered index inactive
            ];
            for &(offset, result) in returns {
                let mut tail = result.to_vec();
                tail.extend([0x5f, 0x5e, 0xc3]);
                std::ptr::copy_nonoverlapping(
                    tail.as_ptr(),
                    (base + offset) as *mut u8,
                    tail.len(),
                );
            }
            let run: extern "system" fn(*const u8, *const u8, u32) -> u32 =
                std::mem::transmute(page);
            widget[0x134..0x138].copy_from_slice(&STORY[0].to_le_bytes());
            assert_eq!(run(bar.as_ptr(), widget.as_ptr(), 0), 10);

            state.store(1, Ordering::Relaxed);
            for (name, index) in STORY.into_iter().zip([0, 2, 3]) {
                widget[0x134..0x138].copy_from_slice(&name.to_le_bytes());
                assert_eq!(run(bar.as_ptr(), widget.as_ptr(), index), 30 + index);
            }
            widget[0x134..0x138].copy_from_slice(&MAP_TAB.to_le_bytes());
            assert_eq!(run(bar.as_ptr(), widget.as_ptr(), 1), 21);
            assert_eq!(run(bar.as_ptr(), widget.as_ptr(), 0), 10);
            widget[0x80] ^= 1;
            assert_eq!(run(bar.as_ptr(), widget.as_ptr(), 1), 10);
            widget[0x80] ^= 1;
            widget[0] ^= 1;
            assert_eq!(run(bar.as_ptr(), widget.as_ptr(), 1), 10);
            widget[0] ^= 1;
            bar[0x33c..0x340].copy_from_slice(&0i32.to_le_bytes());
            assert_eq!(run(bar.as_ptr(), widget.as_ptr(), 1), 21);
            bar[0x33c..0x340].copy_from_slice(&1i32.to_le_bytes());
            assert_eq!(run(bar.as_ptr(), widget.as_ptr(), 1), 0);
            state.store(0, Ordering::Relaxed);
            assert_eq!(run(bar.as_ptr(), widget.as_ptr(), 1), 0);
            assert_eq!(VirtualFree(page, 0, MEM_RELEASE), 1);
        }
    }

    #[test]
    #[cfg(windows)]
    fn only_story_items_in_the_active_map_are_filtered() {
        use windows_sys::Win32::System::Memory::*;
        let state = [const { AtomicUsize::new(0) }; SLOTS];
        let mut code = stub(0, state.as_ptr() as usize);
        let original = code
            .windows(PROLOGUE.len())
            .position(|w| w == PROLOGUE)
            .unwrap();
        code.truncate(original);
        code.extend([0xb8, 1, 0, 0, 0, 0xc3]); // return true on normal dispatch
        let mut widget = [0u8; 0x140];
        widget[..8].copy_from_slice(&TAB_VTABLE.to_le_bytes());
        widget[0x80..0x84].copy_from_slice(&MAP.to_le_bytes());
        // SAFETY: the synthetic widget covers every read and the private
        // test page returns before executing any title code.
        unsafe {
            let page = VirtualAlloc(
                std::ptr::null(),
                4096,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            );
            assert!(!page.is_null());
            std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast(), code.len());
            let run: extern "win64" fn(*const u8) -> u32 = std::mem::transmute(page);
            for name in STORY {
                widget[0x134..0x138].copy_from_slice(&name.to_le_bytes());
                state[0].store(0, Ordering::Relaxed);
                assert_eq!(run(widget.as_ptr()), 1);
                state[0].store(1, Ordering::Relaxed);
                assert_eq!(run(widget.as_ptr()), 0);
                widget[0x80] ^= 1;
                assert_eq!(run(widget.as_ptr()), 1);
                widget[0x80] ^= 1;
                widget[0] ^= 1;
                assert_eq!(run(widget.as_ptr()), 1);
                widget[0] ^= 1;
            }
            widget[0x134..0x138].copy_from_slice(&MAP_TAB.to_le_bytes());
            assert_eq!(run(widget.as_ptr()), 1);
            widget[0] ^= 1;
            for name in FEEDS {
                widget[0x134..0x138].copy_from_slice(&name.to_le_bytes());
                state[0].store(0, Ordering::Relaxed);
                assert_eq!(run(widget.as_ptr()), 1);
                // Only the tabs hidden: the feeds show.
                state[0].store(TABS_ON, Ordering::Relaxed);
                assert_eq!(run(widget.as_ptr()), 1);
                state[0].store(FEEDS_ON, Ordering::Relaxed);
                assert_eq!(run(widget.as_ptr()), 0);
                assert_eq!(state[0].load(Ordering::Relaxed), FEEDS_ON | 16);
            }
            // Only the feeds hidden: the story tabs show.
            widget[0] ^= 1;
            for name in STORY {
                widget[0x134..0x138].copy_from_slice(&name.to_le_bytes());
                state[0].store(FEEDS_ON, Ordering::Relaxed);
                assert_eq!(run(widget.as_ptr()), 1);
                state[0].store(FEEDS_ON | TABS_ON, Ordering::Relaxed);
                assert_eq!(run(widget.as_ptr()), 0);
            }
            assert_eq!(VirtualFree(page, 0, MEM_RELEASE), 1);
        }
    }

    #[cfg(windows)]
    #[test]
    #[cfg(windows)]
    fn the_huds_widget_is_remembered_on_every_server_and_read_by_its_name() {
        use windows_sys::Win32::System::Memory::*;
        let state = [const { AtomicUsize::new(0) }; SLOTS];
        let mut code = stub(0, state.as_ptr() as usize);
        let original = code
            .windows(PROLOGUE.len())
            .position(|w| w == PROLOGUE)
            .unwrap();
        code.truncate(original);
        code.extend([0xb8, 1, 0, 0, 0, 0xc3]); // return true on normal dispatch
        let mut hud = [0u8; 0x160];
        hud[NAME..NAME + 4].copy_from_slice(&HUD.to_le_bytes());
        let mut other = [0u8; 0x160];
        other[NAME..NAME + 4].copy_from_slice(&0xd156a1b4u32.to_le_bytes());
        // SAFETY: the synthetic widgets cover every read and the private
        // test page returns before executing any title code.
        unsafe {
            let page = VirtualAlloc(
                std::ptr::null(),
                4096,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            );
            assert!(!page.is_null());
            std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast(), code.len());
            let run: extern "win64" fn(*const u8) -> u32 = std::mem::transmute(page);
            // Not an empty world (filter off): another widget is shown and not kept.
            assert_eq!(run(other.as_ptr()), 1);
            assert_eq!(state[1].load(Ordering::Relaxed), 0);
            // The HUD is shown, and kept, and nothing about it is filtered.
            assert_eq!(run(hud.as_ptr()), 1);
            assert_eq!(state[1].load(Ordering::Relaxed), hud.as_ptr() as usize);
            assert_eq!(state[0].load(Ordering::Relaxed), 0);
            // The same in an empty world.
            state[1].store(0, Ordering::Relaxed);
            state[0].store(1, Ordering::Relaxed);
            assert_eq!(run(hud.as_ptr()), 1);
            assert_eq!(state[1].load(Ordering::Relaxed), hud.as_ptr() as usize);
            assert_eq!(VirtualFree(page, 0, MEM_RELEASE), 1);
        }
        // Read by its bytes, only while it still has the HUD's name.
        let at = hud.as_ptr() as usize;
        assert_eq!(read_widget(at), Some((false, 0)));
        hud[HUD_ON] = 1;
        hud[OPACITY] = 40;
        std::hint::black_box(&hud); // read through `at`, which the compiler can't see
        assert_eq!(read_widget(at), Some((true, 40)));
        hud[NAME] ^= 1;
        std::hint::black_box(&hud);
        assert_eq!(
            read_widget(at),
            None,
            "made again elsewhere: not this one any more"
        );
        assert_eq!(read_widget(0), None);
    }

    #[test]
    fn a_resource_hides_widgets_by_name_and_a_scan_keeps_what_was_shown() {
        use windows_sys::Win32::System::Memory::*;
        let state = [const { AtomicUsize::new(0) }; SLOTS];
        let table = [const { AtomicU32::new(0) }; SEEN];
        let mut code = stub(0, state.as_ptr() as usize);
        let original = code.windows(PROLOGUE.len()).position(|w| w == PROLOGUE).unwrap();
        code.truncate(original);
        code.extend([0xb8, 1, 0, 0, 0, 0xc3]);
        let mut widget = [0u8; 0x160];
        let name = |w: &mut [u8; 0x160], n: u32| w[NAME..NAME + 4].copy_from_slice(&n.to_le_bytes());
        // SAFETY: the synthetic widget covers every read and the private
        // test page returns before executing any title code.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
            assert!(!page.is_null());
            std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast(), code.len());
            let run: extern "system" fn(*const u8) -> u32 = std::mem::transmute(page);
            // A widget without a name is never taken for an empty slot.
            assert_eq!(run(widget.as_ptr()), 1);
            for slot in 0..NAMES {
                let n = 0x9000_0001 + slot as u32;
                name(&mut widget, n);
                assert_eq!(run(widget.as_ptr()), 1, "slot {slot}");
                state[2 + slot].store(n as usize, Ordering::Relaxed);
                assert_eq!(run(widget.as_ptr()), 0, "slot {slot}");
                name(&mut widget, n + 100);
                assert_eq!(run(widget.as_ptr()), 1, "another name");
            }
            assert!(table.iter().all(|n| n.load(Ordering::Relaxed) == 0), "no scan");
            state[SCAN].store(table.as_ptr() as usize, Ordering::Relaxed);
            name(&mut widget, HUD);
            assert_eq!(run(widget.as_ptr()), 1);
            assert_eq!(table[HUD as usize & (SEEN - 1)].load(Ordering::Relaxed), HUD);
            state[2].store(HUD as usize, Ordering::Relaxed);
            assert_eq!(run(widget.as_ptr()), 0, "the whole HUD hidden");
            assert_eq!(state[0].load(Ordering::Relaxed), 0);
            assert_eq!(VirtualFree(page, 0, MEM_RELEASE), 1);
        }
    }

    #[test]
    fn what_resources_hide_is_kept_apart_and_given_back() {
        hide("hud test a", vec![5, 6]).unwrap();
        hide("hud test b", vec![6, 7]).unwrap();
        assert_eq!(all(&hidden()).into_iter().collect::<Vec<_>>(), [5, 6, 7]);
        assert!(hide("hud test c", (100..100 + NAMES as u32).collect()).is_err());
        assert_eq!(all(&hidden()).len(), 3, "refused whole");
        hide("hud test a", Vec::new()).unwrap();
        hide("hud test b", Vec::new()).unwrap();
        assert!(hidden().is_empty());
    }

    #[test]
    fn the_hud_goes_as_its_fade_out_starts_and_comes_as_it_fades_in() {
        // Frame by frame, as the game did it: (on byte, opacity) -> shown.
        let frames = [
            ((false, 0), false),
            ((true, 3), true), // a press: fading in
            ((true, 60), true),
            ((true, 100), true),
            ((true, 100), true), // steady
            ((true, 96), false), // the fade out starts: gone already
            ((true, 40), false),
            ((true, 0), false), // faded, the byte not yet 0
            ((true, 0), false),
            ((false, 0), false),
            ((true, 5), true), // pressed again
            ((true, 100), true),
            ((true, 94), false), // a fast second press: out...
            ((true, 0), false),
            ((true, 5), true), // ...and in again, the byte left at 1
        ];
        let mut before = None;
        for (i, ((on, opacity), shown)) in frames.into_iter().enumerate() {
            let said = follow(before, on, opacity);
            assert_eq!(said, shown, "frame {i}");
            before = Some((opacity, said));
        }
        // First seen already on (the game showed it before this was read).
        assert!(follow(None, true, 100));
        assert!(!follow(None, false, 100));
    }
}
