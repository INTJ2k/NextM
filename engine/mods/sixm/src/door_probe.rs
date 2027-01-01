//! Streamed door policy and on-demand lookup for the supported title. Engine pointers are kept only inside a [`Handle`], which is checked again with [`Handle::holds`] before anything is read through it.
use crate::pool;
use larp_mod_api::{Mod, Vector3, game, script::object};

fn read<const N: usize>(address: usize) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    pool::copy(address, &mut bytes).then_some(bytes)
}

fn pointer(address: usize) -> Option<usize> {
    let value = usize::from_le_bytes(read(address)?);
    (0x10000..0x8000_0000_0000)
        .contains(&value)
        .then_some(value)
}

fn word(address: usize) -> Option<u32> {
    Some(u32::from_le_bytes(read(address)?))
}

fn valid_handle(handle: u32, tag: u32, capacity: u32) -> bool {
    let index = handle & 0x1ffff;
    index != 0x1ffff
        && index < capacity
        && tag & 0x1ffff == 0x1ffff
        && tag & 0x7fe0000 == handle & 0xfffe0000
}

// The physics lookup at title+0x3ce3b40 uses the handle at door+0x2c.
// Resolve its generation before reading the attached object's world transform.
fn position(base: usize, pool: usize, door: usize, id: u64) -> Option<Vector3> {
    if pointer(door)? != base + 0x633f2b0 || u64::from_le_bytes(read(door + 16)?) != id {
        return None;
    }
    let handle = word(door + 0x2c)?;
    let index = (handle & 0x1ffff) as usize;
    let capacity = word(pool + 12)?;
    if index >= capacity as usize || index == 0x1ffff {
        return None;
    }
    let tag = pointer(pool + 40)? + index * 4;
    if !valid_handle(handle, word(tag)?, capacity) {
        return None;
    }
    let record = pointer(pool)? + index * 0x110;
    if pointer(record)? != base + 0x633e180 {
        return None;
    }
    let entity = pointer(record + 0x38)?;
    if pointer(entity)? != base + 0x6535930 {
        return None;
    }
    let [x, y, z] = [0x90, 0x94, 0x98].map(|offset| word(entity + offset).map(f32::from_bits));
    let at = Vector3::new(x?, y?, z?);
    (word(door + 0x2c)? == handle
        && valid_handle(handle, word(tag)?, capacity)
        && pointer(record + 0x38)? == entity)
        .then_some(at)
}

// Mirror the predicate at title+0x3ce1100. Bit zero distinguished the locked apartment
// from the passable door even while both were closed.
fn state_bit(flags: u32) -> bool {
    flags & 1 != 0 && flags & 0x280000 != 0x80000
}

#[test]
fn door_state_predicate() {
    assert!(state_bit(0x01000001));
    assert!(!state_bit(0));
    assert!(!state_bit(0x80001));
    assert!(state_bit(0x280001));
}

fn registry() -> Result<(usize, usize, usize, Vec<u8>), String> {
    let base = pool::title().ok_or("unsupported title")?;
    if !pool::matches_code(0x6867f6, &[0x8b, 0x15, 0x84, 0xc0, 0x59, 0x07])
        || !pool::matches_code(0x686807, &[0x48, 0x8b, 5, 0x7a, 0xc0, 0x59, 7])
        || !pool::matches_code(0x3ce3b52, &[0x8b, 0x4e, 0x2c, 0xe8, 0x86, 0x68, 0x7c, 1])
    {
        return Err("door lookup code mismatch".into());
    }
    let registry = base + 0x7c22880;
    let count = word(registry)
        .filter(|n| n.is_power_of_two() && *n <= 4096)
        .ok_or("door registry unavailable")?;
    let table = pointer(registry + 8).ok_or("door table unavailable")?;
    let physics = pointer(base + 0xabbe2e8).ok_or("door physics unavailable")?;
    if word(physics + 8) != Some(0x110) || word(physics + 48) != Some(0x1ffff) {
        return Err("door physics layout mismatch".into());
    }
    // Each bucket has sixteen control bytes followed by sixteen key/value pairs.
    let mut bytes = vec![0; count as usize * 0x110];
    if !pool::copy(table, &mut bytes) {
        return Err("door snapshot unavailable".into());
    }
    Ok((base, physics, table, bytes))
}

/// One loaded door: the game makes another, with another handle, when it
/// streams in again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Handle {
    pub id: u64,
    door: usize,
    handle: u32,
}

/// What [`unlock`] changed: the script layer's lock before it, and whether the
/// movement block was lifted.
pub(crate) struct Undo {
    pub door: Handle,
    lock: Option<Option<bool>>,
    lifted: bool,
}

/// The loaded doors `wanted` says yes to.
pub(crate) fn find(wanted: impl Fn(u64, Vector3) -> bool) -> Result<Vec<(Handle, Vector3)>, String> {
    let (base, physics, _, bytes) = registry()?;
    Ok(entries(&bytes)
        .filter_map(|(id, door)| {
            // Most are not loaded: one read tells.
            let handle = word(door + 0x2c).filter(|h| h & 0x1ffff != 0x1ffff)?;
            let at = position(base, physics, door, id)?;
            wanted(id, at).then_some((Handle { id, door, handle }, at))
        })
        .collect())
}

/// The widest reach of `world.doors` (m), and the most doors it gives.
pub(crate) const NEAR_RADIUS: f32 = 50.0;
pub(crate) const NEAR_MOST: usize = 32;

/// A loaded door near a place, for client scripts.
pub(crate) struct Near {
    pub id: u64,
    pub at: Vector3,
    pub distance: f32,
    /// The game's own lock bit and whether it reads closed; None when unreadable.
    pub locked: Option<bool>,
    pub closed: Option<bool>,
}

/// A script's radius: finite, above 0, at most [`NEAR_RADIUS`].
pub(crate) fn near_radius(radius: f64) -> Result<f32, String> {
    if radius.is_finite() && radius > 0.0 && radius <= f64::from(NEAR_RADIUS) {
        Ok(radius as f32)
    } else {
        Err("world.doors: a radius above 0, at most 50 m".into())
    }
}

/// Those within `radius` of `center` that `keep` says yes to, nearest first,
/// at most [`NEAR_MOST`]. `keep` is asked nearest first, until the list is full.
fn nearest<T>(
    found: Vec<(T, Vector3)>,
    center: Vector3,
    radius: f32,
    mut keep: impl FnMut(&T) -> bool,
) -> Vec<(T, Vector3, f32)> {
    let mut rows: Vec<_> = found
        .into_iter()
        .map(|(door, at)| {
            let distance = at.distance(center);
            (door, at, distance)
        })
        .filter(|row| row.2 <= radius)
        .collect();
    rows.sort_by(|a, b| a.2.total_cmp(&b.2));
    rows.into_iter()
        .filter(|row| keep(&row.0))
        .take(NEAR_MOST)
        .collect()
}

#[test]
fn near_radius_bounds() {
    assert_eq!(near_radius(2.5), Ok(2.5));
    assert_eq!(near_radius(50.0), Ok(50.0));
    for bad in [0.0, -1.0, 50.1, f64::NAN, f64::INFINITY] {
        assert!(near_radius(bad).is_err());
    }
}

#[test]
fn nearest_sorts_filters_and_caps() {
    let center = Vector3::new(0.0, 0.0, 0.0);
    let found = vec![
        (1, Vector3::new(3.0, 0.0, 0.0)),
        (2, Vector3::new(1.0, 0.0, 0.0)),
        (3, Vector3::new(9.0, 0.0, 0.0)),
        (4, Vector3::new(0.0, 2.0, 0.0)),
    ];
    let ids: Vec<_> = nearest(found, center, 5.0, |_| true).into_iter().map(|row| row.0).collect();
    assert_eq!(ids, [2, 4, 1]);
    let many = (0..100).map(|i| (i, Vector3::new(i as f32 * 0.1, 0.0, 0.0))).collect();
    let rows = nearest(many, center, 50.0, |_| true);
    assert_eq!(rows.len(), NEAR_MOST);
    assert_eq!(rows[0].0, 0);
}

#[test]
fn nearest_drops_what_keep_refuses_before_the_cap() {
    let center = Vector3::new(0.0, 0.0, 0.0);
    let many = (0..100)
        .map(|i| (i, Vector3::new(i as f32 * 0.1, 0.0, 0.0)))
        .collect();
    let mut asked = Vec::new();
    // The five nearest went away since the read: the next 32 make the list.
    let rows = nearest(many, center, 50.0, |&i| {
        asked.push(i);
        i >= 5
    });
    assert_eq!(
        rows.iter().map(|row| row.0).collect::<Vec<_>>(),
        (5..37).collect::<Vec<_>>()
    );
    // Asked nearest first, and no further than the 32nd kept.
    assert_eq!(asked, (0..37).collect::<Vec<_>>());
}

/// How long one read of the door table answers `world.doors`. A read copies the
/// whole table (up to 1 MiB) and looks up every loaded door, so scripts that ask
/// each frame cost two reads a second between them, not one a call.
const NEAR_READ_EVERY: Duration = Duration::from_millis(500);

/// The last read of every loaded door and where it stands (or why there was
/// none), and when it was made. Not tied to a place: any centre and radius
/// pick their doors out of it.
struct Found<T>(Option<(Instant, Result<Vec<(T, Vector3)>, String>)>);

impl<T: Clone> Found<T> {
    /// The read made less than [`NEAR_READ_EVERY`] before `now`, else `read`'s, kept.
    fn get(
        &mut self,
        now: Instant,
        read: impl FnOnce() -> Result<Vec<(T, Vector3)>, String>,
    ) -> Result<Vec<(T, Vector3)>, String> {
        if let Some((at, doors)) = &self.0
            && now.saturating_duration_since(*at) < NEAR_READ_EVERY
        {
            return doors.clone();
        }
        let doors = read();
        self.0 = Some((now, doors.clone()));
        doors
    }
}

