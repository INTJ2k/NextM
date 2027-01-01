//! Level-switch distances of a model of its own key with levels: its drawable keeps, at +0x70, the
//! distance (m) up to which each of its four levels is drawn (live 2026-12-21: template
//! 0xdff5922bb7bdffa2 reads 3.58, 5.05, 7.14, 9998). A copy keeps its template's, made for the
//! template's size; the server sends ones for the model (scaled to its size, or the model file's
//! own), and the copy's drawable gets them once it is fitted and before it has an object. Never a
//! stock model's: only keys of our own.
//!
//! So does how far its objects are drawn: the model info's +0x3C (the box's fourth lane), which
//! an object copies, as whole metres, into its own +0x88 when it is made (sub_1411B9870,
//! sub_140C93010: `cvttss2si eax, [info+3Ch]; mov [entity+88h], ax`; GET_ENTITY_LOD_DIST reads
//! that word back). The template's is made for its size: a copy of 0xdff5 was gone past ~60 m.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

/// Where the distances are in a drawable.
pub(super) const AT: usize = 0x70;
/// The nearest and farthest a level may switch (m), as the server checks them.
const RANGE: (f32, f32) = (0.5, 5999.);

/// Distances a game can use: finite, in [`RANGE`], each farther than the one before.
pub(super) fn ok(s: &[f32; 3]) -> bool {
    s.iter().all(|d| d.is_finite() && (RANGE.0..=RANGE.1).contains(d)) && s[0] < s[1] && s[1] < s[2]
}

/// Per key: the distances the server sent, and what became of them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Row {
    pub want: [f32; 3],
    pub state: State,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum State {
    /// Not fitted yet (or not since it last loaded).
    Waiting,
    /// In its drawable: the template's were these.
    Written { were: [f32; 3] },
    /// Not written: why.
    Refused(&'static str),
}

static ROWS: Mutex<Option<HashMap<u64, Row>>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut HashMap<u64, Row>) -> T) -> T {
    f(ROWS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

/// The server sent `want` for `key` (checked: [`ok`]).
pub(super) fn want(key: u64, want: [f32; 3]) {
    with(|rows| {
        let row = rows.entry(key).or_insert(Row { want, state: State::Waiting });
        if row.want != want { *row = Row { want, state: State::Waiting }; }
    });
}

pub(super) fn wanted(key: u64) -> Option<[f32; 3]> {
    with(|rows| rows.get(&key).map(|r| r.want))
}

pub(super) fn row(key: u64) -> Option<Row> {
    with(|rows| rows.get(&key).copied())
}

/// Writes `want` into drawable `d`'s distances (levels 0..2; level 3's stays), after
/// `writable` says the bytes may be written. Only over a list that reads as distances: finite,
/// the first above 0, rising. Whether it changed anything; the row says what happened.
pub(super) fn write(key: u64, d: usize, want: [f32; 3], writable: &mut dyn FnMut(usize, usize) -> bool) -> Result<bool, &'static str> {
    let outcome = write_at(d + AT, want, writable);
    with(|rows| {
        if let Some(row) = rows.get_mut(&key).filter(|r| r.want == want) {
            row.state = match outcome {
                Ok((_, were)) => State::Written { were },
                Err(why) => State::Refused(why),
            };
        }
    });
    outcome.map(|(changed, _)| changed)
}

fn write_at(at: usize, want: [f32; 3], writable: &mut dyn FnMut(usize, usize) -> bool) -> Result<(bool, [f32; 3]), &'static str> {
    let old = super::bounds::get::<[f32; 4]>(at).ok_or("its distances unreadable")?;
    if !(old.iter().all(|d| d.is_finite()) && old[0] > 0. && old.windows(2).all(|w| w[0] <= w[1])) {
        return Err("no distances where they are kept");
    }
    let were = [old[0], old[1], old[2]];
    if were == want { return Ok((false, were)); }
    if !ok(&want) || want[2] > old[3] { return Err("distances past its last level's"); }
    if !writable(at, 12) { return Err("its distances not writable"); }
    // SAFETY: readable and writable, checked above.
    unsafe {
        for (i, v) in want.iter().enumerate() {
            ((at + 4 * i) as *mut f32).write_unaligned(*v);
        }
    }
    Ok((true, were))
}

/// For `models levels`: what the key's distances are to be and what became of them.
pub(super) fn text(row: Option<Row>) -> String {
    let Some(Row { want, state }) = row else { return String::new() };
    let state = match state {
        State::Waiting => "not written yet".to_owned(),
        State::Written { were } => format!("written (were {}, {}, {})", were[0], were[1], were[2]),
        State::Refused(why) => format!("not written: {why}"),
    };
    format!(" | switch {}, {}, {}: {state}", want[0], want[1], want[2])
}

