//! Engine-owned map markers for the playerblips resource. Lua gets no handles,
//! position input or ability to draw arbitrary map marks.
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Mod, Vector3, natives as n};
use larp_net::View;

pub(crate) const RESOURCE: &str = "playerblips";
// Distant peers send positions about once a second; tolerate a few lost updates.
const STALE: Duration = Duration::from_secs(5);
/// Who has a marker is settled this often; markers move every [`MOVE_EVERY`].
const UPDATE_INTERVAL: Duration = Duration::from_millis(250);
/// Markers move this often (20 a second), gliding to where each player is now.
const MOVE_EVERY: Duration = Duration::from_millis(50);
/// A state is carried on with its velocity at most this long: past it (a
/// distant player's next state is late) the marker waits where it got to.
const LEAD_MOST: Duration = Duration::from_millis(1500);
/// How fast a marker catches up with where its player is: it closes most of
/// the gap within about this long, so a new state is no jump.
const GLIDE: Duration = Duration::from_millis(100);
/// Farther off than this (m) a marker jumps there at once: a teleport.
const SNAP: f32 = 100.0;
/// A marker is moved in the game once it is this far (m) from where it was set.
const MOVE_MIN: f32 = 0.35;
const MAX_MARKERS: usize = 64;
/// Markers added an update: a full server's within about a second.
const ADD_PER_UPDATE: usize = 8;
/// With the map open, new markers come in batches this far apart: each
/// batch moves its list once (see [`PlayerBlips::reconcile`]).
const OPEN_ADD_EVERY: Duration = Duration::from_secs(2);
/// `blip_style_companion`: one of the styles the pause map's Personal list
/// takes (its filter looks for a listed style among all those a marker has,
/// title+0x2A72CC0), so a player has a row there to pick and cycle to. Alone
/// it is teal and sticks to the edge of the minimap.
const STYLE: u32 = 0x1936_5607;
/// `blip_style_friendly` on top: a blue dot, only on the maps themselves.
const LOOK: u32 = 0xfaab_68a9;
/// `(handle, text)`: the label shown when the marker is pointed at.
const SET_LABEL: u64 = 0x6D50_6409_F43F_5177;

/// The text object [`SET_LABEL`] reads (title+0x2055010): at +18h a provider
/// whose fourth method gives the C string, which the title copies.
#[repr(C)]
struct Provider {
    methods: *const [usize; 4],
    text: *const std::ffi::c_char,
}
extern "win64" fn provided(this: *const Provider, _: u64) -> *const std::ffi::c_char {
    // SAFETY: the title calls it with the provider `label` gave it.
    unsafe { (*this).text }
}

/// A name as a label: the title reads `~` and `<` as markup.
pub(crate) fn label_text(name: &str) -> String {
    let t: String = name.chars().filter(|c| !c.is_control() && !matches!(c, '~' | '<' | '>')).take(32).collect();
    let t = t.trim();
    if t.is_empty() { "Player".to_owned() } else { t.to_owned() }
}

pub(crate) fn label(m: &Mod, handle: i32, name: &str) -> bool {
    let Ok(text) = std::ffi::CString::new(label_text(name)) else { return false };
    let methods = [0, 0, 0, provided as *const () as usize];
    let provider = Provider { methods: &methods, text: text.as_ptr() };
    let mut object = [0u64, 0, 0, &raw const provider as u64];
    m.call(SET_LABEL, &Args::new().int(handle).ptr(object.as_mut_ptr())).is_some()
}

type Pos = [f32; 3];

fn valid(pos: Pos) -> bool {
    pos.into_iter()
        .all(|c| c.is_finite() && c.abs() < 100_000.0)
}
fn d2(a: Pos, b: Pos) -> f32 {
    a.into_iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum()
}
/// Where a player is by now: their last state carried on with its velocity
/// for as long as it has been on its way (at most [`LEAD_MOST`]). Near
/// players' states come up to 20 times a second, those beyond the server's
/// 400 m once a second, so the last one alone is a step behind.
fn ahead(state: &larp_net::PlayerState, age: Duration) -> Pos {
    let v = state.velocity;
    if !v.into_iter().all(|c| c.is_finite() && c.abs() < 200.0) {
        return state.pos;
    }
    let t = age.min(LEAD_MOST).as_secs_f32();
    let at = [
        state.pos[0] + v[0] * t,
        state.pos[1] + v[1] * t,
        state.pos[2] + v[2] * t,
    ];
    if valid(at) { at } else { state.pos }
}

