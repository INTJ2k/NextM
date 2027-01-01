use super::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const NECK: u32 = 0x3346_33C1;
const THIN_NECK: u32 = 0xEFC4_DBFF;
const BELLY: u32 = 0xEFC8_58C0;
const HEAD: u32 = 0x0B84_84E2;
const ME: Guid = Guid { low: 1, high: 9 };
const OTHER: Guid = Guid { low: 2, high: 9 };
const MS: fn(u64) -> Duration = Duration::from_millis;

#[derive(Default)]
struct Ped {
    controls: BTreeMap<u32, f32>,
    size: Option<f32>,
    store: Option<usize>,
    gone: bool,
    writes: usize,
}

#[derive(Clone)]
struct Fake(Rc<RefCell<Ped>>);

impl Body for Fake {
    fn alive(&mut self) -> bool {
        !self.0.borrow().gone
    }
    fn store(&mut self) -> Option<usize> {
        self.0.borrow().store
    }
    fn read(&mut self, id: u32) -> Option<f32> {
        self.0.borrow().controls.get(&id).copied()
    }
    fn write(&mut self, id: u32, value: f32) -> bool {
        let mut p = self.0.borrow_mut();
        p.writes += 1;
        p.controls.insert(id, value).is_some()
    }
    fn list(&mut self) -> Vec<(u32, f32)> {
        let p = self.0.borrow();
        p.controls.iter().map(|(k, v)| (*k, *v)).collect()
    }
    fn size(&mut self) -> Option<f32> {
        self.0.borrow().size
    }
    fn set_size(&mut self, size: f32) -> bool {
        let mut p = self.0.borrow_mut();
        let there = p.size.is_some();
        p.size = p.size.map(|_| size);
        there
    }
}

struct World {
    peds: Peds<Fake>,
    all: Vec<(Guid, Fake)>,
    here: BTreeMap<Who, Guid>,
    now: Cell<Instant>,
}

impl World {
    fn new() -> World {
        let ped = |neck, size| {
            Fake(Rc::new(RefCell::new(Ped {
                controls: [(NECK, neck), (THIN_NECK, 0.0), (BELLY, 0.0), (HEAD, 0.0)].into(),
                size: Some(size),
                store: Some(0x900),
                ..Ped::default()
            })))
        };
        World {
            peds: Peds::new(),
            all: vec![(ME, ped(0.2, 0.942)), (OTHER, ped(0.0, 1.0))],
            here: [(Who::Me, ME), (Who::Player(7), OTHER)].into(),
            now: Cell::new(Instant::now()),
        }
    }
    fn ped(&self, ped: Guid) -> std::cell::RefMut<'_, Ped> {
        let (_, f) = self.all.iter().find(|(g, _)| *g == ped).unwrap();
        f.0.borrow_mut()
    }
    fn at(&self, ped: Guid, id: u32) -> f32 {
        self.ped(ped).controls[&id]
    }
    fn size(&self, ped: Guid) -> f32 {
        self.ped(ped).size.unwrap()
    }
    fn ask(&mut self, who: Who, owner: &str, look: &[(&str, f32)], size: Option<f32>) {
        let want = want(owner, look, size);
        self.peds.ask(who, want).unwrap();
        self.frame();
    }
    /// A frame, late enough for the controls to be looked at again.
    fn frame(&mut self) {
        self.now.set(self.now.get() + CHECK);
        let all = &self.all;
        let open = |g| Some(all.iter().find(|(a, _)| *a == g)?.1.clone());
        self.peds.step(&self.here, self.now.get(), open);
    }
    fn read(&self, ped: Guid) -> Option<Reading> {
        let open = |g| Some(self.all.iter().find(|(a, _)| *a == g)?.1.clone());
        self.peds.read(ped, open)
    }
}

fn want(owner: &str, look: &[(&str, f32)], size: Option<f32>) -> Want {
    let mut controls = BTreeMap::new();
    for (key, value) in look {
        add(&mut controls, key, *value).unwrap();
    }
    Want {
        owner: owner.to_owned(),
        controls,
        size,
    }
}

#[track_caller]
fn near(a: f32, b: f32) {
    assert!(same(a, b, 1e-4), "{a} is not {b}");
}