/// What one key of a resource's model files asks: its switch distances and its draw distance.
pub(super) type Want = (Option<[f32; 3]>, Option<f32>);
/// A resource's asks, by key.
pub(super) type Wants = HashMap<u64, Want>;

/// Per running resource: what its last read model files ask. The rows above hold only keys some
/// resource here asks for, so they live as long as the resources do (a row per key, as many as
/// the game's model store holds), and no resource's start, refresh or stop touches another's.
static OWNED: Mutex<BTreeMap<String, Wants>> = Mutex::new(BTreeMap::new());

/// `owner`'s model files were read and taken up: what they ask replaces what it asked before.
pub(super) fn take(owner: &str, wants: Wants) {
    let mut owned = OWNED.lock().unwrap_or_else(|e| e.into_inner());
    let old = owned.remove(owner).unwrap_or_default();
    let gone: Vec<(u64, bool)> = old.iter()
        .flat_map(|(&k, w)| [(k, true, w.0.is_some()), (k, false, w.1.is_some())])
        .filter(|&(k, switch, had)| had && wants.get(&k).is_none_or(|w| if switch { w.0.is_none() } else { w.1.is_none() }))
        .map(|(k, switch, _)| (k, switch)).collect();
    // Its own asks win for its keys (as before, the latest read's).
    for (&key, &(s, d)) in &wants {
        if let Some(s) = s { want(key, s); }
        if let Some(d) = d { want_draw(key, d); }
    }
    if !wants.is_empty() { owned.insert(owner.to_owned(), wants); }
    settle(&owned, gone);
}

/// `owner` stopped (`None`: the player left): what it asked goes, unless another still asks it.
pub(super) fn retire(owner: Option<&str>) {
    let mut owned = OWNED.lock().unwrap_or_else(|e| e.into_inner());
    let Some(owner) = owner else {
        owned.clear();
        with(|rows| rows.clear());
        with_draws(|rows| rows.clear());
        return;
    };
    let gone = owned.remove(owner).unwrap_or_default().into_iter()
        .flat_map(|(k, w)| [(k, true, w.0.is_some()), (k, false, w.1.is_some())])
        .filter(|&(_, _, had)| had).map(|(k, switch, _)| (k, switch)).collect();
    settle(&owned, gone);
}

/// Asks no longer made by the resource that made them (key, whether its switch distances or its
/// draw distance): each keeps another resource's ask (the first by name), or goes.
fn settle(owned: &BTreeMap<String, Wants>, gone: Vec<(u64, bool)>) {
    for (key, switch) in gone {
        let mut asks = owned.values().filter_map(|w| w.get(&key));
        if switch {
            match asks.find_map(|w| w.0) {
                Some(s) => want(key, s),
                None => { with(|rows| rows.remove(&key)); }
            }
        } else {
            match asks.find_map(|w| w.1) {
                Some(d) => want_draw(key, d),
                None => { with_draws(|rows| rows.remove(&key)); }
            }
        }
    }
}

/// Where an info keeps how far its objects are drawn.
pub(super) const DRAW_AT: usize = 0x3C;
/// The farthest the server sends (m).
const DRAW_MOST: f32 = 6000.;