/// One for every script. A door in it may have been let go of since: it is
/// checked again ([`Handle::holds`]) before it is listed or read.
static FOUND: Mutex<Found<Handle>> = Mutex::new(Found(None));

#[test]
fn near_reads_the_door_table_at_most_twice_a_second() {
    use std::cell::Cell;
    let t = Instant::now();
    let at = |ms| t + Duration::from_millis(ms);
    let reads = Cell::new(0);
    let read = || {
        reads.set(reads.get() + 1);
        Ok(vec![
            (1, Vector3::new(2.0, 0.0, 0.0)),
            (2, Vector3::new(100.0, 0.0, 0.0)),
        ])
    };
    let mut found = Found(None);
    // A script asking every frame for a second: read at 0 and at 512 ms.
    for frame in 0..60 {
        let doors = found.get(at(frame * 16), &read);
        assert_eq!(doors.map(|doors| doors.len()), Ok(2));
    }
    assert_eq!(reads.get(), 2);
    assert!(found.get(at(1_011), &read).is_ok());
    assert_eq!(reads.get(), 2, "the second read is still fresh");
    assert!(found.get(at(1_012), &read).is_ok());
    assert_eq!(reads.get(), 3);
    // Another place and radius in the same half second: the same read, its own doors.
    let origin = Vector3::new(0.0, 0.0, 0.0);
    let far = Vector3::new(99.0, 0.0, 0.0);
    let here = nearest(found.get(at(1_100), &read).unwrap(), origin, 5.0, |_| true);
    let there = nearest(found.get(at(1_200), &read).unwrap(), far, 2.0, |_| true);
    assert_eq!(reads.get(), 3);
    assert_eq!(here.iter().map(|row| row.0).collect::<Vec<_>>(), [1]);
    assert_eq!(there.iter().map(|row| row.0).collect::<Vec<_>>(), [2]);
    // A clock that did not move on is not a wait that ended.
    assert!(found.get(t, &read).is_ok());
    assert_eq!(reads.get(), 3);
}

#[test]
fn near_keeps_a_failed_read_as_long_as_a_good_one() {
    use std::cell::Cell;
    let t = Instant::now();
    let at = |ms| t + Duration::from_millis(ms);
    let reads = Cell::new(0);
    let registry_missing = || -> Result<Vec<(u64, Vector3)>, String> {
        reads.set(reads.get() + 1);
        Err("door registry unavailable".into())
    };
    let mut found = Found(None);
    // A build without the registry is not asked about it each frame either.
    for frame in 0..30 {
        assert_eq!(
            found.get(at(frame * 16), &registry_missing),
            Err("door registry unavailable".into())
        );
    }
    assert_eq!(reads.get(), 1);
    // Once it is there, the next read after the wait finds the doors.
    let one = || Ok(vec![(9, Vector3::new(0.0, 0.0, 0.0))]);
    assert!(found.get(at(499), one).is_err());
    assert_eq!(found.get(at(500), one).map(|doors| doors.len()), Ok(1));
}

/// The loaded doors within `radius` of `center`, nearest first, with what
/// the game reads of each. Err on a build whose door registry isn't found.
pub(crate) fn near(m: &Mod, center: Vector3, radius: f32) -> Result<Vec<Near>, String> {
    let found = FOUND
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(Instant::now(), || find(|_, _| true))?;
    // Read up to half a second ago: one the game has let go of since takes no place.
    Ok(nearest(found, center, radius, |door| door.holds())
        .into_iter()
        .map(|(door, at, distance)| {
            let read = reading(m, door);
            Near {
                id: door.id,
                at,
                distance,
                locked: read.map(|r| r.locked),
                closed: read.and_then(|r| r.closed),
            }
        })
        .collect())
}

impl Handle {
    /// The object of the door, as [`position`] finds it.
    pub(crate) fn entity(self) -> Option<usize> {
        let base = pool::title()?;
        let physics = pointer(base + 0xabbe2e8)?;
        position(base, physics, self.door, self.id)?;
        pointer(pointer(physics)? + (self.handle & 0x1ffff) as usize * 0x110 + 0x38)
    }

    /// Whether the door read there is still this one.
    fn holds(self) -> bool {
        let Some(base) = pool::title() else { return false };
        pointer(self.door) == Some(base + 0x633f2b0)
            && read(self.door + 16) == Some(self.id.to_le_bytes())
            && word(self.door + 0x2c) == Some(self.handle)
    }

    fn layer(self) -> Option<Option<bool>> {
        let (mask, bits) = (word(self.door + 0x78)?, word(self.door + 0x7c)?);
        Some((mask & 1 != 0).then_some(bits & 1 != 0))
    }
}

pub(crate) fn reading(m: &Mod, door: Handle) -> Option<crate::forced_doors::Reading> {
    if !door.holds() {
        return None;
    }
    let flags = word(door.door + 0x34)?;
    let locked = state_bit(flags);
    let closed = object::is_door_closed(m, door.id);
    Some(crate::forced_doors::Reading { locked, flags, closed })
}

fn overrides_supported(m: &Mod) -> bool {
    m.native_exists(OVERRIDE)
        && pool::matches_code(0x3cd5ff0, &[0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x83, 0x79, 0x10, 0])
}

/// Takes the lock and the movement block off a door, and says what it read.
pub(crate) fn unlock(m: &Mod, door: Handle) -> (Option<Undo>, String) {
    let nothing = Undo { door, lock: None, lifted: false };
    if !door.holds() || !overrides_supported(m) {
        return (None, "not on this game build, or gone".into());
    }
    let (Some(before), Some(layer)) = (word(door.door + 0x34), door.layer()) else {
        return (None, "unreadable".into());
    };
    let mut undo = nothing;
    if state_bit(before) && change(m, door.id, Some(false)) {
        undo.lock = Some(layer);
    }
    let (l7_mask, _, higher_mask) = open_block_layers(door.door);
    if before & OPEN_BLOCK != 0 && (l7_mask | higher_mask) & OPEN_BLOCK == 0 {
        undo.lifted = open_block_override(m, door.id, true);
    }
    let after = word(door.door + 0x34).unwrap_or(0);
    (Some(undo), format!("flags {before:08x} -> {after:08x}, script layer had {layer:?}"))
}

pub(crate) fn swing(m: &Mod, door: Handle, way: f32) -> bool {
    door.holds() && open_natives_supported(m) && set_door_ratio(m, door.id, way)
}

/// Whether a server script currently owns a lock or open-ratio rule for `id`
/// (`SixM.SetDoorLocked` / `SixM.SetDoorOpen`). Peer world-sync must yield to
/// explicit server script rules.
pub(crate) fn has_script_rule(id: u64) -> bool {
    let state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    state.rules.contains_key(&id) || state.open_rules.contains_key(&id)
}

/// Puts back what [`unlock`] changed, where it still stands.
pub(crate) fn undo(m: &Mod, undo: Undo) -> bool {
    let door = undo.door;
    if !door.holds() {
        return false;
    }
    if undo.lifted && owns_open_block_override(door.door) {
        open_block_override(m, door.id, false);
    }
    match undo.lock {
        Some(before) if door.layer() == Some(Some(false)) => change(m, door.id, before),
        _ => true,
    }
}

fn radius(arg: Option<&str>) -> Result<u16, String> {
    match arg {
        None => Ok(50),
        Some(value) => value
            .parse::<u16>()
            .ok()
            .filter(|n| (1..=250).contains(n))
            .ok_or_else(|| "usage: doorprobe [metres 1..250]".into()),
    }
}

#[test]
fn doorprobe_range() {
    assert_eq!(radius(None), Ok(50));
    for value in [1, 12, 50, 100, 250] {
        assert_eq!(radius(Some(&value.to_string())), Ok(value));
    }
    for bad in ["0", "251", "-1", "NaN", "1.5"] {
        assert!(radius(Some(bad)).is_err());
    }
}