#[test]
fn names_and_ids_become_controls() {
    let mut c = BTreeMap::new();
    add(&mut c, "neck_fat", 0.4).unwrap();
    assert_eq!(c, [(NECK, 0.4), (THIN_NECK, 0.0)].into());
    add(&mut c, "neck_fat", -0.4).unwrap();
    assert_eq!(c, [(NECK, 0.0), (THIN_NECK, 0.4)].into());
    let mut c = BTreeMap::new();
    add(&mut c, "neck_muscle", -0.4).unwrap();
    add(&mut c, "0xEFC858C0", 9.0).unwrap();
    add(&mut c, "12ab", -9.0).unwrap();
    assert_eq!(
        c,
        [(0x97D1_11CF, -0.4), (BELLY, 2.0), (0x12AB, -2.0)].into()
    );

    for bad in [
        "",
        "0x",
        "nose",
        "0",
        "123456789",
        "+12",
        "0b8484e2",
        "0x9C978205",
    ] {
        assert!(add(&mut c, bad, 0.1).is_err(), "{bad}");
    }
    assert!(add(&mut c, "neck_fat", f32::NAN).is_err());
    assert!(add(&mut c, "neck_fat", f32::INFINITY).is_err());
    assert_eq!(c.len(), 3);
    let all = (1..=MAX_CONTROLS as u32).all(|id| add(&mut c, &format!("{id:x}"), 0.1).is_ok());
    assert!(!all, "a bound on the controls");
}

#[test]
fn every_control_has_one_name() {
    let mut ids: Vec<u32> = NAMES
        .iter()
        .flat_map(|n| [n.more, n.less])
        .filter(|id| *id != 0)
        .collect();
    let count = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), count);
    assert!(!ids.iter().any(|id| never(*id)));
    assert_eq!(name_of(THIN_NECK), Some(("neck_fat", true)));
    assert_eq!(name_of(NECK), Some(("neck_fat", false)));
    assert_eq!(name_of(HEAD), None);
}

#[test]
fn a_shape_is_an_offset_on_the_peds_own_and_goes_back() {
    let mut w = World::new();
    w.ask(Who::Me, "r", &[("neck_fat", 0.4)], None);
    near(w.at(ME, NECK), 0.6);
    near(w.at(OTHER, NECK), 0.0);
    // Asked again from the same own value, not on top of ours.
    w.ask(Who::Me, "r", &[("neck_fat", 0.1), ("belly_fat", 2.0)], None);
    near(w.at(ME, NECK), 0.3);
    near(w.at(ME, BELLY), 1.5);
    // Held, and written only when it has to be.
    let writes = w.ped(ME).writes;
    w.frame();
    assert_eq!(w.ped(ME).writes, writes);
    w.ped(ME).controls.insert(NECK, 0.2);
    w.frame();
    near(w.at(ME, NECK), 0.3);
    // What is no longer in the shape goes back, then all of it.
    w.ask(Who::Me, "r", &[("belly_fat", 0.5)], None);
    near(w.at(ME, NECK), 0.2);
    w.ask(Who::Me, "r", &[], None);
    near(w.at(ME, BELLY), 0.0);
    assert!(w.peds.idle());
}

#[test]
fn an_own_value_outside_the_limits_stays_reachable() {
    near(control_for(1.8, 0.5), 1.8);
    near(control_for(1.8, -0.5), 1.3);
    near(control_for(-0.9, -0.5), -0.9);
    near(control_for(0.2, -2.0), -0.5);
    let mut w = World::new();
    w.ped(ME).controls.insert(NECK, 400.0);
    w.ask(Who::Me, "r", &[("neck_fat", 0.4)], None);
    assert_eq!(
        w.at(ME, NECK),
        400.0,
        "no body control's value: not touched"
    );
}

#[test]
fn a_control_the_game_drives_is_left_to_it() {
    let mut w = World::new();
    w.ask(Who::Me, "r", &[("neck_fat", 0.4)], None);
    let mut v = 0.0;
    for _ in 0..=FIGHTS {
        v += 0.01;
        w.ped(ME).controls.insert(NECK, v);
        w.frame();
    }
    near(w.at(ME, NECK), v);
    w.ask(Who::Me, "r", &[], None);
    near(w.at(ME, NECK), v);

    // A write now and then is not a fight.
    let mut w = World::new();
    w.ask(Who::Me, "r", &[("neck_fat", 0.4)], None);
    for _ in 0..FIGHTS * 2 {
        w.ped(ME).controls.insert(NECK, 0.2);
        w.now.set(w.now.get() + MS(1000));
        w.frame();
        near(w.at(ME, NECK), 0.6);
    }
}