/// Moves `shown` toward `target` for `dt`: most of the way within
/// [`GLIDE`], at once past [`SNAP`].
fn glide_to(shown: Pos, target: Pos, dt: Duration) -> Pos {
    if d2(shown, target) > SNAP * SNAP {
        return target;
    }
    let k = 1.0 - (-dt.as_secs_f32() / GLIDE.as_secs_f32()).exp();
    [0, 1, 2].map(|i| shown[i] + (target[i] - shown[i]) * k)
}

/// The players to mark and where each is by now ([`ahead`]).
pub(crate) fn map_targets(view: &View, now: Instant) -> Vec<(u32, Pos)> {
    let Some(me) = view.id.filter(|&id| id != 0) else {
        return Vec::new();
    };
    let mut out: Vec<_> = view
        .states
        .iter()
        .filter_map(|(&id, &(state, received))| {
            // Membership and position must both still be in the local server view.
            if id == 0
                || id == me
                || crate::player_hide::wanted(id)
                || !view.players.contains_key(&id)
                || now.saturating_duration_since(received) > STALE
                || !valid(state.pos)
            {
                return None;
            }
            // Predict for one observed update interval. A nearby car losing its
            // stream should not drift for the full distant-player timeout.
            let interval = view.history.get(&id)
                .and_then(|h| h.iter().rev().nth(1))
                .map(|(_, previous)| received.saturating_duration_since(*previous))
                .unwrap_or_default()
                .clamp(Duration::from_millis(150), Duration::from_secs(1));
            let age = now.saturating_duration_since(received).min(interval);
            Some((id, ahead(&state, age)))
        })
        .collect();
    // Stable admission, independent of distance or local ped availability.
    out.sort_unstable_by_key(|&(id, _)| id);
    out.truncate(MAX_MARKERS);
    out
}

trait Backend {
    fn add(&mut self, pos: Pos) -> Option<i32>;
    fn exists(&self, handle: i32) -> bool;
    fn name(&mut self, _handle: i32, _player: u32) -> bool {
        true
    }
    fn move_to(&mut self, handle: i32, pos: Pos) -> bool;
    fn remove(&mut self, handle: i32);
}

struct Native<'a>(&'a Mod, Option<&'a View>);
fn vec(pos: Pos) -> Vector3 {
    Vector3::new(pos[0], pos[1], pos[2])
}
impl Backend for Native<'_> {
    fn add(&mut self, pos: Pos) -> Option<i32> {
        let h = self
            .0
            .call(
                n::BLIP_ADD_FOR_COORDS,
                &Args::new().int(STYLE as i32).vector(vec(pos)),
            )?
            .int();
        if h == 0 || !self.exists(h) {
            return None;
        }
        let _ = self.0.call(n::BLIP_ADD_MODIFIER, &Args::new().int(h).int(LOOK as i32));
        Some(h)
    }
    fn name(&mut self, handle: i32, player: u32) -> bool {
        self.1.and_then(|v| v.players.get(&player)).is_some_and(|p| label(self.0, handle, &p.name))
    }
    fn exists(&self, handle: i32) -> bool {
        self.0
            .call(n::DOES_BLIP_EXIST, &Args::new().int(handle))
            .is_some_and(|r| r.bool())
    }
    fn move_to(&mut self, handle: i32, pos: Pos) -> bool {
        self.0
            .call(
                n::SET_BLIP_COORDS,
                &Args::new().int(handle).vector(vec(pos)),
            )
            .is_some_and(|r| r.bool())
    }
    fn remove(&mut self, mut handle: i32) {
        if self.exists(handle) {
            // The title dereferences and clears a writable 32-bit handle.
            let _ = self.0.call(n::REMOVE_BLIP, &Args::new().ptr(&mut handle));
        }
    }
}

pub(crate) fn supported(m: &Mod) -> bool {
    [
        n::BLIP_ADD_FOR_COORDS,
        n::BLIP_ADD_MODIFIER,
        SET_LABEL,
        n::SET_BLIP_COORDS,
        n::DOES_BLIP_EXIST,
        n::REMOVE_BLIP,
    ]
    .into_iter()
    .all(|hash| m.native_exists(hash))
}