pub fn report(m: &Mod, arg: Option<&str>) -> Result<String, String> {
    let range = radius(arg)?;
    let player = game::player_ped(m).ok_or("player unavailable")?;
    let here = game::coords(m, player).ok_or("position unavailable")?;
    let (base, physics, table, bytes) = registry()?;
    let registry = base + 0x7c22880;
    let count = (bytes.len() / 0x110) as u32;
    let mut candidates = Vec::new();
    let mut resolved = 0;
    for (id, door) in entries(&bytes) {
        let Some(at) = position(base, physics, door, id) else {
            continue;
        };
        resolved += 1;
        let distance = here.distance(at);
        if distance <= f32::from(range)
            && let (Some(flags), Some(profile)) = (word(door + 0x34), read::<3>(door + 0x105))
            && read(door + 0x10) == Some(id.to_le_bytes())
        {
            candidates.push((distance, id, at, flags, profile, open_block_layers(door)));
        }
    }
    if pointer(registry + 8) != Some(table)
        || word(registry) != Some(count)
        || pointer(base + 0xabbe2e8) != Some(physics)
    {
        return Err("door snapshot changed, retry doorprobe".into());
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    const PREVIEW: usize = 20;
    let total = candidates.len();
    let locked = candidates.iter().filter(|row| state_bit(row.3)).count();
    let mut lines = vec![format!(
        "{resolved} positioned doors, {total} within {range}m. Lock bit set: {locked}, clear: {}. Closed and locked are separate.",
        total - locked
    )];
    m.log(&format!("doorprobe: {}", lines[0]));
    // Log every matching lock bit, bounding console output and extra native calls.
    for (index, (distance, id, at, flags, profile, (l7_mask, l7_val, higher_mask))) in
        candidates.into_iter().enumerate()
    {
        let bit = state_bit(flags);
        let label = if bit { "set" } else { "clear" };
        let movement = if flags & OPEN_BLOCK != 0 {
            "set"
        } else {
            "clear"
        };
        let summary =
            format!("{distance:.2}m id={id:016x} lock_bit={label} movement_block={movement}");
        let details = if index < PREVIEW {
            let loaded = object::door_system_get_is_physics_loaded(m, id);
            let closed = object::is_door_closed(m, id);
            lines.push(format!("{summary} closed={closed:?}"));
            format!(" physics={loaded:?} closed={closed:?}")
        } else {
            String::new()
        };
        m.log(&format!("doorprobe: {summary} at=({:.2},{:.2},{:.2}){details} state_bit={bit} flags={flags:08x} l7={l7_mask:08x}/{l7_val:08x} l8..12={higher_mask:08x} profile={profile:?}",at.x,at.y,at.z));
    }
    if total > PREVIEW {
        lines.push(format!(
            "Nearest {PREVIEW} shown. All {total} logged to sixm-host.log."
        ));
    }
    Ok(lines.join("\n"))
}

const SET_DOOR_RATIO: u64 = 0x63a4c87d28a78abd;
const OPEN_BLOCK: u32 = 0x00200000;
const DOOR_OPEN_TEST_DURATION: Duration = Duration::from_secs(30);

struct OpenTrial {
    started: Instant,
    reported: bool,
    doors: Vec<OpenDoor>,
}

struct OpenDoor {
    id: u64,
    cleared_block: bool,
}

fn open_block_override(m: &Mod, id: u64, clear: bool) -> bool {
    let select = if clear { OPEN_BLOCK } else { 0 };
    let release = if clear { 0 } else { OPEN_BLOCK };
    let args = larp_mod_api::Args::new()
        .u64(id)
        .int(0)
        .int(select as i32)
        .int(0)
        .int(release as i32);
    m.call(OVERRIDE, &args).is_some()
}

fn owns_open_block_override(door: usize) -> bool {
    owns_movement_override(door, false)
}

/// Sets the movement flag through our override layer: a locked door then holds
/// shut, as the title's own locked doors do.
fn set_open_block_override(m: &Mod, id: u64) -> bool {
    let args = larp_mod_api::Args::new()
        .u64(id)
        .int(0)
        .int(OPEN_BLOCK as i32)
        .int(OPEN_BLOCK as i32)
        .int(0);
    m.call(OVERRIDE, &args).is_some()
}

/// Our override layer holds the movement flag for this door, set or cleared.
/// Layer 7 persists across physics handle re-streams, so ownership tracks
/// layer-7 mask/value rather than the volatile physics handle at `+0x2c`.
fn owns_movement_override(door: usize, set: bool) -> bool {
    word(door + 0x78).is_some_and(|mask| mask & OPEN_BLOCK != 0)
        && word(door + 0x7c).is_some_and(|bits| (bits & OPEN_BLOCK != 0) == set)
}

fn open_block_layers(door: usize) -> (u32, u32, u32) {
    let l7_mask = word(door + 0x78).unwrap_or(0);
    let l7_val = word(door + 0x7c).unwrap_or(0);
    let higher_mask = (8..=12).fold(0u32, |mask, layer| {
        mask | word(door + 0x40 + layer * 8).unwrap_or(0)
    });
    (l7_mask, l7_val, higher_mask)
}

fn release_open_trial(m: &Mod, trial: &OpenTrial) {
    if !trial.doors.iter().any(|door| door.cleared_block) {
        return;
    }
    let Ok((base, _, _, bytes)) = registry() else {
        m.log("dooropen: registry unavailable when releasing the temporary flag override");
        return;
    };
    for (id, door) in entries(&bytes) {
        if trial
            .doors
            .iter()
            .any(|target| target.id == id && target.cleared_block)
            && pointer(door) == Some(base + 0x633f2b0)
            && read(door + 0x10) == Some(id.to_le_bytes())
            && owns_open_block_override(door)
        {
            let released = open_block_override(m, id, false);
            m.log(&format!(
                "dooropen: {id:016X} temporary override release sent={released}"
            ));
        }
    }
}

fn open_natives_supported(m: &Mod) -> bool {
    m.native_exists(SET_DOOR_RATIO)
        && pool::matches_code(0x3cd6fa1, &[0xc5, 0xfa, 0x10, 0x48, 8, 0x83, 0x78, 0x10, 0])
        && pool::matches_code(0x2c17f30, &[0x89, 0xca, 0x81, 0xe2, 0, 0, 0x28, 0])
}

fn set_door_ratio(m: &Mod, id: u64, ratio: f32) -> bool {
    let args = larp_mod_api::Args::new()
        .u64(id)
        .float(ratio)
        .bool(true)
        .bool(false);
    m.call(SET_DOOR_RATIO, &args).is_some()
}

pub fn open_command(m: &Mod, mut words: impl Iterator<Item = String>) -> Result<String, String> {
    if !crate::story::free(m)
        || !crate::net::view().is_some_and(|view| {
            crate::net::empty_world(&view)
        })
    {
        return Err("dooropen requires an empty-world Free Roam session".into());
    }

    let ratio = words.next().map_or(Ok(1.0_f32), |text| {
        text.parse::<f32>()
            .map_err(|_| "open ratio must be a number".to_string())
    })?;
    if !ratio.is_finite() || !(-1.0..=1.0).contains(&ratio) || words.next().is_some() {
        return Err("usage: dooropen [ratio -1..1]".into());
    }
    let mut state = STATE.lock().unwrap();
    if let Some(previous) = state.open_trial.take() {
        release_open_trial(m, &previous);
    }

    let (base, physics, _, bytes) = registry()?;
    if !open_natives_supported(m) || !m.native_exists(OVERRIDE) {
        return Err("door movement natives unavailable for this game build".into());
    }
    let player = game::player_ped(m).ok_or("player unavailable")?;
    let here = game::coords(m, player).ok_or("position unavailable")?;
    let mut nearby: Vec<_> = entries(&bytes)
        .filter_map(|(id, door)| {
            let at = position(base, physics, door, id)?;
            let distance = here.distance(at);
            (distance <= 5.0 && object::door_system_get_is_physics_loaded(m, id) == Some(true))
                .then_some((distance, id, door, at))
        })
        .collect();
    nearby.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let Some(&(_, _, _, target_at)) = nearby.first() else {
        return Err("no loaded registered door within 5m".into());
    };

    let mut trial = OpenTrial {
        started: Instant::now(),
        reported: false,
        doors: Vec::new(),
    };
    let mut lines = Vec::new();
    let state = &mut *state;
    for (_, id, door, _) in nearby
        .into_iter()
        .filter(|row| row.3.distance(target_at) <= 1.5)
        .take(2)
    {
        let info = request_open(
            m,
            &state.rules,
            &mut state.open_block_held,
            &mut trial,
            id,
            door,
            ratio,
        );
        let line = format!("{id:016X} {info}");
        m.log(&format!("dooropen: {line}"));
        lines.push(line);
    }
    if !trial.doors.is_empty() {
        state.open_trial = Some(trial);
    }
    Ok(lines.join("\n"))
}

fn request_open(
    m: &Mod,
    rules: &BTreeMap<u64, bool>,
    open_block_held: &mut BTreeMap<u64, bool>,
    trial: &mut OpenTrial,
    id: u64,
    door: usize,
    ratio: f32,
) -> String {
    if rules.get(&id) == Some(&true) {
        return "locked by server resource".into();
    }
    if word(door + 0x2c).is_none() {
        return "door handle unavailable".into();
    }
    let Some(before) = word(door + 0x34) else {
        return "door flags unavailable".into();
    };
    if state_bit(before) {
        return format!("door still locked (flags={before:08x})");
    }
    let blocked = before & OPEN_BLOCK != 0;
    let mut cleared_for_trial = false;
    if blocked {
        let (l7_mask, l7_val, higher_mask) = open_block_layers(door);
        if higher_mask & OPEN_BLOCK != 0 {
            return format!(
                "opening flag controlled by another script (flags={before:08x}, l7={l7_mask:08x}/{l7_val:08x}, l8..12={higher_mask:08x})"
            );
        }
        if l7_mask & OPEN_BLOCK != 0 {
            if open_block_held.get(&id) == Some(&true) && owns_movement_override(door, true) {
                if !open_block_override(m, id, false) {
                    return "opening flag override release failed".into();
                }
                open_block_held.remove(&id);
                if word(door + 0x34).is_some_and(|flags| flags & OPEN_BLOCK != 0) {
                    if !open_block_override(m, id, true) {
                        return "opening flag override call failed".into();
                    }
                    cleared_for_trial = true;
                }
            } else {
                return format!(
                    "opening flag controlled by another script (flags={before:08x}, l7={l7_mask:08x}/{l7_val:08x}, l8..12={higher_mask:08x})"
                );
            }
        } else {
            if !open_block_override(m, id, true) {
                return "opening flag override call failed".into();
            }
            cleared_for_trial = true;
        }
    }
    trial.doors.push(OpenDoor {
        id,
        cleared_block: cleared_for_trial,
    });
    let Some(after) = word(door + 0x34) else {
        return "door flags unavailable after override".into();
    };
    if after & 0x00300000 != 0 || after & 0x00280000 == 0x00080000 {
        return format!("game still blocks angle changes (flags {before:08x} -> {after:08x})");
    }
    if !set_door_ratio(m, id, ratio) {
        return "door movement native call failed".into();
    }
    format!(
        "open ratio {ratio:.2} requested (flags {before:08x} -> {after:08x}). Check sixm-host.log for the resulting closed state."
    )
}

#[test]
fn rejects_stale_or_unallocated_door_handles() {
    assert!(valid_handle(0x181395, 0x19ffff, 0x6b6c));
    assert!(!valid_handle(0x181395, 0x1bffff, 0x6b6c));
    assert!(!valid_handle(0x181395, 0x190000, 0x6b6c));
    assert!(!valid_handle(0x181395, 0x19ffff, 0x1395));
    assert!(!valid_handle(0x1ffff, 0x1ffff, 0x20000));
}

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
const OVERRIDE: u64 = 0x395269f19e3f424e;
const RESTORE_TRIES: u32 = 20;

#[derive(Default)]
struct PendingRelease {
    held: BTreeMap<u64, bool>,
    open_block: BTreeMap<u64, bool>,
    picks: BTreeMap<u64, u32>,
    last_attempt: Option<Instant>,
    attempts: u32,
    logged_failure: bool,
}

impl PendingRelease {
    fn is_empty(&self) -> bool {
        self.held.is_empty() && self.open_block.is_empty() && self.picks.is_empty()
    }

    fn clear(&mut self) {
        self.held.clear();
        self.open_block.clear();
        self.picks.clear();
        self.last_attempt = None;
        self.attempts = 0;
        self.logged_failure = false;
    }

    /// Moves pending offline releases back into active session tracking on
    /// reconnect so `scan()` keeps matching rules or releases stale overrides.
    fn adopt_into(
        &mut self,
        held: &mut BTreeMap<u64, bool>,
        picks: &mut BTreeMap<u64, u32>,
        open_block: &mut BTreeMap<u64, bool>,
    ) {
        for (id, value) in std::mem::take(&mut self.held) {
            held.entry(id).or_insert(value);
        }
        for (id, value) in std::mem::take(&mut self.picks) {
            picks.entry(id).or_insert(value);
        }
        for (id, value) in std::mem::take(&mut self.open_block) {
            open_block.entry(id).or_insert(value);
        }
        self.last_attempt = None;
        self.attempts = 0;
        self.logged_failure = false;
    }

    /// A door may be temporarily missing or unreadable. Keep it queued
    /// until the retry limit. Recheck ownership after each native call.
    fn release_door(
        &mut self,
        id: u64,
        mut layer: impl FnMut() -> Option<(u32, u32)>,
        mut release: impl FnMut(u32) -> bool,
    ) -> bool {
        let mut complete = true;
        if let Some(&set) = self.open_block.get(&id) {
            let Some((mask, bits)) = layer() else {
                return false;
            };
            let ours = mask & OPEN_BLOCK != 0 && (bits & OPEN_BLOCK != 0) == set;
            if !ours || release(OPEN_BLOCK) {
                self.open_block.remove(&id);
            } else {
                complete = false;
            }
        }
        if let Some(&taken) = self.picks.get(&id) {
            let Some((mask, bits)) = layer() else {
                return false;
            };
            let ours = taken & mask & !bits;
            if ours == 0 || release(ours) {
                self.picks.remove(&id);
            } else {
                complete = false;
            }
        }
        if let Some(&lock) = self.held.get(&id) {
            let Some((mask, bits)) = layer() else {
                return false;
            };
            let ours = mask & 1 != 0 && (bits & 1 != 0) == lock;
            if !ours || release(1) {
                self.held.remove(&id);
            } else {
                complete = false;
            }
        }
        complete
    }

    /// Finishes one offline release attempt. Returns `Some((held, picks, open_block))`
    /// and clears the queue once [`RESTORE_TRIES`] have been exhausted.
    fn finish_attempt(&mut self) -> Option<(usize, usize, usize)> {
        if self.is_empty() {
            self.attempts = 0;
            self.logged_failure = false;
            return None;
        }
        self.attempts = self.attempts.saturating_add(1);
        if self.attempts >= RESTORE_TRIES {
            let left = (self.held.len(), self.picks.len(), self.open_block.len());
            self.clear();
            return Some(left);
        }
        None
    }
}

#[derive(Default)]
struct Session {
    open_trial: Option<OpenTrial>,
    /// Movement flag overrides we hold: whether we set the flag (a script-locked
    /// door held shut) or cleared it (an unlocked door). Tracked without the
    /// volatile physics handle at `+0x2c` because layer 7 survives re-streams.
    open_block_held: BTreeMap<u64, bool>,
    rules: BTreeMap<u64, bool>,
    open_rules: BTreeMap<u64, f32>,
    open_applied: BTreeMap<u64, (u32, f32)>,
    open_unsupported_logged: bool,
    held: BTreeMap<u64, bool>,
    /// Pick and force bits held off on doors a script locked, which go back on
    /// unlock. Tracked without `+0x2c` because layer 7 survives re-streams.
    picks_held: BTreeMap<u64, u32>,
    /// Overrides whose release failed on disconnect and are retried offline.
    pending_release: PendingRelease,
    /// When each script-locked door was last locked again after the game
    /// let go of it, so the two don't fight every scan.
    reasserted: BTreeMap<u64, Instant>,
    /// Doors whose relock or pick-bit hold was already logged this session.
    logged: std::collections::BTreeSet<u64>,
    /// Doors without a resource's rule default to unlocked
    /// (`unlock_doors`); without it they stay as the game has them.
    unlock: bool,
    priority_cursor: usize,
    scan_cursor: usize,
    last: Option<Instant>,
    error: Option<String>,
}
static STATE: Mutex<Session> = Mutex::new(Session {
    open_trial: None,
    open_block_held: BTreeMap::new(),
    rules: BTreeMap::new(),
    open_rules: BTreeMap::new(),
    open_applied: BTreeMap::new(),
    open_unsupported_logged: false,
    held: BTreeMap::new(),
    picks_held: BTreeMap::new(),
    pending_release: PendingRelease {
        held: BTreeMap::new(),
        open_block: BTreeMap::new(),
        picks: BTreeMap::new(),
        last_attempt: None,
        attempts: 0,
        logged_failure: false,
    },
    reasserted: BTreeMap::new(),
    logged: std::collections::BTreeSet::new(),
    unlock: true,
    priority_cursor: 0,
    scan_cursor: 0,
    last: None,
    error: None,
});

fn decode(args: &[serde_json::Value]) -> Option<BTreeMap<u64, bool>> {
    let [serde_json::Value::Object(map)] = args else {
        return None;
    };
    if map.len() > 256 {
        return None;
    }
    let mut out = BTreeMap::new();
    for (id, lock) in map {
        if id.len() != 16 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let id = u64::from_str_radix(id, 16).ok()?;
        if id == 0 || out.insert(id, lock.as_bool()?).is_some() {
            return None;
        }
    }
    Some(out)
}

pub fn snapshot(m: &Mod, args: &[serde_json::Value]) {
    let Some(rules) = decode(args) else {
        m.log("doors: invalid policy snapshot");
        return;
    };
    STATE.lock().unwrap().rules = rules;
}

fn decode_open(args: &[serde_json::Value]) -> Option<BTreeMap<u64, f32>> {
    let [serde_json::Value::Object(map)] = args else {
        return None;
    };
    if map.len() > 256 {
        return None;
    }
    let mut out = BTreeMap::new();
    for (id, value) in map {
        if id.len() != 16 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let id = u64::from_str_radix(id, 16).ok()?;
        let ratio = value.as_f64()?;
        if id == 0 || !ratio.is_finite() || !(-1.0..=1.0).contains(&ratio) {
            return None;
        }
        let ratio = if ratio == 0.0 { 0.0 } else { ratio as f32 };
        if out.insert(id, ratio).is_some() {
            return None;
        }
    }
    Some(out)
}

pub fn open_snapshot(m: &Mod, args: &[serde_json::Value]) {
    let Some(rules) = decode_open(args) else {
        m.log("doors: invalid open policy snapshot");
        return;
    };
    let mut state = STATE.lock().unwrap();
    // Forget applied records for cleared or changed ratios so a later
    // re-apply runs cleanly even when the same handle stays loaded.
    state.open_applied.retain(|id, (_, applied)| {
        rules
            .get(id)
            .is_some_and(|want| (*want - *applied).abs() < 1e-4)
    });
    state.open_rules = rules;
}

#[derive(Debug, PartialEq)]
enum OpenAction {
    Forget,
    Keep,
    Apply(f32),
}

fn open_ratio_plan(
    rule: Option<bool>,
    open_rule: Option<f32>,
    applied: Option<(u32, f32)>,
    handle: u32,
    flags: u32,
) -> OpenAction {
    if rule == Some(true) {
        return OpenAction::Forget;
    }
    let Some(want) = open_rule else {
        return OpenAction::Forget;
    };
    if state_bit(flags) || flags & 0x00300000 != 0 || flags & 0x00280000 == 0x00080000 {
        return OpenAction::Forget;
    }
    if applied.is_some_and(|(h, r)| h == handle && (r - want).abs() < 1e-4) {
        return OpenAction::Keep;
    }
    OpenAction::Apply(want)
}

// Script layer 0 maps to engine layer 7. Select, value and release masks
// only address bit zero. Never replace a higher layer or copy back saved flags.
fn change(m: &Mod, id: u64, lock: Option<bool>) -> bool {
    let args = larp_mod_api::Args::new()
        .u64(id)
        .int(0)
        .int(lock.is_some() as i32)
        .int(lock.unwrap_or(false) as i32)
        .int(lock.is_none() as i32);
    m.call(OVERRIDE, &args).is_some()
}

#[derive(Debug, PartialEq)]
enum Action {
    Keep,
    Forget,
    Set(bool),
    Release,
    /// An explicit resource rule holds the door locked or unlocked, but
    /// layer 7 holds the opposite bit: reassert the rule instead of letting go.
    Reassert(bool),
}

/// The door's pick bit (the game offers its snap gun) and its force bits
/// (break open). While a script holds a door locked they are kept off.
const PICK_BITS: u32 = 0x1000 | 0x0fc2;
/// The longest a relock waits after the last one, so a game script that
/// keeps unlocking a door isn't fought every scan.
const REASSERT_EVERY: Duration = Duration::from_millis(2000);

fn reassert_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|last| now.duration_since(last) >= REASSERT_EVERY)
}