#[test]
fn controls_made_anew_settle_before_they_are_written() {
    let mut w = World::new();
    w.ask(Who::Me, "r", &[("neck_fat", 0.4)], None);
    w.ped(ME).store = Some(0x901);
    w.ped(ME).controls.insert(NECK, 0.0);
    w.frame();
    near(w.at(ME, NECK), 0.0);
    w.ped(ME).controls.insert(NECK, 0.1);
    for _ in 0..6 {
        w.frame();
    }
    near(w.at(ME, NECK), 0.5);
    // With our value brought along, the own value is the one known before.
    w.ped(ME).store = Some(0x902);
    for _ in 0..7 {
        w.frame();
    }
    near(w.at(ME, NECK), 0.5);
    w.ask(Who::Me, "r", &[], None);
    near(w.at(ME, NECK), 0.1);
}

#[test]
fn the_size_is_held_every_frame_within_its_limits() {
    let mut w = World::new();
    let other = Who::Player(7);
    w.ask(other, "r", &[], Some(1.04));
    near(w.size(OTHER), 1.04);
    // The game copied its own back; the next frame is less than a look away.
    w.ped(OTHER).size = Some(1.0);
    w.now.set(w.now.get() + MS(5) - CHECK);
    w.frame();
    near(w.size(OTHER), 1.04);
    w.ask(other, "r", &[], Some(0.5));
    near(w.size(OTHER), SIZE.0);
    w.ask(other, "r", &[], Some(9.0));
    near(w.size(OTHER), SIZE.1);
    // One who is at the smallest already stays there.
    w.ask(Who::Me, "r", &[], Some(0.9));
    near(w.size(ME), 0.942);
    w.ask(other, "r", &[], None);
    near(w.size(OTHER), 1.0);
}

#[test]
fn a_new_ped_of_the_player_gets_the_shape_and_the_old_one_its_own() {
    let mut w = World::new();
    w.ask(Who::Me, "r", &[("neck_fat", 0.4)], Some(1.1));
    // Another skin: the own body is there still.
    w.here = [(Who::Me, OTHER)].into();
    w.frame();
    near(w.at(ME, NECK), 0.2);
    near(w.size(ME), 0.942);
    near(w.at(OTHER, NECK), 0.4);
    near(w.size(OTHER), 1.1);
    // Out of range and back.
    w.here.clear();
    w.ped(OTHER).gone = true;
    w.frame();
    assert!(w.peds.worn.is_empty() && !w.peds.idle());
    near(w.at(OTHER, NECK), 0.4);
    w.here = [(Who::Me, ME)].into();
    w.frame();
    near(w.at(ME, NECK), 0.6);
}

#[test]
fn a_ped_whose_controls_cannot_be_read_is_asked_again() {
    let mut w = World::new();
    w.ped(ME).store = None;
    w.ask(Who::Me, "r", &[("neck_fat", 0.4)], None);
    near(w.at(ME, NECK), 0.2);
    assert_eq!(w.read(ME), None);
    w.ped(ME).store = Some(0x900);
    w.frame();
    near(w.at(ME, NECK), 0.6);
}

#[test]
fn the_last_to_ask_has_it_and_a_stop_gives_back_only_its_own() {
    let mut w = World::new();
    w.ask(Who::Me, "a", &[("neck_fat", 0.4)], None);
    w.ask(Who::Player(7), "b", &[("neck_fat", 0.3)], None);
    w.ask(Who::Me, "b", &[("belly_fat", 0.3)], None);
    near(w.at(ME, NECK), 0.2);
    near(w.at(ME, BELLY), 0.3);
    w.ask(Who::Me, "a", &[], None);
    near(w.at(ME, BELLY), 0.3);
    w.peds.release("a");
    w.frame();
    near(w.at(ME, BELLY), 0.3);
    w.peds.release("b");
    w.frame();
    near(w.at(ME, BELLY), 0.0);
    near(w.at(OTHER, NECK), 0.0);
    assert!(w.peds.idle());
}

#[test]
fn a_reading_gives_the_peds_own_values() {
    let mut w = World::new();
    w.ask(Who::Me, "r", &[("neck_fat", 0.4)], Some(1.1));
    let read = w.read(ME).unwrap();
    // By id, without the head's.
    assert_eq!(read.controls, [(NECK, 0.2), (THIN_NECK, 0.0), (BELLY, 0.0)]);
    assert_eq!(read.size, Some(0.942));
}

#[test]
fn only_so_many_players_have_a_shape() {
    let mut w = World::new();
    let one = || want("r", &[("neck_fat", 0.1)], None);
    for id in 0..MAX_PEDS as u32 {
        w.peds.ask(Who::Player(id), one()).unwrap();
    }
    assert!(w.peds.ask(Who::Me, one()).is_err());
    w.peds.ask(Who::Player(3), want("r", &[], None)).unwrap();
    w.peds.ask(Who::Me, one()).unwrap();
}

/// Memory made of blocks.
#[derive(Default)]
struct Blocks(RefCell<BTreeMap<usize, Vec<u8>>>);