struct Marker {
    handle: i32,
    /// Where it was set in the game.
    pos: Pos,
    /// Where it glides along, and when it last did.
    shown: Pos,
    glided: Instant,
}
#[derive(Default)]
pub(crate) struct PlayerBlips {
    live: BTreeMap<u32, Marker>,
    last: Option<Instant>,
    moved: Option<Instant>,
    targets: usize,
    /// When markers were last added with the map open.
    open_added: Option<Instant>,
    add_failed: u32,
    names_failed: u32,
}
impl PlayerBlips {
    fn drop_all(&mut self, engine: &mut impl Backend) {
        for (_, marker) in std::mem::take(&mut self.live) {
            engine.remove(marker.handle);
        }
        self.last = None;
        self.moved = None;
        self.targets = 0;
    }
    pub(crate) fn report(&self, m: &Mod, enabled: bool) -> String {
        format!(
            "Player blips: {} | natives {} | targets {} | live {} | create failed {} | names failed {} | {}",
            if enabled { "on" } else { "off" },
            if supported(m) { "ready" } else { "missing" },
            self.targets,
            self.live.len(),
            self.add_failed,
            self.names_failed,
            crate::map_visibility::report()
        )
    }
    /// The markers in the game: each in the Personal list's companion style.
    pub(crate) fn shown(&self) -> usize {
        self.live.len()
    }
    /// Removes them all, the map up or not: for when no later tick would.
    pub(crate) fn clear(&mut self, m: &Mod) {
        self.drop_all(&mut Native(m, None));
    }
    /// Removes them all, once the map is down ([`Self::tick`] comes back here).
    pub(crate) fn retire(&mut self, m: &Mod) {
        if !self.live.is_empty() && !crate::map_visibility::open() {
            self.clear(m);
        }
    }

    /// With `map_open` a player who went keeps their marker until it is
    /// closed, and those who came get theirs in batches [`OPEN_ADD_EVERY`]
    /// apart. The map's list loses its highlight and its place when a row is
    /// added or removed, and keeps showing the name of a picked marker that
    /// is gone.
    fn reconcile(
        &mut self,
        target: &[(u32, Pos)],
        map_open: bool,
        now: Instant,
        engine: &mut impl Backend,
    ) {
        self.targets = target.len().min(MAX_MARKERS);
        self.live.retain(|id, marker| {
            if target.iter().any(|(other, _)| other == id) {
                engine.exists(marker.handle)
            } else if map_open {
                true
            } else {
                engine.remove(marker.handle);
                false
            }
        });
        let batch_due = self
            .open_added
            .is_none_or(|t| now.saturating_duration_since(t) >= OPEN_ADD_EVERY);
        // Markers kept for those who went count too: never past the cap.
        let mut budget = if map_open && !batch_due {
            0
        } else {
            ADD_PER_UPDATE.min(MAX_MARKERS.saturating_sub(self.live.len()))
        };
        let had = self.live.len();
        for &(id, pos) in target.iter().take(MAX_MARKERS) {
            if self.live.contains_key(&id) {
                // Moved by [`Self::glide`].
            } else if budget > 0 {
                budget -= 1;
                if let Some(handle) = engine.add(pos) {
                    if !engine.name(handle, id) {
                        self.names_failed = self.names_failed.saturating_add(1);
                    }
                    self.live.insert(
                        id,
                        Marker {
                            handle,
                            pos,
                            shown: pos,
                            glided: now,
                        },
                    );
                } else {
                    self.add_failed = self.add_failed.saturating_add(1);
                }
            }
        }
        if map_open && self.live.len() > had {
            self.open_added = Some(now);
        }
    }

    /// Each marker glides toward where its player is now, and is set in
    /// the game once it moved [`MOVE_MIN`]. One kept for a player who went
    /// (the map is open) stays where it is.
    fn glide(&mut self, target: &[(u32, Pos)], now: Instant, engine: &mut impl Backend) {
        for (id, marker) in &mut self.live {
            // map_targets sorts by player ID and filtering preserves the order.
            let Ok(index) = target.binary_search_by_key(id, |&(other, _)| other) else {
                continue;
            };
            let to = target[index].1;
            let dt = now
                .saturating_duration_since(marker.glided)
                .min(Duration::from_millis(500));
            marker.glided = now;
            marker.shown = glide_to(marker.shown, to, dt);
            if d2(marker.pos, marker.shown) >= MOVE_MIN * MOVE_MIN
                && engine.move_to(marker.handle, marker.shown)
            {
                marker.pos = marker.shown;
            }
        }
    }