#[derive(Debug, PartialEq)]
enum PickAction {
    Keep,
    /// Hold these bits off in our slot.
    Take(u32),
    /// Release these bits from our slot, which gives the door its own back.
    Give(u32),
    Forget,
}

/// Pick and force bits for one door. `held` is the bits we took in layer 7,
/// `own_select`/`own_value` our slot, `others` the higher slots' masks.
fn pick_plan(
    desired: Option<bool>,
    held: Option<u32>,
    flags: u32,
    own_select: u32,
    own_value: u32,
    others: u32,
) -> PickAction {
    if let Some(taken) = held {
        // Only what our slot still holds off is ours to keep or release.
        let ours = taken & own_select & !own_value;
        if ours == 0 {
            return PickAction::Forget;
        }
        if desired == Some(true) {
            return PickAction::Keep;
        }
        return PickAction::Give(ours);
    }
    if desired != Some(true) {
        return PickAction::Keep;
    }
    let want = flags & PICK_BITS & !others & !own_select;
    if want == 0 {
        PickAction::Keep
    } else {
        PickAction::Take(want)
    }
}

fn pick_override(m: &Mod, id: u64, take: u32, give: u32) -> bool {
    let args = larp_mod_api::Args::new()
        .u64(id)
        .int(0)
        .uint(take)
        .uint(0)
        .uint(give);
    m.call(OVERRIDE, &args).is_some()
}
fn desired_lock(unlock_doors: bool, rule: Option<bool>, open_rule: Option<f32>) -> Option<bool> {
    if let Some(lock) = rule {
        Some(lock)
    } else if unlock_doors || open_rule.is_some() {
        Some(false)
    } else {
        None
    }
}