impl Mem for Blocks {
    fn read(&self, at: usize, out: &mut [u8]) -> bool {
        let all = self.0.borrow();
        let Some((start, bytes)) = all.range(..=at).next_back() else {
            return false;
        };
        let Some(from) = bytes.get(at - start..at - start + out.len()) else {
            return false;
        };
        out.copy_from_slice(from);
        true
    }
    fn write(&self, at: usize, from: &[u8]) -> bool {
        let mut all = self.0.borrow_mut();
        let Some((start, bytes)) = all.range_mut(..=at).next_back() else {
            return false;
        };
        let Some(to) = bytes.get_mut(at - *start..at - *start + from.len()) else {
            return false;
        };
        to.copy_from_slice(from);
        true
    }
}

impl Blocks {
    fn block(&self, at: usize, len: usize) {
        self.0.borrow_mut().insert(at, vec![0; len]);
    }
    fn put(&self, at: usize, bytes: &[u8]) {
        assert!(self.write(at, bytes), "{at:#x}");
    }
    fn ptr(&self, at: usize, to: usize) {
        self.put(at, &(to as u64).to_le_bytes());
    }
}

const BASE: usize = 0x1000_0000;
const OBJECT: usize = 0x2000_0000;
const RIG: usize = 0x2001_0000;
const INNER: usize = 0x2002_0000;
const PART: usize = 0x2003_0000;
const STORES: usize = 0x2004_0000;
const STORE: usize = 0x2005_0000;
const LIST: usize = 0x2006_0000;
const VALUES: usize = 0x2007_0000;

/// The chain from a ped's object to its body controls.
fn chain() -> Blocks {
    let mem = Blocks::default();
    for (at, t) in [(TYPE_RIG, 3), (TYPE_STORES, 1), (TYPE_STORE, 2)] {
        mem.block(BASE + at, 1);
        mem.put(BASE + at, &[t]);
    }
    for at in [OBJECT, RIG, INNER, PART, STORES, STORE, LIST, VALUES] {
        mem.block(at, 0x400);
    }
    for at in [OBJECT, INNER] {
        mem.put(at + 0x18, &[NO_SLOT; 6 * TYPES as usize]);
    }
    mem.put(OBJECT + 0x18 + 3 * 6 + 2, &[5]);
    mem.ptr(OBJECT + 0xA0 + 5 * 8, RIG);
    mem.ptr(RIG + 8, INNER);
    mem.put(INNER + 0x18 + 6, &[0]);
    mem.ptr(INNER + 0xA0, PART);
    mem.ptr(PART + 0x18, STORES);
    mem.put(STORES + 0xC0 + 2, &[4]);
    mem.ptr(STORES + 0x10 + 4 * 8, STORE);
    mem.ptr(STORE + 0x20, LIST);
    mem.put(STORE + 0x50, &3u32.to_le_bytes());
    mem.ptr(STORE + 0x68, VALUES);
    for (k, (id, kind, place)) in [
        (NECK, BODY_CONTROL, 7u16),
        (BELLY, 5, 8),
        (THIN_NECK, BODY_CONTROL, 9),
    ]
    .into_iter()
    .enumerate()
    {
        mem.put(LIST + k * ENTRY, &id.to_le_bytes());
        mem.put(LIST + k * ENTRY + 4, &kind.to_le_bytes());
        mem.put(LIST + k * ENTRY + 10, &place.to_le_bytes());
    }
    mem.put(VALUES + 7 * 4, &0.25f32.to_le_bytes());
    mem
}

#[test]
fn the_controls_are_found_in_the_games_memory() {
    let mem = chain();
    assert_eq!(store_of(&mem, BASE, OBJECT), Some(STORE));
    let mut listed = Listed::default();
    listed.follow(&mem, STORE).unwrap();
    assert_eq!(listed.value_at(&mem, NECK), Some(VALUES + 28));
    assert_eq!(rd_f32(&mem, VALUES + 28), Some(0.25));
    assert_eq!(listed.value_at(&mem, THIN_NECK), Some(VALUES + 36));
    assert_eq!(listed.value_at(&mem, BELLY), None, "not a body control");
    // Another list at the same place: refused, then read again.
    mem.put(LIST, &0x55u32.to_le_bytes());
    assert_eq!(listed.value_at(&mem, NECK), None);
    listed.follow(&mem, STORE).unwrap();
    assert_eq!(listed.value_at(&mem, 0x55), Some(VALUES + 28));
}