    pub(crate) fn tick(&mut self, m: &Mod, enabled: bool, view: Option<&View>) {
        let Some(view) = view.filter(|v| enabled && v.id.is_some() && !crate::tp::busy()) else {
            self.retire(m);
            return;
        };
        let now = Instant::now();
        let due = |at: Option<Instant>, every| {
            at.is_none_or(|prev| now.saturating_duration_since(prev) >= every)
        };
        if !due(self.moved, MOVE_EVERY) {
            return;
        }
        self.moved = Some(now);
        let mut targets = map_targets(view, now);
        // A player a resource hides here (`ped.player_visible`) has no marker.
        let hidden = crate::gamemode::hidden_players();
        targets.retain(|(id, _)| !hidden.contains(id));
        let mut engine = Native(m, Some(view));
        if due(self.last, UPDATE_INTERVAL) {
            self.last = Some(now);
            self.reconcile(&targets, crate::map_visibility::open(), now, &mut engine);
        }
        self.glide(&targets, now, &mut engine);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use larp_net::{PlayerInfo, PlayerState};
    #[test]
    fn a_label_is_plain_text() {
        assert_eq!(label_text(" a~r~b<i>c\n "), "arbic");
        assert_eq!(label_text("~~"), "Player");
        assert_eq!(label_text(&"x".repeat(99)).len(), 32);
    }
    #[derive(Default)]
    struct Mock {
        next: i32,
        handles: BTreeMap<i32, Pos>,
        moved: usize,
        removed: usize,
        named: Vec<(i32, u32)>,
    }
    impl Backend for Mock {
        fn add(&mut self, pos: Pos) -> Option<i32> {
            self.next += 1;
            self.handles.insert(self.next, pos);
            Some(self.next)
        }
        fn name(&mut self, id: i32, player: u32) -> bool {
            self.named.push((id, player));
            true
        }
        fn exists(&self, id: i32) -> bool {
            self.handles.contains_key(&id)
        }
        fn move_to(&mut self, id: i32, pos: Pos) -> bool {
            let Some(old) = self.handles.get_mut(&id) else {
                return false;
            };
            *old = pos;
            self.moved += 1;
            true
        }
        fn remove(&mut self, id: i32) {
            if self.handles.remove(&id).is_some() {
                self.removed += 1;
            }
        }
    }

    #[test]
    fn map_keeps_distant_players_for_five_seconds_and_caps_the_live_roster() {
        let now = Instant::now();
        let mut v = View {
            id: Some(1),
            ..View::default()
        };
        for id in 1..=70 {
            if id != 5 {
                v.players.insert(
                    id,
                    PlayerInfo {
                        id,
                        name: String::new(),
                        key: String::new(),
                        fluxer: None,
                    },
                );
            }
            let pos = match id {
                2 => [8_000.0, 0.0, 0.0],
                3 => [f32::NAN, 0.0, 0.0],
                _ => [id as f32, 0.0, 0.0],
            };
            let t = match id {
                2 => now - Duration::from_secs(5),
                4 => now - Duration::from_millis(5_001),
                _ => now,
            };
            v.states.insert(
                id,
                (
                    PlayerState {
                        pos,
                        ..PlayerState::default()
                    },
                    t,
                ),
            );
        }
        let targets = map_targets(&v, now);
        assert_eq!(targets.len(), MAX_MARKERS);
        assert_eq!(targets[0], (2, [8_000.0, 0.0, 0.0]));
        assert_eq!(targets.last().unwrap().0, 68);
        assert!(targets.iter().all(|(id, _)| ![1, 3, 4, 5].contains(id)));
        v.players.remove(&2);
        assert!(!map_targets(&v, now).iter().any(|&(id, _)| id == 2));
        v.id = None;
        assert!(map_targets(&v, now).is_empty());
    }

    #[test]
    fn markers_update_in_place_and_disappear_on_leave_or_clear() {
        let mut engine = Mock::default();
        let mut tracker = PlayerBlips::default();
        let target = [(2, [1.0; 3]), (3, [2.0; 3])];
        let now = Instant::now();
        tracker.reconcile(&target, false, now, &mut engine);
        tracker.reconcile(&target, false, now, &mut engine);
        tracker.glide(&target, now, &mut engine);
        assert_eq!((engine.next, engine.moved), (2, 0));
        assert_eq!(engine.named, [(1, 2), (2, 3)]);
        let later = now + Duration::from_secs(1);
        tracker.reconcile(&[(2, [2.0; 3])], false, later, &mut engine);
        tracker.glide(&[(2, [2.0; 3])], later, &mut engine);
        assert_eq!((engine.next, engine.moved, engine.removed), (2, 1, 1));
        tracker.drop_all(&mut engine);
        assert!(engine.handles.is_empty());
        assert_eq!(engine.removed, 2);
    }

    #[test]
    fn while_the_map_is_open_markers_only_come_in_batches_and_none_go() {
        let mut engine = Mock::default();
        let mut tracker = PlayerBlips::default();
        let t = Instant::now();
        let ms = Duration::from_millis;
        tracker.reconcile(&[(2, [1.0; 3]), (3, [2.0; 3])], false, t, &mut engine);
        // #2 went, #4 came: #2 keeps theirs, #4 gets one at once.
        tracker.reconcile(&[(3, [5.0; 3]), (4, [6.0; 3])], true, t, &mut engine);
        tracker.glide(&[(3, [5.0; 3]), (4, [6.0; 3])], t + ms(600), &mut engine);
        assert_eq!((engine.removed, engine.moved, engine.next), (0, 1, 3));
        // Back before the map closes: the same marker, not a second one.
        let back = [(2, [4.0; 3]), (3, [5.0; 3])];
        tracker.reconcile(&back, true, t + ms(250), &mut engine);
        tracker.glide(&back, t + ms(1200), &mut engine);
        assert_eq!((engine.next, engine.moved), (3, 2));
        // #5 waits for the next batch, then comes.
        let five = [(2, [4.0; 3]), (3, [5.0; 3]), (5, [7.0; 3])];
        tracker.reconcile(&five, true, t + ms(500), &mut engine);
        assert_eq!(engine.next, 3);
        tracker.reconcile(&five, true, t + OPEN_ADD_EVERY, &mut engine);
        assert_eq!(engine.next, 4);
        // Closed: those gone go.
        tracker.reconcile(
            &[(3, [5.0; 3]), (4, [6.0; 3])],
            false,
            t + ms(2250),
            &mut engine,
        );
        assert_eq!(
            (engine.next, engine.removed, engine.handles.len()),
            (4, 2, 2)
        );
    }

    #[test]
    fn creation_budget_and_expired_game_handles() {
        let mut engine = Mock::default();
        let mut tracker = PlayerBlips::default();
        let targets: Vec<_> = (1..=MAX_MARKERS as u32)
            .map(|i| (i, [i as f32; 3]))
            .collect();
        let now = Instant::now();
        tracker.reconcile(&targets, false, now, &mut engine);
        assert_eq!(engine.next as usize, ADD_PER_UPDATE);
        engine.handles.remove(&1);
        tracker.reconcile(&targets, false, now, &mut engine);
        assert!(tracker.live[&1].handle > ADD_PER_UPDATE as i32);
        assert!(tracker.live.len() < MAX_MARKERS);
    }

    #[test]
    fn markers_kept_on_an_open_map_never_pass_the_cap() {
        let mut engine = Mock::default();
        let mut tracker = PlayerBlips::default();
        let t = Instant::now();
        let window = |from: u32, n: u32| -> Vec<_> { (from..from + n).map(|i| (i, [i as f32; 3])).collect() };
        let fill = |tracker: &mut PlayerBlips, engine: &mut Mock, targets: &[(u32, Pos)]| {
            for _ in 0..MAX_MARKERS.div_ceil(ADD_PER_UPDATE) {
                tracker.reconcile(targets, false, t, engine);
            }
        };
        fill(&mut tracker, &mut engine, &window(1, 60));
        assert_eq!(engine.handles.len(), 60);
        // Map open: each batch 8 go and 8 come. Those gone keep theirs, so
        // only the 4 free slots are used, then nothing until it closes.
        for round in 1..=10u32 {
            let targets = window(1 + 8 * round, 60);
            tracker.reconcile(&targets, true, t + OPEN_ADD_EVERY * round, &mut engine);
            assert_eq!(engine.handles.len(), tracker.live.len());
            assert!(engine.handles.len() <= MAX_MARKERS, "round {round}: {}", engine.handles.len());
        }
        assert_eq!((engine.next, engine.removed), (64, 0));
        // Closed: the gone are removed and the rest come in batches.
        let last = window(1 + 8 * 10, 60);
        fill(&mut tracker, &mut engine, &last);
        assert_eq!(engine.handles.len(), 60);
        assert!(tracker.live.keys().copied().eq(last.iter().map(|&(id, _)| id)));
    }

    #[test]
    fn a_player_is_marked_where_their_last_state_has_carried_them_by_now() {
        let state = PlayerState {
            pos: [10.0, 20.0, 1.0],
            velocity: [30.0, 0.0, 0.0],
            ..PlayerState::default()
        };
        assert_eq!(ahead(&state, Duration::ZERO), [10.0, 20.0, 1.0]);
        assert_eq!(ahead(&state, Duration::from_millis(500)), [25.0, 20.0, 1.0]);
        // A late state is carried no farther than LEAD_MOST.
        assert_eq!(ahead(&state, Duration::from_secs(4)), [55.0, 20.0, 1.0]);
        let bad = PlayerState {
            velocity: [f32::NAN, 0.0, 0.0],
            ..state
        };
        assert_eq!(ahead(&bad, Duration::from_secs(1)), [10.0, 20.0, 1.0]);
    }

    #[test]
    fn lost_updates_limit_prediction_to_the_observed_cadence() {
        let t = Instant::now();
        let mut view = View { id: Some(1), ..View::default() };
        view.players.insert(2, PlayerInfo {
            id: 2, name: String::new(), key: String::new(), fluxer: None,
        });
        let state = PlayerState { velocity: [30.0, 0.0, 0.0], ..PlayerState::default() };
        for (gap, expected) in [(50, 4.5), (1000, 30.0), (3000, 30.0)] {
            let received = t + Duration::from_millis(gap);
            view.states.insert(2, (state, received));
            view.history.insert(2, std::collections::VecDeque::from([(state, t), (state, received)]).into());
            let targets = map_targets(&view, received + Duration::from_secs(2));
            assert_eq!(targets, vec![(2, [expected, 0.0, 0.0])]);
        }
        view.history.clear();
        assert_eq!(map_targets(&view, t + Duration::from_secs(5)), vec![(2, [4.5, 0.0, 0.0])]);
    }

    #[test]
    fn a_marker_glides_to_its_player_and_jumps_only_a_teleport() {
        let half = glide_to([0.0; 3], [10.0, 0.0, 0.0], GLIDE);
        assert!((half[0] - 6.32).abs() < 0.01, "{half:?}");
        let near = glide_to([0.0; 3], [10.0, 0.0, 0.0], GLIDE * 5);
        assert!(near[0] > 9.9 && near[0] < 10.0);
        assert_eq!(
            glide_to([0.0; 3], [500.0, 0.0, 0.0], Duration::from_millis(50)),
            [500.0, 0.0, 0.0]
        );
    }

    #[test]
    fn a_driving_player_moves_in_small_steps_not_in_one_a_second() {
        let mut engine = Mock::default();
        let mut tracker = PlayerBlips::default();
        let t = Instant::now();
        tracker.reconcile(&[(2, [0.0; 3])], false, t, &mut engine);
        // 30 m/s, its states a second apart: where it is by now, 20 times a second.
        let mut biggest = 0.0f32;
        let mut last = 0.0;
        for step in 1..=40u32 {
            let now = t + MOVE_EVERY * step;
            let state = PlayerState {
                pos: [30.0 * (step / 20) as f32, 0.0, 0.0],
                velocity: [30.0, 0.0, 0.0],
                ..PlayerState::default()
            };
            let age = now.saturating_duration_since(t + Duration::from_secs((step / 20) as u64));
            tracker.glide(&[(2, ahead(&state, age))], now, &mut engine);
            let x = engine.handles[&1][0];
            biggest = biggest.max(x - last);
            last = x;
        }
        assert!(last > 50.0, "kept up: {last}");
        assert!(biggest < 3.0, "no step past 3 m: {biggest}");
        assert!(engine.moved >= 35, "{}", engine.moved);
    }
}