fn plan(
    held: Option<bool>,
    layer: Option<bool>,
    higher: bool,
    current: bool,
    desired: Option<bool>,
    explicit: bool,
) -> Action {
    if higher {
        return if held.is_some() && held == layer {
            Action::Release
        } else {
            Action::Forget
        };
    }
    if layer.is_some() && held != layer {
        // Someone else (or an earlier session) wrote our slot. An explicit
        // resource rule reasserts its state; passive `unlock_doors` yields.
        return match desired {
            Some(true) => Action::Reassert(true),
            Some(false) if explicit => Action::Reassert(false),
            _ => Action::Forget,
        };
    }
    let Some(desired) = desired else {
        return if held.is_some() && held == layer {
            Action::Release
        } else {
            Action::Forget
        };
    };
    if layer == Some(desired) {
        return Action::Keep;
    }
    if layer.is_none() && current == desired {
        return Action::Forget;
    }
    Action::Set(desired)
}

fn entries(bytes: &[u8]) -> impl Iterator<Item = (u64, usize)> + '_ {
    bytes
        .chunks_exact(0x110)
        .flat_map(|bucket| bucket[..16].iter().zip(bucket[16..].chunks_exact(16)))
        .filter_map(|(&control, pair)| {
            if control >= 128 {
                return None;
            }
            let id = u64::from_le_bytes(pair[..8].try_into().ok()?);
            let door = usize::from_le_bytes(pair[8..].try_into().ok()?);
            (id != 0 && id as u8 & 127 == control && (0x10000..0x8000_0000_0000).contains(&door))
                .then_some((id, door))
        })
}

#[derive(Debug, PartialEq)]
enum MovementOverride {
    Clear,
    /// A script-locked door the title lets swing: block its movement so the
    /// lock holds against players walking into it.
    Set,
    Release,
}

/// `held`: the movement override we hold on this door in layer 7, if any
/// (`true` when we set the flag, `false` when we cleared it).
/// `explicit`: whether a server resource explicitly manages this door
/// (`SetDoorLocked` or `SetDoorOpen`), as opposed to passive `unlock_doors`.
/// `own_mask` is layer 7's select mask (`+0x78`); `higher_mask` is the OR of
/// layers `8..=12` select masks.
fn movement_override(
    held: Option<bool>,
    desired: Option<bool>,
    explicit: bool,
    flags: u32,
    own_mask: u32,
    higher_mask: u32,
) -> Option<MovementOverride> {
    if higher_mask & OPEN_BLOCK != 0 {
        return held.map(|_| MovementOverride::Release);
    }
    if let Some(set) = held {
        // Kept while the rule still wants it: a set flag while locked, a cleared one while unlocked.
        return (desired != Some(set)).then_some(MovementOverride::Release);
    }
    let layer7_free = own_mask & OPEN_BLOCK == 0;
    if flags & OPEN_BLOCK != 0 && desired == Some(false) && (layer7_free || explicit) {
        return Some(MovementOverride::Clear);
    }
    (flags & OPEN_BLOCK == 0 && desired == Some(true) && (layer7_free || explicit))
        .then_some(MovementOverride::Set)
}

fn update_open_block(
    m: &Mod,
    held: &mut BTreeMap<u64, bool>,
    id: u64,
    door: usize,
    desired: Option<bool>,
    explicit: bool,
    data: &[u8; 0xa8],
    mut loaded: impl FnMut() -> bool,
) -> bool {
    let field = |offset: usize| u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap());
    let own_mask = field(0x78);
    let own_val = field(0x7c);
    let ours = held
        .get(&id)
        .copied()
        .filter(|&set| own_mask & OPEN_BLOCK != 0 && (own_val & OPEN_BLOCK != 0) == set);
    if ours.is_none() {
        held.remove(&id);
    }
    let higher_mask = (8..=12).fold(0, |mask, layer| mask | field(0x40 + layer * 8));
    match movement_override(ours, desired, explicit, field(0x34), own_mask, higher_mask) {
        Some(MovementOverride::Release) => {
            if open_block_override(m, id, false) {
                held.remove(&id);
            }
            true
        }
        Some(MovementOverride::Clear) if loaded() => {
            if open_block_override(m, id, true) && owns_movement_override(door, false) {
                held.insert(id, false);
            }
            true
        }
        Some(MovementOverride::Set) if loaded() => {
            if set_open_block_override(m, id) && owns_movement_override(door, true) {
                held.insert(id, true);
            }
            true
        }
        _ => false,
    }
}

/// Partition registry entries so doors with explicit rules or active overrides
/// are always processed ahead of rotating passive `unlock_doors` doors, while
/// rotating both buckets so failing writes cannot starve later doors.
fn partition_scan_doors(
    doors: Vec<(u64, usize)>,
    priority_cursor: &mut usize,
    scan_cursor: &mut usize,
    mut is_priority: impl FnMut(u64) -> bool,
) -> (Vec<(u64, usize)>, Vec<(u64, usize)>) {
    let mut priority = Vec::new();
    let mut ambient = Vec::new();
    for entry in doors {
        if is_priority(entry.0) {
            priority.push(entry);
        } else {
            ambient.push(entry);
        }
    }
    if !priority.is_empty() {
        let start = *priority_cursor % priority.len();
        priority.rotate_left(start);
        *priority_cursor = start;
    } else {
        *priority_cursor = 0;
    }
    if !ambient.is_empty() {
        let start = *scan_cursor % ambient.len();
        ambient.rotate_left(start);
        *scan_cursor = start;
    } else {
        *scan_cursor = 0;
    }
    (priority, ambient)
}

#[test]
fn door_policy_clears_movement_flags_without_overriding_resource_locks() {
    use MovementOverride::*;
    // Unlocked: the movement flag is cleared, unless a script layer holds it.
    assert_eq!(
        movement_override(None, Some(false), false, 0x01270000, 0, 0),
        Some(Clear)
    );
    assert_eq!(
        movement_override(None, Some(false), false, 0x01200000, 1, 0),
        Some(Clear)
    );
    assert_eq!(
        movement_override(None, Some(false), false, 0x01000000, 0, 0),
        None
    );
    assert_eq!(movement_override(None, None, false, OPEN_BLOCK, 0, 0), None);
    // Passive unlock_doors yields to layer 7 or higher layers.
    assert_eq!(
        movement_override(None, Some(false), false, OPEN_BLOCK, OPEN_BLOCK, 0),
        None
    );
    assert_eq!(
        movement_override(None, Some(false), false, OPEN_BLOCK, 0, OPEN_BLOCK),
        None
    );
    // Explicit resource unlock/open reclaims an orphaned layer-7 movement block
    // (for example left behind after a reload or physics re-stream), while still
    // respecting higher script layers 8..=12.
    assert_eq!(
        movement_override(None, Some(false), true, 0x01200000, OPEN_BLOCK, 0),
        Some(Clear)
    );
    assert_eq!(
        movement_override(None, Some(false), true, 0x01200000, OPEN_BLOCK, OPEN_BLOCK),
        None
    );
    // A cleared flag we hold is kept while unlocked, given back otherwise or if a higher layer takes over.
    assert_eq!(
        movement_override(Some(false), Some(false), false, 0, OPEN_BLOCK, 0),
        None
    );
    assert_eq!(
        movement_override(Some(false), Some(false), true, 0, OPEN_BLOCK, OPEN_BLOCK),
        Some(Release)
    );
    assert_eq!(
        movement_override(Some(false), Some(true), true, 0, OPEN_BLOCK, 0),
        Some(Release)
    );
    assert_eq!(
        movement_override(Some(false), None, false, 0, OPEN_BLOCK, 0),
        Some(Release)
    );
}

#[test]
fn door_policy_holds_script_locked_doors_shut() {
    use MovementOverride::*;
    // A locked door the title lets swing gets the movement flag set...
    assert_eq!(
        movement_override(None, Some(true), true, 0x01000001, 0, 0),
        Some(Set)
    );
    // ...but not when the title already blocks it, or a higher script layer holds the flag.
    assert_eq!(
        movement_override(None, Some(true), true, OPEN_BLOCK | 1, 0, 0),
        None
    );
    assert_eq!(
        movement_override(None, Some(true), false, 0x01000001, OPEN_BLOCK, 0),
        None
    );
    assert_eq!(
        movement_override(None, Some(true), true, 0x01000001, 0, OPEN_BLOCK),
        None
    );
    // Explicit lock reclaims an orphaned layer-7 clear when higher layers are free.
    assert_eq!(
        movement_override(None, Some(true), true, 0x01000001, OPEN_BLOCK, 0),
        Some(Set)
    );
    // No rule: left as the title has it.
    assert_eq!(movement_override(None, None, false, 0x01000001, 0, 0), None);
    // A set flag we hold is kept while locked, given back on unlock or when the rule goes.
    assert_eq!(
        movement_override(Some(true), Some(true), true, OPEN_BLOCK | 1, OPEN_BLOCK, 0),
        None
    );
    assert_eq!(
        movement_override(Some(true), Some(false), true, OPEN_BLOCK, OPEN_BLOCK, 0),
        Some(Release)
    );
    assert_eq!(
        movement_override(Some(true), None, false, OPEN_BLOCK, OPEN_BLOCK, 0),
        Some(Release)
    );
}