#[test]
fn a_chain_that_is_not_as_expected_is_refused() {
    let broken = |at: usize, bytes: &[u8]| {
        let mem = chain();
        mem.put(at, bytes);
        store_of(&mem, BASE, OBJECT).and_then(|s| Listed::default().follow(&mem, s))
    };
    assert!(broken(VALUES, &[0]).is_some());
    assert!(broken(BASE + TYPE_RIG, &[TYPES]).is_none(), "no such type");
    assert!(
        broken(OBJECT + 0x18 + 3 * 6 + 2, &[NO_SLOT]).is_none(),
        "no slot"
    );
    assert!(
        broken(OBJECT + 0x18 + 3 * 6, &[MAX_SLOT]).is_none(),
        "a slot out of bounds"
    );
    assert!(broken(RIG + 8, &[0; 8]).is_none(), "null");
    assert!(broken(PART + 0x18, &[0xFF; 8]).is_none(), "no address");
    assert!(broken(STORES + 0xC0 + 2, &[0xFF]).is_none(), "no store");
    assert!(broken(STORE + 0x50, &[0; 4]).is_none(), "nothing listed");
    assert!(
        broken(STORE + 0x50, &[0xFF; 4]).is_none(),
        "a length out of bounds"
    );
    assert!(
        broken(STORE + 0x20, &1u64.to_le_bytes()).is_none(),
        "no list"
    );
}

#[test]
fn the_size_is_written_where_the_game_reads_it() {
    let mem = Blocks::default();
    const PED: usize = 0x3000_0000;
    const A: usize = 0x3001_0000;
    const B: usize = 0x3002_0000;
    for at in [PED, A, B] {
        mem.block(at, 0x400);
    }
    mem.ptr(PED + 0x28, A);
    mem.ptr(PED + 0x38, B);
    let matrix = |at: usize, x: f32, less: f32| {
        for (i, v) in [(7, less), (11, less), (12, x)] {
            mem.put(at + i * 4, &v.to_le_bytes());
        }
    };
    matrix(PED + OFF_MATRIX, 50.0, -0.058);
    matrix(A + 0x160, 50.5, -0.058);
    matrix(A + 0x1E0, 90.0, -0.058); // somewhere else: not this ped's
    matrix(B + 0x50, 50.0, 0.9); // no size
    near(read_size(&mem, PED).unwrap(), 0.942);
    assert!(write_size(&mem, PED, 1.1));
    let less = |at: usize| {
        (
            rd_f32(&mem, at + 28).unwrap(),
            rd_f32(&mem, at + 44).unwrap(),
        )
    };
    near(read_size(&mem, PED).unwrap(), 1.1);
    near(less(A + 0x160).0, 0.1);
    near(less(A + 0x160).1, 0.1);
    assert_eq!(less(A + 0x1E0), (-0.058, -0.058));
    assert_eq!(less(B + 0x50), (0.9, 0.9));
    assert!(!write_size(&mem, PED, 2.0) && !write_size(&mem, PED, f32::NAN));
    // Two spare slots that differ hold no size.
    mem.put(PED + OFF_MATRIX + 28, &0.0f32.to_le_bytes());
    assert_eq!(read_size(&mem, PED), None);
    assert!(!write_size(&mem, PED, 1.1));
}

#[test]
fn only_the_known_build_is_touched() {
    let mem = Blocks::default();
    mem.block(BASE, 0x400);
    mem.put(BASE, b"MZ");
    mem.put(BASE + 0x3C, &0x100u32.to_le_bytes());
    mem.put(BASE + 0x100, b"PE\0\0");
    mem.put(BASE + 0x108, &PE_TIMESTAMP.to_le_bytes());
    mem.put(BASE + 0x150, &PE_IMAGE_SIZE.to_le_bytes());
    for (at, head) in [FROM_REF, FROM_ID, SET_CONTROL] {
        mem.block(BASE + at, 16);
        mem.put(BASE + at, &head);
    }
    assert!(build_ok(&mem, BASE));
    for at in [
        0x100,
        0x108,
        0x150,
        FROM_REF.0 + 3,
        FROM_ID.0,
        SET_CONTROL.0 + 15,
    ] {
        let was = rd_u8(&mem, BASE + at).unwrap();
        mem.put(BASE + at, &[was ^ 1]);
        assert!(!build_ok(&mem, BASE), "{at:#x}");
        mem.put(BASE + at, &[was]);
    }
    assert!(build_ok(&mem, BASE));
}

/// An unknown image must fail the same checks as an incompatible one.
#[test]
fn the_games_code_waits_for_the_build_check() {
    assert_eq!(gate(Some(true)), Ok(()));
    assert_eq!(gate(Some(false)), Err(UNSUPPORTED));
    assert_eq!(gate(None), Err(NOT_READY));
}