/// Per key: the draw distance the server sent, and what became of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct DrawRow {
    pub want: f32,
    pub state: DrawState,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum DrawState {
    Waiting,
    /// In its info: the template's was this.
    Written { was: f32 },
    Refused(&'static str),
}

static DRAWS: Mutex<Option<HashMap<u64, DrawRow>>> = Mutex::new(None);

fn with_draws<T>(f: impl FnOnce(&mut HashMap<u64, DrawRow>) -> T) -> T {
    f(DRAWS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

/// A draw distance a game can use, past the last of `switch` when there are any in the whole
/// metres an object keeps of it.
pub(super) fn draw_ok(draw: f32, switch: Option<&[f32; 3]>) -> bool {
    draw.is_finite() && (1.0..=DRAW_MOST).contains(&draw) && switch.is_none_or(|s| draw.floor() > s[2])
}

/// The server sent `want` as `key`'s draw distance (checked: [`draw_ok`]).
pub(super) fn want_draw(key: u64, want: f32) {
    with_draws(|rows| {
        let row = rows.entry(key).or_insert(DrawRow { want, state: DrawState::Waiting });
        if row.want != want { *row = DrawRow { want, state: DrawState::Waiting }; }
    });
}

pub(super) fn wanted_draw(key: u64) -> Option<f32> {
    with_draws(|rows| rows.get(&key).map(|r| r.want))
}

pub(super) fn draw_row(key: u64) -> Option<DrawRow> {
    with_draws(|rows| rows.get(&key).copied())
}

/// Writes `want` as info `info`'s draw distance, after `writable` says the bytes may be written,
/// over a value that reads as one (finite, above 0, at most 65535). Whether it changed.
pub(super) fn write_draw(key: u64, info: usize, want: f32, writable: &mut dyn FnMut(usize, usize) -> bool) -> Result<bool, &'static str> {
    let outcome = write_draw_at(info + DRAW_AT, want, writable);
    with_draws(|rows| {
        if let Some(row) = rows.get_mut(&key).filter(|r| r.want == want) {
            row.state = match outcome {
                Ok((_, was)) => DrawState::Written { was },
                Err(why) => DrawState::Refused(why),
            };
        }
    });
    outcome.map(|(changed, _)| changed)
}

fn write_draw_at(at: usize, want: f32, writable: &mut dyn FnMut(usize, usize) -> bool) -> Result<(bool, f32), &'static str> {
    let was = super::bounds::get::<f32>(at).ok_or("its draw distance unreadable")?;
    if !(was.is_finite() && was > 0. && was <= 65535.) { return Err("no draw distance where it is kept"); }
    if was == want { return Ok((false, was)); }
    if !draw_ok(want, None) { return Err("a draw distance out of range"); }
    if !writable(at, 4) { return Err("its draw distance not writable"); }
    // SAFETY: readable and writable, checked above.
    unsafe { (at as *mut f32).write_unaligned(want) };
    Ok((true, was))
}

/// For `models levels`: the key's draw distance and what became of it.
pub(super) fn draw_text(row: Option<DrawRow>) -> String {
    let Some(DrawRow { want, state }) = row else { return String::new() };
    let state = match state {
        DrawState::Waiting => "not written yet".to_owned(),
        DrawState::Written { was } => format!("written (was {was})"),
        DrawState::Refused(why) => format!("not written: {why}"),
    };
    format!(" | draw {want}: {state}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(v: [f32; 4]) -> Vec<f32> { v.to_vec() }

    #[test]
    fn distances_go_over_distances_only_once_checked() {
        let mut d = bytes([3.580396, 5.049732, 7.1372595, 9998.]);
        let at = d.as_mut_ptr() as usize;
        // Refused by the region check: nothing written.
        assert_eq!(write_at(at, [13.5, 19., 26.9], &mut |_, _| false), Err("its distances not writable"));
        assert_eq!(d, [3.580396, 5.049732, 7.1372595, 9998.]);
        // Written, level 3's left as it is; the check asked for exactly the three.
        let mut asked = None;
        assert_eq!(write_at(at, [13.5, 19., 26.9], &mut |a, n| { asked = Some((a, n)); true }), Ok((true, [3.580396, 5.049732, 7.1372595])));
        assert_eq!(asked, Some((at, 12)));
        assert_eq!(d, [13.5, 19., 26.9, 9998.]);
        // Again: nothing to do.
        assert_eq!(write_at(at, [13.5, 19., 26.9], &mut |_, _| panic!("no write")), Ok((false, [13.5, 19., 26.9])));
        // Not distances (zeros, NaN, falling): left alone.
        for not in [[0., 0., 0., 0.], [f32::NAN, 1., 2., 3.], [5., 4., 3., 2.]] {
            let mut x = bytes(not);
            let at = x.as_mut_ptr() as usize;
            assert_eq!(write_at(at, [13.5, 19., 26.9], &mut |_, _| true), Err("no distances where they are kept"));
        }
        // Past level 3's own, or not rising: refused.
        let mut x = bytes([1., 2., 3., 20.]);
        let at = x.as_mut_ptr() as usize;
        assert!(write_at(at, [10., 15., 25.], &mut |_, _| true).is_err());
        assert!(write_at(at, [10., 9., 12.], &mut |_, _| true).is_err());
        assert_eq!(x, [1., 2., 3., 20.]);
    }

    #[test]
    fn a_draw_distance_goes_over_one_only_once_checked() {
        let key = 0x5a5a_0000_0000_d4a3;
        let mut info = [0f32; 16];
        info[15] = 60.;
        let base = info.as_mut_ptr() as usize;
        assert_eq!(draw_text(draw_row(key)), "");
        want_draw(key, 100.);
        assert_eq!(draw_text(draw_row(key)), " | draw 100: not written yet");
        assert_eq!(write_draw(key, base, 100., &mut |_, _| false), Err("its draw distance not writable"));
        assert_eq!(info[15], 60.);
        assert_eq!(draw_text(draw_row(key)), " | draw 100: not written: its draw distance not writable");
        let mut asked = None;
        assert_eq!(write_draw(key, base, 100., &mut |a, n| { asked = Some((a, n)); true }), Ok(true));
        assert_eq!((asked, info[15]), (Some((base + DRAW_AT, 4)), 100.));
        assert_eq!(draw_text(draw_row(key)), " | draw 100: written (was 60)");
        assert_eq!(write_draw(key, base, 100., &mut |_, _| panic!("no write")), Ok(false));
        assert_eq!(wanted_draw(key), Some(100.));
        // Not a distance there: left alone.
        for not in [0., -1., f32::NAN, 70000.] {
            info[15] = not;
            assert_eq!(write_draw_at(base + DRAW_AT, 100., &mut |_, _| true), Err("no draw distance where it is kept"));
        }
        assert!(draw_ok(100., Some(&[10., 20., 50.])) && !draw_ok(50., Some(&[10., 20., 50.])) && !draw_ok(0.5, None));
        assert!(!draw_ok(50.9, Some(&[10., 20., 50.2])) && draw_ok(51., Some(&[10., 20., 50.2])));
    }

    #[test]
    fn a_key_s_row_says_what_became_of_its_distances() {
        let key = 0x5a5a_0000_0000_7e57;
        assert_eq!(text(row(key)), "");
        want(key, [13.5, 19., 26.9]);
        assert_eq!(text(row(key)), " | switch 13.5, 19, 26.9: not written yet");
        let mut d = bytes([3.5, 5., 7., 9998.]);
        assert_eq!(write(key, d.as_mut_ptr() as usize - AT, [13.5, 19., 26.9], &mut |_, _| true), Ok(true));
        assert_eq!(text(row(key)), " | switch 13.5, 19, 26.9: written (were 3.5, 5, 7)");
        // Other distances sent: waiting again.
        want(key, [10., 20., 30.]);
        assert_eq!(wanted(key), Some([10., 20., 30.]));
        assert_eq!(row(key).map(|r| r.state), Some(State::Waiting));
        assert!(ok(&[0.5, 1., 5999.]) && !ok(&[0.5, 1., 6000.]) && !ok(&[0.4, 1., 2.]) && !ok(&[1., 1., 2.]) && !ok(&[1., 2., f32::INFINITY]));
    }
    #[test]
    fn running_packs_keep_their_distances_past_any_count_and_lose_them_with_their_stop() {
        // Three packs of a full 4,096 keys each (12,288 asks in all, past the old 4,096 cap).
        let key = |pack: u64, i: u64| 0x5a5b_0000_0000_0000 | pack << 16 | i;
        let pack = |n: u64, s: [f32; 3]| -> Wants { (0..4096).map(|i| (key(n, i), (Some(s), Some(s[2] + 10.)))).collect() };
        take("lod-a", pack(1, [1., 2., 3.]));
        take("lod-b", pack(2, [4., 5., 6.]));
        take("lod-c", pack(3, [7., 8., 9.]));
        // b refreshed (its asks changed) and c refreshed with half its keys.
        take("lod-b", pack(2, [4.5, 5., 6.]));
        take("lod-c", (0..2048).map(|i| (key(3, i), (Some([7., 8., 9.]), None))).collect());
        // An earlier pack's key refit: its distances are still there to write.
        let k = key(1, 17);
        assert_eq!((wanted(k), wanted_draw(k)), (Some([1., 2., 3.]), Some(13.)));
        let mut d = bytes([3.5, 5., 7., 9998.]);
        assert_eq!(write(k, d.as_mut_ptr() as usize - AT, [1., 2., 3.], &mut |_, _| true), Ok(true));
        assert_eq!(d, [1., 2., 3., 9998.]);
        assert_eq!(wanted(key(2, 4095)), Some([4.5, 5., 6.]));
        // c's dropped keys and its dropped draw distances went; the rest stayed.
        assert_eq!((wanted(key(3, 2048)), wanted_draw(key(3, 2048))), (None, None));
        assert_eq!((wanted(key(3, 0)), wanted_draw(key(3, 0))), (Some([7., 8., 9.]), None));
        // A key two packs ask: it keeps the other's ask when one stops, and goes with the last.
        let shared = key(9, 1);
        take("lod-d", [(shared, (Some([1., 5., 9.]), None))].into());
        take("lod-e", [(shared, (Some([2., 6., 10.]), Some(20.)))].into());
        assert_eq!(wanted(shared), Some([2., 6., 10.]));
        retire(Some("lod-e"));
        assert_eq!((wanted(shared), wanted_draw(shared)), (Some([1., 5., 9.]), None));
        retire(Some("lod-d"));
        assert_eq!(wanted(shared), None);
        // A stop takes only its own pack's.
        retire(Some("lod-b"));
        assert_eq!(wanted(key(2, 0)), None);
        assert_eq!(wanted(key(1, 4095)), Some([1., 2., 3.]));
        assert_eq!(row(k).map(|r| r.state), Some(State::Written { were: [3.5, 5., 7.] }));
        retire(Some("lod-a"));
        retire(Some("lod-c"));
        assert_eq!((wanted(k), wanted(key(3, 0))), (None, None));
    }
}