// A failed native must not change ownership or start a relock cooldown.
fn apply_lock(
    state: &mut Session,
    id: u64,
    action: Action,
    now: Instant,
    write: impl FnOnce(Option<bool>) -> bool,
) -> bool {
    let target = match action {
        Action::Set(lock) | Action::Reassert(lock) => Some(lock),
        Action::Release => None,
        Action::Keep | Action::Forget => return false,
    };
    if !write(target) {
        return false;
    }
    if let Some(lock) = target {
        state.held.insert(id, lock);
        if matches!(action, Action::Reassert(_)) {
            state.reasserted.insert(id, now);
        }
    } else {
        state.held.remove(&id);
    }
    true
}

#[test]
fn failed_door_writes_do_not_claim_or_release_ownership() {
    let mut state = Session::default();
    let now = Instant::now();
    assert!(!apply_lock(&mut state, 1, Action::Set(true), now, |_| {
        false
    }));
    assert!(!state.held.contains_key(&1));
    state.held.insert(2, false);
    assert!(!apply_lock(
        &mut state,
        2,
        Action::Reassert(true),
        now,
        |_| false
    ));
    assert!(!state.reasserted.contains_key(&2));
    assert!(!apply_lock(&mut state, 2, Action::Release, now, |_| false));
    assert_eq!(state.held.get(&2), Some(&false));
    assert!(apply_lock(
        &mut state,
        2,
        Action::Reassert(true),
        now,
        |v| v == Some(true)
    ));
    assert_eq!(state.held.get(&2), Some(&true));
    assert_eq!(state.reasserted.get(&2), Some(&now));
    assert!(apply_lock(&mut state, 2, Action::Release, now, |v| v.is_none()));
    assert!(!state.held.contains_key(&2));
}

fn scan(m: &Mod, state: &mut Session) -> Result<(), String> {
    let (base, physics, table, bytes) = registry()?;
    if !m.native_exists(OVERRIDE)
        || !pool::matches_code(
            0x3cd5ff0,
            &[0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x83, 0x79, 0x10, 0],
        )
    {
        return Err("unsupported override native".into());
    }
    if pointer(base + 0x7c22888) != Some(table)
        || word(base + 0x7c22880) != Some((bytes.len() / 0x110) as u32)
        || pointer(base + 0xabbe2e8) != Some(physics)
    {
        return Err("registry changed".into());
    }
    let can_open = if state.open_rules.is_empty() {
        false
    } else if open_natives_supported(m) {
        true
    } else {
        if !state.open_unsupported_logged {
            state.open_unsupported_logged = true;
            m.log("doors: door movement natives unavailable for this game build");
        }
        false
    };
    if !state.pending_release.is_empty() {
        state.pending_release.adopt_into(
            &mut state.held,
            &mut state.picks_held,
            &mut state.open_block_held,
        );
    }
    const SCAN_LIMIT: usize = 16;
    const PRIORITY_LIMIT: usize = 12;
    let mut changes = 0;
    let mut outcome = Ok(());
    let mut seen = std::collections::BTreeSet::new();
    let (priority_doors, ambient_doors) = partition_scan_doors(
        entries(&bytes).collect(),
        &mut state.priority_cursor,
        &mut state.scan_cursor,
        |id| {
            state.rules.contains_key(&id)
                || state.open_rules.contains_key(&id)
                || state.held.contains_key(&id)
                || state.picks_held.contains_key(&id)
                || state.open_block_held.contains_key(&id)
                || state.open_applied.contains_key(&id)
        },
    );
    let priority_limit = if ambient_doors.is_empty() {
        SCAN_LIMIT
    } else {
        PRIORITY_LIMIT
    };
    let mut priority_capped = false;
    let mut completed_all = true;
    let ordered = priority_doors
        .into_iter()
        .enumerate()
        .map(|(offset, entry)| (true, offset, entry))
        .chain(
            ambient_doors
                .into_iter()
                .enumerate()
                .map(|(offset, entry)| (false, offset, entry)),
        );
    for (is_priority, offset, (id, door)) in ordered {
        if is_priority && priority_capped {
            continue;
        }
        if state.held.contains_key(&id)
            || state.picks_held.contains_key(&id)
            || state.open_block_held.contains_key(&id)
            || state.open_applied.contains_key(&id)
        {
            seen.insert(id);
        }
        // Read flags and override masks together. Resolve physics only for changes.
        let Some(data) = read::<0xa8>(door) else {
            continue;
        };
        if data[..8] != (base + 0x633f2b0).to_le_bytes() || data[16..24] != id.to_le_bytes() {
            continue;
        }
        let flags = u32::from_le_bytes(data[52..56].try_into().unwrap());
        let layer = (data[0x78] & 1 != 0).then_some(data[0x7c] & 1 != 0);
        let higher = (8..=12).any(|i| data[0x40 + i * 8] & 1 != 0);
        let rule = state.rules.get(&id).copied();
        let open_rule = state.open_rules.get(&id).copied();
        let explicit = rule.is_some() || open_rule.is_some();
        let desired = desired_lock(state.unlock, rule, open_rule);
        // Without `unlock_doors` only doors with an active rule — or an
        // override we still hold that now needs releasing — are visited.
        if desired.is_none()
            && !state.held.contains_key(&id)
            && !state.picks_held.contains_key(&id)
            && !state.open_block_held.contains_key(&id)
            && !state.open_applied.contains_key(&id)
        {
            continue;
        }
        let mut loaded_cache = None;
        let mut loaded = || {
            *loaded_cache.get_or_insert_with(|| {
                position(base, physics, door, id).is_some()
                    && object::door_system_get_is_physics_loaded(m, id) == Some(true)
            })
        };
        // Record one write against the per-scan budget. Returns `Some(true)` to
        // end the whole scan now, `Some(false)` to yield the rest of the priority
        // bucket to ambient doors, or `None` to keep processing this door.
        let mut charge = |priority_cursor: &mut usize, scan_cursor: &mut usize| -> Option<bool> {
            changes += 1;
            if is_priority {
                if changes >= priority_limit {
                    *priority_cursor += offset + 1;
                    completed_all = false;
                    if changes >= SCAN_LIMIT {
                        return Some(true);
                    }
                    priority_capped = true;
                    return Some(false);
                }
            } else if changes >= SCAN_LIMIT {
                *scan_cursor += offset + 1;
                return Some(true);
            }
            None
        };
        // Work from the same door snapshot and charge all writes against the scan limit.
        // A lock rule yields the movement flag override as well as setting the lock bit.
        if update_open_block(
            m,
            &mut state.open_block_held,
            id,
            door,
            desired,
            explicit,
            &data,
            &mut loaded,
        ) {
            if state.open_block_held.contains_key(&id) {
                seen.insert(id);
            }
            match charge(&mut state.priority_cursor, &mut state.scan_cursor) {
                Some(true) => return outcome,
                Some(false) => continue,
                None => {}
            }
        }
        let field = |offset: usize| u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap());
        let others = (8..=12).fold(0, |mask, layer| mask | field(0x40 + layer * 8));
        let picks = pick_plan(
            desired,
            state.picks_held.get(&id).copied(),
            flags,
            field(0x78),
            field(0x7c),
            others,
        );
        let mut picks_changed = false;
        match picks {
            PickAction::Keep => {}
            PickAction::Forget => {
                state.picks_held.remove(&id);
            }
            PickAction::Give(bits) => {
                if pick_override(m, id, 0, bits) {
                    state.picks_held.remove(&id);
                }
                picks_changed = true;
            }
            PickAction::Take(bits) if loaded() => {
                pick_override(m, id, bits, 0);
                picks_changed = true;
                let took = word(door + 0x78).is_some_and(|s| s & bits == bits)
                    && word(door + 0x7c).is_some_and(|v| v & bits == 0);
                if took {
                    state.picks_held.insert(id, bits);
                    seen.insert(id);
                } else if state.logged.insert(id) {
                    m.log(&format!(
                        "doors: {id:016x} kept its pick/force bits {bits:04x}; the lock is still re-set if picked"
                    ));
                }
            }
            PickAction::Take(_) => {}
        }
        if picks_changed {
            match charge(&mut state.priority_cursor, &mut state.scan_cursor) {
                Some(true) => return outcome,
                Some(false) => continue,
                None => {}
            }
        }
        let action = plan(
            state.held.get(&id).copied(),
            layer,
            higher,
            state_bit(flags),
            desired,
            explicit,
        );
        match action {
            Action::Forget => {
                state.held.remove(&id);
            }
            Action::Keep => {}
            Action::Set(_) | Action::Reassert(_) | Action::Release => {
                let now = Instant::now();
                let reassert = matches!(action, Action::Reassert(_));
                if reassert && !reassert_due(state.reasserted.get(&id).copied(), now) {
                    continue;
                }
                if !loaded() {
                    continue;
                }
                let ok = apply_lock(state, id, action, now, |want| change(m, id, want));
                if !ok {
                    // Report the failure, but let other doors run. Failed attempts
                    // use the same budget and advance the same cursors as successes.
                    outcome = Err("override call failed".into());
                } else if let Some(&want) = state.held.get(&id) {
                    seen.insert(id);
                    if reassert && layer == Some(!want) && state.logged.insert(id) {
                        let verb = if want { "unlocked" } else { "locked" };
                        let restored = if want { "locked" } else { "unlocked" };
                        m.log(&format!(
                            "doors: the game {verb} {id:016x} under a script rule; {restored} it again"
                        ));
                    }
                }
                match charge(&mut state.priority_cursor, &mut state.scan_cursor) {
                    Some(true) => return outcome,
                    Some(false) => continue,
                    None if !ok => continue,
                    None => {}
                }
            }
        }
        if rule == Some(true) || open_rule.is_none() {
            state.open_applied.remove(&id);
            continue;
        }
        if !can_open {
            continue;
        }
        if pointer(door) != Some(base + 0x633f2b0) || read(door + 16) != Some(id.to_le_bytes()) {
            continue;
        }
        let (Some(handle), Some(after_flags)) = (word(door + 0x2c), word(door + 0x34)) else {
            continue;
        };
        match open_ratio_plan(
            rule,
            open_rule,
            state.open_applied.get(&id).copied(),
            handle,
            after_flags,
        ) {
            OpenAction::Forget => {
                state.open_applied.remove(&id);
            }
            OpenAction::Keep => {
                seen.insert(id);
            }
            OpenAction::Apply(want) => {
                if !loaded() {
                    continue;
                }
                if set_door_ratio(m, id, want) {
                    state.open_applied.insert(id, (handle, want));
                    seen.insert(id);
                }
                match charge(&mut state.priority_cursor, &mut state.scan_cursor) {
                    Some(true) => return outcome,
                    Some(false) => continue,
                    None => {}
                }
            }
        }
    }
    if completed_all {
        state.held.retain(|id, _| seen.contains(id));
        state.picks_held.retain(|id, _| seen.contains(id));
        state.reasserted.retain(|id, _| seen.contains(id));
        state.open_block_held.retain(|id, _| seen.contains(id));
        state.open_applied.retain(|id, _| seen.contains(id));
    }
    outcome
}

fn drain_pending_release(m: &Mod, pending: &mut PendingRelease) {
    if pending.is_empty() {
        return;
    }
    if !overrides_supported(m) {
        if !pending.logged_failure {
            m.log("doors: override native unavailable on release; dropping pending restores");
        }
        pending.clear();
        return;
    }
    let Ok((base, _, _, bytes)) = registry() else {
        if !pending.logged_failure {
            pending.logged_failure = true;
            m.log("doors: registry unavailable on release; will retry");
        }
        if let Some((held, picks, open_block)) = pending.finish_attempt() {
            m.log(&format!(
                "doors: gave up releasing {held} lock, {picks} pick, {open_block} movement overrides after {RESTORE_TRIES} tries"
            ));
        }
        return;
    };
    for (id, door) in entries(&bytes) {
        let layer = || {
            if pointer(door) != Some(base + 0x633f2b0)
                || read(door + 0x10) != Some(id.to_le_bytes())
            {
                return None;
            }
            Some((word(door + 0x78)?, word(door + 0x7c)?))
        };
        let complete = pending.release_door(id, layer, |mask| match mask {
            OPEN_BLOCK => open_block_override(m, id, false),
            1 => change(m, id, None),
            bits => pick_override(m, id, 0, bits),
        });
        if !complete && !pending.logged_failure {
            pending.logged_failure = true;
            m.log(&format!("doors: could not restore {id:016x}; will retry"));
        }
        if pending.is_empty() {
            break;
        }
    }
    if let Some((held, picks, open_block)) = pending.finish_attempt() {
        m.log(&format!(
            "doors: gave up releasing {held} lock, {picks} pick, {open_block} movement overrides after {RESTORE_TRIES} tries"
        ));
    }
}

fn retry_pending(m: &Mod, pending: &mut PendingRelease) {
    if pending.is_empty() {
        return;
    }
    if pending
        .last_attempt
        .is_some_and(|last| last.elapsed() < Duration::from_millis(500))
    {
        return;
    }
    pending.last_attempt = Some(Instant::now());
    drain_pending_release(m, pending);
}

fn release(m: &Mod, state: &mut Session) {
    if let Some(trial) = state.open_trial.take() {
        release_open_trial(m, &trial);
    }
    state.open_applied.clear();
    state.open_unsupported_logged = false;
    state.reasserted.clear();
    state.logged.clear();
    state
        .pending_release
        .held
        .extend(std::mem::take(&mut state.held));
    state
        .pending_release
        .picks
        .extend(std::mem::take(&mut state.picks_held));
    state
        .pending_release
        .open_block
        .extend(std::mem::take(&mut state.open_block_held));
    if !state.pending_release.is_empty() {
        state.pending_release.attempts = 0;
        state.pending_release.logged_failure = false;
        drain_pending_release(m, &mut state.pending_release);
        state.pending_release.last_attempt = Some(Instant::now());
    }
    state.last = None;
    state.error = None;
    state.priority_cursor = 0;
    state.scan_cursor = 0;
}

/// Retries releasing any layer-7 overrides left behind when disconnect ran
/// while the door registry or native call was unavailable.
pub fn retry_restore(m: &Mod) {
    let mut state = STATE.lock().unwrap();
    retry_pending(m, &mut state.pending_release);
}

pub fn disconnected(m: &Mod) {
    let mut state = STATE.lock().unwrap();
    release(m, &mut state);
    state.rules.clear();
    state.open_rules.clear();
}

pub fn tick(m: &Mod, empty: bool, unlock: bool) {
    let mut state = STATE.lock().unwrap();
    state.unlock = unlock;
    if !empty {
        if state.last.is_some() || state.open_trial.is_some() {
            release(m, &mut state);
        } else {
            retry_pending(m, &mut state.pending_release);
        }
        return;
    }
    if state
        .last
        .is_some_and(|last| last.elapsed() < Duration::from_millis(500))
    {
        return;
    }
    if state.last.is_none() {
        m.log("doors: empty-world door policy active")
    }
    if let Some(trial) = state.open_trial.as_mut()
        && !trial.reported
        && trial.started.elapsed() >= Duration::from_millis(700)
    {
        trial.reported = true;
        for door in &trial.doors {
            let closed = object::is_door_closed(m, door.id);
            m.log(&format!(
                "dooropen: {} after movement request closed={closed:?}",
                format_args!("{:016X}", door.id)
            ));
        }
    }
    if state
        .open_trial
        .as_ref()
        .is_some_and(|trial| trial.started.elapsed() >= DOOR_OPEN_TEST_DURATION)
        && let Some(trial) = state.open_trial.take()
    {
        release_open_trial(m, &trial);
    }

    state.last = Some(Instant::now());
    let error = scan(m, &mut state).err();
    if error != state.error {
        if let Some(e) = &error {
            m.log(&format!("doors: {e}"))
        }
        state.error = error;
    }
}

#[test]
fn door_policy_transitions() {
    use Action::*;
    assert_eq!(
        plan(None, None, false, true, Some(false), false),
        Set(false)
    );
    assert_eq!(plan(None, None, false, false, Some(false), false), Forget);
    assert_eq!(
        plan(Some(false), Some(false), false, false, Some(true), true),
        Set(true)
    );
    assert_eq!(
        plan(Some(true), Some(true), false, true, Some(false), true),
        Set(false)
    );
    assert_eq!(
        plan(Some(false), Some(false), false, false, Some(false), false),
        Keep
    );
    assert_eq!(
        plan(None, Some(true), false, true, Some(false), false),
        Forget
    );
    assert_eq!(
        plan(None, Some(true), false, true, Some(false), true),
        Reassert(false)
    );
    assert_eq!(
        plan(Some(false), Some(false), true, true, Some(false), true),
        Release
    );
    assert_eq!(
        plan(Some(false), None, false, true, Some(false), false),
        Set(false)
    );
    // Releasing the last rule when `unlock_doors = false` restores the game's lock state.
    assert_eq!(
        plan(Some(false), Some(false), false, false, None, false),
        Release
    );
    assert_eq!(
        plan(Some(true), Some(true), false, true, None, false),
        Release
    );
    assert_eq!(plan(Some(false), None, false, true, None, false), Forget);
    assert_eq!(plan(None, Some(false), false, false, None, false), Forget);
}

#[test]
fn a_script_lock_holds_when_the_game_clears_it() {
    use Action::*;
    // Locked by a script, then the snap gun wrote "unlocked" into our slot:
    // lock it again instead of forgetting the door.
    assert_eq!(
        plan(Some(true), Some(false), false, false, Some(true), true),
        Reassert(true)
    );
    // After an old build forgot it, the next scan still locks it again.
    assert_eq!(
        plan(None, Some(false), false, false, Some(true), true),
        Reassert(true)
    );
    // A higher game layer still wins, as before.
    assert_eq!(
        plan(Some(true), Some(false), true, false, Some(true), true),
        Forget
    );
    // Passive unlock_doors lets the game keep its layer-7 value; explicit unlock reclaims it.
    assert_eq!(
        plan(Some(false), Some(true), false, true, Some(false), false),
        Forget
    );
    assert_eq!(
        plan(Some(false), Some(true), false, true, Some(false), true),
        Reassert(false)
    );
    assert_eq!(
        plan(Some(true), Some(false), false, false, None, false),
        Forget
    );
    // Relocks are spaced out so we don't fight the game every scan.
    let now = Instant::now();
    assert!(reassert_due(None, now));
    assert!(!reassert_due(Some(now), now + Duration::from_millis(500)));
    assert!(reassert_due(Some(now), now + REASSERT_EVERY));
}

#[test]
fn script_locks_hold_pick_bits_off_and_give_them_back() {
    use PickAction::*;
    // The issue's street door: lock bit, pick and force bits.
    let flags = 0x01001fc3;
    assert_eq!(pick_plan(Some(true), None, flags, 1, 1, 0), Take(0x1fc2));
    // A door with only the pick bit, and one with neither.
    assert_eq!(
        pick_plan(Some(true), None, 0x01001001, 1, 1, 0),
        Take(0x1000)
    );
    assert_eq!(pick_plan(Some(true), None, 0x01070000, 1, 1, 0), Keep);
    // Bits a higher layer or our slot already selects aren't taken.
    assert_eq!(
        pick_plan(Some(true), None, flags, 1, 1, 0x1000),
        Take(0x0fc2)
    );
    assert_eq!(
        pick_plan(Some(true), None, flags, 0x1001, 1, 0),
        Take(0x0fc2)
    );
    // Held while locked — persists across physics handle changes as long as layer 7 still holds it.
    let held = Some(0x1fc2);
    assert_eq!(pick_plan(Some(true), held, 0x01000001, 0x1fc3, 1, 0), Keep);
    // Unlocked or rule gone: exactly the bits we took go back.
    assert_eq!(
        pick_plan(Some(false), held, 0x01000000, 0x1fc3, 0, 0),
        Give(0x1fc2)
    );
    assert_eq!(
        pick_plan(None, held, 0x01000000, 0x1fc3, 0, 0),
        Give(0x1fc2)
    );
    // Someone else rewrote part of our slot: only what's still ours.
    assert_eq!(
        pick_plan(None, held, 0x01000000, 0x1fc3, 0x0fc2, 0),
        Give(0x1000)
    );
    // Layer 7 cleared on a fresh load: nothing left of ours to release.
    assert_eq!(pick_plan(None, held, flags, 0, 0, 0), Forget);
    // Doors no script locked are never touched.
    assert_eq!(pick_plan(None, None, flags, 0, 0, 0), Keep);
    assert_eq!(pick_plan(Some(false), None, flags, 1, 0, 0), Keep);
}

#[test]
fn priority_doors_scan_before_rotating_ambient_doors() {
    let doors: Vec<(u64, usize)> = (1..=6).map(|id| (id, id as usize * 0x100)).collect();
    let mut priority_cursor = 0;
    let mut cursor = 2;
    let (priority, ambient) =
        partition_scan_doors(doors, &mut priority_cursor, &mut cursor, |id| {
            id == 2 || id == 5
        });
    assert_eq!(priority, vec![(2, 0x200), (5, 0x500)]);
    // Remaining ambient doors [1, 3, 4, 6] rotated left by 2 -> [4, 6, 1, 3].
    assert_eq!(
        ambient,
        vec![(4, 0x400), (6, 0x600), (1, 0x100), (3, 0x300)]
    );
    assert_eq!(priority_cursor, 0);
    assert_eq!(cursor, 2);

    // More than 16 priority doors rotate cleanly across consecutive scans, even with no ambient doors.
    let many: Vec<(u64, usize)> = (1..=20).map(|id| (id, id as usize * 0x100)).collect();
    let mut pcur = 12;
    let mut acur = 3;
    let (p2, a2) = partition_scan_doors(many, &mut pcur, &mut acur, |_| true);
    assert!(a2.is_empty());
    assert_eq!(acur, 0);
    assert_eq!(pcur, 12);
    assert_eq!(p2[0].0, 13);
    assert_eq!(p2[7].0, 20);
    assert_eq!(p2[8].0, 1);
}

#[test]
fn pending_restore_waits_for_readable_flags_and_checks_each_write() {
    let mut queue = PendingRelease::default();
    queue.held.insert(17, true);
    queue.open_block.insert(17, true);
    queue.picks.insert(17, 0x1000);
    assert!(!queue.release_door(17, || None, |_| panic!("unknown ownership")));
    let ours = (OPEN_BLOCK | 0x1001, OPEN_BLOCK | 1);
    let mut layers = [ours, (0x1001, 1), (1, 0)].into_iter();
    let mut writes = Vec::new();
    assert!(!queue.release_door(
        17,
        || layers.next(),
        |mask| {
            writes.push(mask);
            mask != 0x1000
        }
    ));
    // The lock changed owners between calls. Only the failed pick release remains.
    assert_eq!(writes, [OPEN_BLOCK, 0x1000]);
    assert!(queue.held.is_empty() && queue.open_block.is_empty());
    assert_eq!(queue.picks.get(&17), Some(&0x1000));
    assert!(queue.release_door(17, || Some((0x1000, 0)), |mask| mask == 0x1000));
    assert!(queue.is_empty());
}

#[test]
fn pending_release_caps_retries_and_adopts_on_reconnect() {
    let mut pending = PendingRelease::default();
    pending.held.insert(0x11, true);
    pending.picks.insert(0x22, 0x1000);
    pending.open_block.insert(0x33, true);
    for _ in 0..(RESTORE_TRIES - 1) {
        assert_eq!(pending.finish_attempt(), None);
        assert!(!pending.is_empty());
    }
    assert_eq!(pending.finish_attempt(), Some((1, 1, 1)));
    assert!(pending.is_empty());
    assert_eq!(pending.attempts, 0);

    // Reconnecting before retries finish hands pending overrides back to active tracking
    // without overwriting entries already tracked by the new session.
    pending.held.insert(0x11, true);
    pending.held.insert(0x44, false);
    pending.picks.insert(0x22, 0x1000);
    pending.open_block.insert(0x33, true);
    let mut held = BTreeMap::from([(0x11, false)]);
    let mut picks = BTreeMap::new();
    let mut open_block = BTreeMap::new();
    pending.adopt_into(&mut held, &mut picks, &mut open_block);
    assert!(pending.is_empty());
    assert_eq!(held.get(&0x11), Some(&false));
    assert_eq!(held.get(&0x44), Some(&false));
    assert_eq!(picks.get(&0x22), Some(&0x1000));
    assert_eq!(open_block.get(&0x33), Some(&true));
}

#[test]
fn desired_lock_releases_unmanaged_doors_when_unlock_doors_is_off() {
    assert_eq!(desired_lock(false, None, None), None);
    assert_eq!(desired_lock(false, None, Some(0.0)), Some(false));
    assert_eq!(desired_lock(false, Some(true), Some(1.0)), Some(true));
    assert_eq!(desired_lock(false, Some(false), None), Some(false));
    assert_eq!(desired_lock(true, None, None), Some(false));
    assert_eq!(desired_lock(true, Some(true), None), Some(true));
}

#[test]
fn door_snapshot_requires_exact_ids_and_booleans() {
    use serde_json::json;
    assert_eq!(
        decode(&[json!({"ffffffffffffffff":true})]).unwrap()[&u64::MAX],
        true
    );
    assert!(decode(&[json!({"6812ab5a722ab8ad":1})]).is_none());
    assert!(decode(&[json!({"invalid":true})]).is_none());
    assert!(decode(&[json!({})]).unwrap().is_empty());
}

#[test]
fn door_open_snapshot_requires_exact_ids_and_bounded_ratios() {
    use serde_json::json;
    let parsed = decode_open(&[json!({
        "ffffffffffffffff": 1,
        "6812ab5a722ab8ad": -0.5,
        "0000000000000001": -0.0,
    })])
    .unwrap();
    assert_eq!(parsed[&u64::MAX], 1.0);
    assert_eq!(parsed[&0x6812ab5a722ab8ad], -0.5);
    assert_eq!(parsed[&1], 0.0);
    assert!(!parsed[&1].is_sign_negative());
    assert!(decode_open(&[json!({})]).unwrap().is_empty());

    assert!(decode_open(&[json!({"6812ab5a722ab8ad": true})]).is_none());
    assert!(decode_open(&[json!({"6812ab5a722ab8ad": "1"})]).is_none());
    assert!(decode_open(&[json!({"6812ab5a722ab8ad": 1.5})]).is_none());
    assert!(decode_open(&[json!({"6812ab5a722ab8ad": -1.01})]).is_none());
    assert!(decode_open(&[json!({"0000000000000000": 1.0})]).is_none());
    assert!(decode_open(&[json!({"invalid": 1.0})]).is_none());
    assert!(decode_open(&[json!(1.0)]).is_none());

    let mut too_many = serde_json::Map::new();
    for i in 1..=257_u64 {
        too_many.insert(format!("{i:016x}"), json!(1.0));
    }
    assert!(decode_open(&[serde_json::Value::Object(too_many)]).is_none());
}

#[test]
fn door_open_plan_respects_lock_dedupes_and_reapplies_on_new_handle() {
    use OpenAction::*;
    // Explicit lock always takes precedence over an open ratio.
    assert_eq!(open_ratio_plan(Some(true), Some(1.0), None, 7, 0), Forget);
    // Cleared open rule forgets applied state.
    assert_eq!(
        open_ratio_plan(Some(false), None, Some((7, 1.0)), 7, 0),
        Forget
    );
    // Still locked or movement-blocked: wait/forget until clear.
    assert_eq!(
        open_ratio_plan(None, Some(1.0), Some((7, 1.0)), 7, 0x01000001),
        Forget
    );
    assert_eq!(
        open_ratio_plan(None, Some(1.0), None, 7, OPEN_BLOCK),
        Forget
    );
    assert_eq!(
        open_ratio_plan(None, Some(1.0), None, 7, 0x00100000),
        Forget
    );
    assert_eq!(
        open_ratio_plan(None, Some(1.0), None, 7, 0x00080000),
        Forget
    );
    // Unlocked and unblocked: applies once, then keeps for same handle + ratio.
    assert_eq!(open_ratio_plan(None, Some(1.0), None, 7, 0), Apply(1.0));
    assert_eq!(
        open_ratio_plan(None, Some(1.0), Some((7, 1.0)), 7, 0),
        Keep
    );
    // Ratio change re-applies.
    assert_eq!(
        open_ratio_plan(None, Some(0.0), Some((7, 1.0)), 7, 0),
        Apply(0.0)
    );
    // New physics handle (re-streamed door) re-applies the same ratio.
    assert_eq!(
        open_ratio_plan(None, Some(1.0), Some((7, 1.0)), 8, 0),
        Apply(1.0)
    );
}
