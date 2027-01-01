//! The server's resources in the game: the client scripts a server sends
//! (its chat box and whatever else it makes), run here in `sixm-script`'s
//! sandbox, one VM each.
//!
//! At the welcome the server names its resources with their hashes; a
//! resource cached here (`resources/<hash>.json` in the mod's data folder,
//! checked against its hash) runs from the cache, else it is fetched. A
//! restart on the server sends new files at once; leaving the server stops
//! them all.
//!
//! Client scripts have the common functions (`sixm_script`) and these
//! (`docs/resources.md` in sixm-server has them all):
//! - `net.emit(name, ...)`: to the server's scripts;
//! - `execute(line)`: a command line: a client command (`register_command`
//!   in a client script) runs here, any other goes to the server;
//! - `ui.show(surface, columns, rows)`, `ui.hide(surface)`,
//!   `ui.notify(text, ms)`: panels on "left" (a fifth of the way down) or
//!   "hud" (top right); a row is `{band = "plain"|"title"|"selected"|
//!   "rule"|"head", spans = {{col, text, color}}}`, a colour `{r, g, b}`
//!   or "text", "heading", "dim", "value", "good", "warn", "accent";
//! - `input.capture(on)` (the game gets no keys), `input.text(on)` (keys
//!   type and request capture), `input.typed()` (what was typed: text, "\r" Enter, "\b"
//!   Backspace, "\27" Escape), `input.pressed(key)`, `input.down(key)`
//!   (keys: a letter or digit, "enter", "escape", "tab", "space",
//!   "backspace", "up", "down", "left", "right", "pageup", "pagedown",
//!   "home", "end", "slash", "f1".."f12", "mouse1".."mouse5"), `input.pad()`,
//!   `input.wheel()`;
//! - `me()` (`{id, name}`), `players()`, `player(id)` (`{id, name, pos}`);
//! - `commands()`: the running resources' own commands here (`{name, help,
//!   usage, details, resource}`), for the chat's suggestions and help;
//! - `skin.set(hex)`, `skin.reset()`, `skin.current()`, `teleport.to(x, y, z)`: play as another ped, and be yourself
//!   again; `skin.make(hex, pieces)` and `skin.made()`: be made again in a look made to measure; `skin.outfit(look?)` and `skin.outfit_done()`: read what your character wears, and put clothes on it (the
//!   ones it had go back when the resource lets go); `teleport.player(who)`: go to a player, as `/tp who` does. A
//!   resource that registers `tp` gets every `/tp`, the console's too;
//! - `files.read(path)`: a file the resource sent;
//! - `texture.replace(target, picture)`, `texture.clear(target?)`: a
//!   picture on a world texture (`crate::script_texture`);
//! - `station.name()`, `station.tuned()`, `station.tune(on)`: the server's
//!   own radio station in the car we drive (`server_radio`);
//! - events `tick` (each frame), `player_joined(p)`, `player_left(p)`,
//!   `player_died(p, death)`, `player_respawned(p)` (other players'),
//!   `own_died(death)`, `own_respawned()`, `own_down(on)` (our own player's),
//!   `server_notice(text)`, `resource_started(name)`.
//!
//! What scripts can't do: run sixm's own commands (join, name, spawn...),
//! touch files, the network or the game beyond this. While sixm's console
//! (F9) is open, they get no keys.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use larp_mod_api::{Band, Mod, Panel, Surface, Tone, Vector3, game, vk};
use larp_net::{Bundle, Client, Event, ResourceRef, View};
use mlua::{Lua, Table, Value, Variadic};
use sixm_script::{Json, Limits, Vm, to_json, to_lua};

use crate::console;

/// Whether a box, a menu or a script has the keys or the typing now.
static HOLDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Whether a resource's box (a chat box) takes the typing now.
static TYPING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a resource's box (a chat box) takes what is typed: sixm's own
/// keys (the browser, the console) do nothing meanwhile.
pub fn resource_typing() -> bool {
    TYPING.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether a resource keeps the game's controls off with every key still
/// seen (`input.capture(true, { controls_only = true })`): sixm's own
/// gameplay keys (riding, rolling, driving) stay off too.
static CONTROLS_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn controls_off() -> bool {
    CONTROLS_OFF.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn holding_input() -> bool {
    HOLDING.load(std::sync::atomic::Ordering::Relaxed)
}

// The list of interactions shares the input gate with the other menus.
// Keep its ownership through the release of the key that closed it.
static GESTURE_INPUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn gesture_input() -> bool {
    GESTURE_INPUT.load(std::sync::atomic::Ordering::Relaxed)
}

#[derive(Default)]
struct Claim {
    /// Native editor (None), or the input generation of the page that asked.
    page: Option<u64>,
    /// Distinguishes a fresh request from a handler repeating an old one.
    epoch: u64,
}

#[derive(Default)]
struct MenuPages {
    // F3 keeps a snapshot until reopened, except for actual withdrawals.
    removed: u64,
    epoch: u64,
    pages: BTreeMap<String, (u64, Json)>,
    pending: Option<(String, u64, String)>,
}

fn valid_page(page: &Json) -> bool {
    fn text(v: &Json, max: usize) -> bool {
        v.as_str().is_some_and(|s| s.len() <= max && !s.trim().is_empty() && !s.contains(char::is_control))
    }
    let Some(rows) = page["rows"].as_array() else { return false };
    let mut ids = BTreeSet::new();
    text(&page["title"], 48) && page.as_object().is_some_and(|m| m.len() == 2)
        && (1..=100).contains(&rows.len()) && rows.iter().all(|row| {
            let Some(id) = row["id"].as_str() else { return false };
            !id.is_empty() && id.len() <= 48 && ids.insert(id)
                && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                && text(&row["label"], 80)
                && row.as_object().is_some_and(|m| m.iter().all(|(k,v)| match k.as_str() {
                    "id" | "label" => true,
                    "admin" | "state" => v.is_boolean(),
                    "number" => v.as_f64().is_some_and(|n| n.abs() <= 1e6 && n.fract() == 0.0),
                    _ => false,
                }))
        })
}

impl MenuPages {
    fn withdraw(&mut self, owner: &str) {
        if self.pages.remove(owner).is_some() { self.removed += 1; }
        if owner == "peds" || self.pending.as_ref().is_some_and(|p| p.0 == owner) {
            self.pending = None;
        }
    }

    fn publish(&mut self, owner: &str, page: Json) -> bool {
        if !valid_page(&page) { return false; }
        if let Some((_, old)) = self.pages.get_mut(owner) {
            let a = old["rows"].as_array().unwrap();
            let b = page["rows"].as_array().unwrap();
            // Display-only samples do not invalidate stable actions.
            if old["title"] == page["title"] && a.len() == b.len()
                && a.iter().zip(b).all(|(x,y)| ["id","label","admin"].iter().all(|k| x[*k] == y[*k])) {
                *old = page;
                return true;
            }
        }
        if self.pages.len() >= 64 && !self.pages.contains_key(owner) { return false; }
        self.epoch += 1;
        self.pages.insert(owner.to_owned(), (self.epoch, page));
        true
    }

    fn pick(&mut self, owner: String, rev: u64, id: String) -> bool {
        let Some((version, page)) = self.pages.get(&owner) else { return false };
        if self.pending.is_some() || *version != rev
            || !page["rows"].as_array().unwrap().iter().any(|row| row["id"] == id) {
            return false;
        }
        self.pending = Some((owner, rev, id));
        true
    }

    fn take(&mut self) -> Option<(String, String)> {
        let (owner, rev, id) = self.pending.take()?;
        (self.pages.get(&owner)?.0 == rev).then_some((owner, id))
    }
}

#[test]
fn menu_rows_are_scoped_and_expire() {
    use serde_json::json;
    let mut pages = MenuPages::default();
    let row = json!({"id":"ride","label":"Ride","state":false,"number":0});
    assert!(!pages.publish("a", json!({"title":"A","rows":[row,row]})));
    assert!(!pages.publish("a", json!({"title":"A","rows":[{"id":"x","label":"Bad","admin":1}]})));
    let page = json!({"title":"A","rows":[row]});
    assert!(pages.publish("a", page.clone()));
    assert!(!pages.pick("b".into(), 1, "ride".into()));
    assert!(!pages.pick("a".into(), 1, "other".into()));
    assert!(pages.pick("a".into(), 1, "ride".into()));
    pages.withdraw("a");
    assert!(pages.publish("a", page));
    assert!(pages.take().is_none());
    assert!(!pages.pick("a".into(), 1, "ride".into()));
    assert!(pages.pick("a".into(), 2, "ride".into()));
    for n in 1..=120 {
        assert!(pages.publish("a", json!({"title":"A","rows":[{"id":"ride","label":"Ride","number":n}]})));
        assert_eq!(pages.removed, 1);
    }
    assert_eq!(pages.take(), Some(("a".into(), "ride".into())));
    assert!(pages.publish("a", json!({"title":"A","rows":[{"id":"ride","label":"Ride","admin":true}]})));
    assert!(!pages.pick("a".into(), 2, "ride".into()));
}

/// What a resource's functions share with the runtime (not the VMs).
/// A `race.menu` call, applied on the game's thread.
enum MenuAsk {
    Open(Vec<String>, usize),
    Highlight(usize),
    Close,
}

#[derive(Default)]
struct Shared {
    local_server: bool,
    menu: MenuPages,
    /// This tick's typed text, for the resource that wants text.
    typed: String,
    capture: BTreeMap<String, Claim>,
    text: BTreeMap<String, Claim>,
    /// `input.hide_pad`: the gamepad buttons (GameInput's bits) each
    /// resource keeps from the game, until it gives them back or stops.
    pad_hidden: BTreeMap<String, u32>,
    /// The game's pause menu, asked for (`input.open_pause_menu`).
    pause_press: Option<PausePress>,
    /// Resources holding the stock focus ability off for the local player.
    focus_disabled: BTreeSet<String>,
    /// `input.block`: the game's control actions each resource keeps from
    /// the game, until it gives them back or stops.
    blocked: BTreeMap<String, std::collections::BTreeSet<u32>>,
    /// The named claims behind each resource's blocks (`input.block`'s
    /// `claim`, "" when none is given): an action stays in `blocked` until
    /// the resource's last claim on it ends.
    block_claims: BTreeMap<String, BTreeMap<u32, std::collections::BTreeSet<String>>>,
    /// `input.capture(true, { controls_only = true })`: the resources that
    /// keep the game's controls off (no key hidden from anyone), each with
    /// the controls it lets through (`allow`).
    controls_only: BTreeMap<String, BTreeSet<u32>>,
    /// `screen.fade`: each resource's fade of the screen.
    fades: crate::ui::fade::Fades,
    /// `screen.effect` and `screen.filter`: each resource's effects and filter.
    fx: crate::screen_fx::Claims,
    text_order: Vec<String>,
    text_switched: bool,
    start_epoch: u64,
    /// A page may ask for input from a callback without taking NUI focus.
    callback: Option<(String, u64)>,
    /// Resources in the order they took the keys (a menu, a box), the last
    /// on top: one under another that took them since (the chat box under
    /// the spawn menu) gets no keys and no typing meanwhile.
    held: Vec<String>,
    /// Each surface's panels, shown and not hidden since, by resource: the
    /// one shown last at the end.
    panels: BTreeMap<u32, Vec<(String, Panel)>>,
    /// Which resource each surface shows.
    surfaces: BTreeMap<u32, String>,
    /// Surfaces the runner shows as text (egui was not drawing yet).
    native: BTreeSet<u32>,
    /// Wheel notches turned this tick while a resource takes the typing,
    /// up positive: that resource reads them as Page Up and Page Down.
    wheel: i32,
    /// Wheel notches turned this tick, whoever types (`input.wheel`).
    turned: i32,
    /// The mouse buttons down this tick and the last ([`MOUSE`] bits).
    mouse: u8,
    mouse_was: u8,
    /// The game was in front last tick (for the mouse buttons' edges).
    mouse_front: bool,
    /// What to send once the calls are done (the network's lock is not to be
    /// taken inside them).
    out: Vec<Out>,
    view: Option<std::sync::Arc<View>>,
    me: Option<(u32, String)>,
    /// The saved name's change count `me` was read at ([`crate::net::name_changes`]).
    me_name: u32,
    player_blips: bool,
    /// What the race resource asked the map to show (`race.marks`).
    race_marks: Vec<crate::race::Mark>,
    /// What each other resource asked the map to show (`map.marks`), by
    /// resource name.
    map_marks: std::collections::BTreeMap<String, Vec<crate::race::Mark>>,
    /// The resources refused marks over their share or the map's total.
    marks_refused: crate::mark_quota::Refused,
    /// The numbers each resource put on the map (`map.numbers`).
    map_numbers: crate::map_numbers::Wanted,
    /// The ground markers each resource asked for (`marker.set`).
    markers: crate::world_markers::Wanted,
    /// The lights each resource keeps (`light.set`).
    lights: crate::script_lights::Lights,
    /// The shared cars each resource holds as emergency cars (`car.emergency`).
    emergency: crate::car_emergency::Wanted,
    /// The cars each resource holds fireproof (`car.fireproof`).
    fireproof: crate::car_fireproof::Held,
    /// The organizers the race resource asked for (`race.organizers`).
    race_organizers: Vec<crate::race_organizers::Want>,
    /// The words of the game's interaction on each organizer
    /// (`race.organizer_prompt`), and the organizer (from 1) whose
    /// interaction was pressed since the script last looked.
    race_organizer_words: Option<String>,
    race_organizer_pressed: Option<usize>,
    race_organizer_states: Vec<&'static str>,
    /// The people each other resource placed (`peds.place`), by resource
    /// name, and when each last changed them.
    placed_peds: BTreeMap<String, Vec<crate::race_organizers::Want>>,
    /// The look of each person a resource placed, in its order (`peds.presets`).
    placed_looks: BTreeMap<String, Vec<Option<u32>>>,
    /// Each resource's placed people here, by place in its list (`peds.pieces`).
    placed_guids: BTreeMap<String, Vec<Option<larp_mod_api::Guid>>>,
    /// `peds.move` asks not yet carried out: resource, index (from 0), place and heading.
    placed_moves: Vec<(String, usize, [f32; 4])>,
    /// `peds.use_spot`, `peds.scenario_at` and `peds.wander` asks not yet carried out.
    placed_spots: Vec<(String, usize, SpotAsk)>,
    /// How each of them is doing (`peds.states`).
    placed_states: BTreeMap<String, Vec<crate::race_organizers::PlacedState>>,
    /// The clothes of each person a resource placed, in its order (`items`).
    placed_clothes: BTreeMap<String, Vec<Option<crate::outfit::Look>>>,
    /// What each person a resource placed is asked to do, in its order
    /// (`peds.act`, `peds.play`); shorter than its list when nothing is asked
    /// of the last ones.
    placed_acts: BTreeMap<String, Vec<Option<crate::placed_acts::Asked>>>,
    /// The placed person the player points a gun at: whose, and which (from 0).
    placed_aimed: Option<(String, usize)>,
    placed_dressed: BTreeMap<String, std::time::Instant>,
    /// Where each person a resource placed walks to, in its order (`walk`).
    placed_walks: BTreeMap<String, Vec<Option<[f32; 4]>>>,
    placed_walked: BTreeMap<String, std::time::Instant>,
    placed_changed: BTreeMap<String, std::time::Instant>,
    /// What each placed person does beyond standing, in its order (a
    /// resource's `scenario`; the server's people's, as it said).
    placed_extras: BTreeMap<String, Vec<crate::server_npcs::Extras>>,
    /// The words of the game's interaction on each placed person, in its
    /// order: the server's people's only.
    placed_prompts: BTreeMap<String, Vec<Option<String>>>,
    /// `race.seat` and `race.ghost` since the last frame.
    race_seat: Option<Option<u32>>,
    race_ghost: Option<bool>,
    /// `race.ghost_only` since the last frame: Some(None) clears it.
    race_ghost_only: Option<Option<Vec<u32>>>,
    race_hold: Option<bool>,
    /// `seat.put`'s request, and whether the race had the player's seat
    /// (`race.seat`) as of the last frame.
    seat: crate::seat::Put,
    race_seated: bool,
    /// `race.menu` calls since the last frame, and whether the last open failed.
    race_menu: Vec<MenuAsk>,
    race_menu_failed: bool,
    /// The organizer focused on (from 1), the prompt asked for, and the
    /// presses of it and of the menu's buttons since the script last looked.
    race_focus: Option<usize>,
    race_prompt: Option<Option<(String, u32)>>,
    race_prompt_pressed: bool,
    race_menu_pressed: Option<&'static str>,
    /// `race.respawn(point, now)`, to hand the race's car; and its resets so
    /// far (done, wrecked) for `race.resets()`.
    race_respawn: Option<(Option<([f32; 3], f32)>, bool)>,
    race_resets: (u32, u32),
    /// `ui.game_notice` calls, to post on the game's thread: resource, kind,
    /// title, line, seconds.
    game_notices: Vec<(String, &'static crate::game_notice::Kind, String, String, Option<f32>)>,
    car_tool: Option<String>,
    repair: Option<crate::damage::tools::Pending>,
    /// `god(on)` since the last frame.
    god: Option<bool>,
    /// `ped.set`: what each resource asks of the player's own character,
    /// until it gives it back or stops.
    ped_asks: crate::ped_flags::Asks,
    /// The running resources' own commands, with the resource each is from,
    /// for `commands()`.
    commands: Vec<(sixm_script::CommandInfo, String)>,
    /// What the server's scripts keep on players, as far as this game may see.
    player_data: crate::player_data::Known,
    /// What the server's scripts keep on shared objects (`entity_data`).
    entity_data: crate::player_data::Objects,
    /// The actions each resource put on things to pick (`target.add`).
    targets: Rc<RefCell<crate::target::Local>>,
}

impl Shared {
    /// Asking the host for characters does not consume the keys that made
    /// them. A text box holds input even without a separate capture request.
    fn holds_input(&self) -> bool {
        !self.capture.is_empty() || !self.text.is_empty()
    }

    fn feed_text(&mut self, enabled: bool, typed: &str, wheel: i32) {
        if enabled && !self.text_switched {
            self.typed.push_str(typed);
            self.wheel = wheel;
        } else {
            self.typed.clear();
            self.wheel = 0;
        }
    }

    fn finish_input(&mut self) { self.text_switched = false; }

    fn typing(&self, owner: &str) -> bool {
        self.typist() == Some(owner)
    }

    /// The box the typing goes to: the one opened last, unless a resource
    /// took the keys over it since (the spawn menu over the chat box).
    fn typist(&self) -> Option<&str> {
        self.text_order
            .last()
            .filter(|n| !self.covered(n))
            .map(String::as_str)
    }

    /// The controls let through while some resource keeps the game's
    /// controls off (`controls_only`), or None when none does: only what
    /// every such resource allows, so one resource never frees a control
    /// another keeps.
    fn controls_let_through(&self) -> Option<BTreeSet<u32>> {
        let mut holds = self.controls_only.values();
        let first = holds.next()?.clone();
        Some(holds.fold(first, |both, allow| both.intersection(allow).copied().collect()))
    }

    fn holding(&self, owner: &str) -> bool {
        self.capture.contains_key(owner) || self.text.contains_key(owner)
    }

    /// Whether a resource other than `owner` holds the keys or a text box
    /// (a panel of its own open, say over the game's menu).
    fn others_hold(&self, owner: &str) -> bool {
        self.capture.keys().chain(self.text.keys()).any(|o| o != owner)
    }

    /// Whether `owner` holds the keys under a resource that took them since.
    fn covered(&self, owner: &str) -> bool {
        let live: Vec<&String> = self.held.iter().filter(|o| self.holding(o)).collect();
        live.iter()
            .position(|o| *o == owner)
            .is_some_and(|i| i + 1 < live.len())
    }

    /// The typing changed hands (a menu opened over a box, or closed): what
    /// was typed, and the key that did it, are nobody's.
    fn retyped(&mut self, before: Option<String>) {
        if self.typist() != before.as_deref() {
            self.typed.clear();
            self.wheel = 0;
            self.text_switched = true;
        }
    }

    fn read_text(&mut self, owner: &str) -> String {
        if self.typing(owner) { std::mem::take(&mut self.typed) } else { String::new() }
    }

    // Keys belong to the box active at collection. Discard unread keys
    // when switching, including a page reclaim under the same resource ID.
    fn route_text(&mut self, opened: Option<&str>) {
        if opened.is_some() || self.text_order.last().is_some_and(|n| !self.text.contains_key(n)) {
            self.typed.clear();
            self.wheel = 0;
            self.text_switched = true;
        }
        self.text_order.retain(|n| self.text.contains_key(n) && Some(n.as_str()) != opened);
        if let Some(name) = opened { self.text_order.push(name.to_owned()); }
    }

    /// Every resource's hold on the keys and typing ends (Esc held over a
    /// server screen): the resources that held them.
    fn let_go_of_keys(&mut self) -> Vec<String> {
        let before = self.typist().map(str::to_owned);
        let held: BTreeSet<String> = self.capture.keys().chain(self.text.keys()).cloned().collect();
        self.capture.clear();
        self.text.clear();
        self.route_text(None);
        self.retyped(before);
        held.into_iter().collect()
    }

    fn release_input(&mut self, owner: &str) {
        self.menu.withdraw(owner);
        let before = self.typist().map(str::to_owned);
        self.capture.remove(owner);
        self.text.remove(owner);
        self.pad_hidden.remove(owner);
        self.focus_disabled.remove(owner);
        self.blocked.remove(owner);
        self.block_claims.remove(owner);
        self.controls_only.remove(owner);
        self.route_text(None);
        self.retyped(before);
    }

    /// What a resource whose start failed may still hold: a script can ask
    /// for input, map marks, labels, people, the respawn hold or a wanted cap before a later
    /// load fails, and with no running VM stop() never releases them.
    fn release_failed_start(&mut self, owner: &str) {
        self.release_input(owner);
        let ks: Vec<u32> = self.panels.keys().copied().collect();
        for k in ks {
            self.take(k, owner);
        }
        end_route(owner);
        self.map_marks.remove(owner);
        self.map_numbers.release(owner);
        crate::map_icons::release(owner);
        self.release_peds(owner);

        crate::labels::release(owner);

        self.markers.release(owner);
        self.lights.release(owner);
        self.emergency.release(owner);
        self.fireproof.release(owner);
        crate::combat::release_hold(owner);
        crate::down::release(owner);
        crate::combat::release_wanted_cap(owner);
        crate::outfit::script_release(owner);
        crate::pose::pair::forget(&format!("{owner}/"));
        self.seat.forget(owner);
        self.fades.release(owner);
        self.ped_asks.forget(owner);
        self.fx.release(owner);
        self.targets.borrow_mut().release(owner);
    }

    /// Whether the race has the player's seat: a `race.seat` this frame, or
    /// the last frame's, unless this frame's forgets it. `seat.put` is
    /// refused then, and what it kept is dropped.
    fn race_holds(&self) -> bool {
        self.race_seat.map_or(self.race_seated, |car| car.is_some())
    }

    /// The people `owner` placed are no longer asked for; the next turn
    /// takes them away.
    fn release_peds(&mut self, owner: &str) {
        self.placed_peds.remove(owner);
        self.placed_changed.remove(owner);
        self.placed_clothes.remove(owner);
        self.placed_dressed.remove(owner);
        self.placed_walks.remove(owner);
        self.placed_walked.remove(owner);
        self.placed_states.remove(owner);
        self.placed_extras.remove(owner);
        self.forget_acts(owner);
    }

    /// `owner`'s list is another one, or gone: what was asked of the people in
    /// it goes with it.
    fn forget_acts(&mut self, owner: &str) {
        self.placed_acts.remove(owner);
        self.placed_aimed.take_if(|(o, _)| o == owner);
    }

    /// How many people the resources other than `owner` ask for.
    fn peds_placed_besides(&self, owner: &str) -> usize {
        self.placed_peds.iter().filter(|(o, _)| o.as_str() != owner).map(|(_, l)| l.len()).sum()
    }

    /// How many map marks one resource may have on this server
    /// (`map_marks_per_resource`; 100 when it says nothing).
    fn marks_each(&self) -> usize {
        crate::mark_quota::each(self.view.as_deref().and_then(|v| v.world).and_then(|(w, _)| w.map_marks_each))
    }

    /// How many of the game's 64 the race's own list may use: what the
    /// resources' people leave.
    fn race_room(&self) -> usize {
        crate::race_organizers::MOST.saturating_sub(self.peds_placed_besides(""))
    }

    fn expire_pages(&mut self, generation: impl Fn(&str) -> Option<u64>) {
        let before = self.typist().map(str::to_owned);
        for claims in [&mut self.capture, &mut self.text] {
            claims.retain(|owner, claim| claim.page.is_none() || generation(owner) == claim.page);
        }
        self.route_text(None);
        self.retyped(before);
    }

    /// The panel surface `k` is to show: of the resources with one there,
    /// the one holding the keys on top, else the one shown last.
    fn top(&self, k: u32) -> Option<&(String, Panel)> {
        let list = self.panels.get(&k)?;
        let rank = |(o, _): &&(String, Panel)| {
            self.holding(o)
                .then(|| self.held.iter().position(|h| h == o))
                .flatten()
        };
        list.iter()
            .filter(|e| rank(e).is_some())
            .max_by_key(rank)
            .or(list.last())
    }

    /// `owner`'s new rows on surface `k`.
    fn put(&mut self, k: u32, owner: &str, p: Panel) {
        let list = self.panels.entry(k).or_default();
        list.retain(|(o, _)| o != owner);
        list.push((owner.to_owned(), p));
    }

    /// `owner`'s panel off surface `k`; whether it had one there.
    fn take(&mut self, k: u32, owner: &str) -> bool {
        let Some(list) = self.panels.get_mut(&k) else {
            return false;
        };
        let had = list.len();
        list.retain(|(o, _)| o != owner);
        let taken = list.len() != had;
        if list.is_empty() {
            self.panels.remove(&k);
        }
        taken
    }

    /// What surface `k` is to do now: show the panel on top when it shows
    /// another resource's (or `again`, that one's new rows), hide when none
    /// is left; nothing when it already shows the right one.
    fn settle(&mut self, k: u32, again: bool) -> Option<Change> {
        match self.top(k).cloned() {
            Some((owner, p)) => {
                if !again && self.surfaces.get(&k) == Some(&owner) {
                    return None;
                }
                self.surfaces.insert(k, owner);
                Some(Change::Show(p))
            }
            None => self.surfaces.remove(&k).map(|_| Change::Hide),
        }
    }

    /// Every surface's [`settle`](Self::settle), once the keys changed hands.
    fn settle_all(&mut self) -> Vec<(u32, Change)> {
        let ks: BTreeSet<u32> = self
            .panels
            .keys()
            .chain(self.surfaces.keys())
            .copied()
            .collect();
        ks.into_iter()
            .filter_map(|k| self.settle(k, false).map(|c| (k, c)))
            .collect()
    }
}

/// What a surface is to do: show a resource's panel, or nothing.
#[derive(Debug, PartialEq)]
enum Change {
    Show(Panel),
    Hide,
}

/// Puts surface `k`'s [`Change`] on screen: drawn with egui where it draws,
/// the runner's text otherwise. Whether a panel shows.
fn apply(m: &Mod, sh: &mut Shared, k: u32, change: Change) -> bool {
    let s = if k == 0 { Surface::Menu } else { Surface::Hud };
    match change {
        Change::Show(p) => {
            // The console has the top right while it is open.
            if s == Surface::Hud && console::is_open() {
                sh.surfaces.remove(&k);
                return false;
            }
            if crate::ui::show_panel(m, s, &p) {
                if sh.native.remove(&k) {
                    m.hide_panel(s);
                }
                return true;
            }
            sh.native.insert(k);
            m.show_panel(s, &p)
        }
        Change::Hide => {
            sh.native.remove(&k);
            crate::ui::hide_panel(s);
            if !(s == Surface::Hud && console::is_open()) {
                m.hide_panel(s);
            }
            false
        }
    }
}

/// Which resource has the left when two want it, as the chat (its lines,
/// or its box) and the spawn menu: the one that took the keys last is on top
/// until it lets go, and lines that hold no keys never cover a menu.
fn apply_all(m: &Mod, sh: &mut Shared) {
    for (k, change) in sh.settle_all() {
        apply(m, sh, k, change);
    }
}

/// No borrow of Shared across a Lua call: its input functions borrow it too.
fn from_page<T>(shared: &RefCell<Shared>, owner: &str, page: Option<u64>, call: impl FnOnce() -> T) -> T {
    let old = std::mem::replace(&mut shared.borrow_mut().callback, page.map(|g| (owner.to_owned(), g)));
    let result = call();
    shared.borrow_mut().callback = old;
    result
}

/// A game control as scripts name it (`input.block`, `allow`): an `INPUT_*`
/// name, a short name, or the action's 32-bit hash.
fn control_of(name: &Value) -> mlua::Result<u32> {
    use crate::control_actions as control;
    match name {
        Value::String(name) => name.to_str().ok().and_then(|n| control::action(&n)),
        Value::Integer(n) => control::hash(*n as f64),
        Value::Number(n) => control::hash(*n),
        _ => None,
    }.ok_or_else(|| mlua::Error::runtime("expected an INPUT_* name or a non-zero 32-bit action hash"))
}

/// `allow` of `input.capture(true, { controls_only = true, allow = {...} })`:
/// at most [`crate::control_actions::PER_RESOURCE`] controls.
fn allowed_controls(opts: &Table) -> mlua::Result<BTreeSet<u32>> {
    let Some(list) = opts.get::<Option<Table>>("allow")? else { return Ok(BTreeSet::new()) };
    let mut allow = BTreeSet::new();
    for name in list.sequence_values::<Value>() {
        allow.insert(control_of(&name?)?);
        if allow.len() > crate::control_actions::PER_RESOURCE {
            return Err(mlua::Error::runtime(format!("allow lists at most {} controls", crate::control_actions::PER_RESOURCE)));
        }
    }
    Ok(allow)
}

fn input_claims(vm: &Vm, shared: &Rc<RefCell<Shared>>) -> Result<(), String> {
    for key in ["capture", "text"] {
        let (shared, owner) = (shared.clone(), vm.name().to_owned());
        vm.function("input", key, move |_, (on, opts): (bool, Option<Table>)| {
            if let Some(opts) = opts {
                if key == "capture" && opts.get::<Option<bool>>("controls_only")?.unwrap_or(false) {
                    let allow = allowed_controls(&opts)?;
                    let mut s = shared.borrow_mut();
                    if on {
                        s.controls_only.insert(owner.clone(), allow);
                    } else {
                        s.controls_only.remove(&owner);
                    }
                    return Ok(());
                }
                if opts.contains_key("allow")? {
                    return Err(mlua::Error::runtime("allow is for input.capture with controls_only = true"));
                }
            }
            let mut s = shared.borrow_mut();
            let before = s.typist().map(str::to_owned);
            let callback = s.callback.as_ref().filter(|(name, _)| name == &owner).map(|(_, g)| *g);
            let epoch = s.start_epoch;
            let claims = if key == "text" { &mut s.text } else { &mut s.capture };
            let mut opened = on && !claims.contains_key(&owner);
            if on {
                // Idempotent: a later handler cannot change an existing
                // native claim into a page claim (or vice versa).
                let page = callback.or_else(|| crate::nui::focused_input_generation(&owner));
                let claim = claims.entry(owner.clone()).or_insert(Claim { page, epoch });
                // A callback can reclaim before the next frame sweeps stale claims.
                if page.is_some() && claim.page.is_some() && page != claim.page {
                    opened = true;
                    *claim = Claim { page, epoch };
                }
            } else {
                claims.remove(&owner);
            }
            // Taking the keys anew puts it on top (a menu over the chat box).
            if opened {
                s.held.retain(|o| o != &owner);
                s.held.push(owner.clone());
            }
            if key == "text" { s.route_text(opened.then_some(owner.as_str())); }
            s.retyped(before);
            Ok(())
        })?;
    }
    let (focus_shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("input", "disable_focus", move |_, on: bool| {
        let mut s = focus_shared.borrow_mut();
        if on {
            s.focus_disabled.insert(owner.clone());
        } else {
            s.focus_disabled.remove(&owner);
        }
        Ok(())
    })?;
    let (hide_shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("input", "hide_pad", move |_, (name, on): (String, bool)| {
        let bit = pad_button(&name).ok_or_else(|| mlua::Error::runtime(format!("no pad button `{name}`")))?;
        let mut s = hide_shared.borrow_mut();
        let hidden = s.pad_hidden.entry(owner.clone()).or_insert(0);
        if on { *hidden |= bit } else { *hidden &= !bit }
        if *hidden == 0 {
            s.pad_hidden.remove(&owner);
        }
        Ok(())
    })?;
    // The game's own pause menu (with its settings), for a server that keeps its
    // button hidden: the button is shown pressed for a moment.
    let press_shared = shared.clone();
    vm.function("input", "open_pause_menu", move |_, ()| {
        press_shared.borrow_mut().pause_press = Some(PausePress::new(0x0001, PausePress::HELD));
        Ok(true)
    })?;
    // The same for the buttons that open and leave the game's own map.
    let press_shared = shared.clone();
    vm.function("input", "tap_pad", move |_, (name, ms): (String, Option<u32>)| {
        let bit = pad_button(&name).filter(|b| TAPPED & b != 0)
            .ok_or_else(|| mlua::Error::runtime(format!("no button to tap `{name}`: menu, view or b")))?;
        let held = std::time::Duration::from_millis(u64::from(ms.unwrap_or(150).clamp(50, 1500)));
        press_shared.borrow_mut().pause_press = Some(PausePress::new(bit, held));
        Ok(true)
    })?;
    // NextM: the runner's own first-person view, on and off.
    vm.function("input", "first_person", |_, ()| Ok(crate::game_input::first_person()))?;
    vm.function("input", "overlay", |_, ()| Ok(crate::map_visibility::which()))?;
    // Closes the game as its window's cross does. Only from a page the player
    // is using (it has their mouse), so a script can't do it behind their back.
    let owner = vm.name().to_owned();
    vm.function("", "QuitGame", move |_, ()| {
        Ok(crate::nui::owns_focus(&owner) && crate::quit::quit().is_ok())
    })?;
    let (shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("input", "block", move |_, (name, on, claim): (Value, bool, Option<String>)| {
        use crate::control_actions as control;
        let action = control_of(&name)?;
        let claim = claim.unwrap_or_default();
        if claim.len() > 32 {
            return Err(mlua::Error::runtime("a claim name is at most 32 bytes"));
        }
        let mut s = shared.borrow_mut();
        let has = |s: &Shared| s.block_claims.get(&owner).and_then(|a| a.get(&action)).is_some_and(|c| c.contains(&claim));
        if on == has(&s) {
            // This claim already holds it, or never did: nothing changes.
            return Ok(false);
        }
        let claims_held = s.block_claims.get(&owner).map_or(0, |a| a.values().map(|c| c.len()).sum::<usize>());
        if on && claims_held >= control::CLAIMS_PER_RESOURCE {
            return Err(mlua::Error::runtime("too many block claims for this resource"));
        }
        if on && !s.blocked.get(&owner).is_some_and(|held| held.contains(&action)) {
            if s.blocked.get(&owner).is_some_and(|held| held.len() >= control::PER_RESOURCE) {
                return Err(mlua::Error::runtime("too many blocked controls for this resource"));
            }
            if !s.blocked.values().any(|held| held.contains(&action))
                && blocked_actions(&s).len() >= control::ALL
            {
                return Err(mlua::Error::runtime("too many blocked controls across resources"));
            }
        }
        let actions = s.block_claims.entry(owner.clone()).or_default();
        let claims = actions.entry(action).or_default();
        if on { claims.insert(claim); } else { claims.remove(&claim); }
        let last_gone = claims.is_empty();
        if last_gone {
            actions.remove(&action);
            if actions.is_empty() {
                s.block_claims.remove(&owner);
            }
        }
        let held = s.blocked.entry(owner.clone()).or_default();
        if on { held.insert(action); } else if last_gone { held.remove(&action); }
        if held.is_empty() {
            s.blocked.remove(&owner);
        }
        // This claim took the block, or gave it up.
        Ok(true)
    })?;
    Ok(())
}

/// `world_system.set` and `world_system.get` (the game's world systems in
/// this game), `interaction.block` and `interaction.list` (the game's own
/// interactions).
fn game_switches(vm: &Vm, m: &Mod) -> Result<(), String> {
    fn system_of(v: &Value) -> mlua::Result<u32> {
        let hash = match v {
            Value::String(s) => s.to_str().ok().and_then(|t| larp_net::world::world_system(&t)),
            Value::Integer(n) => crate::control_actions::hash(*n as f64),
            Value::Number(n) => crate::control_actions::hash(*n),
            _ => None,
        };
        hash.ok_or_else(|| mlua::Error::runtime("a world system is a known name (\"ATMs\", \"PlayerVehicles\"...) or its hash, 1 to 8 hex digits"))
    }
    let owner = vm.name().to_owned();
    vm.function("world_system", "set", move |_, (name, on): (Value, Option<bool>)| {
        let system = system_of(&name)?;
        crate::world_systems::set_local(&owner, system, on).map_err(mlua::Error::runtime)
    })?;
    let mm = m.clone();
    vm.function("world_system", "get", move |_, name: Value| Ok(crate::world_systems::read(&mm, system_of(&name)?)))?;
    let owner = vm.name().to_owned();
    vm.function("interaction", "block", move |_, (action, on, opts): (Value, bool, Option<Table>)| {
        let actions = match &action {
            Value::String(s) => s.to_str().ok().and_then(|t| crate::interactions::actions_named(&t)),
            Value::Integer(n) => crate::interactions::action_number(*n as f64).map(|a| vec![a]),
            Value::Number(n) => crate::interactions::action_number(*n).map(|a| vec![a]),
            _ => None,
        }
        .ok_or_else(|| mlua::Error::runtime("an interaction is a preset name (interaction.list) or a game action's id, 1 to 8 hex digits"))?;
        let (car, claim) = match &opts {
            None => (None, String::new()),
            Some(t) => {
                let car = match t.raw_get::<Value>("entity")? {
                    Value::Nil => None,
                    v => Some(crate::car_doors::obj_id(&v).map_err(mlua::Error::runtime)?.ok_or_else(|| mlua::Error::runtime("entity is a shared car's id"))?),
                };
                let claim: Option<String> = t.raw_get("claim")?;
                (car, claim.unwrap_or_default())
            }
        };
        if claim.len() > 32 {
            return Err(mlua::Error::runtime("a claim name is at most 32 bytes"));
        }
        crate::interactions::block(&owner, &actions, car, on, &claim).map_err(mlua::Error::runtime)
    })?;
    vm.function("interaction", "list", |lua, ()| {
        let t = lua.create_table()?;
        for (name, ids) in crate::interactions::PRESETS {
            let list = lua.create_table()?;
            for (i, id) in ids.iter().enumerate() {
                list.raw_set(i + 1, format!("{id:08x}"))?;
            }
            t.raw_set(*name, list)?;
        }
        Ok(t)
    })?;
    Ok(())
}

/// What Ctrl+V types: Windows sends it as this character.
const CTRL_V: char = '\u{16}';

/// What was typed for a script's box, with each Ctrl+V made the clipboard's
/// text. The clipboard is read for that key and at no other time: a script
/// has no way to ask for it.
fn with_paste(typed: String, clipboard: impl Fn() -> Option<String>) -> String {
    if !typed.contains(CTRL_V) {
        return typed;
    }
    typed.replace(CTRL_V, &clipboard().unwrap_or_default())
}

#[test]
fn ctrl_v_types_the_clipboard_and_nothing_else_reads_it() {
    let unread = || -> Option<String> { panic!("the clipboard was read without Ctrl+V") };
    assert_eq!(with_paste("hello\r".into(), unread), "hello\r");
    assert_eq!(with_paste(String::new(), unread), "");
    let clip = |text: &'static str| move || Some(text.to_owned());
    assert_eq!(with_paste("a\u{16}b".into(), clip("é ok")), "aé okb", "in its place");
    assert_eq!(with_paste("\u{16}\u{16}".into(), clip("x")), "xx", "twice");
    assert_eq!(with_paste("a\u{16}".into(), || None), "a", "no text there");
}

/// Register a PNG declared in this resource's files. Returns a sprite for
/// map.marks, or nil and a reason so the caller can use a built-in sprite.
fn map_icon(vm: &Vm, files: std::collections::BTreeMap<String, String>, supported: bool) -> Result<(), String> {
    let owner = vm.name().to_owned();
    vm.function("map", "icon", move |_, (name, path): (String, Option<String>)| {
        use base64::Engine as _;
        let Some(path) = path else {
            crate::map_icons::remove(&owner, &name);
            return Ok((None, None));
        };
        if !supported { return Ok((None, Some("map icons are unavailable".to_owned()))); }
        if !path.to_ascii_lowercase().ends_with(".png") || path.contains("..") || path.contains(':') || path.starts_with('/') || path.contains('\\') {
            return Ok((None, Some("use a declared resource PNG path".to_owned())));
        }
        let Some(data) = files.get(&path) else { return Ok((None, Some("PNG is not in this resource's files".to_owned()))); };
        if data.len() > 409_600 { return Ok((None, Some("PNG exceeds 300 KiB".to_owned()))); }
        let bytes = match base64::engine::general_purpose::STANDARD.decode(data) {
            Ok(bytes) => bytes,
            Err(_) => return Ok((None, Some("invalid PNG encoding".to_owned()))),
        };
        match crate::map_icons::set(&owner, &name, &bytes) {
            Ok(sprite) => Ok((Some(sprite), None)),
            Err(why) => Ok((None, Some(why))),
        }
    })
}

/// `map.marks(list)`: this resource's marks on the map, a list of
/// `{x, y, z, kind, label?}` as `race.marks` takes them (`next` and `finish`
/// also stand as the game's checkpoint beam). Nil or an empty list takes them
/// off. All resources share [`crate::race::MAX_MARKS`] (500), each up to its own
/// share ([`crate::mark_quota`]): a list over either raises, and the last list
/// stays. True when this build can draw them; false: show it another way.
fn map_marks(vm: &Vm, shared: &Rc<RefCell<Shared>>, supported: bool) -> Result<(), String> {
    let (shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("map", "marks", move |_, list: Option<Table>| {
        let marks = match list {
            Some(l) => crate::race::parse(&l)?,
            None => Vec::new(),
        };
        if !supported {
            return Ok(false);
        }
        let mut sh = shared.borrow_mut();
        let each = sh.marks_each();
        if let Err(why) = crate::mark_quota::check(&owner, marks.len(), each, &sh.map_marks) {
            sh.marks_refused.note(&owner, &why);
            return Err(mlua::Error::runtime(why));
        }
        if marks.is_empty() {
            sh.map_marks.remove(&owner);
        } else {
            sh.map_marks.insert(owner.clone(), marks);
        }
        Ok(true)
    })
}

/// `map.numbers(list, options)`: this resource's numbers on the map
/// ([`crate::map_numbers`]), in place of the last list. Nil or an empty list
/// takes them off. False when this build can't draw them.
fn map_numbers(vm: &Vm, shared: &Rc<RefCell<Shared>>, supported: bool) -> Result<(), String> {
    let (shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("map", "numbers", move |_, (list, options): (Option<Table>, Option<Table>)| {
        let asked = crate::map_numbers::parse(list, options)?;
        if supported {
            shared.borrow_mut().map_numbers.set(&owner, asked);
        }
        Ok(supported)
    })
}

/// `peds.pieces(index)`.
fn placed_pieces(vm: &Vm, shared: &Rc<RefCell<Shared>>, m: &Mod) -> Result<(), String> {
    // `peds.pieces(index)`: the pieces a person this resource placed is drawn
    // with, as `skin.pieces` gives the player's, or nil and why.
    let (pieces_shared, owner, pm) = (shared.clone(), vm.name().to_owned(), m.clone());
    vm.function("peds", "pieces", move |lua, index: i64| {
        use mlua::IntoLuaMulti;
        let ped = usize::try_from(index - 1).ok().and_then(|i| {
            pieces_shared.borrow().placed_guids.get(&owner).and_then(|l| l.get(i).copied().flatten())
        });
        let Some(ped) = ped else {
            return (Value::Nil, "nobody of that number is here").into_lua_multi(lua);
        };
        match crate::outfit::pieces_of(&pm, ped) {
            Ok((pieces, unread)) => {
                let list = lua.create_table()?;
                for p in &pieces {
                    let row = lua.create_table()?;
                    row.set("piece", p.text())?;
                    row.set("category", p.name.clone().unwrap_or_else(|| format!("{:08x}", p.category)))?;
                    row.set("clothes", p.clothes)?;
                    list.push(row)?;
                }
                (list, unread as i64).into_lua_multi(lua)
            }
            Err(why) => (Value::Nil, why).into_lua_multi(lua),
        }
    })?;
    Ok(())
}

/// `peds.place(list)` and `peds.clear()`: standing people for this resource,
/// as the race has for its organizers. `list` is up to
/// [`PER_RESOURCE`](crate::race_organizers::PER_RESOURCE) of
/// `{x, y, z, heading?, model}` (a hex hash); it replaces the last list, and
/// the same list again does nothing. Each game makes its own people within
/// 120 m of its player. Returns true, or false and why: the build cannot
/// make them, the game's 64 are used up by the race and other resources, or
/// the list changed less than a second ago. `peds.clear()` takes them all
/// away, and is never refused.
/// What a script asked of a placed person beyond standing and walking, carried
/// out on the next frame: the game's own spot near a place, a scenario at
/// exactly a place, or the game's wandering around one.
#[derive(Clone, Copy, Debug, PartialEq)]
enum SpotAsk {
    Nearest { at: [f32; 3], radius: f32, ms: i32 },
    At { hash: u32, at: [f32; 3], heading: f32, ms: i32, sitting: bool, teleport: bool, degrees: bool },
    Wander { at: [f32; 3], radius: f32 },
}

/// `{x, y, z}` from a script, for `what`, at most [`race_organizers::WALK_MOST`]
/// from where `owner`'s person `index` (from 1) is made: the index from 0 and
/// the place, or false and why.
fn spot_place(
    sh: &Shared,
    owner: &str,
    what: &str,
    index: i64,
    to: &Table,
) -> mlua::Result<Result<(usize, [f32; 3], crate::race_organizers::Want), &'static str>> {
    let num = |k: &str| -> mlua::Result<f32> {
        match to.get::<Value>(k)? {
            Value::Number(v) if v.is_finite() && v.abs() < 100_000.0 => Ok(v as f32),
            Value::Integer(v) if v.abs() < 100_000 => Ok(v as f32),
            _ => Err(mlua::Error::runtime(format!("peds.{what}: a place needs a number {k}"))),
        }
    };
    let at = [num("x")?, num("y")?, num("z")?];
    let Some(i) = usize::try_from(index - 1).ok() else { return Ok(Err("nobody of that number")) };
    let Some(want) = sh.placed_peds.get(owner).and_then(|l| l.get(i)).copied() else {
        return Ok(Err("nobody of that number"));
    };
    let gap = ((at[0] - want.at[0]).powi(2) + (at[1] - want.at[1]).powi(2) + (at[2] - want.at[2]).powi(2)).sqrt();
    if gap > crate::race_organizers::WALK_MOST {
        return Err(mlua::Error::runtime(format!(
            "peds.{what}: at most {} m from where the person is made",
            crate::race_organizers::WALK_MOST
        )));
    }
    Ok(Ok((i, at, want)))
}

fn placed_peds(vm: &Vm, shared: &Rc<RefCell<Shared>>, supported: bool) -> Result<(), String> {
    use crate::race_organizers as org;
    let (place_shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("peds", "place", move |_, list: Table| {
        let want = org::parse_placed(&list)?;
        let clothes = placed_clothes(&list)?;
        let extras = placed_extras(&list)?;
        let walks = placed_walks(&list, &want)?;
        if !supported {
            return Ok((false, Some("this build cannot place people")));
        }
        let mut sh = place_shared.borrow_mut();
        let now = std::time::Instant::now();
        let same = |old: &Vec<org::Want>| org::same_people(old, &want);
        if sh.placed_peds.get(&owner).map_or(want.is_empty(), same) {
            // Facing another way: turned where they stand, as often as asked.
            if let Some(old) = sh.placed_peds.get_mut(&owner) {
                *old = want;
                // What they do: as often as asked, as a turn.
                sh.placed_extras.insert(owner.clone(), extras);
            }
            // The same people: only what they wear, or where they walk, may
            // have changed. They are dressed again or turn and go, not made
            // again, a few times a second at most.
            let same_walks = sh.placed_walks.get(&owner).map_or(walks.iter().all(Option::is_none), |old| *old == walks);
            if sh.placed_clothes.get(&owner).map_or(true, |old| *old == clothes) {
                if same_walks {
                    return Ok((true, None));
                }
                if sh.placed_walked.get(&owner).is_some_and(|at| now.saturating_duration_since(*at) < org::WALK_EVERY) {
                    return Ok((false, Some("walked less than a quarter of a second ago")));
                }
                sh.placed_walked.insert(owner.clone(), now);
                sh.placed_walks.insert(owner.clone(), walks);
                return Ok((true, None));
            }
            if sh.placed_dressed.get(&owner).is_some_and(|at| now.saturating_duration_since(*at) < org::DRESS_EVERY) {
                return Ok((false, Some("dressed less than a quarter of a second ago")));
            }
            sh.placed_dressed.insert(owner.clone(), now);
            sh.placed_clothes.insert(owner.clone(), clothes);
            sh.placed_walks.insert(owner.clone(), walks);
            return Ok((true, None));
        }
        if !org::fits(sh.race_organizers.len(), sh.peds_placed_besides(&owner), want.len()) {
            return Ok((
                false,
                Some("the game's 64 people are used up by the race and other resources"),
            ));
        }
        if !org::may_change(sh.placed_changed.get(&owner).copied(), now) {
            return Ok((false, Some("changed less than a second ago")));
        }
        sh.placed_changed.insert(owner.clone(), now);
        // What is known, and asked, is of the people before.
        sh.placed_states.remove(&owner);
        sh.forget_acts(&owner);
        if want.is_empty() {
            sh.placed_peds.remove(&owner);
            sh.placed_clothes.remove(&owner);
            sh.placed_extras.remove(&owner);
            sh.placed_walks.remove(&owner);
        } else {
            sh.placed_peds.insert(owner.clone(), want);
            sh.placed_clothes.insert(owner.clone(), clothes);
            sh.placed_extras.insert(owner.clone(), extras);
            sh.placed_walks.insert(owner.clone(), walks);
        }
        Ok((true, None))
    })?;
    // `peds.move(index, {x, y, z, heading?})`: that person set down exactly
    // `peds.use_spot(index, {x, y, z}, radius?, seconds?)`: the game's own
    // scenario spot nearest there (a chair, a bed) used by that person, the
    // game's way; `peds.on_spot(index)`: whether the game has them on one.
    let (spot_shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("peds", "use_spot", move |_, (index, to, radius, seconds): (i64, Table, Option<f64>, Option<f64>)| {
        let radius = match radius {
            None => 2.0,
            Some(r) if r.is_finite() && r > 0.0 && r <= 10.0 => r as f32,
            Some(_) => return Err(mlua::Error::runtime("peds.use_spot: the radius is above 0, at most 10 metres")),
        };
        let ms = match seconds {
            None => -1,
            Some(v) if v.is_finite() && v >= 1.0 && v <= 3600.0 => (v * 1000.0) as i32,
            Some(_) => return Err(mlua::Error::runtime("peds.use_spot: seconds is 1 to 3600")),
        };
        let mut sh = spot_shared.borrow_mut();
        let (i, at, _) = match spot_place(&sh, &owner, "use_spot", index, &to)? {
            Ok(p) => p,
            Err(why) => return Ok((false, Some(why))),
        };
        sh.placed_spots.retain(|(o, n, _)| !(o == &owner && *n == i));
        sh.placed_spots.push((owner.clone(), i, SpotAsk::Nearest { at, radius, ms }));
        Ok((true, None))
    })?;
    // `peds.scenario_at(index, hash, {x, y, z, heading?}, opts?)`: one of the
    // game's scenarios started exactly there; `peds.wander(index, {x, y, z}, radius?)`:
    // the game's own wandering around a place.
    let (at_shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("peds", "scenario_at", move |_, (index, hash, to, opts): (i64, Value, Table, Option<Table>)| {
        let hash = match &hash {
            Value::String(t) => crate::server_npcs::scenario_text(&t.to_str()?),
            Value::Integer(n) => crate::server_npcs::scenario_number(*n as f64),
            Value::Number(n) => crate::server_npcs::scenario_number(*n),
            _ => None,
        }
        .ok_or_else(|| mlua::Error::runtime("peds.scenario_at: a scenario is its hash, 1 to 8 hex digits or a whole number"))?;
        let heading = match to.get::<Value>("heading")? {
            Value::Nil => None,
            Value::Number(v) if v.is_finite() => Some(v as f32),
            Value::Integer(v) => Some(v as f32),
            _ => return Err(mlua::Error::runtime("peds.scenario_at: heading is a number")),
        };
        let flag = |k: &str, default: bool| -> mlua::Result<bool> {
            match opts.as_ref().map(|o| o.get::<Value>(k)).transpose()?.unwrap_or(Value::Nil) {
                Value::Nil => Ok(default),
                Value::Boolean(b) => Ok(b),
                _ => Err(mlua::Error::runtime(format!("peds.scenario_at: {k} is true or false"))),
            }
        };
        let (sitting, teleport, degrees) = (flag("sitting", false)?, flag("teleport", false)?, flag("degrees", true)?);
        let ms = match opts.as_ref().map(|o| o.get::<Value>("seconds")).transpose()?.unwrap_or(Value::Nil) {
            Value::Nil => -1,
            Value::Number(v) if v.is_finite() && (1.0..=3600.0).contains(&v) => (v * 1000.0) as i32,
            Value::Integer(v) if (1..=3600).contains(&v) => (v * 1000) as i32,
            _ => return Err(mlua::Error::runtime("peds.scenario_at: seconds is 1 to 3600")),
        };
        let mut sh = at_shared.borrow_mut();
        let (i, at, want) = match spot_place(&sh, &owner, "scenario_at", index, &to)? {
            Ok(p) => p,
            Err(why) => return Ok((false, Some(why))),
        };
        let heading = heading.unwrap_or(want.heading);
        sh.placed_spots.retain(|(o, n, _)| !(o == &owner && *n == i));
        sh.placed_spots.push((owner.clone(), i, SpotAsk::At { hash, at, heading, ms, sitting, teleport, degrees }));
        Ok((true, None))
    })?;
    let (wander_shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("peds", "wander", move |_, (index, to, radius): (i64, Table, Option<f64>)| {
        let radius = match radius {
            None => 8.0,
            Some(r) if r.is_finite() && r > 0.0 && r <= 50.0 => r as f32,
            Some(_) => return Err(mlua::Error::runtime("peds.wander: the radius is above 0, at most 50 metres")),
        };
        let mut sh = wander_shared.borrow_mut();
        let (i, at, _) = match spot_place(&sh, &owner, "wander", index, &to)? {
            Ok(p) => p,
            Err(why) => return Ok((false, Some(why))),
        };
        sh.placed_spots.retain(|(o, n, _)| !(o == &owner && *n == i));
        sh.placed_spots.push((owner.clone(), i, SpotAsk::Wander { at, radius }));
        Ok((true, None))
    })?;
    // there (a seat, a spot by the stove), without being made again.
    let (move_shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("peds", "move", move |_, (index, to): (i64, Table)| {
        let num = |k: &str| -> mlua::Result<f32> {
            match to.get::<Value>(k)? {
                Value::Number(v) if v.is_finite() && v.abs() < 100_000.0 => Ok(v as f32),
                Value::Integer(v) if v.abs() < 100_000 => Ok(v as f32),
                _ => Err(mlua::Error::runtime(format!("peds.move: a place needs a number {k}"))),
            }
        };
        let at = [num("x")?, num("y")?, num("z")?];
        let heading = match to.get::<Value>("heading")? {
            Value::Nil => None,
            Value::Number(v) if v.is_finite() => Some(v as f32),
            Value::Integer(v) => Some(v as f32),
            _ => return Err(mlua::Error::runtime("peds.move: heading is a number")),
        };
        let mut sh = move_shared.borrow_mut();
        let Some(i) = usize::try_from(index - 1).ok() else { return Ok((false, Some("nobody of that number"))) };
        let Some(want) = sh.placed_peds.get(&owner).and_then(|l| l.get(i)).copied() else {
            return Ok((false, Some("nobody of that number")));
        };
        let gap = ((at[0] - want.at[0]).powi(2) + (at[1] - want.at[1]).powi(2) + (at[2] - want.at[2]).powi(2)).sqrt();
        if gap > crate::race_organizers::WALK_MOST {
            return Err(mlua::Error::runtime(format!(
                "peds.move: at most {} m from where the person is made",
                crate::race_organizers::WALK_MOST
            )));
        }
        let heading = heading.unwrap_or(want.heading);
        sh.placed_moves.retain(|(o, n, _)| !(o == &owner && *n == i));
        sh.placed_moves.push((owner.clone(), i, [at[0], at[1], at[2], heading]));
        Ok((true, None))
    })?;
    let (looks_shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("peds", "presets", move |lua, ()| {
        let t = lua.create_table()?;
        if let Some(looks) = looks_shared.borrow().placed_looks.get(&owner) {
            for (i, look) in looks.iter().enumerate() {
                match look {
                    Some(key) => t.raw_set(i + 1, format!("{key:08x}"))?,
                    None => t.raw_set(i + 1, false)?,
                }
            }
        }
        Ok(t)
    })?;
    let (states_shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("peds", "states", move |lua, ()| {
        let (states, missing) = (lua.create_table()?, lua.create_table()?);
        let sh = states_shared.borrow();
        // Those just asked for have no state before the next frame.
        let asked = sh.placed_peds.get(&owner).map_or(0, Vec::len);
        let known = sh.placed_states.get(&owner).map(Vec::as_slice).unwrap_or(&[]);
        for i in 0..asked {
            let (state, unknown) = match known.get(i) {
                Some(org::PlacedState::Here) => ("here", None),
                Some(org::PlacedState::Failed(look)) => ("failed", look.as_ref().map(|l| &l.unknown)),
                Some(org::PlacedState::Waiting) | None => ("waiting", None),
            };
            states.raw_set(i + 1, state)?;
            match unknown {
                Some(u) => missing.raw_set(i + 1, u.iter().map(|p| format!("{p:08x}")).collect::<Vec<_>>())?,
                None => missing.raw_set(i + 1, false)?,
            }
        }
        Ok((states, missing))
    })?;
    let (act_shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("peds", "act", move |_, (index, act): (i64, String)| {
        use crate::placed_acts::Act;
        let act = match act.as_str() {
            "stand" => None,
            "hands_up" => Some(Act::HandsUp),
            "cower" => Some(Act::Cower),
            _ => return Err(mlua::Error::runtime("act: \"stand\", \"hands_up\" or \"cower\"")),
        };
        Ok(ask_placed(&mut act_shared.borrow_mut(), &owner, supported, index, act))
    })?;
    // `peds.chase(index, id, opts?)` and `peds.attack(index, id, opts?)`:
    // the person goes after player `id` (our own player, or one whose copy
    // this game has), until `peds.act(index, "stand")`.
    let pursue = |attack: bool| {
        let (sh, owner) = (shared.clone(), vm.name().to_owned());
        let name = if attack { "attack" } else { "chase" };
        move |_: &Lua, (index, id, opts): (i64, Value, Option<Table>)| {
            let pursuit = pursuit(name, attack, &id, opts.as_ref())?;
            let mut s = sh.borrow_mut();
            let here = s.me.as_ref().is_some_and(|(me, _)| *me == pursuit.target)
                || s.view
                    .as_ref()
                    .is_some_and(|v| v.players.contains_key(&pursuit.target));
            if supported && s.placed_peds.get(&owner).is_some_and(|l| !l.is_empty()) && !here {
                return Ok((false, Some("no such player here")));
            }
            Ok(ask_placed(
                &mut s,
                &owner,
                supported,
                index,
                Some(crate::placed_acts::Act::Pursue(pursuit)),
            ))
        }
    };
    vm.function("peds", "chase", pursue(false))?;
    vm.function("peds", "attack", pursue(true))?;
    // `peds.ride(index, id, opts?)`: the person sits in the car player `id`
    // is in (this game's copy), and gets out beside it with them, until
    // `peds.act(index, "stand")`.
    let (ride_shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("peds", "ride", move |_, (index, id, opts): (i64, Value, Option<Table>)| {
        let target = match id {
            Value::Integer(i) if i >= 0 && i <= i64::from(u32::MAX) => i as u32,
            Value::Number(f) if f.fract() == 0.0 && f >= 0.0 && f <= f64::from(u32::MAX) => f as u32,
            _ => return Err(mlua::Error::runtime("peds.ride: the player is an id")),
        };
        let seat = match opts.as_ref().map(|o| o.get::<Value>("seat")).transpose()? {
            None | Some(Value::Nil) => None,
            Some(Value::Integer(i)) if (0..=14).contains(&i) => Some(i as i32),
            Some(Value::Number(f)) if f.fract() == 0.0 && (0.0..=14.0).contains(&f) => Some(f as i32),
            _ => return Err(mlua::Error::runtime("peds.ride: seat is a passenger seat, 0 to 14")),
        };
        let mut s = ride_shared.borrow_mut();
        let here = s.me.as_ref().is_some_and(|(me, _)| *me == target)
            || s.view.as_ref().is_some_and(|v| v.players.contains_key(&target));
        if supported && s.placed_peds.get(&owner).is_some_and(|l| !l.is_empty()) && !here {
            return Ok((false, Some("no such player here")));
        }
        let ride = crate::placed_acts::Ride { target, seat };
        Ok(ask_placed(&mut s, &owner, supported, index, Some(crate::placed_acts::Act::Ride(ride))))
    })?;
    let (play_shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("peds", "play", move |_, (index, dict, clip, opts): (i64, String, String, Option<Table>)| {
        let how = opts.as_ref().map(anim_how).transpose()?.unwrap_or_default();
        let clip = crate::anim::placed_clip(&dict, &clip, how).map_err(mlua::Error::runtime)?;
        let act = Some(crate::placed_acts::Act::Clip(clip));
        Ok(ask_placed(&mut play_shared.borrow_mut(), &owner, supported, index, act))
    })?;
    let (aimed_shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("peds", "aimed", move |_, ()| {
        let sh = aimed_shared.borrow();
        Ok(sh.placed_aimed.as_ref().filter(|(o, _)| *o == owner).map(|(_, i)| i + 1))
    })?;
    let (shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("peds", "clear", move |_, ()| {
        let mut sh = shared.borrow_mut();
        sh.placed_peds.remove(&owner);
        sh.placed_clothes.remove(&owner);
        sh.placed_extras.remove(&owner);
        sh.forget_acts(&owner);
        sh.placed_walks.remove(&owner);
        Ok(true)
    })
}

/// What each person in a `peds.place` list does beyond standing, in its
/// order: its `scenario`, a hash ([`crate::server_npcs::scenario_text`]).
fn placed_extras(list: &Table) -> mlua::Result<Vec<crate::server_npcs::Extras>> {
    let mut out = Vec::new();
    for person in list.sequence_values::<Table>() {
        let person = person?;
        let friend = match person.get::<Value>("friend")? {
            Value::Nil => false,
            Value::Boolean(b) => b,
            _ => return Err(mlua::Error::runtime("peds.place: friend is true or false")),
        };
        let scenario = match person.get::<Value>("scenario")? {
            Value::Nil => None,
            Value::String(s) => Some(crate::server_npcs::scenario_text(&s.to_str()?)),
            Value::Integer(n) => Some(crate::server_npcs::scenario_number(n as f64)),
            Value::Number(n) => Some(crate::server_npcs::scenario_number(n)),
            _ => Some(None),
        };
        if scenario == Some(None) {
            return Err(mlua::Error::runtime("peds.place: a scenario is its hash, 1 to 8 hex digits or a whole number"));
        }
        out.push(crate::server_npcs::Extras { scenario: scenario.flatten(), friend, ..crate::server_npcs::Extras::PLACED });
        if out.len() > crate::race_organizers::PER_RESOURCE {
            break;
        }
    }
    Ok(out)
}

/// `ped.describe`'s table: only what was read; the rest is nil.
fn description_table(lua: &Lua, d: &crate::describe::Description) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("on_foot", d.on_foot)?;
    t.set("heading", d.heading)?;
    t.set("direction", d.direction)?;
    t.set("street", d.street.clone())?;
    t.set("cross", d.cross.clone())?;
    if let Some(outfit) = &d.outfit {
        let o = lua.create_table()?;
        for (kind, category, piece) in outfit {
            let w = lua.create_table()?;
            w.set("category", category.as_str())?;
            w.set("piece", piece.as_str())?;
            o.set(*kind, w)?;
        }
        t.set("outfit", o)?;
    }
    if let Some(v) = &d.vehicle {
        let c = lua.create_table()?;
        c.set("model", v.model.map(|m| format!("{m:016x}")))?;
        c.set("class", v.class)?;
        c.set("plate", v.plate.clone())?;
        c.set("object", v.object)?;
        c.set("driver", v.driver)?;
        for (key, paint) in [("primary", &v.primary), ("secondary", &v.secondary)] {
            if let Some(p) = paint {
                let pt = lua.create_table()?;
                pt.set("item", format!("{:08x}", p.item))?;
                let [r, g, b] = p.rgb;
                (pt.set("r", r)?, pt.set("g", g)?, pt.set("b", b)?);
                pt.set("colour", p.word)?;
                c.set(key, pt)?;
            }
        }
        t.set("vehicle", c)?;
    }
    Ok(t)
}

/// The pursuit `peds.chase` (`attack` false) or `peds.attack` asks for:
/// player `id`, a whole number from 0, and its options, checked. A chase
/// takes `{speed?, distance?, car?}`, an attack `{weapon?, ammo?}`.
fn pursuit(
    name: &str,
    attack: bool,
    id: &Value,
    opts: Option<&Table>,
) -> mlua::Result<crate::placed_acts::Pursuit> {
    let bad = |why: &str| mlua::Error::runtime(format!("peds.{name}: {why}"));
    let target = match id {
        Value::Integer(n) => u32::try_from(*n).ok(),
        Value::Number(n) if n.fract() == 0.0 && *n >= 0.0 && *n <= f64::from(u32::MAX) => {
            Some(*n as u32)
        }
        _ => None,
    }
    .ok_or_else(|| bad("the player's id is a whole number from 0"))?;
    let mut p = crate::placed_acts::Pursuit {
        target,
        attack,
        car: false,
        speed: 2.0,
        distance: 2.0,
        weapon: None,
    };
    let Some(opts) = opts else { return Ok(p) };
    let known: &[&str] = if attack {
        &["weapon", "ammo"]
    } else {
        &["speed", "distance", "car"]
    };
    for pair in opts.pairs::<Value, Value>() {
        let (k, _) = pair?;
        let key = match &k {
            Value::String(k) => k.to_string_lossy(),
            _ => String::new(),
        };
        if !known.contains(&key.as_str()) {
            return Err(bad(&format!("options are {}", known.join(", "))));
        }
    }
    if attack {
        let ammo = match opts.get::<Value>("ammo")? {
            Value::Nil => None,
            Value::Integer(n) if (1..=9999).contains(&n) => Some(n as u32),
            Value::Number(n) if n.fract() == 0.0 && (1.0..=9999.0).contains(&n) => Some(n as u32),
            _ => return Err(bad("ammo is a whole number from 1 to 9999")),
        };
        match opts
            .get::<Option<String>>("weapon")
            .map_err(|_| bad("weapon is a key of 8 hex digits"))?
        {
            Some(key) => {
                let key = key.trim_start_matches("0x").to_ascii_lowercase();
                if !crate::gamemode::WEAPONS.contains(&key.as_str()) {
                    return Err(bad(&format!("not a known weapon: {key}")));
                }
                let weapon = u32::from_str_radix(&key, 16)
                    .map_err(|_| bad("weapon is a key of 8 hex digits"))?;
                p.weapon = Some((weapon, ammo.unwrap_or(100)));
            }
            None if ammo.is_some() => return Err(bad("ammo goes with a weapon")),
            None => {}
        }
        return Ok(p);
    }
    p.speed = match opts.get::<Value>("speed")? {
        Value::Nil => 2.0,
        Value::String(s) if s == "walk" => 1.0,
        Value::String(s) if s == "run" => 2.0,
        Value::String(s) if s == "sprint" => 3.0,
        _ => return Err(bad("speed is \"walk\", \"run\" or \"sprint\"")),
    };
    p.distance = match opts.get::<Value>("distance")? {
        Value::Nil => 2.0,
        Value::Integer(n) if (1..=50).contains(&n) => n as f32,
        Value::Number(n) if (0.5..=50.0).contains(&n) => n as f32,
        _ => return Err(bad("distance is 0.5 to 50 metres")),
    };
    p.car = match opts.get::<Value>("car")? {
        Value::Nil => false,
        Value::Boolean(b) => b,
        _ => return Err(bad("car is true or false")),
    };
    Ok(p)
}

/// `peds.act` and `peds.play`: asks `act` (none: stand) of person `index`,
/// from 1, of `owner`'s list. True, or false and why.
fn ask_placed(
    sh: &mut Shared,
    owner: &str,
    supported: bool,
    index: i64,
    act: Option<crate::placed_acts::Act>,
) -> (bool, Option<&'static str>) {
    if !supported {
        return (false, Some("this build cannot place people"));
    }
    let placed = sh.placed_peds.get(owner).map_or(0, Vec::len);
    let Some(i) = usize::try_from(index).ok().and_then(|i| i.checked_sub(1)).filter(|&i| i < placed) else {
        return (false, Some("nobody is placed under that number"));
    };
    let acts = sh.placed_acts.entry(owner.to_owned()).or_default();
    if acts.len() <= i {
        acts.resize(i + 1, None);
    }
    crate::placed_acts::ask(&mut acts[i], act);
    (true, None)
}

/// Where each person in a `peds.place` list walks to, in its order: none for
/// a person without `walk`. A walk is `{x=, y=, z=, speed?}` (1 walk, 2 run,
/// 3 sprint; 1 without it), at most
/// `WALK_MOST` metres from where the person is made.
fn placed_walks(list: &Table, want: &[crate::race_organizers::Want]) -> mlua::Result<Vec<Option<[f32; 4]>>> {
    let mut out = Vec::new();
    for (i, person) in list.sequence_values::<Table>().enumerate() {
        if i >= want.len() {
            break;
        }
        let walk = match person?.get::<Value>("walk")? {
            Value::Nil => {
                out.push(None);
                continue;
            }
            Value::Table(t) => t,
            _ => return Err(mlua::Error::runtime("peds.place: a walk is {x=, y=, z=}")),
        };
        let num = |k: &str| -> mlua::Result<f32> {
            match walk.get::<Value>(k)? {
                Value::Number(v) if v.is_finite() => Ok(v as f32),
                Value::Integer(v) => Ok(v as f32),
                _ => Err(mlua::Error::runtime(format!("peds.place: a walk needs a number {k}"))),
            }
        };
        let to = [num("x")?, num("y")?, num("z")?];
        let from = want[i].at;
        let gap = ((to[0] - from[0]).powi(2) + (to[1] - from[1]).powi(2) + (to[2] - from[2]).powi(2)).sqrt();
        if gap > crate::race_organizers::WALK_MOST {
            return Err(mlua::Error::runtime(format!(
                "peds.place: a walk goes at most {} m from where the person is made",
                crate::race_organizers::WALK_MOST
            )));
        }
        let speed = match walk.get::<Value>("speed")? {
            Value::Nil => 1.0,
            Value::Number(v) if (1.0..=3.0).contains(&v) => v as f32,
            Value::Integer(v) if (1..=3).contains(&v) => v as f32,
            _ => return Err(mlua::Error::runtime("peds.place: a walk's speed is 1 (walk) to 3 (sprint)")),
        };
        out.push(Some([to[0], to[1], to[2], speed]));
    }
    Ok(out)
}

/// The clothes of each person in a `peds.place` list, in its order: none for
/// a person without `items`. Checked as `skin.outfit` checks a look.
fn placed_clothes(list: &Table) -> mlua::Result<Vec<Option<crate::outfit::Look>>> {
    let mut out = Vec::new();
    for person in list.sequence_values::<Table>() {
        let person = person?;
        if matches!(person.get::<Value>("items")?, Value::Nil) {
            out.push(None);
            continue;
        }
        let (items, variants) = look_of(&person).map_err(|why| mlua::Error::runtime(why.replace("skin.outfit", "peds.place")))?;
        let look = crate::outfit::Look::asked(items, variants)
            .map_err(|why| mlua::Error::runtime(format!("peds.place: {why}")))?;
        out.push(Some(look));
        if out.len() > crate::race_organizers::PER_RESOURCE {
            break;
        }
    }
    Ok(out)
}

/// A label's id as a script gave it: a string, or a whole number.
fn label_id<R>(
    id: &Value,
    then: impl FnOnce(crate::labels::IdRef) -> mlua::Result<R>,
) -> mlua::Result<R> {
    use crate::labels::IdRef;
    match id {
        Value::String(s) => {
            let text = s.to_str()?;
            then(IdRef::Text(&text))
        }
        Value::Integer(n) => then(IdRef::Number(i64::from(*n))),
        // A whole number the script wrote as a float, within what a float keeps exactly.
        Value::Number(n) if n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_992.0 => {
            then(IdRef::Number(*n as i64))
        }
        _ => Err(mlua::Error::runtime(
            "label: an id is a string or a whole number",
        )),
    }
}

/// `label.set(id, {x, y, z, text, range?})` and `label.clear(id)`: text this
/// resource has at a place in the world, drawn by the nameplates' painter
/// after the names, nearest first, while the player is within `range`
/// metres (10 by default, 50 at most). Setting an id to the values it has
/// does nothing. Up to 32 for a resource and 128 in all. They go when the
/// resource stops or fails to start, and when the player leaves.
fn label_calls(vm: &Vm) -> Result<(), String> {
    let owner = vm.name().to_owned();
    vm.function("label", "set", move |_, (id, spec): (Value, Table)| {
        let coord = |k: &str| spec.get::<f32>(k);
        let at = [coord("x")?, coord("y")?, coord("z")?];
        let text: mlua::String = spec.get("text")?;
        let text = text.to_str()?;
        let range: Option<f32> = spec.get("range")?;
        let colour = spec.get::<Option<Table>>("colour")?.or(spec.get::<Option<Table>>("color")?);
        let colour = colour.map(|c| -> mlua::Result<[u8; 3]> {
            let read = |i| {
                let n = c.get::<f32>(i)?;
                if !(0.0..=255.0).contains(&n) {
                    return Err(mlua::Error::runtime("label.set: colour components are 0 to 255"));
                }
                Ok(n.round() as u8)
            };
            Ok([read(1)?, read(2)?, read(3)?])
        }).transpose()?;
        let style = crate::labels::Style {
            colour,
            size: spec.get::<Option<f32>>("size")?.unwrap_or(1.0),
            height: spec.get::<Option<f32>>("height")?.unwrap_or(0.0),
        };
        label_id(&id, |id| {
            crate::labels::set(&owner, id, at, &text, range, style).map_err(mlua::Error::runtime)
        })
    })?;
    let owner = vm.name().to_owned();
    vm.function("label", "clear", move |_, id: Value| {
        label_id(&id, |id| Ok(crate::labels::clear(&owner, id)))
    })
}

/// What `marker.set` has already read out of the strings a script passes it.
/// A script calls it with the same few strings (an id, a kind, a colour) every
/// frame, and Lua keeps one copy of each, so the same string seen again is
/// found by its address, and reading its bytes (which costs the heap a small
/// allocation each time) is skipped. A row holds its string, so the address
/// cannot be given to another string meanwhile.
struct Seen<T> {
    rows: Vec<(mlua::String, T)>,
    most: usize,
    next: usize,
}

impl<T: Clone> Seen<T> {
    fn new(most: usize) -> Self {
        Self {
            rows: Vec::with_capacity(most),
            most,
            next: 0,
        }
    }
    fn find(&self, s: &mlua::String) -> Option<&T> {
        let at = s.to_pointer();
        self.rows
            .iter()
            .find(|(r, _)| r.to_pointer() == at)
            .map(|(_, v)| v)
    }
    /// Keeps `s` and what it means; the oldest row goes when all are in use.
    fn keep(&mut self, s: mlua::String, v: T) -> &T {
        let at = if self.rows.len() < self.most {
            self.rows.push((s, v));
            self.rows.len() - 1
        } else {
            let at = self.next;
            self.next = (self.next + 1) % self.most;
            self.rows[at] = (s, v);
            at
        };
        &self.rows[at].1
    }
}

/// The marker ids a script has used, and the words (`kind`, `colour`).
/// Each is borrowed only while no script runs: reading a table can run its
/// `__index`, which may call `marker.set` again.
struct MarkerWords {
    ids: RefCell<Seen<crate::world_markers::Id>>,
    kinds: RefCell<Seen<crate::world_markers::Shape>>,
    colours: RefCell<Seen<crate::world_markers::Colour>>,
}

/// Runs `f` with the marker id a script gave: a text of 1 to 32 bytes or a
/// whole number.
fn with_marker_id<R>(
    call: &str,
    id: &Value,
    seen: &RefCell<Seen<crate::world_markers::Id>>,
    f: impl FnOnce(crate::world_markers::IdRef) -> mlua::Result<R>,
) -> mlua::Result<R> {
    use crate::world_markers::{ID_LEN, Id, IdRef, whole};
    let bad = || {
        mlua::Error::runtime(format!(
            "{call}: id is a text of 1 to {ID_LEN} bytes or a whole number"
        ))
    };
    match id {
        Value::String(s) => {
            let mut seen = seen.borrow_mut();
            if let Some(id) = seen.find(s) {
                return f(id.by_ref());
            }
            let text = s.to_str().map_err(|_| bad())?;
            if text.is_empty() || text.len() > ID_LEN {
                return Err(bad());
            }
            let id = Id::Name(text.as_ref().into());
            drop(text);
            f(seen.keep(s.clone(), id).by_ref())
        }
        Value::Integer(n) => f(IdRef::Num(*n as i64)),
        Value::Number(n) => f(IdRef::Num(whole(*n).ok_or_else(bad)?)),
        _ => Err(bad()),
    }
}

/// A word from a script's table (`kind`, `colour`): absent is `none`, and
/// anything but one of the words `parse` knows is refused.
fn marker_word<T: Clone + Copy>(
    t: &Table,
    key: &str,
    seen: &RefCell<Seen<T>>,
    parse: fn(&str) -> Option<T>,
    none: T,
    words: &str,
) -> mlua::Result<T> {
    let bad = || mlua::Error::runtime(format!("marker.set: {key} is {words}"));
    match t.get::<Value>(key)? {
        Value::Nil => Ok(none),
        Value::String(s) => {
            if let Some(word) = seen.borrow().find(&s) {
                return Ok(*word);
            }
            let word = s.to_str().ok().and_then(|w| parse(&w)).ok_or_else(bad)?;
            Ok(*seen.borrow_mut().keep(s, word))
        }
        _ => Err(bad()),
    }
}

/// `marker.set(id, {x, y, z, kind?, colour?, scale?})` and `marker.clear(id)`:
/// a ground marker this resource keeps at a place, drawn on this player's game
/// only. `id` is a text or a whole number, this resource's own; `kind` is
/// `"cylinder"` (the default) or `"chevron"`, `colour` one of `"red"` (the
/// default), `"blue"`, `"green"`, `"yellow"` or `"white"`, `scale` from 0.1
/// to 10 (default 1). Setting an id again with the same values does nothing,
/// so a script may call it every frame. A marker stands only while the player
/// is near, and not over the game's map or menus; it goes when the resource
/// stops. `set` is true when the marker is kept, false when this build cannot
/// draw them (nothing is kept), and raises for a bad argument or past 32 for
/// this resource or 128 in all.
fn ground_markers(vm: &Vm, shared: &Rc<RefCell<Shared>>, supported: bool) -> Result<(), String> {
    use crate::world_markers::{Colour, PER_RESOURCE, Shape, Spec};
    // The words this resource has used: at most its ids, and a few of each.
    let words = Rc::new(MarkerWords {
        ids: RefCell::new(Seen::new(PER_RESOURCE)),
        kinds: RefCell::new(Seen::new(4)),
        colours: RefCell::new(Seen::new(8)),
    });
    let (shared_set, owner, words_set) = (shared.clone(), vm.name().to_owned(), words.clone());
    vm.function("marker", "set", move |_, (id, t): (Value, Table)| {
        let num = |key: &str| -> mlua::Result<f64> {
            t.get::<Option<f64>>(key)?
                .ok_or_else(|| mlua::Error::runtime("marker.set: x, y and z are numbers"))
        };
        let at = [num("x")?, num("y")?, num("z")?];
        let shape = marker_word(
            &t,
            "kind",
            &words_set.kinds,
            Shape::parse,
            Shape::Cylinder,
            "\"cylinder\", \"chevron\" or \"pink_cylinder\"",
        )?;
        let colour_key = if !matches!(t.get::<Value>("colour")?, Value::Nil) { "colour" } else { "color" };
        let colour = marker_word(
            &t,
            colour_key,
            &words_set.colours,
            Colour::parse,
            Colour::Red,
            "a colour name (letters, digits and underscores)",
        )?;
        let scale = t.get::<Option<f64>>("scale")?.unwrap_or(1.0);
        let rotation = [
            t.get::<Option<f64>>("rx")?.unwrap_or(0.0),
            t.get::<Option<f64>>("ry")?.unwrap_or(0.0),
            t.get::<Option<f64>>("rz")?.unwrap_or(0.0),
        ];
        let alpha = t.get::<Option<f64>>("alpha")?.unwrap_or(1.0);
        let spec = Spec::new(at, shape, colour, scale)
            .and_then(|s| s.styling(rotation, alpha)).map_err(mlua::Error::runtime)?;
        with_marker_id("marker.set", &id, &words_set.ids, |id| {
            if !supported {
                return Ok(false);
            }
            let kept = shared_set.borrow_mut().markers.set(&owner, id, spec);
            kept.map(|_| true).map_err(mlua::Error::runtime)
        })
    })?;
    let (shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("marker", "clear", move |_, id: Value| {
        with_marker_id("marker.clear", &id, &words.ids, |id| {
            Ok(shared.borrow_mut().markers.clear(&owner, id))
        })
    })
}

/// A light's id as a script gave it: a string, or a whole number.
fn light_id<R>(
    id: &Value,
    then: impl FnOnce(crate::labels::IdRef) -> mlua::Result<R>,
) -> mlua::Result<R> {
    use crate::labels::{IdRef, MAX_ID_BYTES};
    let bad = || {
        mlua::Error::runtime(format!(
            "light: an id is a string of 1 to {MAX_ID_BYTES} bytes or a whole number"
        ))
    };
    match id {
        Value::String(s) => {
            let text = s.to_str()?;
            if text.is_empty() || text.len() > MAX_ID_BYTES {
                return Err(bad());
            }
            then(IdRef::Text(&text))
        }
        Value::Integer(n) => then(IdRef::Number(i64::from(*n))),
        Value::Number(n) => then(IdRef::Number(
            crate::world_markers::whole(*n).ok_or_else(bad)?,
        )),
        _ => Err(bad()),
    }
}

/// A number from a script's table: absent is `none` (None when there is no
/// default, so the caller says it is missing), anything else but a number is
/// refused.
fn light_number(t: &Table, key: &str, what: &str, none: Option<f32>) -> mlua::Result<f32> {
    match t.get::<Value>(key)? {
        Value::Integer(n) => Ok(n as f32),
        Value::Number(n) => Ok(n as f32),
        Value::Nil => {
            none.ok_or_else(|| mlua::Error::runtime(format!("light.set: {what} is missing")))
        }
        _ => Err(mlua::Error::runtime(format!(
            "light.set: {what} is a number"
        ))),
    }
}

/// What a `light.set` table asks for. A place is `{x, y, z}`; a point on a car
/// is `{car, offset = {x, y, z}}` and a bone of it `{car, bone}`; either way
/// `colour = {r, g, b}` (0 to 255) is needed, `range` and `intensity` not.
fn light_spot(t: &Table) -> mlua::Result<crate::script_lights::Spot> {
    use crate::script_lights::{Anchor, DEFAULT_INTENSITY, DEFAULT_RANGE, Spot};
    let err = |why: &str| mlua::Error::runtime(format!("light.set: {why}"));
    let xyz = |t: &Table, what: &str| -> mlua::Result<[f32; 3]> {
        let part = |k: &str| light_number(t, k, &format!("{what}{k}"), None);
        Ok([part("x")?, part("y")?, part("z")?])
    };
    let (car, offset, bone) = (
        t.get::<Value>("car")?,
        t.get::<Value>("offset")?,
        t.get::<Value>("bone")?,
    );
    let anchor = if matches!(car, Value::Nil) {
        if !matches!(offset, Value::Nil) || !matches!(bone, Value::Nil) {
            return Err(err("offset and bone need a car"));
        }
        Anchor::Place(xyz(t, "")?)
    } else {
        let car = match car {
            Value::Integer(n) => u32::try_from(n).ok(),
            Value::Number(n) => crate::world_markers::whole(n).and_then(|n| u32::try_from(n).ok()),
            _ => None,
        }
        .ok_or_else(|| err("car is a shared car's id"))?;
        if ["x", "y", "z"]
            .iter()
            .any(|k| !matches!(t.get::<Value>(*k), Ok(Value::Nil)))
        {
            return Err(err(
                "a light is at a place (x, y, z) or on a car (car with offset or bone), not both",
            ));
        }
        match (offset, bone) {
            (Value::Table(o), Value::Nil) => Anchor::Offset {
                car,
                at: xyz(&o, "offset ")?,
            },
            (Value::Nil, Value::String(name)) => {
                let name = name.to_str().map_err(|_| err("bone is a name"))?;
                Anchor::Bone {
                    car,
                    bone: crate::script_markers::joaat(&name) as i32,
                }
            }
            (Value::Nil, Value::Nil) => {
                return Err(err("a light on a car needs an offset or a bone"));
            }
            (Value::Nil, _) => return Err(err("bone is a name")),
            (_, Value::Nil) => return Err(err("offset is {x, y, z}")),
            _ => return Err(err("a light on a car has an offset or a bone, not both")),
        }
    };
    let colour = match (t.get::<Value>("colour")?, t.get::<Value>("color")?) {
        (Value::Table(c), _) | (Value::Nil, Value::Table(c)) => c,
        (Value::Nil, Value::Nil) => return Err(err("colour is missing: {r, g, b}, each 0 to 255")),
        _ => return Err(err("colour is {r, g, b}, each 0 to 255")),
    };
    let mut rgb = [0u8; 3];
    for (i, part) in rgb.iter_mut().enumerate() {
        *part = colour_part(&colour, i + 1)?
            .ok_or_else(|| err("colour is {r, g, b}, each 0 to 255"))?;
    }
    let range = light_number(t, "range", "range", Some(DEFAULT_RANGE))?;
    let intensity = light_number(t, "intensity", "intensity", Some(DEFAULT_INTENSITY))?;
    Spot::new(anchor, rgb, range, intensity).map_err(mlua::Error::runtime)
}

/// One colour component: a whole number from 0 to 255.
fn colour_part(c: &Table, i: usize) -> mlua::Result<Option<u8>> {
    let n = match c.get::<Value>(i)? {
        Value::Integer(n) => n as f64,
        Value::Number(n) => n,
        _ => return Ok(None),
    };
    Ok((n.fract() == 0.0 && (0.0..=255.0).contains(&n)).then_some(n as u8))
}

/// `light.set(id, spot)` and `light.clear(id)`: a light this resource keeps at
/// a point on a car or at a place, drawn every frame by this player's game
/// only (see [`crate::script_lights`]). Setting an id again with the same values
/// does nothing, so a script may call it every frame. `set` is true when the
/// light is kept, false when this build cannot draw lights (nothing is kept),
/// and raises for a bad argument or past 128 for this resource or 256 in all.
/// A light on a car that is not here, or has no such bone, is not drawn until
/// it is. All go when the resource stops or fails to start.
fn light_calls(vm: &Vm, shared: &Rc<RefCell<Shared>>, supported: bool) -> Result<(), String> {
    let (set, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("light", "set", move |_, (id, t): (Value, Table)| {
        let spot = light_spot(&t)?;
        light_id(&id, |id| {
            if !supported {
                return Ok(false);
            }
            let kept = set.borrow_mut().lights.set(&owner, id, spot);
            kept.map(|()| true).map_err(mlua::Error::runtime)
        })
    })?;
    let (shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("light", "clear", move |_, id: Value| {
        light_id(&id, |id| Ok(shared.borrow_mut().lights.clear(&owner, id)))
    })
}

/// A prop's id as a script gave it: a string (1 to 64 bytes), or a whole number.
fn prop_id<R>(
    id: &Value,
    then: impl FnOnce(crate::labels::IdRef) -> mlua::Result<R>,
) -> mlua::Result<R> {
    use crate::labels::{IdRef, MAX_ID_BYTES};
    let bad = || {
        mlua::Error::runtime(format!(
            "prop: an id is a string of 1 to {MAX_ID_BYTES} bytes or a whole number"
        ))
    };
    match id {
        Value::String(s) => {
            let bytes = s.as_bytes();
            if bytes.is_empty() || bytes.len() > MAX_ID_BYTES {
                return Err(bad());
            }
            let text = std::str::from_utf8(&bytes).map_err(|_| bad())?;
            then(IdRef::Text(text))
        }
        Value::Integer(n) => then(IdRef::Number(i64::from(*n))),
        Value::Number(n) => then(IdRef::Number(
            crate::world_markers::whole(*n).ok_or_else(bad)?,
        )),
        _ => Err(bad()),
    }
}

fn prop_number(t: &Table, caller: &str, key: &str, none: Option<f64>) -> mlua::Result<f64> {
    match t.get::<Value>(key)? {
        Value::Integer(n) => Ok(n as f64),
        Value::Number(n) => Ok(n),
        Value::Nil => {
            none.ok_or_else(|| mlua::Error::runtime(format!("{caller}: {key} is missing")))
        }
        _ => Err(mlua::Error::runtime(format!("{caller}: {key} is a number"))),
    }
}

fn prop_bool(t: &Table, caller: &str, key: &str, default: bool) -> mlua::Result<bool> {
    match t.get::<Value>(key)? {
        Value::Boolean(b) => Ok(b),
        Value::Nil => Ok(default),
        _ => Err(mlua::Error::runtime(format!("{caller}: {key} is a boolean"))),
    }
}

fn prop_model(t: &Table, caller: &str) -> mlua::Result<u64> {
    let bad = || {
        mlua::Error::runtime(format!(
            "{caller}: model is a non-zero 16-hex-digit hash string"
        ))
    };
    match t.get::<Value>("model")? {
        Value::String(s) => {
            let bytes = s.as_bytes();
            if !(16..=18).contains(&bytes.len()) {
                return Err(bad());
            }
            let raw = std::str::from_utf8(&bytes).map_err(|_| bad())?;
            crate::map_objects::parse_script_model(raw).ok_or_else(bad)
        }
        Value::Nil => Err(mlua::Error::runtime(format!("{caller}: model is missing"))),
        _ => Err(bad()),
    }
}

fn prop_spec(t: &Table) -> mlua::Result<crate::map_objects::Spec> {
    use crate::map_objects::{DEFAULT_DISTANCE, Spec};
    let c = "prop.set";
    let model = prop_model(t, c)?;
    let pos = [
        prop_number(t, c, "x", None)?,
        prop_number(t, c, "y", None)?,
        prop_number(t, c, "z", None)?,
    ];
    let has_rz = !matches!(t.get::<Value>("rz")?, Value::Nil);
    let has_heading = !matches!(t.get::<Value>("heading")?, Value::Nil);
    if has_rz && has_heading {
        return Err(mlua::Error::runtime("prop.set: rz or heading, not both"));
    }
    let yaw = if has_heading {
        prop_number(t, c, "heading", None)?
    } else {
        prop_number(t, c, "rz", Some(0.0))?
    };
    let rotation = [
        prop_number(t, c, "rx", Some(0.0))?,
        prop_number(t, c, "ry", Some(0.0))?,
        yaw,
    ];
    let solid = prop_bool(t, c, "solid", true)?;
    let frozen = prop_bool(t, c, "frozen", true)?;
    let distance = prop_number(t, c, "distance", Some(DEFAULT_DISTANCE))?;
    Spec::new(model, pos, rotation, solid, frozen, distance).map_err(|why| {
        let detail = why.strip_prefix("server prop: ").unwrap_or(why);
        mlua::Error::runtime(format!("{c}: {detail}"))
    })
}

fn prop_hide_spec(t: &Table) -> mlua::Result<crate::map_objects::HideSpec> {
    let c = "prop.hide";
    let model = prop_model(t, c)?;
    let pos = [
        prop_number(t, c, "x", None)?,
        prop_number(t, c, "y", None)?,
        prop_number(t, c, "z", None)?,
    ];
    let radius = prop_number(t, c, "radius", None)?;
    crate::map_objects::HideSpec::new(model, pos, radius).map_err(|why| {
        let detail = why.strip_prefix("hide: ").unwrap_or(why);
        mlua::Error::runtime(format!("{c}: {detail}"))
    })
}

/// `prop.set(id, spec)`, `prop.clear(id?)`, `prop.hide(id, spec)` and
/// `prop.unhide(id?)`: keyed props and stock-part hides this resource keeps
/// through [`crate::map_objects`], in this player's game only. Same values
/// again do nothing so scripts may call them every frame; changing position,
/// rotation or `frozen` (or toggling `solid` once collision is installed) with
/// the same model updates the live object in place (across both owned and
/// released objects), while changing `model` or enabling `solid` without
/// installed collision recreates it. All go when the resource stops, fails to
/// start or the player leaves.
fn prop_calls(vm: &Vm, supported: bool, hide_supported: bool) -> Result<(), String> {
    let owner = vm.name().to_owned();
    vm.function("prop", "set", move |_, (id, t): (Value, Table)| {
        let spec = prop_spec(&t)?;
        prop_id(&id, |id| {
            if !supported {
                return Ok(false);
            }
            crate::map_objects::set_script_prop(&owner, id, spec)
                .map(|()| true)
                .map_err(mlua::Error::runtime)
        })
    })?;
    let owner = vm.name().to_owned();
    vm.function("prop", "clear", move |_, id: Value| {
        if matches!(id, Value::Nil) {
            return Ok(crate::map_objects::clear_script_prop(&owner, None));
        }
        prop_id(&id, |id| {
            Ok(crate::map_objects::clear_script_prop(&owner, Some(id)))
        })
    })?;
    let owner = vm.name().to_owned();
    vm.function("prop", "hide", move |_, (id, t): (Value, Table)| {
        let spec = prop_hide_spec(&t)?;
        prop_id(&id, |id| {
            if !hide_supported {
                return Ok(false);
            }
            crate::map_objects::set_script_hide(&owner, id, spec)
                .map(|()| true)
                .map_err(mlua::Error::runtime)
        })
    })?;
    let owner = vm.name().to_owned();
    vm.function("prop", "unhide", move |_, id: Value| {
        if matches!(id, Value::Nil) {
            return Ok(crate::map_objects::clear_script_hide(&owner, None));
        }
        prop_id(&id, |id| {
            Ok(crate::map_objects::clear_script_hide(&owner, Some(id)))
        })
    })
}

/// `prop.offset(id, opts?)` and `prop.clear_offsets()`: client-local visual
/// move/rotation/collision overrides applied in place to live server props
/// (zero extra network traffic, smooth per-frame animation).
fn prop_offset_calls(vm: &Vm, m: &Mod) -> Result<(), String> {
    let read_opt = |t: &Table, key: &str| -> mlua::Result<f32> {
        match t.get::<Value>(key)? {
            Value::Nil => Ok(0.0),
            Value::Integer(n) => Ok(n as f32),
            Value::Number(n) if n.is_finite() => Ok(n as f32),
            _ => Err(mlua::Error::runtime(format!("prop.offset: `{key}` must be a finite number"))),
        }
    };
    let (m_set, owner_set) = (m.clone(), vm.name().to_owned());
    vm.function("prop", "offset", move |_, (id, opts): (Value, Value)| {
        let id = match id {
            Value::Integer(n) if n > 0 => n as u64,
            Value::Number(n) if n.is_finite() && n > 0.0 && n.fract() == 0.0 && n <= u64::MAX as f64 => n as u64,
            _ => return Err(mlua::Error::runtime("prop.offset: id must be a positive whole number")),
        };
        let off = match opts {
            Value::Nil => None,
            Value::Table(t) => {
                let pos = [read_opt(&t, "x")?, read_opt(&t, "y")?, read_opt(&t, "z")?];
                let rot = [read_opt(&t, "rx")?, read_opt(&t, "ry")?, read_opt(&t, "rz")?];
                let solid = match t.get::<Value>("solid")? {
                    Value::Nil => None,
                    Value::Boolean(b) => Some(b),
                    _ => return Err(mlua::Error::runtime("prop.offset: `solid` must be a boolean")),
                };
                Some((pos, rot, solid))
            }
            _ => return Err(mlua::Error::runtime("prop.offset: opts must be a table or nil")),
        };
        crate::map_objects::set_prop_offset(&m_set, &owner_set, id, off)
            .map_err(mlua::Error::runtime)
    })?;
    let (m_clr, owner_clr) = (m.clone(), vm.name().to_owned());
    vm.function("prop", "clear_offsets", move |_, ()| {
        crate::map_objects::clear_prop_offsets(&m_clr, &owner_clr);
        Ok(())
    })
}

/// `car.emergency(car, on)`: this resource holds a shared car as an emergency
/// car, so this player's game makes its traffic pull over for it, until it lets
/// go (`on` false), stops or fails to start, or the player leaves (see
/// [`crate::car_emergency`]). Asking again for what is held does nothing, so a
/// script may call it every frame. True when kept (or let go), false when this
/// build has no such game call (nothing is kept), and raises for a bad
/// argument or past 64 cars for this resource or 128 in all. A car that is not
/// here is skipped until it is.
fn emergency_calls(vm: &Vm, shared: &Rc<RefCell<Shared>>, supported: bool) -> Result<(), String> {
    let (shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("car", "emergency", move |_, (car, on): (Value, Value)| {
        let car = crate::car_doors::car_id(&car, "car.emergency").map_err(mlua::Error::runtime)?;
        let (Some(car), Value::Boolean(on)) = (car, on) else {
            return Err(mlua::Error::runtime("car.emergency: car is a shared car's id, and on is true or false"));
        };
        if !supported {
            return Ok(false);
        }
        let kept = shared.borrow_mut().emergency.set(&owner, car, on);
        kept.map(|()| true).map_err(mlua::Error::runtime)
    })
}

/// `screen.fade`'s numbers: how dark (0 clear to 1 black) and how long.
fn fade_args(to: f64, ms: f64) -> Result<(f32, f64), String> {
    use crate::ui::fade::MAX_MS;
    if !to.is_finite() || !(0.0..=1.0).contains(&to) {
        return Err("screen.fade: `to` is a number from 0 (clear) to 1 (black)".into());
    }
    if !ms.is_finite() || !(0.0..=MAX_MS).contains(&ms) {
        return Err(format!("screen.fade: `ms` is a number from 0 to {MAX_MS}"));
    }
    Ok((to as f32, ms))
}

/// `screen.fade(to, ms)`: this resource's cover over the screen, from where
/// it is now to `to` (0 clear, 1 black) over `ms` milliseconds (0 to 10000).
/// Drawn by sixm, not the game's fade, so the game and other players carry
/// on behind it; menus and the console draw over it. True when this build
/// can draw it; false: egui is not drawing, nothing is asked. Asking again
/// for the same `to` changes nothing, so it is safe every frame. It goes when
/// the resource stops, fails to start or the player leaves the server, and a
/// black screen not asked clear lifts itself after a minute.
fn screen_fade(
    vm: &Vm,
    shared: &Rc<RefCell<Shared>>,
    now: Rc<dyn Fn() -> f64>,
    can_draw: fn() -> bool,
    shown: fn() -> bool,
) -> Result<(), String> {
    // `screen.faded()`: this resource's own cover as it is drawn now, how
    // dark (0 to 1) and where it is going. Nothing while nothing is drawn:
    // before the first frame, or once drawing failed.
    let (faded, owner, clock) = (shared.clone(), vm.name().to_owned(), now.clone());
    vm.function("screen", "faded", move |_, ()| {
        Ok(if shown() { faded.borrow().fades.state(&owner, clock()) } else { (0.0, 0.0) })
    })?;
    let (shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("screen", "fade", move |_, (to, ms): (f64, f64)| {
        let (to, ms) = fade_args(to, ms).map_err(mlua::Error::runtime)?;
        if !can_draw() {
            return Ok(false);
        }
        let mut s = shared.borrow_mut();
        let epoch = s.start_epoch;
        s.fades.ask(&owner, to, ms, now(), epoch);
        Ok(true)
    })
}

/// The hash `screen.effect` was given: a name, hashed the way the game does,
/// or the hash as a number.
fn effect_arg(v: &Value) -> Result<u32, String> {
    let bad = || "screen.effect: the effect is a name or a hash".to_string();
    match v {
        Value::String(name) => Ok(crate::script_markers::joaat(&name.to_str().map_err(|_| bad())?)),
        Value::Integer(n) => u32::try_from(*n).map_err(|_| bad()),
        Value::Number(n) if n.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(n) => Ok(*n as u32),
        _ => Err(bad()),
    }
}

/// `screen.filter`'s numbers: how strong (0 to 1, 1 when not given) and how
/// long the change takes (0 to 10000 ms, at once when not given).
fn filter_args(strength: Option<f64>, ms: Option<f64>) -> Result<(f32, u32), String> {
    let strength = strength.unwrap_or(1.0);
    if !strength.is_finite() || !(0.0..=1.0).contains(&strength) {
        return Err("screen.filter: `strength` is a number from 0 to 1".into());
    }
    let ms = ms.unwrap_or(0.0);
    if !ms.is_finite() || !(0.0..=crate::screen_fx::MAX_MS).contains(&ms) {
        return Err(format!("screen.filter: `ms` is a number from 0 to {}", crate::screen_fx::MAX_MS));
    }
    Ok((strength as f32, ms as u32))
}

/// `screen.effect(name)`, `screen.effect_stop(name?)` and
/// `screen.filter(name?, {strength?, ms?})`: the game's screen effects and
/// colour filters (see [`crate::screen_fx`]). `effect` and `filter` give true,
/// or false and why: "no native" (this game build has no such calls),
/// "unknown" (not a name seen working in the game) or "too many" (eight
/// effects held already). Asking again for what is held changes nothing, so
/// all are safe every frame. What a resource asked for ends when it stops,
/// fails to start or the player leaves the server.
fn screen_effects(vm: &Vm, shared: &Rc<RefCell<Shared>>, supported: bool) -> Result<(), String> {
    use crate::screen_fx::{self, Refused};
    let (s, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("screen", "effect", move |_, name: Value| {
        let hash = effect_arg(&name).map_err(mlua::Error::runtime)?;
        if !supported {
            return Ok((false, Some("no native")));
        }
        let mut s = s.borrow_mut();
        let epoch = s.start_epoch;
        Ok(match s.fx.effect(&owner, hash, epoch) {
            Ok(()) => (true, None),
            Err(why) => (false, Some(Refused::why(why))),
        })
    })?;
    let (s, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("screen", "effect_stop", move |_, name: Option<Value>| {
        let hash = name.map(|n| effect_arg(&n)).transpose().map_err(mlua::Error::runtime)?;
        s.borrow_mut().fx.effect_stop(&owner, hash);
        Ok(())
    })?;
    let (s, owner) = (shared.clone(), vm.name().to_owned());
    vm.function("screen", "filter", move |_, (name, opts): (Option<String>, Option<Table>)| {
        let Some(name) = name else {
            s.borrow_mut().fx.filter_release(&owner);
            return Ok((true, None));
        };
        let (strength, ms) = match &opts {
            Some(t) => filter_args(t.get("strength")?, t.get("ms")?),
            None => filter_args(None, None),
        }
        .map_err(mlua::Error::runtime)?;
        if !supported {
            return Ok((false, Some("no native")));
        }
        let Ok(hash) = screen_fx::filter_hash(&name) else {
            return Ok((false, Some(Refused::Unknown.why())));
        };
        let mut s = s.borrow_mut();
        let epoch = s.start_epoch;
        s.fx.filter(&owner, screen_fx::Shown { hash, strength, ms }, epoch);
        Ok((true, None))
    })
}

/// The most `health.set` takes before the ped's own maximum caps it.
const HEALTH_LIMIT: f64 = 100_000.0;
/// The most armour `armour.set` takes, in the game's points (a vest seen
/// in #679 held 150).
const ARMOUR_LIMIT: f64 = 100_000.0;
/// The farthest from the origin on any axis `health.revive` takes a point.
const REVIVE_RANGE: f64 = 100_000.0;
/// The most ammo `ammo.fill` takes; the game cuts it to the weapon's own limit.
const AMMO_MOST: i64 = 9999;

/// `health.set`'s number as a whole health: finite, from 0 to the limit. A
/// number above 0 is at least 1, so only 0 itself kills.
fn health_amount(v: f64) -> Result<i32, String> {
    if !v.is_finite() || !(0.0..=HEALTH_LIMIT).contains(&v) {
        return Err(format!(
            "health.set: health is a number from 0 to {HEALTH_LIMIT}"
        ));
    }
    Ok(if v > 0.0 { (v.round() as i32).max(1) } else { 0 })
}

/// `health.revive`'s point: none, or all of x, y and z, finite and in range.
fn revive_point(x: Option<f64>, y: Option<f64>, z: Option<f64>) -> Result<Option<Vector3>, String> {
    let (Some(x), Some(y), Some(z)) = (x, y, z) else {
        return if x.is_none() && y.is_none() && z.is_none() {
            Ok(None)
        } else {
            Err("health.revive: give x, y and z together, or none".into())
        };
    };
    let in_range = |v: &f64| v.is_finite() && v.abs() <= REVIVE_RANGE;
    if ![x, y, z].iter().all(in_range) {
        return Err(format!(
            "health.revive: x, y and z are numbers within {REVIVE_RANGE} of the origin"
        ));
    }
    Ok(Some(Vector3::new(x as f32, y as f32, z as f32)))
}

/// A map part's key: the game keys them by the 64-bit hash of the part's
/// name (the same MurmurHash3 as game pictures), so a name is hashed and 16
/// hex digits are taken as the key itself.
fn map_part(what: &str, name: &str) -> Result<u64, String> {
    let hex = name.strip_prefix("0x").unwrap_or(name);
    if hex.len() == 16 && hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return u64::from_str_radix(hex, 16).map_err(|e| format!("{what}: {e}"));
    }
    if name.is_empty() || name.len() > 128 || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return Err(format!("{what}: not a map part name or 16 hex digits"));
    }
    Ok(crate::game_picture::key_for(name))
}

/// `health.set(n)`, `health.revive(x?, y?, z?)` and `health.hold(on)`: the
/// player's own health, from a script. `set` caps `n` at the ped's maximum
/// and returns the health it reads back (0 kills); `revive` brings the
/// player back from a death, where they lie or at a point, and returns
/// whether it did; `hold(true)` keeps the player down after a death instead
/// of the automatic respawn, for up to ten minutes. `set` and `revive`
/// return false where the game would fight them (story mode, a race, or
/// `revive` on a player who is alive); `hold` returns false with no player
/// yet. A hold goes when the resource stops.
fn health_calls(vm: &Vm, m: &Mod) -> Result<(), String> {
    let mm = m.clone();
    vm.function("health", "set", move |_, n: f64| {
        let n = health_amount(n).map_err(mlua::Error::runtime)?;
        Ok(match crate::combat::set_health(&mm, n) {
            Some(hp) => Value::Integer(hp.into()),
            None => Value::Boolean(false),
        })
    })?;
    let mm = m.clone();
    vm.function(
        "health",
        "revive",
        move |_, at: (Option<f64>, Option<f64>, Option<f64>)| {
            let at = revive_point(at.0, at.1, at.2).map_err(mlua::Error::runtime)?;
            Ok(crate::combat::revive(&mm, at))
        },
    )?;
    let (mm, owner) = (m.clone(), vm.name().to_owned());
    vm.function("health", "hold", move |_, on: bool| {
        Ok(crate::combat::hold(&mm, &owner, on))
    })?;
    // `health.down(on, {ragdoll?})`: our own player kept down on every
    // screen ([`crate::down`]). Ends with the resource. `health.is_down()`:
    // this or any resource or the server keeps us down.
    let owner = vm.name().to_owned();
    vm.function("health", "down", move |_, (on, opts): (bool, Option<Table>)| {
        let ragdoll = match opts {
            None => true,
            Some(t) => match t.raw_get::<Value>("ragdoll")? {
                Value::Nil => true,
                Value::Boolean(b) => b,
                _ => return Err(mlua::Error::runtime("health.down: opts.ragdoll is true or false")),
            },
        };
        crate::down::ask(&owner, on, ragdoll);
        Ok(())
    })?;
    vm.function("health", "is_down", |_, ()| Ok(crate::down::on()))
}

/// `armour.get()` and `armour.set(n)`: the player's own armour, in the
/// game's points. `get` gives the total and the most the player's armour
/// holds (0 without any; nil when unread), or nil. `set` gives `true, total`
/// read back, `false, total` when the game has another total (a write that
/// failed part-way, or one the game kept), or `false, why` when it could
/// not tell or changed nothing.
fn armour_calls(vm: &Vm, m: &Mod) -> Result<(), String> {
    let mm = m.clone();
    vm.function("armour", "get", move |_, ()| {
        let Some(ped) = game::player_ped(&mm) else { return Ok((None, None)) };
        let now = crate::world::armour(&mm, ped).filter(|a| *a >= 0.0);
        let most = now.and_then(|_| crate::world::armour_zones(&mm, ped)).map(|z| z.iter().sum::<f32>());
        Ok((now, most))
    })?;
    let mm = m.clone();
    vm.function("armour", "set", move |lua, n: f64| {
        if !(0.0..=ARMOUR_LIMIT).contains(&n) {
            return Err(mlua::Error::runtime(format!("armour.set: armour is a number from 0 to {ARMOUR_LIMIT}")));
        }
        let why = |w: &str| Ok((false, Value::String(lua.create_string(w)?)));
        let Some(ped) = game::player_ped(&mm) else { return why("no player") };
        if !crate::combat::armour_allowed(&mm, ped) {
            return why("not now");
        }
        use crate::world::ArmourSet;
        Ok(match crate::world::set_armour(&mm, ped, n as f32) {
            ArmourSet::Done(now) => (true, Value::Number(now.into())),
            ArmourSet::Kept(now) => (false, Value::Number(now.into())),
            ArmourSet::NoArmour => return why("no armour"),
            ArmourSet::Unavailable => return why("unavailable"),
            ArmourSet::Unconfirmed => return why("unconfirmed"),
        })
    })?;
    Ok(())
}

/// How many attributes a character has: the game's character attribute table
/// lists 41, numbered from 0.
const ATTRIBUTES: i64 = 41;
/// The highest rank an attribute has in the game's data (the lowest is 0).
const ATTRIBUTE_RANK_MOST: i64 = 100;

/// `attribute.get(id)` and `attribute.set(id, rank)`: a rank of one of the
/// player's own character attributes, by the game's number for it. `get`
/// gives the rank, or nil. `set` sets the base rank and gives `true, rank`
/// read back, `false, rank` when the game has another, or `false, why`. What
/// it set is given back by [`crate::attributes`].
fn attribute_calls(vm: &Vm, m: &Mod) -> Result<(), String> {
    use larp_mod_api::script::attribute;
    let id_of = |call: &str, id: i64| {
        if (0..ATTRIBUTES).contains(&id) {
            return Ok(id as i32);
        }
        Err(mlua::Error::runtime(format!(
            "attribute.{call}: id is a whole number from 0 to {}",
            ATTRIBUTES - 1
        )))
    };
    let mm = m.clone();
    vm.function("attribute", "get", move |_, id: i64| {
        let id = id_of("get", id)?;
        Ok(game::player_ped(&mm).and_then(|me| attribute::get_attribute_rank(&mm, me, id)))
    })?;
    let (mm, owner) = (m.clone(), vm.name().to_owned());
    vm.function("attribute", "set", move |lua, (id, rank): (i64, i64)| {
        let id = id_of("set", id)?;
        if !(0..=ATTRIBUTE_RANK_MOST).contains(&rank) {
            return Err(mlua::Error::runtime(format!(
                "attribute.set: rank is a whole number from 0 to {ATTRIBUTE_RANK_MOST}"
            )));
        }
        let rank = rank as i32;
        let why = |w: &str| Ok((false, Value::String(lua.create_string(w)?)));
        let Some(me) = game::player_ped(&mm) else {
            return why("no player");
        };
        if !crate::story::free(&mm) || crate::race::current_lock().is_some() {
            return why("not now");
        }
        // Without the rank it had, there is nothing to put back at the stop.
        let Some(before) = attribute::get_attribute_rank(&mm, me, id) else {
            return why("unavailable");
        };
        if attribute::set_attribute_base_rank(&mm, me, id, rank).is_none() {
            return why("unavailable");
        }
        let now = attribute::get_attribute_rank(&mm, me, id);
        // Held at the rank the game has, not the one asked for: a set the game
        // did not take is never put back for this resource when another stops.
        // Unread, the rank from before is the safe one to put back.
        crate::attributes::note(&owner, me, id, before, now.unwrap_or(before));
        Ok(match now {
            Some(now) => (now == rank, Value::Integer(now.into())),
            None => return why("unconfirmed"),
        })
    })?;
    Ok(())
}

/// A hash a script gives: a whole number from 1, or hex text (`"0x"` first or
/// not) of up to 8 digits.
pub(crate) fn hash_of(v: &Value) -> Result<u32, String> {
    let n = match v {
        Value::Integer(n) => u32::try_from(*n).ok(),
        Value::String(s) => {
            let s = s.to_string_lossy();
            let digits = s.trim_start_matches("0x");
            (digits.len() <= 8)
                .then(|| u32::from_str_radix(digits, 16).ok())
                .flatten()
        }
        _ => None,
    };
    n.filter(|&n| n != 0)
        .ok_or_else(|| "skin.outfit: an item is a whole number or hex text, not 0".to_owned())
}

/// `skin.outfit`'s argument, `{items = {...}, variants = {{item, variant}...}}`,
/// as the items and the pairs. A wrong kind of value is an error; how many
/// there may be is for `Look::asked`.
fn look_of(t: &Table) -> Result<(Vec<u32>, Vec<(u32, u32)>), String> {
    let cap = crate::outfit::MOST_ITEMS + 1;
    let list = |name: &str| -> Result<Vec<Value>, String> {
        match t.get::<Value>(name).map_err(|e| e.to_string())? {
            Value::Nil => Ok(Vec::new()),
            Value::Table(list) => list
                .sequence_values::<Value>()
                .take(cap)
                .collect::<mlua::Result<_>>()
                .map_err(|e| e.to_string()),
            _ => Err(format!("skin.outfit: {name} is a list")),
        }
    };
    let items = list("items")?
        .iter()
        .map(hash_of)
        .collect::<Result<Vec<_>, _>>()?;
    let mut variants = Vec::new();
    for pair in list("variants")? {
        let Value::Table(pair) = pair else {
            return Err("skin.outfit: a variant is {item, variant}".into());
        };
        let (item, variant): (Value, Value) = (
            pair.get(1).map_err(|e| e.to_string())?,
            pair.get(2).map_err(|e| e.to_string())?,
        );
        variants.push((hash_of(&item)?, hash_of(&variant)?));
    }
    Ok((items, variants))
}

/// A look as a script reads it: hex text, as `skin.current` gives a model.
fn look_table(lua: &Lua, look: &crate::outfit::Look) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    let items = lua.create_table()?;
    for &item in &look.items {
        items.push(format!("{item:08x}"))?;
    }
    let variants = lua.create_table()?;
    for &(item, variant) in &look.variants {
        variants
            .push(lua.create_sequence_from([format!("{item:08x}"), format!("{variant:08x}")])?)?;
    }
    t.set("items", items)?;
    t.set("variants", variants)?;
    Ok(t)
}

/// `skin.make(model, pieces)` and `skin.made()`: our own player made again
/// in a look made to measure, as `peds.place` takes `pieces` (the tailor's
/// looks, worn from the moment the ped is made), and how that went.
fn make_calls(vm: &Vm, m: &Mod) -> Result<(), String> {
    let mm = m.clone();
    vm.function("skin", "make", move |_, (model, pieces): (String, Table)| {
        let model = u64::from_str_radix(model.trim_start_matches("0x"), 16).map_err(|_| mlua::Error::runtime("not a model hash"))?;
        let pieces = crate::outfit::made::pieces_of(&pieces).map_err(|e| mlua::Error::runtime(format!("skin.make: {e}")))?;
        crate::adult::remember(&mm);
        Ok(match crate::skin::make(model, crate::tailor::order(model, pieces)) {
            Ok(()) => (true, None),
            Err(why) => (false, Some(why)),
        })
    })?;
    vm.function("skin", "made", move |_, ()| {
        use crate::skin::Making;
        Ok(match crate::skin::making() {
            None => (None, None, None),
            Some(Making::UnderWay) => (Some("making"), None, None),
            Some(Making::Made) => (Some("made"), None, None),
            Some(Making::Failed { why, unknown }) => (
                Some("failed"),
                Some(why),
                (!unknown.is_empty()).then(|| unknown.iter().map(|p| format!("{p:08x}")).collect::<Vec<_>>()),
            ),
        })
    })?;
    Ok(())
}

/// `pair.load(name, text)`, `pair.play(name, actor, opts?)`, `pair.speed(x)`,
/// `pair.stop(now?)`, `pair.state()`: a resource's paired clips, played on
/// our own body ([`crate::pose::pair`]). Clip names are the resource's own.
fn pair_calls(vm: &Vm, m: &Mod) -> Result<(), String> {
    use mlua::IntoLuaMulti;
    let owner = vm.name().to_owned();
    vm.function("pair", "load", move |lua: &Lua, (name, text): (String, String)| {
        if name.is_empty() || name.len() > 96 {
            return Err(mlua::Error::runtime("pair.load: a name of 1 to 96 bytes"));
        }
        match crate::pose::pair::load(&format!("{owner}/{name}"), &text) {
            Ok((actors, seconds)) => (true, actors, seconds).into_lua_multi(lua),
            Err(why) => (false, why).into_lua_multi(lua),
        }
    })?;
    let owner = vm.name().to_owned();
    vm.function("pair", "loaded", move |_, name: String| Ok(crate::pose::pair::loaded(&format!("{owner}/{name}"))))?;
    let owner = vm.name().to_owned();
    vm.function("pair", "play", move |lua: &Lua, (name, actor, opts): (String, u32, Option<Table>)| {
        let get = |k: &str| -> mlua::Result<Option<f32>> { opts.as_ref().map_or(Ok(None), |o| o.get::<Option<f32>>(k)) };
        let speed = get("speed")?.unwrap_or(1.0);
        let at = get("at")?.unwrap_or(0.0);
        let looped = opts.as_ref().map_or(Ok(None), |o| o.get::<Option<bool>>("loop"))?.unwrap_or(true);
        if actor < 1 {
            return Err(mlua::Error::runtime("pair.play: actor is 1 or 2"));
        }
        let shift = match opts.as_ref().map(|o| o.get::<Option<Table>>("shift")).transpose()?.flatten() {
            Some(t) => [t.get::<Option<f32>>("x")?.unwrap_or(0.0), t.get::<Option<f32>>("y")?.unwrap_or(0.0), t.get::<Option<f32>>("z")?.unwrap_or(0.0)],
            None => [0.0; 3],
        };
        let bend = get("bend")?;
        if let Some(stiff) = get("stiff")? {
            crate::pose::pair::set_stiffness(stiff);
        }
        if let Some(length) = get("length")? {
            crate::pose::pair::set_length(length);
        }
        match crate::pose::pair::play(&format!("{owner}/{name}"), actor as usize - 1, at, speed, looped, shift, bend) {
            Ok(seconds) => (true, seconds).into_lua_multi(lua),
            Err(why) => (false, why).into_lua_multi(lua),
        }
    })?;
    let owner = vm.name().to_owned();
    vm.function("pair", "speed", move |_, x: f32| {
        let mine =
            crate::pose::pair::state().is_some_and(|s| s.0.starts_with(&format!("{owner}/")));
        Ok(mine && crate::pose::pair::set_speed(x))
    })?;
    // To try a clip without a second player: side `actor` on the person (not a
    // player) nearest `{x, y, z}` within 2 m, such as one `peds.place` stood
    // there. This player's view only.
    let (owner, mm) = (vm.name().to_owned(), m.clone());
    vm.function("pair", "play_near", move |lua: &Lua, (name, actor, at, opts): (String, u32, Table, Option<Table>)| {
        let get = |k: &str| -> mlua::Result<Option<f32>> { opts.as_ref().map_or(Ok(None), |o| o.get::<Option<f32>>(k)) };
        let xyz = [at.get::<f32>("x")?, at.get::<f32>("y")?, at.get::<f32>("z")?];
        if actor < 1 || !xyz.iter().all(|v| v.is_finite()) {
            return Err(mlua::Error::runtime("pair.play_near: name, actor 1 or 2, {x, y, z}"));
        }
        // `reach`: nearer than the 2 m, to take the one standing on the spot.
        let reach = get("reach")?.filter(|r| r.is_finite()).map_or(2.0, |r| r.clamp(0.05, 2.0));
        let Some(ped) = crate::pose::pair::nearest_person(&mm, xyz, reach) else {
            return (false, "nobody (not a player) within reach of that spot").into_lua_multi(lua);
        };
        let looped = opts.as_ref().map_or(Ok(None), |o| o.get::<Option<bool>>("loop"))?.unwrap_or(true);
        match crate::pose::pair::play_on(
            crate::pose::pair::Body::Npc,
            Some(ped),
            &format!("{owner}/{name}"),
            actor as usize - 1,
            get("at")?.unwrap_or(0.0),
            get("speed")?.unwrap_or(1.0),
            looped,
            [0.0; 3],
            get("bend")?,
        ) {
            Ok(seconds) => (true, seconds).into_lua_multi(lua),
            Err(why) => (false, why).into_lua_multi(lua),
        }
    })?;
    let owner = vm.name().to_owned();
    vm.function("pair", "speed_near", move |_, x: f32| {
        let mine = crate::pose::pair::state_of(crate::pose::pair::Body::Npc)
            .is_some_and(|s| s.0.starts_with(&format!("{owner}/")));
        Ok(mine && crate::pose::pair::set_speed_on(crate::pose::pair::Body::Npc, x))
    })?;
    let owner = vm.name().to_owned();
    vm.function("pair", "stop_near", move |_, now: Option<bool>| {
        let mine = crate::pose::pair::state_of(crate::pose::pair::Body::Npc).is_some_and(|s| s.0.starts_with(&format!("{owner}/")));
        if mine {
            crate::pose::pair::stop_on(crate::pose::pair::Body::Npc, now.unwrap_or(false));
        }
        Ok(mine)
    })?;
    let owner = vm.name().to_owned();
    vm.function("pair", "stop", move |_, now: Option<bool>| {
        let mine = crate::pose::pair::state().is_some_and(|s| s.0.starts_with(&format!("{owner}/")));
        if mine {
            crate::pose::pair::stop(now.unwrap_or(false));
        }
        Ok(mine)
    })?;
    vm.function("pair", "state", |lua: &Lua, near: Option<bool>| {
        let body = if near == Some(true) { crate::pose::pair::Body::Npc } else { crate::pose::pair::Body::Own };
        let Some((name, actor, time, found, total, why)) = crate::pose::pair::state_of(body) else { return Ok(Value::Nil) };
        let t = lua.create_table()?;
        t.set("name", name.split_once('/').map_or(name.as_str(), |(_, n)| n))?;
        t.set("actor", actor + 1)?;
        t.set("time", time)?;
        t.set("bones", found)?;
        t.set("of", total)?;
        t.set("why", why)?;
        Ok(Value::Table(t))
    })?;
    Ok(())
}

/// `skin.outfit()`, `skin.outfit(look)` and `skin.outfit_done()`: a script
/// putting clothes on the player's own character. The first reads what the
/// player wears; the second puts the look on (items are put on, never taken
/// off, and only clothing) and returns true, or false and why; the third
/// says how many are on and how many were asked for. The player's own clothes
/// go back when the resource stops, fails to start or the connection ends.
fn outfit_calls(vm: &Vm, m: &Mod) -> Result<(), String> {
    use mlua::IntoLuaMulti;
    let mm = m.clone();
    let owner = vm.name().to_owned();
    vm.function("skin", "outfit", move |lua: &Lua, look: Option<Table>| {
        let Some(look) = look else {
            return match crate::outfit::script_read(&mm) {
                Ok(read) => (look_table(lua, &read)?,).into_lua_multi(lua),
                Err(why) => (Value::Nil, why).into_lua_multi(lua),
            };
        };
        let (items, variants) = look_of(&look).map_err(mlua::Error::runtime)?;
        let (replace, top) = match look.get::<Value>("replace")? {
            Value::Nil => (false, false),
            Value::Boolean(b) => (b, false),
            Value::String(t) if &*t.to_str()? == "top" => (true, true),
            _ => return Err(mlua::Error::runtime("skin.outfit: replace is true, false or \"top\"")),
        };
        // With `replace`, no items at all is the body alone: every piece of
        // clothing comes off and nothing goes on.
        let look = if replace && items.is_empty() && variants.is_empty() {
            if let Some(why) = crate::adult::refused() {
                return (false, why).into_lua_multi(lua);
            }
            Ok(crate::outfit::Look::default())
        } else {
            crate::outfit::Look::asked(items, variants)
        };
        let asked = look.and_then(|look| {
            if top {
                crate::outfit::script_ask_top(&mm, &owner, look)
            } else {
                crate::outfit::script_ask(&mm, &owner, look, replace)
            }
        });
        match asked {
            Ok(()) => (true,).into_lua_multi(lua),
            Err(why) => (false, why).into_lua_multi(lua),
        }
    })?;
    vm.function("skin", "outfit_done", move |_, ()| {
        let (on, asked) = crate::outfit::script_done();
        Ok((on as i64, asked as i64))
    })?;
    // `skin.pieces()`: the pieces the player is drawn with, as `skin.make`
    // takes them, with each one's category, and how many aren't listed.
    let mm = m.clone();
    vm.function(
        "skin",
        "pieces",
        move |lua: &Lua, ()| match crate::outfit::script_pieces(&mm) {
            Ok((pieces, unread)) => {
                let list = lua.create_table()?;
                for p in &pieces {
                    let row = lua.create_table()?;
                    row.set("piece", p.text())?;
                    row.set(
                        "category",
                        p.name
                            .clone()
                            .unwrap_or_else(|| format!("{:08x}", p.category)),
                    )?;
                    row.set("clothes", p.clothes)?;
                    list.push(row)?;
                }
                (list, unread as i64).into_lua_multi(lua)
            }
            Err(why) => (Value::Nil, why).into_lua_multi(lua),
        },
    )?;
    // `skin.adult_allowed()`: whether a script may bare the player here, or false and why.
    vm.function("skin", "adult_allowed", move |_, ()| {
        let why = crate::adult::refused();
        Ok((why.is_none(), why))
    })?;
    // `skin.nudity_hidden()`: whether this player's settings hide nudity.
    vm.function("skin", "nudity_hidden", move |_, ()| Ok(crate::hide_nudity::on()))?;
    // `skin.states(piece)`: the states a piece can be worn in, as hex, or nil.
    vm.function("skin", "states", move |lua: &Lua, piece: String| {
        let item = u32::from_str_radix(piece.trim_start_matches("0x"), 16).map_err(|_| mlua::Error::runtime("skin.states: a piece is up to 8 hex digits"))?;
        match crate::outfit::piece_states(item) {
            Some(list) => {
                let t = lua.create_table()?;
                for s in list {
                    t.push(format!("{s:08x}"))?;
                }
                Ok(Value::Table(t))
            }
            None => Ok(Value::Nil),
        }
    })?;
    // `skin.outfit_release()`: this resource no longer wants a look, and the
    // player's own clothes go back, as when it stops.
    let owner = vm.name().to_owned();
    vm.function("skin", "outfit_release", move |_, ()| {
        crate::outfit::script_release(&owner);
        Ok(())
    })
}

/// `seat.put(car, seat?)`: the player in a seat of a shared car, once it is
/// here. `seat` is -1 for the driver's, 0 and up for the passengers' (as
/// FiveM numbers them); none asks for the first free passenger seat. True when
/// the request is kept, or false and why (a race has the player's seat, or
/// another resource is seating them). `seat.put(nil)` forgets this resource's
/// request. One request is kept for the player, never a list, so asking again
/// every frame costs nothing more.
fn seat_api(vm: &Vm, shared: &Rc<RefCell<Shared>>) -> Result<(), String> {
    let (shared, owner) = (shared.clone(), vm.name().to_owned());
    vm.function(
        "seat",
        "put",
        move |_, (car, seat, seconds): (Option<u32>, Option<i32>, Option<f64>)| {
            let mut s = shared.borrow_mut();
            let Some(car) = car else {
                s.seat.forget(&owner);
                return Ok((true, None));
            };
            if seat.is_some_and(|n| !(-1..=crate::seat::LAST_SEAT).contains(&n)) {
                return Err(mlua::Error::runtime(format!(
                    "seat.put: seat is -1 (the driver) or 0 to {}",
                    crate::seat::LAST_SEAT
                )));
            }
            let seconds = seconds.unwrap_or(crate::seat::TRY_FOR.as_secs_f64());
            if !(1.0..=60.0).contains(&seconds) {
                return Err(mlua::Error::runtime("seat.put: retry window is 1 to 60 seconds"));
            }
            let race_has = s.race_holds();
            let now = std::time::Instant::now();
            Ok(match s.seat.ask_for(&owner, car, seat, race_has, now, std::time::Duration::from_secs_f64(seconds)) {
                Ok(()) => (true, None),
                Err(why) => (false, Some(why)),
            })
        },
    )
}

/// A weapon hash as `weapon.current` gives it: lower-case hex, no prefix, the
/// form the weapons resource names them in. 0 is none known: nil.
fn weapon_hex(hash: u64) -> Option<String> {
    (hash != 0).then(|| format!("{hash:08x}"))
}

/// Bare hands, as the game names them: not a weapon one can take away.
const UNARMED: u64 = 0x5595_784f;

/// `weapon.remove`'s weapon: up to 8 hex digits, as `weapon.current` gives it
/// (bare hands included: refused with a reason, not raised).
fn weapon_hash(hex: &str) -> Option<u64> {
    let hash = (1..=8).contains(&hex.len()).then(|| u64::from_str_radix(hex, 16).ok())??;
    (hash != 0 && !hex.starts_with('+')).then_some(hash)
}

#[test]
fn a_weapon_to_remove_is_a_hash_and_not_bare_hands() {
    assert_eq!(weapon_hash("362c337e"), Some(0x362c_337e));
    assert_eq!(weapon_hash("0208AC5F"), Some(0x0208_ac5f));
    // Bare hands, as `weapon.current` names them: a reason, not an error.
    assert_eq!(weapon_hash("5595784f"), Some(UNARMED));
    for bad in ["", "pistol", "0", "0x362c33", "+62c337e", "1362c337e", "-1"] {
        assert_eq!(weapon_hash(bad), None, "{bad:?}");
    }
}

/// Checks a wanted level argument (`0..=larp_net::MAX_WANTED_LEVEL`) for
/// `wanted.set` and `wanted.set_max`.
fn wanted_level_arg(fn_name: &str, level: i64) -> Result<u8, String> {
    let max = i64::from(larp_net::MAX_WANTED_LEVEL);
    if !(0..=max).contains(&level) {
        return Err(format!(
            "{fn_name}: wanted level must be between 0 and {max}"
        ));
    }
    Ok(level as u8)
}

/// `wanted.get()`, `wanted.set(level)`, `wanted.clear()` and
/// `wanted.set_max(level?)`: the local player's wanted level when the server
/// enables wanted levels. `set` and `clear` return false in story mode, in a
/// race, or (for `set`) when wanted is off or capped at 0; `set_max`
/// caps this resource's maximum wanted level until cleared with `nil` or the
/// resource stops.
fn wanted_calls(vm: &Vm, shared: &Rc<RefCell<Shared>>, m: &Mod) -> Result<(), String> {
    let mm = m.clone();
    vm.function("wanted", "get", move |_, ()| {
        Ok(crate::combat::wanted_get(&mm))
    })?;
    let (mm, sh) = (m.clone(), shared.clone());
    vm.function("wanted", "set", move |_, level: i64| {
        let level = wanted_level_arg("wanted.set", level).map_err(mlua::Error::runtime)?;
        let view = sh.borrow().view.clone();
        Ok(crate::combat::wanted_set(&mm, view.as_deref(), level))
    })?;
    let mm = m.clone();
    vm.function("wanted", "clear", move |_, ()| {
        Ok(crate::combat::wanted_clear(&mm))
    })?;
    let (owner, mm, sh) = (vm.name().to_owned(), m.clone(), shared.clone());
    vm.function("wanted", "set_max", move |_, level: Option<i64>| {
        let cap = match level {
            Some(n) => Some(wanted_level_arg("wanted.set_max", n).map_err(mlua::Error::runtime)?),
            None => None,
        };
        crate::combat::set_wanted_cap(&owner, cap);
        let view = sh.borrow().view.clone();
        crate::combat::sync_wanted_cap(&mm, view.as_deref());
        Ok(())
    })
}
// GameInput's D-pad Right button bit (v0).
const PAD_RIGHT: u32 = 0x0200;

/// The gamepad's menu and view buttons. Hidden or not, the game has them while
/// its own map or pause menu is up, so the player can always leave it.
const PAUSE_BUTTONS: u32 = 0x0001 | 0x0002;
/// What `input.tap_pad` may press: menu, view and b.
const TAPPED: u32 = PAUSE_BUTTONS | 0x0008;

/// `input.open_pause_menu`: the menu button shown to the game as pressed, once
/// nothing of sixm's holds the input any more.
#[derive(Clone, Copy)]
struct PausePress {
    button: u32,
    held: std::time::Duration,
    asked: std::time::Instant,
    began: Option<std::time::Instant>,
}
impl PausePress {
    const HELD: std::time::Duration = std::time::Duration::from_millis(150);
    const WAITS: std::time::Duration = std::time::Duration::from_secs(3);
    fn new(button: u32, held: std::time::Duration) -> Self {
        Self { button, held, asked: std::time::Instant::now(), began: None }
    }
    /// Whether it is pressed at `now`; none once it is over.
    fn step(&mut self, now: std::time::Instant, held: bool) -> Option<bool> {
        match self.began {
            Some(t) => (now.saturating_duration_since(t) < self.held).then_some(true),
            None if now.saturating_duration_since(self.asked) >= Self::WAITS => None,
            None if held => Some(false),
            None => {
                self.began = Some(now);
                Some(true)
            }
        }
    }
}

/// `input.hide_pad`'s button names: GameInput's gamepad bits (v0).
fn pad_button(name: &str) -> Option<u32> {
    Some(match name.to_ascii_lowercase().as_str() {
        "menu" => 0x0001,
        "view" => 0x0002,
        "a" => 0x0004,
        "b" => 0x0008,
        "x" => 0x0010,
        "y" => 0x0020,
        "up" => 0x0040,
        "down" => 0x0080,
        "left" => 0x0100,
        "right" => PAD_RIGHT,
        "lb" => 0x0400,
        "rb" => 0x0800,
        "ls" => 0x1000,
        "rs" => 0x2000,
        _ => return None,
    })
}

/// What keeps the pad buttons from the game where the title hook can't.
const PAD_FALLBACK: &str = if cfg!(windows) {
    "the game's own control actions for those D-pad buttons are disabled each frame instead"
} else {
    "PengVIn's pad filter takes them instead, and the game's own control actions for those D-pad buttons are disabled each frame"
};

/// The pad buttons whose game actions are disabled this frame
/// (`DISABLE_CONTROL_ACTION`): none while the Windows title hook keeps the
/// buttons themselves (`title_hook`). Without it, the buttons resources hide,
/// the shortcut buttons kept now (a chord such as RB + D-pad Up, which would
/// open the game's phone with the server browser) and, while a FasterMP menu,
/// the console or a page holds the pad (`menu_holds`), the whole D-pad.
fn pad_buttons_by_actions(title_hook: bool, hidden: u32, shortcuts: u32, menu_holds: bool) -> u32 {
    if title_hook {
        return 0;
    }
    let menu = if menu_holds { crate::control_actions::DPAD_BUTTONS } else { 0 };
    (hidden | shortcuts | menu) & crate::control_actions::DPAD_BUTTONS
}

fn hidden_pad_mask(shared: &Shared, block_character_switch: bool) -> u32 {
    let stock = if block_character_switch { PAD_RIGHT } else { 0 };
    shared.pad_hidden.values().fold(stock, |all, buttons| all | buttons)
}

/// Why our own player is not asked out of a car now, if anything holds them.
/// `in_car` is what the game reads (none: no answer); `task` is why the ped
/// takes no task now ([`crate::world::task_block`]).
fn leave_refusal(
    in_car: Option<bool>,
    moving: bool,
    racing: bool,
    task: Option<&str>,
) -> Option<&str> {
    match in_car {
        None => Some("no native"),
        Some(false) => Some("not in a vehicle"),
        Some(true) if moving => Some("moving"),
        Some(true) if racing => Some("racing"),
        Some(true) => task,
    }
}

/// The `TASK_LEAVE_VEHICLE` flags for `seat.leave`: 0 is the game's own way
/// out (the car brakes to a stop first); 16 jumps out of the car as it moves.
fn leave_flag(jump: bool) -> i32 {
    if jump { 16 } else { 0 }
}

/// The `jump` of a `seat.leave` call: nothing or `{}` or `{jump = false}` is
/// the game's own way out, `{jump = true}` jumps. Any other key, or a `jump`
/// that is not a boolean, is a usage error.
fn leave_jump(opts: Option<Table>) -> mlua::Result<bool> {
    let mut jump = false;
    for pair in opts.into_iter().flat_map(|t| t.pairs::<Value, Value>().collect::<Vec<_>>()) {
        match pair? {
            (Value::String(key), Value::Boolean(on)) if &*key.to_str()? == "jump" => jump = on,
            _ => return Err(mlua::Error::runtime("seat.leave: nothing, or {jump = true|false}")),
        }
    }
    Ok(jump)
}

/// `seat.leave({jump?})`: our own player gets out of the car they sit in, the
/// way the game does it (`TASK_LEAVE_VEHICLE`, as rides take a passenger out), and
/// the car stays where it is. With `jump = true` they jump out of a moving car
/// instead of waiting for it to stop. True once the game took the task, or
/// false and why. Nothing is kept: the script reads `car.health()` (nil on
/// foot) to see them out, which takes a moment.
fn seat_leave(vm: &Vm, m: &Mod) -> Result<(), String> {
    use larp_mod_api::{Args, Guid, natives as n};
    let m = m.clone();
    vm.function("seat", "leave", move |_, opts: Option<Table>| {
        let jump = leave_jump(opts)?;
        let Some(me) = game::player_ped(&m) else {
            return Ok((false, Some("no player")));
        };
        let in_car = game::in_any_vehicle(&m, me);
        let task = if in_car == Some(true) { crate::world::task_block(&m, me) } else { None };
        let racing = crate::race::current_lock().is_some();
        if let Some(why) = leave_refusal(in_car, crate::tp::pending(), racing, task) {
            return Ok((false, Some(why)));
        }
        let Some(car) = crate::world::vehicle_of(&m, me) else {
            return Ok((false, Some("not in a vehicle")));
        };
        let args = Args::new().guid(me).guid(car).int(leave_flag(jump)).guid(Guid::NONE).u64(0).int(0);
        Ok(match m.call(n::TASK_LEAVE_VEHICLE, &args) {
            Some(_) => (true, None),
            None => (false, Some("no native")),
        })
    })
}

/// How deep our own player is in water, 0 dry to 1 under, from the game's
/// submerged level. No answer, or a reading outside that range, gives a
/// number in it, so a script can compare without checking.
fn water_depth(level: Option<f32>) -> f64 {
    match level {
        Some(l) if l.is_finite() => f64::from(l.clamp(0.0, 1.0)),
        _ => 0.0,
    }
}

/// `ped.set({frozen?, invincible?, move?})`: what this resource asks of our
/// own player ([`crate::ped_flags`]). It only keeps the request, so a call
/// costs nothing however often it is made; the tick does the rest and gives
/// it back when the resource stops or fails to start. `ped.set(nil)` gives
/// back everything this resource asked.
fn ped_set(vm: &Vm, shared: &Rc<RefCell<Shared>>) -> Result<(), String> {
    const USAGE: &str =
        "ped.set: {frozen = true|false, invincible = true|false, move = 0.5 to 1.15}, or nil";
    let (shared, owner) = (shared.clone(), vm.name().to_owned());
    const PACE_UNSEEN: &str = "move: no effect on your own character seen in the game yet";
    vm.function("ped", "set", move |_, opts: Option<Table>| {
        let Some(t) = opts else {
            shared.borrow_mut().ped_asks.forget(&owner);
            return Ok((true, None));
        };
        let bad = || mlua::Error::runtime(USAGE);
        let mut change = crate::ped_flags::Change::default();
        for pair in t.pairs::<Value, Value>() {
            let (key, value) = pair?;
            let Value::String(key) = key else {
                return Err(bad());
            };
            match (&*key.to_str()?, value) {
                ("frozen", Value::Boolean(on)) => change.frozen = Some(on),
                ("invincible", Value::Boolean(on)) => change.invincible = Some(on),
                ("move", Value::Number(n)) => {
                    change.pace = Some(crate::ped_flags::pace(n).ok_or_else(bad)?)
                }
                ("move", Value::Integer(n)) => {
                    change.pace = Some(crate::ped_flags::pace(n as f64).ok_or_else(bad)?)
                }
                _ => return Err(bad()),
            }
        }
        shared.borrow_mut().ped_asks.set(&owner, change);
        // The game check of PR 432 measured no change in the player's own
        // speed from the pace (walk or jog, 0.6 to 1.15): it is kept and set,
        // and the script is told, until a way the game takes is found.
        Ok((true, change.pace.filter(|p| *p != 1.0).map(|_| PACE_UNSEEN)))
    })
}

mod flight;

/// Whose body `ped.shape` means: our own without an id or with our own.
fn shape_of(shared: &RefCell<Shared>, id: Option<u32>) -> crate::ped_shape::Who {
    let me = shared.borrow().me.as_ref().map(|(me, _)| *me);
    match id {
        Some(id) if me != Some(id) => crate::ped_shape::Who::Player(id),
        _ => crate::ped_shape::Who::Me,
    }
}

fn ped_shape_calls(vm: &Vm, shared: &Rc<RefCell<Shared>>, m: &Mod) -> Result<(), String> {
    // `ped.shape(look?, id?)`: our own player's build and size, or those of
    // player `id`'s copy here ([`crate::ped_shape`]). Nothing in `look` gives
    // this resource's back; the resource's end does too.
    let owner = vm.name().to_owned();
    let sh = shared.clone();
    vm.function(
        "ped",
        "shape",
        move |_, (look, id): (Option<Table>, Option<u32>)| {
            let bad = |why: String| mlua::Error::runtime(format!("ped.shape: {why}"));
            let mut want = crate::ped_shape::Want {
                owner: owner.clone(),
                controls: Default::default(),
                size: None,
            };
            for pair in look.iter().flat_map(|t| t.pairs::<Value, f64>()) {
                let (key, value) = pair?;
                // A list's numbers are not names: `{0.4}` is no control 1.
                let Value::String(key) = key else {
                    return Err(bad("a key is a name or a control's id".to_owned()));
                };
                let key = key.to_string_lossy();
                if key != "size" {
                    crate::ped_shape::add(&mut want.controls, &key, value as f32).map_err(bad)?;
                } else if value.is_finite() && value > 0.0 {
                    want.size = Some(value as f32);
                } else {
                    return Err(bad("size is a number above 0".to_owned()));
                }
            }
            let who = shape_of(&sh, id);
            let view = sh.borrow().view.clone();
            let here = |id: u32| view.as_ref().is_some_and(|v| v.players.contains_key(&id));
            Ok(match crate::ped_shape::ask(who, want, here) {
                Ok(()) => (true, None),
                Err(why) => (false, Some(why)),
            })
        },
    )?;
    // `ped.shape_controls(id?)`: what can be changed on them, each with the
    // ped's own value, and their own size.
    let sh = shared.clone();
    let mm = m.clone();
    vm.function(
        "ped",
        "shape_controls",
        move |lua: &Lua, id: Option<u32>| {
            use mlua::IntoLuaMulti;
            let ped = match shape_of(&sh, id) {
                crate::ped_shape::Who::Me => game::player_ped(&mm),
                crate::ped_shape::Who::Player(id) => crate::puppets::ped_of(id),
            };
            let read = ped.ok_or("no ped").and_then(crate::ped_shape::read);
            let read = match read {
                Ok(read) => read,
                Err(why) => return (Value::Nil, why).into_lua_multi(lua),
            };
            let controls = lua.create_table()?;
            for (id, value) in read.controls {
                let row = lua.create_table()?;
                row.set("id", format!("{id:08x}"))?;
                row.set("value", value)?;
                if let Some((name, less)) = crate::ped_shape::name_of(id) {
                    row.set("name", name)?;
                    row.set("less", less)?;
                }
                controls.push(row)?;
            }
            (controls, read.size).into_lua_multi(lua)
        },
    )
}

/// `ped.ragdoll(ms, {push = {x, y, z}}?)`: knocks our own player over for
/// `ms`, with a push. True, or false and why. It starts a fall and nothing
/// else: no request is kept, so there is nothing to give back when the
/// resource stops or fails to start. The numbers and the refusals are
/// [`crate::ragdoll`]'s.
fn ped_calls(vm: &Vm, shared: &Rc<RefCell<Shared>>, m: &Mod) -> Result<(), String> {
    // Development only: `dev.console(line)` queues an F9 console line of
    // FasterMP's own (gamephone, gametext, ...), for a local tool driving a dev
    // server (an MCP server, a test script). Only the one resource the player
    // named in SIXM_DEV_CONSOLE, set on their own PC: no server can turn it on.
    if dev_console_for(std::env::var("SIXM_DEV_CONSOLE").ok().as_deref(), vm.name()) {
        vm.function("dev", "console", move |_, line: String| {
            if line.len() > 400 {
                return Err(mlua::Error::runtime("dev.console: at most 400 bytes"));
            }
            // Not run here: a resource runs with the runtime locked, and the
            // console's commands take it too. [`tick`] runs it before it locks.
            let mut q = DEV_LINES.lock().unwrap_or_else(|e| e.into_inner());
            if q.len() >= 16 {
                return Err(mlua::Error::runtime("dev.console: 16 lines already waiting"));
            }
            q.push(line.trim().to_owned());
            Ok(())
        })?;
        // `dev.answers()`: the answers of the lines run since the last call, in order.
        vm.function("dev", "answers", move |_, ()| {
            Ok(std::mem::take(&mut *DEV_ANSWERS.lock().unwrap_or_else(|e| e.into_inner())))
        })?;
    }
    flight::register(vm, m)?;
    // `ped.face(heading)`: our own player on foot turns to `heading`, in
    // degrees as `player(id).heading` gives it. True, or false and why.
    let mm = m.clone();
    vm.function("ped", "face", move |_, heading: f64| {
        if !heading.is_finite() {
            return Err(mlua::Error::runtime("ped.face: a heading in degrees"));
        }
        let Some(me) = game::player_ped(&mm) else { return Ok((false, Some("no player"))) };
        if game::in_any_vehicle(&mm, me) != Some(false) {
            return Ok((false, Some("in a vehicle")));
        }
        if crate::tp::pending() {
            return Ok((false, Some("moving")));
        }
        let radians = (heading.rem_euclid(360.0) as f32).to_radians();
        Ok(match larp_mod_api::script::entity::set_entity_heading(&mm, me, radians) {
            Some(()) => (true, None),
            None => (false, Some("the game did not take it")),
        })
    })?;
    // `ped.water()`: our own player's water state, `{swimming, under_water,
    // in_water, submerged}`, or nil without a ped. Four reads the mod already
    // makes elsewhere (world.rs, flight.rs), nothing kept.
    let mm = m.clone();
    vm.function("ped", "water", move |lua, ()| {
        use larp_mod_api::{Args, natives as n};
        let Some(me) = game::player_ped(&mm) else { return Ok(None) };
        let a = Args::new().guid(me);
        let read = |native| mm.call(native, &a).is_some_and(|r| r.bool());
        let t = lua.create_table()?;
        t.set("swimming", read(n::IS_PED_SWIMMING))?;
        t.set("under_water", read(n::IS_PED_SWIMMING_UNDER_WATER))?;
        t.set("in_water", read(n::IS_ENTITY_IN_WATER))?;
        let level = mm.call(n::GET_ENTITY_SUBMERGED_LEVEL, &a).map(|r| r.float());
        t.set("submerged", water_depth(level))?;
        Ok(Some(t))
    })?;
    // `ped.bone(bone, id?)`: where a bone of our own player, or of player
    // `id` while their copy is in view here, is in the world: `{x, y, z}`, or
    // nil. Bones are named as `props.attach` takes them.
    let sh = shared.clone();
    let mm = m.clone();
    vm.function("ped", "bone", move |lua: &Lua, (bone, id): (Value, Option<u32>)| {
        let tag = bone_tag(&bone).map_err(|why| mlua::Error::runtime(format!("ped.bone: {why}")))?;
        // Our own id from the resources' shared state, never NET: scripts run
        // inside the network's tick, which holds that lock, so asking for it
        // here waits on itself and the game hangs.
        let me = sh.borrow().me.as_ref().map(|(me, _)| *me);
        let ped = match id {
            None => game::player_ped(&mm),
            Some(id) if me == Some(id) => game::player_ped(&mm),
            Some(id) => crate::puppets::ped_of(id),
        };
        let Some(at) = ped.and_then(|p| bone_place(&mm, p, tag, Vector3::new(0.0, 0.0, 0.0))) else { return Ok(Value::Nil) };
        to_lua(lua, &serde_json::json!({"x": at.x, "y": at.y, "z": at.z}))
    })?;
    // `ped.describe(id?)`: what can be seen of our own player, or of player
    // `id`'s copy here ([`crate::describe`]); nil when there is none.
    let sh = shared.clone();
    let mm = m.clone();
    vm.function("ped", "describe", move |lua: &Lua, id: Option<u32>| {
        let me = sh.borrow().me.as_ref().map(|(me, _)| *me);
        let ped = match id {
            None => game::player_ped(&mm),
            Some(id) if me == Some(id) => game::player_ped(&mm),
            Some(id) => crate::puppets::ped_of(id),
        };
        let Some(d) = ped.and_then(|p| crate::describe::of(&mm, p)) else {
            return Ok(Value::Nil);
        };
        description_table(lua, &d).map(Value::Table)
    })?;
    // `ped.aiming()`: our own player aims a weapon now (free aim or
    // lock-on), read as the shop robbery reads it. Nothing is kept.
    let mm = m.clone();
    vm.function("ped", "aiming", move |_, ()| Ok(crate::shop_robbery::aiming(&mm)))?;
    ped_shape_calls(vm, shared, m)?;
    // `ped.hide(on, {hold?})`: our own player out of sight on this screen,
    // held still unless `hold = false`, for a script that shows someone else
    // in their place. Ends with the resource.
    let owner = vm.name().to_owned();
    vm.function("ped", "hide", move |_, (on, opts): (bool, Option<mlua::Table>)| {
        let hold = match opts {
            Some(o) => o.get::<Option<bool>>("hold")?.unwrap_or(true),
            None => true,
        };
        crate::ped_hide::ask(&owner, on, hold);
        Ok(())
    })?;
    hold_calls(vm, m)?;
    // `spectating()`: whom the server has this player spectate, nil for no
    // one (FiveM's `NetworkIsInSpectatorMode`).
    vm.function("", "spectating", |_, ()| Ok(crate::spectate::watching()))?;
    // `ped.attach(id, {bone?, offset?, rotation?})`: our own player hangs on
    // player `id`'s copy, on this screen alone (the others see us follow by
    // our position); `ped.detach()` lets go. Ends with the resource. The
    // server's `attach_player` goes first.
    let owner = vm.name().to_owned();
    let sh = shared.clone();
    vm.function("ped", "attach", move |_, (id, opts): (u32, Option<Table>)| {
        let fail = |why: &str| mlua::Error::runtime(format!("ped.attach: {why}"));
        let xyz = |k: &str| -> mlua::Result<[f32; 3]> {
            let Some(t) = opts.as_ref().map(|o| o.raw_get::<Option<Table>>(k)).transpose()?.flatten() else { return Ok([0.0; 3]) };
            let get = |c: &str| t.raw_get::<Option<f32>>(c).map(|v| v.unwrap_or(0.0));
            Ok([get("x")?, get("y")?, get("z")?])
        };
        let tag = match opts.as_ref().map(|o| o.raw_get::<Option<f64>>("bone")).transpose()?.flatten() {
            None => 0,
            Some(t) if t.fract() == 0.0 && (0.0..=65535.0).contains(&t) => t as u16,
            Some(_) => return Err(fail("a bone is the game's tag, 0 to 65535 (0 the body itself)")),
        };
        let (offset, rotation) = (xyz("offset")?, xyz("rotation")?);
        if !crate::player_attach::fits(offset, rotation) {
            return Err(fail(&format!(
                "offset within {} m and turns within {} degrees",
                crate::player_attach::FURTHEST,
                crate::player_attach::MOST_TURN
            )));
        }
        // Our own id from the resources' shared state, never NET: scripts run
        // inside the network's tick, which holds that lock, so asking for it
        // here waits on itself and the game hangs.
        let me = sh.borrow().me.as_ref().map(|(me, _)| *me);
        if me == Some(id) {
            return Ok((false, Some("that is you")));
        }
        crate::player_attach::ask_local(&owner, Some(crate::player_attach::Hold { to: id, tag, offset, rotation, native: None }));
        Ok((true, None))
    })?;
    let owner = vm.name().to_owned();
    vm.function("ped", "detach", move |_, ()| {
        crate::player_attach::ask_local(&owner, None);
        Ok(())
    })?;
    camera_calls(vm, m)?;
    care_calls(vm, m)?;
    crate::script_blasts::bind(vm, m)?;
    let m = m.clone();
    vm.function(
        "ped",
        "ragdoll",
        move |_, (ms, opts): (f64, Option<Table>)| {
            let push = match opts {
                None => None,
                Some(t) => match t.get::<Value>("push")? {
                    Value::Nil => None,
                    Value::Table(p) => Some((p.get("x")?, p.get("y")?, p.get("z")?)),
                    _ => {
                        return Err(mlua::Error::runtime(
                            "ped.ragdoll: push is {x = , y = , z = }",
                        ));
                    }
                },
            };
            let req = crate::ragdoll::request(ms, push).map_err(mlua::Error::runtime)?;
            Ok(match crate::ragdoll::call_game(&m, &req) {
                Ok(()) => (true, None),
                Err(why) => (false, Some(why)),
            })
        },
    )
}

/// NextM: `ped.hold(list)`, who is held by whom ([`crate::holding`]): the whole
/// list each time, each `{carrier = , held = , x = , y = , z = , turn = }` (player
/// numbers; metres to the right, ahead and up of the carrier; degrees). And
/// `ped.board(player, object, seat)`: that player began to get into the shared
/// car, as their own game told (`car.entering()`).
fn hold_calls(vm: &Vm, m: &Mod) -> Result<(), String> {
    let owner = vm.name().to_owned();
    vm.function("ped", "hold", move |_, list: Option<Table>| {
        let mut pairs = Vec::new();
        for one in list.iter().flat_map(|l| l.sequence_values::<Table>()).take(crate::holding::MOST) {
            let t = one?;
            let part = |k: &str| t.get::<Option<f64>>(k).map(|v| v.unwrap_or(0.0) as f32);
            pairs.push(crate::holding::Pair {
                carrier: t.get("carrier")?,
                held: t.get("held")?,
                place: [part("x")?, part("y")?, part("z")?],
                turn: part("turn")?,
            });
        }
        crate::holding::set(&owner, pairs);
        Ok(true)
    })?;
    let owner = vm.name().to_owned();
    let mm = m.clone();
    // NextM: `ped.grab(reach, place)`, `ped.carrying()`, `ped.let_go()` and
    // `ped.bodies(list)`: the street's dead, carried ([`crate::body_hold`]).
    fn place_of(t: &Table) -> mlua::Result<crate::body_hold::Place> {
        let part = |k: &str| t.get::<Option<f64>>(k).map(|v| v.unwrap_or(0.0) as f32);
        Ok(crate::body_hold::Place { at: [part("x")?, part("y")?, part("z")?], turn: part("turn")? })
    }
    vm.function("ped", "grab", move |_, (reach, place): (f64, Table)| {
        Ok(match crate::body_hold::grab(&mm, &owner, reach as f32, place_of(&place)?) {
            Ok(object) => (Some(object), None),
            Err(why) => (None, Some(why)),
        })
    })?;
    // NextM: the game's own prompts on people, things and places, kept off ([`crate::prompt_lock`]).
    let (prompts_owner, mm) = (vm.name().to_owned(), m.clone());
    vm.function("input", "hide_prompts", move |_, (on, lists): (bool, Option<Table>)| {
        let kinds = |name: &str| -> mlua::Result<Vec<u32>> {
            let Some(list) = lists.as_ref().map(|t| t.get::<Option<Table>>(name)).transpose()?.flatten() else { return Ok(Vec::new()) };
            let kinds: Vec<u32> = list.sequence_values::<String>()
                .map(|k| u32::from_str_radix(&k?, 16).map_err(|_| mlua::Error::runtime("a kind is 8 hex digits")))
                .collect::<mlua::Result<_>>()?;
            if kinds.len() > crate::prompt_lock::MOST_KINDS {
                return Err(mlua::Error::runtime("at most 32 kinds"));
            }
            Ok(kinds)
        };
        let wish = if on { Some((kinds("off")?, kinds("keep")?)) } else { None };
        Ok(crate::prompt_lock::ask(&mm, &prompts_owner, wish))
    })?;
    vm.function("ped", "carrying", |_, ()| Ok(crate::body_hold::carrying()))?;
    let mm = m.clone();
    vm.function("ped", "let_go", move |_, ()| Ok(crate::body_hold::let_go(&mm)))?;
    let owner = vm.name().to_owned();
    vm.function("ped", "bodies", move |_, list: Option<Table>| {
        let mut bodies = Vec::new();
        for one in list.iter().flat_map(|l| l.sequence_values::<Table>()).take(crate::body_hold::MOST) {
            let t = one?;
            bodies.push(crate::body_hold::Body { carrier: t.get("carrier")?, object: t.get("object")?, place: place_of(&t)? });
        }
        crate::body_hold::set(&owner, bodies);
        Ok(true)
    })?;
    vm.function("ped", "board", move |_, (player, object, seat): (u32, u32, i32)| {
        if !(-1..crate::world::MAX_PASSENGERS).contains(&seat) { return Ok(false); }
        Ok(crate::objects::seat_vehicle(object).is_some_and(|car| crate::puppets::begins_to_board(player, car, seat)))
    })
}

/// The game's tag for a bone as a script gives it: a name as `props.attach`
/// takes it, or the tag.
fn bone_tag(v: &Value) -> Result<u16, String> {
    match v {
        Value::String(s) => larp_net::bones::bone(Some(&s.to_string_lossy()), None),
        Value::Integer(n) => larp_net::bones::bone(None, Some(*n as f64)),
        Value::Number(n) => larp_net::bones::bone(None, Some(*n)),
        _ => larp_net::bones::bone(None, None),
    }
}

#[test]
fn bones_are_named_as_props_attach_takes_them() {
    let lua = Lua::new();
    let s = |t: &str| Value::String(lua.create_string(t).unwrap());
    assert_eq!(bone_tag(&s("head")), Ok(21030));
    assert_eq!(bone_tag(&s("right_hand")), Ok(22798));
    assert_eq!(bone_tag(&s("SKEL_L_Hand")), Ok(34606));
    assert_eq!(bone_tag(&Value::Integer(21030)), Ok(21030));
    assert_eq!(bone_tag(&Value::Number(14414.0)), Ok(14414));
    for bad in [s(""), s("a b"), Value::Integer(-1), Value::Number(1.5), Value::Integer(65536), Value::Nil, Value::Boolean(true)] {
        assert!(bone_tag(&bad).is_err());
    }
}

/// The index of the bone with tag `tag` on `ped`, if its skeleton has one:
/// the game gives -1 for a tag it doesn't know, and the index is checked
/// against the skeleton as `held` and `player_attach` do.
pub(crate) fn bone_index(m: &Mod, ped: larp_mod_api::Guid, tag: u16) -> Option<i32> {
    use larp_mod_api::{Args, natives as n};
    let i = m.call(n::GET_PED_BONE_INDEX, &Args::new().guid(ped).int(i32::from(tag)))?.int();
    let count = crate::pose::bone_count(ped)?;
    (i >= 0 && (i as usize) < count).then_some(i)
}

/// Where bone `tag` of `ped` is, `offset` added as the game takes it. Only
/// for a bone the skeleton has: for any other tag the game gives the ped's
/// own place, which is never passed off as the bone's.
pub(crate) fn bone_place(m: &Mod, ped: larp_mod_api::Guid, tag: u16, offset: Vector3) -> Option<Vector3> {
    bone_index(m, ped, tag)?;
    let at = larp_mod_api::script::ped::get_ped_bone_coords(m, ped, i32::from(tag), offset)?;
    (at.x.is_finite() && at.y.is_finite() && at.z.is_finite()).then_some(at)
}

/// `camera.set(at, look, fov?, ms?)`, `camera.clear(ms?)`, `camera.held()`:
/// a still camera for this resource ([`crate::script_cam`]); and
/// `camera.get()`, where the rendered camera is and which way it looks;
/// and `world.clock()`, the time and date the player sees.
fn camera_calls(vm: &Vm, m: &Mod) -> Result<(), String> {
    fn point(t: &Table, what: &str) -> mlua::Result<[f32; 3]> {
        let get = |k: &str| t.get::<Option<f32>>(k).ok().flatten();
        match (get("x"), get("y"), get("z")) {
            (Some(x), Some(y), Some(z)) => Ok([x, y, z]),
            _ => Err(mlua::Error::runtime(format!("camera.set: {what} is {{x = , y = , z = }}"))),
        }
    }
    fn ease(ms: Option<f64>) -> mlua::Result<std::time::Duration> {
        let ms = ms.unwrap_or(0.0);
        if !ms.is_finite() || !(0.0..=crate::script_cam::LONGEST_EASE_MS as f64).contains(&ms) {
            return Err(mlua::Error::runtime("camera: ms is 0 to 10000"));
        }
        Ok(std::time::Duration::from_millis(ms as u64))
    }
    let mm = m.clone();
    let owner = vm.name().to_owned();
    vm.function("camera", "spectate", move |_, (on, free): (bool, Option<bool>)| {
        Ok(crate::spectator::set(&mm, &owner, on, free.unwrap_or(true)))
    })?;
    let owner = vm.name().to_owned();
    vm.function("camera", "exclude", move |_, (id, on): (u32, bool)| {
        Ok(crate::spectator::exclude(&owner, id, on))
    })?;
    let mm = m.clone();
    let owner = vm.name().to_owned();
    vm.function("camera", "set", move |_, (at, look, fov, ms): (Table, Table, Option<f64>, Option<f64>)| {
        let (at, look) = (point(&at, "the place")?, point(&look, "what it looks at")?);
        let fov = fov.filter(|f| f.is_finite()).map(|f| f as f32);
        Ok(match crate::script_cam::set(&mm, &owner, at, look, fov, ease(ms)?) {
            Ok(()) => (true, None),
            Err(why) => (false, Some(why)),
        })
    })?;
    let owner = vm.name().to_owned();
    vm.function("camera", "clear", move |_, ms: Option<f64>| Ok(crate::script_cam::clear(&owner, ease(ms)?)))?;
    let owner = vm.name().to_owned();
    vm.function("camera", "held", move |_, ()| Ok(crate::script_cam::owner().is_some_and(|o| o == owner)))?;
    let owner = vm.name().to_owned();
    vm.function("camera", "perspective", move |_, mode: Option<String>| {
        Ok(crate::perspective::request(&owner, mode.as_deref()))
    })?;
    // Three native reads (place, rotation, field of view) and a table: cheap, and safe to call every frame.
    let mm = m.clone();
    vm.function("camera", "get", move |lua: &Lua, ()| match crate::world::camera(&mm) {
        Some(c) => to_lua(lua, &camera_json(&c)),
        None => Ok(Value::Nil),
    })?;
    // Seven native reads and a table: the clock this game shows (the server's
    // once combat.rs sets it), not the server's `world.get`.
    let mm = m.clone();
    vm.function("world", "clock", move |lua: &Lua, ()| match crate::world::calendar(&mm) {
        Some(c) => to_lua(lua, &clock_json(&c)),
        None => Ok(Value::Nil),
    })?;
    Ok(())
}

/// What `world.clock()` gives: the game's own numbers, the month from 0.
fn clock_json(c: &crate::world::Calendar) -> Json {
    serde_json::json!({
        "hour": c.hour, "minute": c.minute, "second": c.second,
        "weekday": c.weekday, "day": c.day, "month": c.month, "year": c.year,
    })
}

/// What `camera.get()` gives: the place, then pitch and heading in degrees
/// (heading 0 to 360, as `player(me).heading`) and the field of view.
/// `ped.clean`, `ped.can_ragdoll`, `ped.bike_fall` and `camera.shake` with
/// its kin: our own character's looks and falls and the camera's shake, the
/// same calls as FiveM's names (`ped_care`). On this screen only.
fn care_calls(vm: &Vm, m: &Mod) -> Result<(), String> {
    use crate::ped_care::{self as care, NotNow};
    fn answer(r: Result<(), NotNow>) -> (bool, Option<&'static str>) {
        match r {
            Ok(()) => (true, None),
            Err(e) => (false, Some(e.why())),
        }
    }
    let mm = m.clone();
    vm.function("ped", "clean", move |_, what: Option<String>| {
        let (blood, wet) = match what.as_deref() {
            None => (true, true),
            Some("blood") => (true, false),
            Some("wet") => (false, true),
            Some(_) => return Err(mlua::Error::runtime("ped.clean: \"blood\", \"wet\" or nothing for both")),
        };
        Ok(answer(care::me(&mm).and_then(|me| {
            if blood {
                care::clear_blood(&mm, me)?;
            }
            if wet {
                care::dry(&mm, me)?;
            }
            Ok(())
        })))
    })?;
    let mm = m.clone();
    vm.function("ped", "can_ragdoll", move |_, on: bool| {
        Ok(answer(care::me(&mm).and_then(|me| care::can_ragdoll(&mm, me, on))))
    })?;
    let mm = m.clone();
    vm.function("ped", "bike_fall", move |_, how: String| {
        let state = care::bike_fall_state(&how)
            .ok_or_else(|| mlua::Error::runtime("ped.bike_fall: \"normal\", \"never\", \"easy\" or \"hard\""))?;
        Ok(answer(care::me(&mm).and_then(|me| care::bike_fall(&mm, me, state))))
    })?;
    let mm = m.clone();
    vm.function("ped", "sweat", move |_, level: f64| {
        let level = care::within(level, care::SWEAT_MOST)
            .ok_or_else(|| mlua::Error::runtime("ped.sweat: level is 0 to 100"))?;
        Ok(answer(care::me(&mm).and_then(|me| care::sweat(&mm, me, level))))
    })?;
    let mm = m.clone();
    vm.function("ped", "action_mode", move |_, on: bool| {
        Ok(answer(care::me(&mm).and_then(|me| care::action_mode(&mm, me, on))))
    })?;
    let mm = m.clone();
    vm.function("ped", "in_action_mode", move |_, ()| {
        Ok(care::me(&mm).is_ok_and(|me| care::in_action_mode(&mm, me)))
    })?;
    let mm = m.clone();
    vm.function("ped", "water_time", move |_, t: Table| {
        const USAGE: &str = "ped.water_time: {surface = seconds, under = seconds}, 0 to 3600, at least one";
        let bad = || mlua::Error::runtime(USAGE);
        let (mut surface, mut under) = (None, None);
        for pair in t.pairs::<Value, Value>() {
            let (key, value) = pair?;
            let Value::String(key) = key else { return Err(bad()) };
            let seconds = match value {
                Value::Integer(n) => care::within(n as f64, care::WATER_MOST),
                Value::Number(n) => care::within(n, care::WATER_MOST),
                _ => None,
            }
            .ok_or_else(bad)?;
            match &*key.to_str()? {
                "surface" => surface = Some(seconds),
                "under" => under = Some(seconds),
                _ => return Err(bad()),
            }
        }
        if surface.is_none() && under.is_none() {
            return Err(bad());
        }
        Ok(answer(care::me(&mm).and_then(|me| care::water_time(&mm, me, surface, under))))
    })?;
    let mm = m.clone();
    vm.function("ped", "look_around", move |_, on: bool| {
        Ok(answer(care::me(&mm).and_then(|me| care::look_around(&mm, me, on))))
    })?;
    fn strength(a: Option<f64>, what: &str) -> mlua::Result<f32> {
        match a {
            None => Ok(1.0),
            Some(a) if a.is_finite() && (0.0..=care::SHAKE_MOST as f64).contains(&a) => Ok(a as f32),
            Some(_) => Err(mlua::Error::runtime(format!("{what}: amplitude is 0 to 10"))),
        }
    }
    let mm = m.clone();
    vm.function("camera", "shake", move |_, (name, a): (String, Option<f64>)| {
        let hash = care::shake_hash(&name).ok_or_else(|| {
            mlua::Error::runtime(format!("camera.shake: a shake seen in this game: {}", care::SHAKES.join(", ")))
        })?;
        let a = strength(a, "camera.shake")?;
        Ok(answer(care::shake(&mm, hash, a)))
    })?;
    let mm = m.clone();
    vm.function("camera", "shake_amplitude", move |_, a: f64| {
        let a = strength(Some(a), "camera.shake_amplitude")?;
        Ok(answer(care::shake_amplitude(&mm, a)))
    })?;
    let mm = m.clone();
    vm.function("camera", "stop_shake", move |_, now: Option<bool>| {
        Ok(answer(care::stop_shake(&mm, now.unwrap_or(true))))
    })?;
    let mm = m.clone();
    vm.function("camera", "shaking", move |_, ()| Ok(care::shaking(&mm)))?;
    Ok(())
}

fn camera_json(c: &crate::world::Camera) -> Json {
    serde_json::json!({
        "x": c.at.x, "y": c.at.y, "z": c.at.z,
        "pitch": c.pitch.to_degrees(),
        "heading": c.heading.to_degrees().rem_euclid(360.0),
        "fov": c.fov,
    })
}

/// The speeds noclip flies at now, as a table: `normal`, `fast`, `slow`, and
/// `step` (the longest one frame's step, m).
fn noclip_speeds(lua: &mlua::Lua) -> mlua::Result<Table> {
    let sp = crate::noclip::speeds();
    let t = lua.create_table()?;
    t.set("normal", sp.normal)?;
    t.set("fast", sp.fast)?;
    t.set("slow", sp.slow)?;
    t.set("step", sp.step)?;
    Ok(t)
}

/// A resource's scripts end: `resource_stopping` runs first, then the clip
/// they played on our ped and what they held of our car go, so nothing asked
/// for while stopping is left.
fn end_scripts(vm: &Vm, name: &str) -> Vec<String> {
    let errors = vm.stopping();
    crate::shop_prices::release(name);
    crate::anim::release(name);
    crate::scenario::release(name);
    crate::noclip::release(name);
    crate::attributes::release(name);
    crate::car_lights::release(name);
    crate::car_keys::release(name);
    crate::game_phone::release(name);
    crate::phone_model::release(name);
    crate::atm_screen::release(name);
    crate::game_home::release(name);
    crate::game_text::release(name);
    crate::script_texture::release(name);
    crate::script_cam::release(name);
    crate::perspective::release(name);
    crate::ped_hide::release(name);
    crate::ped_shape::release(name);
    crate::world_systems::release(name);
    crate::interactions::release(name);
    crate::player_attach::release(name);
    crate::down::release(name);
    crate::player_hide::release(name);
    crate::interior_sets::release(name);
    crate::map_objects::release_script(name);
    end_route(name);
    crate::holding::release(name);
    crate::body_hold::release(name);
    crate::prompt_lock::release(name);
    crate::money_hud::release(name);
    errors
}

/// Every action any resource keeps from the game now: one resource giving
/// an action back must not free it while another still blocks it.
fn blocked_actions(shared: &Shared) -> std::collections::BTreeSet<u32> {
    shared.blocked.values().flatten().copied().collect()
}

/// Whether `blocked` keeps the camera's look from the game: one of its
/// actions ([`crate::control_actions::LOOK`]).
fn holds_look(blocked: &std::collections::BTreeSet<u32>) -> bool {
    crate::control_actions::LOOK
        .iter()
        .filter_map(|n| crate::control_actions::action(n))
        .any(|a| blocked.contains(&a))
}

/// Hands the overlay the darkness of the fades still held at `now` (clear when
/// none are). The client's tick and `stop_all` both end here, so a player is
/// not left on a black screen once the fades are gone.
fn show_fades(shared: &RefCell<Shared>, now: f64, set: impl FnOnce(f32)) {
    let dark = shared.borrow_mut().fades.alpha(now).max(crate::world_map::cover());
    set(dark);
}

/// How long the first choice of area resources waits for the resources that may say where the
/// player arrives.
const AREAS_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// A resource that never ran: what its scripts asked for while loading goes.
fn drop_claims(shared: &RefCell<Shared>, name: &str) {
    // input claims and map marks
    shared.borrow_mut().release_failed_start(name);
    crate::tp::drop_asked(name);
    crate::player_attach::release(name);
    crate::anim::release(name);
    crate::scenario::release(name);
    crate::noclip::release(name);
    crate::attributes::release(name);
    crate::car_lights::release(name);
    crate::car_keys::release(name);
    crate::game_phone::release(name);
    crate::phone_model::release(name);
    crate::atm_screen::release(name);
    // Its phone screen page and takeover, and a photo it asked for: as at a stop.
    crate::game_picture::screen_page_off(name);
    crate::game_picture::photo_drop(name);
    crate::game_home::release(name);
    crate::game_text::release(name);
    crate::script_texture::release(name);
    crate::script_cam::release(name);
    crate::perspective::release(name);
    crate::ped_hide::release(name);
    crate::holding::release(name);
    crate::body_hold::release(name);
    crate::prompt_lock::release(name);
    crate::money_hud::release(name);
    crate::ped_shape::release(name);
    crate::world_systems::release(name);
    crate::interactions::release(name);
    crate::down::release(name);
    crate::player_hide::release(name);
    crate::interior_sets::release(name);
    crate::car_tune::release(name);
    crate::map_objects::release(name);
    crate::map_lights::release(name);
    crate::roads::release(name);
    crate::minimap::release(name);
    crate::stream_sounds::release(name);
    crate::shop_prices::release(name);
    crate::discord::forget(name);
    #[cfg(windows)]
    crate::own_models::release(Some(name));
}

/// Whether `players.me()`'s copy of the saved name must be read again: a
/// new id (joined, or left), or a name saved since it was read.
fn me_stale(me: Option<&(u32, String)>, id: Option<u32>, read_at: u32, changes: u32) -> bool {
    me.map(|(id, _)| *id) != id || read_at != changes
}

#[test]
fn the_saved_name_is_read_on_a_new_id_or_a_new_name_only() {
    let me = (7, "Ada".to_string());
    // The same id, no name saved since: every frame after the first.
    assert!(!me_stale(Some(&me), Some(7), 3, 3));
    assert!(me_stale(None, Some(7), 3, 3), "joined");
    assert!(me_stale(Some(&me), Some(8), 3, 3), "another id");
    assert!(me_stale(Some(&me), None, 3, 3), "left");
    assert!(me_stale(Some(&me), Some(7), 3, 4), "a name saved");
    assert!(!me_stale(None, None, 0, 0), "not joined: nothing to read");
}

/// Only the failing handler's new claims are lost. Never undo a release.
fn run_started(shared: &RefCell<Shared>, vm: &Vm) -> Vec<String> {
    let owner = vm.name();
    vm.fire_with_rollback("resource_started", &[Json::from(owner)], || {
        let epoch = {
            let mut s = shared.borrow_mut();
            s.start_epoch = s.start_epoch.wrapping_add(1);
            s.start_epoch
        };
        move || {
            let s = &mut *shared.borrow_mut();
            for claims in [&mut s.capture, &mut s.text] {
                if claims.get(owner).is_some_and(|claim| claim.epoch == epoch) {
                    claims.remove(owner);
                }
            }
            s.route_text(None);
            s.fades.roll_back(owner, epoch);
            s.fx.roll_back(owner, epoch);
        }
    })
}

enum Out {
    Emit(String, Vec<Json>),
    /// A command line no client resource took.
    Command(String),
    /// A command line, to run once the calls are done.
    Execute(String),
    /// A script's event for the other resources: whose, its name, its values.
    Others(String, Option<String>, String, Vec<Json>),
}

struct Running {
    vm: Rc<Vm>,
    hash: String,
}

/// A running part of a big map: an area resource without scripts. No script machine (a city has
/// dozens of parts in reach, several come and go a minute, and each machine takes milliseconds
/// of the game's thread and most of a MiB), so nothing but its maps and models runs of it.
struct Part {
    hash: String,
    /// What its start took of the game's thread.
    start: std::time::Duration,
}

/// What a resource's files say of its map, read on any thread.
struct Content {
    maps: crate::map_objects::MapFiles,
    lights: (Vec<crate::map_lights::MapLight>, Vec<String>),
    minimap: Result<Option<sixm_script::minimap::Checked>, String>,
    models: bool,
    /// Why its maps and models aren't used.
    refused: Option<String>,
}

impl Content {
    /// Only the files the server's content list names.
    fn of(files: &BTreeMap<String, String>) -> Content {
        let (declared, refused) = match sixm_script::content::declared(files) {
            Ok(d) => (d, None),
            Err(e) => (Default::default(), Some(e)),
        };
        let (maps, models) = declared;
        Content {
            lights: crate::map_lights::read_files(maps.iter().copied()),
            minimap: sixm_script::minimap::from_bundle(files),
            maps: crate::map_objects::read_files(maps),
            models: !models.is_empty(),
            refused,
        }
    }
}

/// An area resource's files, checked, and what they say of its map if it is a part.
struct Come {
    bundle: Bundle,
    content: Option<Content>,
}

impl Come {
    fn new(bundle: Bundle) -> Come {
        let content = bundle.scripts.is_empty().then(|| Content::of(&bundle.files));
        Come { bundle, content }
    }
}

/// A player's slot in a group move, and the centre everybody's is around.
type GroupSpot = (u8, [f32; 3]);

/// Reads `5 1.5 -20 3.25` (`group_code` in larp-net).
fn group_spot(code: &str) -> Option<GroupSpot> {
    let mut words = code.split(' ');
    let slot = words.next()?.parse::<u8>().ok().filter(|s| *s < crate::tp::GROUP_SLOTS)?;
    let mut centre = [0f32; 3];
    for n in &mut centre { *n = words.next()?.parse::<f32>().ok().filter(|n| n.is_finite())?; }
    words.next().is_none().then_some((slot, centre))
}

#[derive(Default)]
struct Runtime {
    intent: Option<(u32, String, std::time::Instant, larp_mod_api::Guid)>,
    visit: Option<(u32,u32,[Option<(u32,u32)>;3],Option<GroupSpot>)>,
    running: BTreeMap<String, Running>,
    /// The running parts of a big map ([`Part`]): not in `running`.
    parts: BTreeMap<String, Part>,
    /// Each running resource's script time per second, how long its start
    /// took and when it ended, for `costs` and the low fps report. Beside
    /// `running`, not in it: added and removed with it, at start and stop.
    timing: BTreeMap<String, (sixm_script::Load, std::time::Duration, std::time::Instant)>,
    /// The running resources, for `call` between them.
    calls: sixm_script::Calls,
    /// Resources asked for: name -> the hash expected.
    wanted: BTreeMap<String, String>,
    /// Per-resource fetch start time, to bound deferring server-prop spawns while
    /// newly started resource bundles (carrying `#668` own models) arrive.
    wanted_at: BTreeMap<String, std::time::Instant>,
    /// Resources come and not started yet, in the order they came, with the resources their
    /// FiveM manifest names as `dependency`: each waits for those still coming ([`next_held`]).
    held: Vec<(Bundle, Vec<String>, std::time::Instant)>,
    /// Every area resource the server runs, with where its map is ([`crate::area_reach`]).
    areas: BTreeMap<String, (ResourceRef, sixm_script::content::Area)>,
    /// The area resources this game runs (or is fetching): those near the player.
    area_running: std::collections::BTreeSet<String>,
    /// When which area resources to run was last chosen.
    area_at: Option<std::time::Instant>,
    /// The chosen area resources asked for and not come yet: asked again when an ask looks
    /// lost, a few at a time ([`crate::area_reach::Asks`]).
    area_asks: crate::area_reach::Asks,
    /// The same for those of `wanted` that are not area resources.
    asks: crate::area_reach::OtherAsks,
    /// Bytes of each running area resource's client files: what it holds of memory.
    area_bytes: BTreeMap<String, u64>,
    /// The real limit that last left area resources within reach out, said once each time it
    /// starts to ([`crate::area_reach::Limit`]).
    area_short: Option<crate::area_reach::Limit>,
    /// Area resources' files read, checked and kept off the game's thread ([`Disk`]).
    disk: Option<Disk>,
    /// Area resources whose files the disk thread reads now (from the cache), by name.
    disk_loading: std::collections::BTreeSet<String>,
    /// Area resources' files ready to run, started one a tick.
    disk_ready: std::collections::VecDeque<Come>,
    /// Area resources left behind, stopped two a tick.
    area_leaving: std::collections::VecDeque<String>,
    /// When the reach check last said what it chose (a status line at most every 30 s).
    area_said: Option<std::time::Instant>,
    /// The place the areas were last chosen for, when it is not where the player is
    /// ([`crate::world_map::heading_to`]).
    area_to: Option<[f32; 3]>,
    /// The server's list came then and no area was chosen since.
    areas_new: Option<std::time::Instant>,
    /// The network's events for resources, until the next tick.
    queue: Vec<Event>,
    /// The server the resources came from: its certificate fingerprint,
    /// taken at its welcome (which names them all before any can start).
    server: Option<String>,
    changing_server: bool,
    shared: Rc<RefCell<Shared>>,
    /// Whether sixm holds the keys / wants text (for the console or a resource).
    capturing: bool,
    texting: bool,
    engine_gate: Option<bool>,
    /// Who we were with which weapon out when the input was taken ([`Rt::keep_weapon`]).
    armed: Option<(larp_mod_api::Guid, u64)>,
    weapon_tries: u8,
    weapon_next: Option<std::time::Instant>,
    player_blips: crate::playerblips::PlayerBlips,
    race_marks: crate::race::RaceMarks,
    /// The game's blips and checkpoints for `map.marks`, all resources together.
    map_marks: crate::race::RaceMarks,
    /// The game's blips for `map.numbers`, all resources together.
    map_numbers: crate::map_numbers::Numbers,
    /// The game's ground markers for `marker.set`, all resources together.
    markers: crate::world_markers::Markers,
    /// What the game was told for `car.emergency`, all resources together.
    emergency: crate::car_emergency::Told,
    race_organizers: crate::race_organizers::Organizers,
    /// The people the other resources placed, a set for each.
    placed_peds: crate::race_organizers::Placed,
    /// The server's people near the player, as last stood, and what was
    /// done on each placed person beyond standing.
    server_near: crate::server_npcs::Near,
    placed_done: crate::server_npcs::Applied,
    /// The game's interactions on the server's props.
    prop_prompts: crate::prop_prompts::Prompts,
    /// The target key and its list (`target.add`).
    target_ui: crate::target::Ui,
    /// Whether the looks the FasterMP before this one left were taken over.
    looks_adopted: bool,
    /// The game prompt shown for the race resource (handle, words), and how
    /// the focused organizer was last seen.
    race_prompt: Option<(i32, (String, u32))>,
    race_focus_how: Option<&'static str>,
    race_car: crate::race::RaceCar,
    god: crate::god::God,
    /// The character held still or at another pace for `ped.set`.
    ped_flags: crate::ped_flags::Flags,
    /// The last game notice each resource posted of each kind: a new one
    /// takes its place.
    notice_ids: BTreeMap<(String, &'static str), u32>,
    /// Frames the keys have waited to go back to the game for a key to be up.
    releasing: crate::focus_release::Release,
    /// A page holding the input while it shows nothing (`stuck_input`).
    stale_focus: crate::stuck_input::StaleFocus,
    /// Esc held to take the input back from a server screen (`stuck_input`).
    esc_hold: crate::stuck_input::EscHold,
    /// The gamepad buttons kept from the game now (`input.hide_pad`).
    pad_hidden: u32,
    /// The menu button is shown to the game as pressed (`input.open_pause_menu`).
    pause_pressed: u32,
    /// The Windows title hook could not take the hidden buttons: they are
    /// kept by the game's control actions instead ([`pad_buttons_by_actions`]).
    pad_hook_missing: bool,
    /// Whether the last D-pad action block was taken (logged once per change).
    pad_actions_taken: Option<bool>,
    /// Whether the last `input.block` call to the game was taken (logged once
    /// per change, not each frame).
    block_taken: Option<bool>,
    /// Whether the last `controls_only` gate was taken (logged once per change).
    controls_only_taken: Option<bool>,
    /// The game's own HUD as the scripts last heard of it (`hud_changed`).
    hud_visible: Option<bool>,
    /// Shared deadline across `other_resource_started` notifications in a start batch.
    start_budget: Option<std::time::Instant>,
}

/// The runtime, behind a lock: larp calls a mod's ticks from whichever
/// thread runs the title's script update, and its commands from another, so
/// a thread's own copy would be a different, empty runtime each time.
static RT: std::sync::LazyLock<std::sync::Mutex<Held>> = std::sync::LazyLock::new(|| std::sync::Mutex::new(Held(Runtime::default())));

/// The runtime as kept in [`RT`].
struct Held(Runtime);

// SAFETY: the Lua states and the `Rc`s shared with their functions are only
// ever touched with RT's lock held (every way in is `with_rt`, or a
// `try_lock` that reads plain fields: `race_grid_busy`, `timing`), so no two
// threads touch them at once; Luau has no tie to the thread that made it.
unsafe impl Send for Held {}

pub(crate) fn race_grid_busy() -> bool {
    RT.try_lock().map_or(true, |rt| rt.0.race_car.grid_held())
}

fn with_rt<R>(f: impl FnOnce(&mut Runtime) -> R) -> R {
    f(&mut RT.lock().unwrap_or_else(|e| e.into_inner()).0)
}

/// A network event for the resources (from `net`'s tick, which holds the
/// connection's lock: they run at [`tick`]).
static VOICE_WIDEBAND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn wideband_voice() -> bool { VOICE_WIDEBAND.load(std::sync::atomic::Ordering::Acquire) }

/// The resource with the player list.
const ROSTER_RESOURCE: &str = "roster";

static VOICE_RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn voice_running() -> bool {
    VOICE_RUNNING.load(std::sync::atomic::Ordering::Acquire)
}

// Called while publishing a receiver, before it can queue any events.
// The menu may switch servers between the network and resource ticks.
pub fn new_connection() {
    with_rt(Runtime::change_server);
}

/// As [`queue`], for a resource's files ([`Event::Bundle`]).
pub fn queue_files(e: Event) {
    with_rt(|rt| rt.queue.push(e));
}

pub fn queue(e: &Event) {
    if matches!(
        e,
        Event::Connected { .. }
            | Event::Disconnected(_)
            | Event::Refused(_)
            | Event::Resources(_)
            | Event::Started(_)
            | Event::Stopped(_)
            | Event::Script { .. }
            | Event::Notice(_)
            | Event::Joined(_)
            | Event::Left(_)
            | Event::Died { .. }
            | Event::Respawned(_)
    ) {
        with_rt(|rt| rt.queue.push(e.clone()));
    }
}

/// Local wanted/busted transitions queued from `combat::tick` and delivered
/// to running client resource VMs on `resources::tick` (never while holding
/// `COMBAT`).
enum LocalWantedEvent {
    Changed { level: u8, previous: u8 },
    Busted { pos: [f32; 3], wanted: u8 },
    /// Our own player died: killed by player `killer`, if one, where they lie.
    Died { killer: Option<u32>, weapon: u64, pos: Option<[f32; 3]> },
    /// Our own player is back on their feet.
    Respawned,
    /// A script keeps our own player down, or let them up.
    Down(bool),
}

const MAX_LOCAL_WANTED_EVENTS: usize = 64;
static LOCAL_WANTED: std::sync::Mutex<Vec<LocalWantedEvent>> = std::sync::Mutex::new(Vec::new());

fn push_local_wanted(ev: LocalWantedEvent) {
    let mut q = LOCAL_WANTED.lock().unwrap_or_else(|e| e.into_inner());
    if q.len() >= MAX_LOCAL_WANTED_EVENTS {
        q.remove(0);
    }
    q.push(ev);
}

fn drain_local_wanted() -> Vec<LocalWantedEvent> {
    std::mem::take(&mut *LOCAL_WANTED.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Queues a local `"wanted_changed"` event (`{ level, previous }`) for
/// running client resource scripts.
pub fn wanted_changed(level: u8, previous: u8) {
    push_local_wanted(LocalWantedEvent::Changed { level, previous });
}

/// Queues a local `"player_busted"` event (`{ x, y, z, wanted }`) for
/// running client resource scripts.
pub fn player_busted(pos: [f32; 3], wanted: u8) {
    push_local_wanted(LocalWantedEvent::Busted { pos, wanted });
}

/// Queues a local `"own_died"` event for running client resource scripts:
/// this player's own death, as their game tells the server.
pub fn own_died(killer: Option<u32>, weapon: u64, pos: Option<[f32; 3]>) {
    push_local_wanted(LocalWantedEvent::Died { killer, weapon, pos });
}

/// Queues a local `"own_respawned"` event: this player is back on their feet.
pub fn own_respawned() {
    push_local_wanted(LocalWantedEvent::Respawned);
}

/// Queues a local `"own_down"` event: a script (any resource here, or the
/// server's `down`) keeps this player down (`true`), or let them up.
pub fn own_down(on: bool) {
    push_local_wanted(LocalWantedEvent::Down(on));
}

fn cache_path_in(data: &std::path::Path, hash: &str) -> std::path::PathBuf {
    data.join("resources").join(format!("{hash}.json"))
}

/// Whether a big map's parts run without a script machine, their files read off the game's thread:
/// on unless `SIXM_MAP_PARTS=0` (to compare with before).
static PARTS_ON: std::sync::LazyLock<std::sync::atomic::AtomicBool> = std::sync::LazyLock::new(||
    std::sync::atomic::AtomicBool::new(std::env::var_os("SIXM_MAP_PARTS").is_none_or(|v| v != "0")));

/// What the disk thread is asked ([`Disk`]).
enum DiskJob {
    /// Read area resource `r`'s files from the cache.
    Load(ResourceRef),
    /// Check that arrived files match their hash, then keep them (`chosen`: never let go of).
    Arrived(Bundle, std::collections::HashSet<String>),
    /// Read the picture of this SHA-256 from the cache ([`crate::part_pictures`]).
    Picture(String),
    /// Check a picture that came, keep it and give it to the models that wear it.
    PictureArrived(String, Bundle, std::collections::HashSet<String>),
}

/// What the disk thread answers.
enum DiskDone {
    /// Read from the cache, or not there (`None`: ask the server).
    Loaded(ResourceRef, Option<Box<Come>>),
    /// Checked and kept; `Err(name)` when they don't match their hash.
    Arrived(Result<Box<Come>, String>),
    /// Not in the cache: ask the server.
    PictureMissing(String),
    /// Not a picture that can be worn, and why.
    PictureBad(String, String),
}

/// A thread for area resources' files: a city part's are megabytes, and reading, hashing and
/// writing them on the game's thread held frames up for half a second each.
struct Disk {
    tx: std::sync::mpsc::Sender<DiskJob>,
    rx: std::sync::mpsc::Receiver<DiskDone>,
}

impl Disk {
    fn new(data: std::path::PathBuf) -> Option<Disk> {
        let (tx, jobs) = std::sync::mpsc::channel::<DiskJob>();
        let (done, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new().name("sixm-resource-files".into()).spawn(move || {
            for job in jobs {
                let answer = match job {
                    DiskJob::Picture(d) => match std::fs::read_to_string(cache_path_in(&data, &d)).ok()
                        .and_then(|t| crate::part_pictures::checked(&d, &t)) {
                        Some(png) => match wear(&d, png) { Some(bad) => bad, None => continue },
                        None => DiskDone::PictureMissing(d),
                    },
                    DiskJob::PictureArrived(d, b, chosen) => {
                        let text = b.files.get(&sixm_script::model_picture::shared_for(&d));
                        match text.and_then(|t| Some((t, crate::part_pictures::checked(&d, t)?))) {
                            Some((text, png)) => {
                                keep_text(&data, &d, text, &chosen);
                                match wear(&d, png) { Some(bad) => bad, None => continue }
                            }
                            None => DiskDone::PictureBad(d, "it isn't the picture asked for".into()),
                        }
                    }
                    DiskJob::Load(r) => {
                        let b = cached_in(&data, &r);
                        DiskDone::Loaded(r, b.map(|b| Box::new(Come::new(b))))
                    }
                    DiskJob::Arrived(b, chosen) => {
                        if b.is_whole() {
                            keep_in(&data, &b, &chosen);
                            DiskDone::Arrived(Ok(Box::new(Come::new(b))))
                        } else {
                            DiskDone::Arrived(Err(b.name))
                        }
                    }
                };
                if done.send(answer).is_err() {
                    return;
                }
            }
        }).ok()?;
        Some(Disk { tx, rx })
    }
}

/// Gives a picture's PNG to the models that wear it: what is wrong with it, if they can't.
fn wear(digest: &str, png: Vec<u8>) -> Option<DiskDone> {
    match crate::own_models::supply_picture(digest, png) {
        Ok(()) => { crate::part_pictures::came(digest); None }
        Err(e) => Some(DiskDone::PictureBad(digest.to_owned(), e)),
    }
}

/// The longest a resource waits for its dependencies: one whose files never come (a lost
/// ask) holds it no longer.
const HOLD_MOST: std::time::Duration = std::time::Duration::from_secs(60);

/// The resources `b`'s FiveM manifest names as `dependency` (or `dependencies`), as the
/// server reads them for its own start order: not `/server:` and the like.
fn dependencies(b: &Bundle) -> Vec<String> {
    b.files
        .get(sixm_script::fivem::INDEX)
        .and_then(|t| serde_json::from_str::<sixm_script::fivem::Info>(t).ok())
        .and_then(|mut i| i.meta.remove("dependency"))
        .unwrap_or_default()
        .into_iter()
        .filter(|d| !d.starts_with('/'))
        .collect()
}

/// Which of the held resources (name, dependencies, held too long), in the order they came,
/// starts next: the first with no dependency still coming (asked for, or held itself), or
/// held too long. When those left wait only on each other (a cycle, and those behind it),
/// the first come, as the server starts a cycle in name order. None while every one waits
/// on a resource still coming.
fn next_held(held: &[(&str, &[String], bool)], coming: impl Fn(&str) -> bool) -> Option<usize> {
    let waits_on =
        |name: &str, d: &str| d != name && (coming(d) || held.iter().any(|(h, ..)| *h == d));
    if let Some(i) = held
        .iter()
        .position(|(name, deps, late)| *late || !deps.iter().any(|d| waits_on(name, d)))
    {
        return Some(i);
    }
    // Those that wait, through others held, on one still coming.
    let mut waiting: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    loop {
        let before = waiting.len();
        for (name, deps, _) in held {
            if deps
                .iter()
                .any(|d| d != name && (coming(d) || waiting.contains(d.as_str())))
            {
                waiting.insert(name);
            }
        }
        if waiting.len() == before {
            break;
        }
    }
    held.iter().position(|(name, ..)| !waiting.contains(name))
}

fn cached(m: &Mod, r: &ResourceRef) -> Option<Bundle> {
    cached_in(&m.data_dir(), r)
}

fn cached_in(data: &std::path::Path, r: &ResourceRef) -> Option<Bundle> {
    if r.hash.len() != 64 || !r.hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let text = std::fs::read_to_string(cache_path_in(data, &r.hash)).ok()?;
    let b: Bundle = serde_json::from_str(&text).ok()?;
    (b.name == r.name && b.hash == r.hash && b.is_whole()).then_some(b)
}

#[test]
fn area_files_are_checked_kept_and_read_back_off_the_game_thread() {
    let data = std::env::temp_dir().join(format!("sixm-disk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    let disk = Disk::new(data.clone()).unwrap();
    let b = Bundle::new("city_1", vec![], [("maps/m.map.json".into(), "x".repeat(1 << 20))].into());
    let wait = |d: &Disk| d.rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
    disk.tx.send(DiskJob::Arrived(b.clone(), Default::default())).unwrap();
    assert!(matches!(wait(&disk), DiskDone::Arrived(Ok(x)) if x.bundle == b));
    let r = ResourceRef { name: "city_1".into(), hash: b.hash.clone(), area: None, reach: None, cost: None };
    disk.tx.send(DiskJob::Load(r.clone())).unwrap();
    assert!(matches!(wait(&disk), DiskDone::Loaded(_, Some(x)) if x.bundle == b && x.content.is_some()), "read back from the cache");
    // Files that don't match their hash are neither kept nor run.
    let mut bad = b.clone();
    bad.files.insert("maps/m.map.json".into(), "y".into());
    disk.tx.send(DiskJob::Arrived(bad, Default::default())).unwrap();
    assert!(matches!(wait(&disk), DiskDone::Arrived(Err(n)) if n == "city_1"));
    disk.tx.send(DiskJob::Load(ResourceRef { hash: "ab".repeat(32), ..r })).unwrap();
    assert!(matches!(wait(&disk), DiskDone::Loaded(_, None)), "not in the cache: asked of the server");
    // A picture is kept by its own SHA-256, whatever bundle it came in; another is not taken.
    use base64::Engine as _;
    let mut png = Vec::new();
    png::Encoder::new(&mut png, 1, 1).write_header().unwrap().write_image_data(&[7]).unwrap();
    let (digest, text) = (larp_net::update::sha256_hex(&png), base64::engine::general_purpose::STANDARD.encode(&png));
    let came = |digest: &str| Bundle::new("picture:x", vec![], [(sixm_script::model_picture::shared_for(digest), text.clone())].into());
    disk.tx.send(DiskJob::Picture(digest.clone())).unwrap();
    assert!(matches!(wait(&disk), DiskDone::PictureMissing(d) if d == digest));
    let other = "cd".repeat(32);
    disk.tx.send(DiskJob::PictureArrived(other.clone(), came(&other), Default::default())).unwrap();
    assert!(matches!(wait(&disk), DiskDone::PictureBad(d, _) if d == other));
    crate::part_pictures::need(&digest);
    disk.tx.send(DiskJob::PictureArrived(digest.clone(), came(&digest), Default::default())).unwrap();
    disk.tx.send(DiskJob::Picture(other.clone())).unwrap();
    assert!(matches!(wait(&disk), DiskDone::PictureMissing(d) if d == other));
    assert!(!crate::part_pictures::asked(&digest), "here now");
    assert_eq!(std::fs::read_to_string(cache_path_in(&data, &digest)).unwrap(), text);
    let _ = std::fs::remove_dir_all(&data);
}

fn keep(m: &Mod, b: &Bundle, chosen: &std::collections::HashSet<String>) {
    keep_in(&m.data_dir(), b, chosen);
}

fn keep_in(data: &std::path::Path, b: &Bundle, chosen: &std::collections::HashSet<String>) {
    if let Ok(text) = serde_json::to_string(b) { keep_text(data, &b.hash, &text, chosen); }
}

/// Keeps `text` in the cache by its hash, as [`cache_path_in`] names it.
fn keep_text(data: &std::path::Path, hash: &str, text: &str, chosen: &std::collections::HashSet<String>) {
    let path = cache_path_in(data, hash);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // Whole or not at all, also with a second game open.
    let new = path.with_extension(format!("{}.new", std::process::id()));
    if std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, &path)).is_err() {
        let _ = std::fs::remove_file(&new);
    } else if let Some(dir) = path.parent() {
        prune(dir, &path, *CACHE_MOST, chosen);
    }
}

/// Where a FiveM resource keeps its values (`SetResourceKvp`): a folder for
/// each server, named by its certificate, so another server with a resource
/// of the same name can't read or change them (as in FiveM). Both names are
/// the server's, so only plain ones name a file.
fn kept_file(data: &std::path::Path, server: Option<&str>, name: &str) -> Result<std::path::PathBuf, String> {
    let server = server.filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())).ok_or(
        // Not the server's doing: sixm missed its certificate. Better no
        // start than values another server could read.
        "sixm didn't learn which server this is, so it can't keep the resource's saved values apart from other servers'. This is a fault in sixm: please report it",
    )?;
    if name.is_empty() || name.len() > 64 || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_') {
        return Err("its name is no plain word".into());
    }
    Ok(data.join("resources").join("kept").join(server.to_ascii_lowercase()).join(format!("{}.json", name.to_ascii_lowercase())))
}

/// What a resource may keep with `store` in the game: as its FiveM KVP.
const STORE_MOST: usize = 1024 * 1024;

/// Where a resource keeps its `store` in the game: beside its FiveM KVP's
/// file, so also apart for each server. Its folder is made here: the writing
/// thread makes none (a server resource's folder is always there).
fn store_file(
    data: &std::path::Path,
    server: Option<&str>,
    name: &str,
) -> Result<std::path::PathBuf, String> {
    let file = kept_file(data, server, name)?.with_extension("store.json");
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("its folder can't be made: {e}"))?;
    }
    Ok(file)
}

/// About how much of a player's disk the servers' files are kept on.
static CACHE_MOST: std::sync::LazyLock<u64> = std::sync::LazyLock::new(|| {
    cache_bytes(std::env::var("SIXM_RESOURCE_CACHE_MIB").ok().as_deref())
});

fn cache_bytes(setting: Option<&str>) -> u64 {
    setting.and_then(|s| s.parse::<u64>().ok()).unwrap_or(512).clamp(512, 4096) << 20
}

#[test]
fn resource_cache_size_is_local_and_bounded() {
    assert_eq!(cache_bytes(None), 512 << 20);
    assert_eq!(cache_bytes(Some("invalid")), 512 << 20);
    assert_eq!(cache_bytes(Some("0")), 512 << 20);
    assert_eq!(cache_bytes(Some("3072")), 3 << 30);
    assert_eq!(cache_bytes(Some("65536")), 4 << 30);
}

/// Removes the oldest bundles in `dir` beyond `most` bytes, never `newest` nor one whose hash is
/// in `chosen` (the area resources chosen now: one let go while chosen would be fetched again
/// at once). One that is needed again later is fetched again.
fn prune(dir: &std::path::Path, newest: &std::path::Path, most: u64, chosen: &std::collections::HashSet<String>) {
    let Ok(all) = std::fs::read_dir(dir) else { return };
    let mut kept: Vec<_> = all
        .flatten()
        .filter_map(|f| {
            let (path, about) = (f.path(), f.metadata().ok()?);
            // Only what `keep` names: 64 hex digits. Nothing else is ours.
            let ours = path.extension().is_some_and(|e| e == "json")
                && path.file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()));
            let older = path != newest
                && !path.file_stem().and_then(|s| s.to_str()).is_some_and(|s| chosen.contains(&s.to_ascii_lowercase()));
            (ours && about.is_file()).then(|| (older, about.modified().ok(), about.len(), path))
        })
        .collect();
    // The newest first, then by age.
    kept.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    let mut sum = 0u64;
    for (older, _, len, path) in kept {
        sum = sum.saturating_add(len);
        if older && sum > most {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn say(m: &Mod, text: &str, tone: Tone) {
    m.log(&format!("resources: {text}"));
    console::line_from(m, "resources", text, tone);
}

struct StaminaDrain(f32);

#[test]
fn stamina_override_is_local_to_the_vm_and_releasable() {
    let vm = Vm::new("stamina", sixm_script::Limits::CLIENT, |_| {}).unwrap();
    register_stamina(&vm).unwrap();
    let lua = vm.lua();
    vm.load("set", "SetStaminaDrainMultiplier(0.5)").unwrap();
    assert!(vm.load("invalid", "SetStaminaDrainMultiplier(-1)").is_err());
    assert_eq!(lua.app_data_ref::<StaminaDrain>().unwrap().0, 0.5);
    vm.load("clear", "SetStaminaDrainMultiplier(nil)").unwrap();
    assert!(lua.app_data_ref::<StaminaDrain>().is_none());
}

pub(crate) fn focus_disabled() -> bool {
    with_rt(|rt| !rt.shared.borrow().focus_disabled.is_empty())
}

struct StaminaBarHidden;

#[test]
fn stamina_bar_hide_is_local_to_the_vm_and_releasable() {
    let vm = Vm::new("stamina", sixm_script::Limits::CLIENT, |_| {}).unwrap();
    register_stamina(&vm).unwrap();
    let lua = vm.lua();
    vm.load("hide", "SetStaminaBarHidden(true)").unwrap();
    assert!(lua.app_data_ref::<StaminaBarHidden>().is_some());
    vm.load("show", "SetStaminaBarHidden(false)").unwrap();
    assert!(lua.app_data_ref::<StaminaBarHidden>().is_none());
    vm.load("hide", "SetStaminaBarHidden(true)").unwrap();
    vm.load("release", "SetStaminaBarHidden(nil)").unwrap();
    assert!(lua.app_data_ref::<StaminaBarHidden>().is_none());
}

#[test]
fn a_stamina_read_is_given_only_when_it_makes_sense() {
    assert_eq!(
        stamina_read(Some(40.0), Some(100.0)),
        (Some(40.0), Some(100.0))
    );
    assert_eq!(
        stamina_read(Some(0.0), Some(100.0)),
        (Some(0.0), Some(100.0)),
        "spent"
    );
    assert_eq!(stamina_read(None, Some(100.0)), (None, None), "no answer");
    assert_eq!(stamina_read(Some(40.0), None), (None, None));
    assert_eq!(
        stamina_read(Some(40.0), Some(0.0)),
        (None, None),
        "no maximum"
    );
    assert_eq!(stamina_read(Some(-1.0), Some(100.0)), (None, None));
    assert_eq!(stamina_read(Some(f32::NAN), Some(100.0)), (None, None));
    assert_eq!(stamina_read(Some(40.0), Some(f32::INFINITY)), (None, None));
}

// Only live VMs participate. Stopping a script releases its override.
pub(crate) fn stamina_drain() -> Option<f32> {
    with_rt(|rt| {
        rt.running
            .values()
            .find_map(|running| {
                running
                    .vm
                    .lua()
                    .app_data_ref::<StaminaDrain>()
                    .map(|rate| rate.0)
            })
    })
}

/// Whether a live resource hides the game's stamina bar.
pub(crate) fn stamina_bar_hidden() -> bool {
    with_rt(|rt| {
        rt.running.values().any(|running| {
            running
                .vm
                .lua()
                .app_data_ref::<StaminaBarHidden>()
                .is_some()
        })
    })
}

/// The game's stamina and its maximum, or neither when a read failed or
/// makes no sense.
fn stamina_read(value: Option<f32>, max: Option<f32>) -> (Option<f32>, Option<f32>) {
    value
        .zip(max)
        .filter(|(value, max)| value.is_finite() && *value >= 0.0 && max.is_finite() && *max > 0.0)
        .unzip()
}

fn register_stamina(vm: &Vm) -> Result<(), String> {
    vm.function("", "SetStaminaDrainMultiplier", |lua, rate: Option<f32>| {
        match rate {
            Some(value) if value.is_finite() && value >= 0.0 => {
                lua.set_app_data(StaminaDrain(value));
            }
            None => {
                lua.remove_app_data::<StaminaDrain>();
            }
            _ => {
                return Err(mlua::Error::runtime(
                    "expected a finite non-negative stamina multiplier or nil",
                ));
            }
        }
        Ok(())
    })?;
    vm.function("", "SetStaminaBarHidden", |lua, on: bool| {
        if on {
            lua.set_app_data(StaminaBarHidden);
        } else {
            lua.remove_app_data::<StaminaBarHidden>();
        }
        Ok(())
    })
}

/// `stamina.reset`, `stamina.restore`, `ped.drunk` and `ped.health_recharge`:
/// our own character's condition, the same calls as FiveM's names
/// (`ped_condition`). On this screen only.
fn condition_calls(vm: &Vm, m: &Mod) -> Result<(), String> {
    use crate::ped_condition::{self as cond, NotNow};
    fn answer(r: Result<(), NotNow>) -> (bool, Option<&'static str>) {
        match r {
            Ok(()) => (true, None),
            Err(e) => (false, Some(e.why())),
        }
    }
    fn checked(v: f64, f: fn(f64) -> Option<f32>, what: &str) -> mlua::Result<f32> {
        f(v).ok_or_else(|| mlua::Error::runtime(format!("{what}: a finite number")))
    }
    let mm = m.clone();
    vm.function("stamina", "reset", move |_, ()| {
        Ok(answer(
            cond::me(&mm).and_then(|me| cond::reset_stamina(&mm, me)),
        ))
    })?;
    let mm = m.clone();
    vm.function("stamina", "restore", move |_, share: f64| {
        let share = checked(share, cond::share, "stamina.restore")?;
        Ok(answer(
            cond::me(&mm).and_then(|me| cond::restore_stamina(&mm, me, share)),
        ))
    })?;
    let mm = m.clone();
    vm.function("ped", "drunk", move |_, level: Option<f64>| {
        let level = checked(level.unwrap_or(1.0), cond::drunk_level, "ped.drunk")?;
        Ok(answer(
            cond::me(&mm).and_then(|me| cond::drunk(&mm, me, level)),
        ))
    })?;
    let mm = m.clone();
    vm.function("ped", "health_recharge", move |_, rate: f64| {
        let rate = checked(rate, cond::recharge, "ped.health_recharge")?;
        Ok(answer(
            cond::me(&mm).and_then(|me| cond::health_recharge(&mm, me, rate)),
        ))
    })?;
    Ok(())
}

/// `stamina.reset`, `stamina.restore`, `ped.drunk` and `ped.health_recharge` make the calls
/// seen in the game, cut their numbers, and say why they did nothing.
#[test]
fn own_drunkenness_stamina_and_healing() {
    use crate::vehicle_lights::tests::fake_host;
    use larp_mod_api::natives as n;
    let m = fake_host::test_mod();
    let vm = Vm::new("condition", sixm_script::Limits::CLIENT, |_| {}).unwrap();
    condition_calls(&vm, &m).unwrap();
    vm.load(
        "none",
        r#"
        local ok, why = stamina.reset()
        assert(ok == false and why == "no character", tostring(why))
        "#,
    )
    .unwrap();
    fake_host::answer(n::PLAYER_PED_ID, 41);
    fake_host::take_calls();
    vm.load(
        "calls",
        r#"
        assert(stamina.reset() == true)
        assert(stamina.restore(0.1) == true)
        assert(stamina.restore(5) == true)
        assert(ped.drunk() == true)
        assert(ped.drunk(0.3) == true)
        assert(ped.drunk(0) == true)
        assert(ped.health_recharge(0) == true)
        assert(ped.health_recharge(50) == true)
        assert(not pcall(stamina.restore, 0/0))
        assert(not pcall(ped.drunk, math.huge))
        assert(not pcall(ped.health_recharge, "fast"))
        "#,
    )
    .unwrap();
    let f = |x: f32| u64::from(x.to_bits());
    let calls: Vec<_> = fake_host::take_calls()
        .into_iter()
        .filter(|(h, _)| *h != n::PLAYER_PED_ID)
        .collect();
    assert_eq!(
        calls,
        [
            (n::_RESET_PED_STAMINA, vec![41, 0]),
            (n::_RESTORE_PED_STAMINA, vec![41, 0, f(0.1)]),
            (n::_RESTORE_PED_STAMINA, vec![41, 0, f(1.0)]),
            (n::_SET_PED_DRUNKNESS, vec![41, 0, 1, f(1.0)]),
            (n::_SET_PED_DRUNKNESS, vec![41, 0, 1, f(0.3)]),
            (n::_SET_PED_DRUNKNESS, vec![41, 0, 0, f(0.0)]),
            (n::_SET_HEALTH_RECHARGE_MULTIPLIER, vec![41, 0, f(0.0)]),
            (n::_SET_HEALTH_RECHARGE_MULTIPLIER, vec![41, 0, f(10.0)]),
        ]
    );
}

/// The parts of the game's own HUD a resource may hide (`hud.hide`): the ones
/// FasterMP already hides in empty worlds, and the health bar, through the same hook.
pub(crate) mod hud_part {
    /// The cash and bank figures, on the HUD and the map.
    pub(crate) const CASH: u16 = 1;
    /// The stamina bar.
    pub(crate) const STAMINA: u16 = 2;
    /// The focus bar.
    pub(crate) const FOCUS: u16 = 4;
    /// The Wasted text and the red screen, while the player is dead.
    pub(crate) const WASTED: u16 = 8;
    /// The health bar.
    pub(crate) const HEALTH: u16 = 16;
    // 32 is taken by a part in another open change (`hot_mic`).
    /// The wanted stars.
    pub(crate) const WANTED: u16 = 64;
    /// What the police know of the player, beside the stars: outfit, face, weapon.
    pub(crate) const BADGES: u16 = 128;
    /// The weapon in the hand and its rounds.
    pub(crate) const WEAPON: u16 = 256;
}

/// A `hud.hide` part by its name.
fn hud_part_named(name: &str) -> Option<u16> {
    match name {
        "cash" => Some(hud_part::CASH),
        "stamina" => Some(hud_part::STAMINA),
        "focus" => Some(hud_part::FOCUS),
        "wasted" => Some(hud_part::WASTED),
        "health" => Some(hud_part::HEALTH),
        "wanted" => Some(hud_part::WANTED),
        "badges" => Some(hud_part::BADGES),
        "weapon" => Some(hud_part::WEAPON),
        _ => None,
    }
}

/// How long a FiveM script's `HideHudComponentThisFrame` holds: a few of the
/// game's frames, so a script that calls it every frame keeps it hidden and
/// one that stops gets it back at once.
const HUD_FRAME_HIDE: std::time::Duration = std::time::Duration::from_millis(150);

/// What one resource hides of the game's HUD: for good (`hud.hide`), and
/// for the frame (FiveM's `HideHudComponentThisFrame`). Kept in its VM, so
/// it goes when the resource stops.
#[derive(Default)]
struct HudHidden {
    kept: u16,
    frame: u16,
    until: Option<std::time::Instant>,
}

impl HudHidden {
    fn keep(&mut self, part: u16, on: bool) {
        if on { self.kept |= part } else { self.kept &= !part }
    }
    fn this_frame(&mut self, part: u16, now: std::time::Instant) {
        if self.until.is_none_or(|u| now >= u) {
            self.frame = 0;
        }
        self.frame |= part;
        self.until = Some(now + HUD_FRAME_HIDE);
    }
    fn hides(&self, part: u16, now: std::time::Instant) -> bool {
        self.kept & part != 0 || (self.frame & part != 0 && self.until.is_some_and(|u| now < u))
    }
}

fn with_hud_hidden<R>(lua: &mlua::Lua, f: impl FnOnce(&mut HudHidden) -> R) -> R {
    if lua.app_data_ref::<HudHidden>().is_none() {
        lua.set_app_data(HudHidden::default());
    }
    let mut hidden = lua.app_data_mut::<HudHidden>().expect("set just above");
    f(&mut hidden)
}

/// FiveM's `HideHudComponentThisFrame` for this VM: `part` hidden for the frame.
pub(crate) fn hide_hud_this_frame(lua: &mlua::Lua, part: u16) {
    with_hud_hidden(lua, |h| h.this_frame(part, std::time::Instant::now()));
}

/// Whether a live resource hides a part of the game's HUD ([`hud_part`]).
pub(crate) fn hud_hidden(part: u16) -> bool {
    let now = std::time::Instant::now();
    with_rt(|rt| {
        rt.running.values().any(|running| {
            running.vm.lua().app_data_ref::<HudHidden>().is_some_and(|h| h.hides(part, now))
        })
    })
}

fn register_hud(vm: &Vm) -> Result<(), String> {
    vm.function("hud", "hide", |lua, (part, on): (Value, Value)| {
        let part = match &part {
            Value::String(s) => s.to_str().ok().and_then(|s| hud_part_named(&s)),
            _ => None,
        }
        .ok_or_else(|| mlua::Error::runtime("hud.hide: the part is \"cash\", \"stamina\", \"focus\", \"health\", \"wanted\", \"badges\", \"weapon\" or \"wasted\""))?;
        let on = match on {
            Value::Nil => true,
            Value::Boolean(b) => b,
            _ => return Err(mlua::Error::runtime("hud.hide: on is true, false or nothing")),
        };
        if part == hud_part::WASTED && on && !crate::wasted_screen::supported() {
            return Err(mlua::Error::runtime("hud.hide: \"wasted\" is not on this build of the game"));
        }
        with_hud_hidden(lua, |h| h.keep(part, on));
        Ok(())
    })
}

#[test]
fn hud_hides_are_by_name_kept_or_for_the_frame_and_end_with_the_vm() {
    use std::time::{Duration, Instant};
    assert_eq!(hud_part_named("cash"), Some(hud_part::CASH));
    assert_eq!(hud_part_named("Cash"), None);
    assert_eq!(hud_part_named("radar"), None);
    let t = Instant::now();
    let mut h = HudHidden::default();
    h.keep(hud_part::CASH, true);
    assert!(h.hides(hud_part::CASH, t) && !h.hides(hud_part::STAMINA, t));
    h.this_frame(hud_part::FOCUS, t);
    assert!(h.hides(hud_part::FOCUS, t + Duration::from_millis(100)));
    assert!(!h.hides(hud_part::FOCUS, t + HUD_FRAME_HIDE), "called no more: back");
    h.this_frame(hud_part::STAMINA, t + HUD_FRAME_HIDE);
    assert!(!h.hides(hud_part::FOCUS, t + HUD_FRAME_HIDE), "an old frame's part stays back");
    h.keep(hud_part::CASH, false);
    assert!(!h.hides(hud_part::CASH, t));

    let vm = Vm::new("hud", sixm_script::Limits::CLIENT, |_| {}).unwrap();
    register_hud(&vm).unwrap();
    vm.load("hide", "hud.hide('stamina', true); hud.hide('cash')").unwrap();
    let now = Instant::now();
    let kept = |part| vm.lua().app_data_ref::<HudHidden>().is_some_and(|h| h.hides(part, now));
    assert!(kept(hud_part::STAMINA) && kept(hud_part::CASH) && !kept(hud_part::FOCUS));
    vm.load("show", "hud.hide('cash', false)").unwrap();
    assert!(!kept(hud_part::CASH));
    for bad in ["hud.hide('radar', true)", "hud.hide(1, true)", "hud.hide()", "hud.hide('cash', 1)", "hud.hide('cash', 'yes')"] {
        assert!(vm.load("bad", bad).is_err(), "{bad}");
    }
    assert!(kept(hud_part::STAMINA), "a refused call changes nothing");
    assert!(!kept(hud_part::HEALTH));
    vm.load("health", "hud.hide('health')").unwrap();
    assert!(kept(hud_part::HEALTH) && kept(hud_part::STAMINA), "beside the others");
    vm.load("health back", "hud.hide('health', false)").unwrap();
    assert!(!kept(hud_part::HEALTH) && kept(hud_part::STAMINA));
    vm.load("wanted", "hud.hide('wanted'); hud.hide('badges')").unwrap();
    assert!(kept(hud_part::WANTED) && kept(hud_part::BADGES) && kept(hud_part::STAMINA), "beside the others");
    vm.load("wanted back", "hud.hide('wanted', false)").unwrap();
    assert!(!kept(hud_part::WANTED) && kept(hud_part::BADGES), "each on its own");
    vm.load("weapon", "hud.hide('weapon')").unwrap();
    assert!(kept(hud_part::WEAPON) && kept(hud_part::BADGES), "past the first eight parts");
}

/// Whether `resource` gets `dev.console`: the player named it, exactly, in
/// SIXM_DEV_CONSOLE (ASCII case ignored). Empty or unset: no resource.
fn dev_console_for(env: Option<&str>, resource: &str) -> bool {
    env.map(str::trim).is_some_and(|want| !want.is_empty() && want.eq_ignore_ascii_case(resource))
}

#[test]
fn dev_console_is_only_for_the_resource_the_player_named() {
    assert!(dev_console_for(Some("devconsole"), "devconsole"));
    assert!(dev_console_for(Some(" DevConsole "), "devconsole"));
    assert!(!dev_console_for(Some("devconsole"), "devconsole2"));
    assert!(!dev_console_for(Some("1"), "devconsole"));
    assert!(!dev_console_for(Some(""), "devconsole"));
    assert!(!dev_console_for(None, "devconsole"));
}

/// A `dev.console` line's answer: `run` only on a server on this PC.
fn dev_line(local_server: bool, run: impl FnOnce() -> Result<String, String>) -> Result<String, String> {
    if !local_server {
        return Err("dev.console: only on a server on this PC".into());
    }
    run()
}

#[test]
fn dev_console_lines_run_only_on_a_server_on_this_pc() {
    assert_eq!(dev_line(true, || Ok("ran".into())), Ok("ran".into()));
    let mut ran = false;
    assert!(dev_line(false, || {
        ran = true;
        Ok("ran".into())
    })
    .is_err());
    assert!(!ran, "a remote server's resource never runs a line");
}

/// `dev.console` lines waiting for [`tick`], and their answers for `dev.answers`.
static DEV_LINES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
static DEV_ANSWERS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Runs the waiting `dev.console` lines: with no lock held (not the
/// runtime's, not the connection's), as the F9 console does. Only on a
/// server on this PC (`local_server`): a resource is the server's, and a
/// public server could ship one under the name the player set, so there each
/// line is refused.
pub fn run_dev_lines(m: &Mod, local_server: bool) {
    let lines = std::mem::take(&mut *DEV_LINES.lock().unwrap_or_else(|e| e.into_inner()));
    for line in lines {
        let answer = match dev_line(local_server, || crate::command(m, &line)) {
            Ok(a) => a,
            Err(e) => format!("error: {e}"),
        };
        let mut a = DEV_ANSWERS.lock().unwrap_or_else(|e| e.into_inner());
        if a.len() < 64 {
            a.push(answer);
        }
    }
}

#[test]
fn the_wasted_part_is_by_name_refused_without_its_hook_and_given_back() {
    use std::time::Instant;
    assert_eq!(hud_part_named("wasted"), Some(hud_part::WASTED));
    assert_eq!(hud_part_named("Wasted"), None);
    let parts = [hud_part::CASH, hud_part::STAMINA, hud_part::FOCUS, hud_part::WASTED, hud_part::HEALTH, hud_part::WANTED, hud_part::BADGES, hud_part::WEAPON];
    for (i, a) in parts.iter().enumerate() {
        assert_eq!(a.count_ones(), 1, "one bit each");
        assert!(parts[i + 1..].iter().all(|b| a & b == 0), "no two parts share a bit");
    }
    let now = Instant::now();
    let mut h = HudHidden::default();
    h.keep(hud_part::WASTED, true);
    assert!(h.hides(hud_part::WASTED, now) && !h.hides(hud_part::CASH, now));
    h.keep(hud_part::WASTED, false);
    assert!(!h.hides(hud_part::WASTED, now), "given back");

    // Where the title's phase call is not there to be checked (as here),
    // asking for it raises and holds nothing; letting go never raises.
    let vm = Vm::new("hud", sixm_script::Limits::CLIENT, |_| {}).unwrap();
    register_hud(&vm).unwrap();
    assert!(vm.load("on", "hud.hide('wasted', true)").is_err());
    assert!(vm.load("on", "hud.hide('wasted')").is_err());
    let held = || vm.lua().app_data_ref::<HudHidden>().is_some_and(|h| h.hides(hud_part::WASTED, Instant::now()));
    assert!(!held());
    vm.load("off", "hud.hide('wasted', false)").unwrap();
    assert!(!held());
}

/// Once a tick, after the network's: takes the queued events, the keys and
/// the typed text, runs the scripts, sends what they asked to.
pub fn tick(m: &Mod, client: Option<&Client>, view: Option<std::sync::Arc<View>>, local_server: bool) {
    // Clothes a script put on go on, or back, with or without a connection.
    crate::outfit::script_tick(m, client.is_some());
    // Map parts a stopped resource left whose removal the game did not take.
    retry_map_parts(m, std::time::Instant::now());
    let empty_world = view.as_deref().is_some_and(crate::net::empty_world);
    with_rt(|rt| {
        // Attribute ranks a stopped resource set go back, under the lock
        // every `attribute.set` runs under, so none comes in between.
        crate::attributes::tick(m, std::time::Instant::now());
        if rt.finish_change(|rt, name| rt.stop_one(m, name, false)) {
            crate::map_objects::clear(m);
            crate::map_parts::clear(m);
            // The flags written stay on cars the world keeps: put back by each
            // copy's handle now, not through the shared ids this leave clears.
            crate::car_emergency::let_go_all(m, &mut rt.emergency);
            #[cfg(windows)]
            crate::own_models::release(None);
        }
        let typing = rt.shared.borrow().typist().is_some() || crate::console::is_open() || crate::menu::is_open();
        if crate::spectator::active() {
            crate::spectator::tick(m, rt.capture_requested());
        }
        crate::gamemode::tick(m, typing);
        crate::props::tick(m);
        // Interior sets a stopped resource turned on or off go back.
        crate::interior_sets::tick(m, std::time::Instant::now());
        {
            let mut s = rt.shared.borrow_mut();
            // The saved name is a file: read it on a new id or a new name,
            // not every frame (it was most of the resources' time a frame).
            let id = view.as_ref().and_then(|v| v.id);
            let changes = crate::net::name_changes();
            if me_stale(s.me.as_ref(), id, s.me_name, changes) {
                s.me = id.map(|id| (id, crate::net::name(m)));
                s.me_name = changes;
            }
            crate::script_map::refresh(client.and(view.as_deref()).filter(|v| v.id.is_some()));
            s.view = view;
            s.local_server = local_server;
        }
        if rt.intent.is_some() {
            rt.check_intent(client.is_some_and(Client::joined).then(|| live_ped(m)).flatten());
        }
        for e in std::mem::take(&mut rt.queue) {
            rt.event(m, client, e);
            rt.release_held(m);
        }
        if let Some(c) = client {
            crate::timed(m, "resources/areas", || {
                rt.disk_done(m, c);
                rt.reach_areas(m, c);
                rt.ask_wanted(c);
                rt.ask_pictures(m, c);
                rt.tell_loading();
                crate::world_map::feed(c, rt.shared.borrow().view.as_deref());
            });
        }
        rt.release_held(m);
        rt.start_budget = None;
        // Shared cars' `locked` data: each game locks its copy's doors, and
        // their boots with it, or alone with `trunk_locked`.
        if client.is_some() {
            let s = rt.shared.borrow();
            if let Some(v) = s.view.as_deref() {
                let locked_of = |id| s.entity_data.get(id, "locked").and_then(Json::as_bool) == Some(true);
                let trunk_of = |id| s.entity_data.get(id, "trunk_locked").and_then(Json::as_bool) == Some(true);
                crate::car_lock::sync(m, || crate::objects::vehicle_ids(v), locked_of, trunk_of, std::time::Instant::now());
                crate::car_lock::guard(m);
            }
        }
        // Shared cars' `tank` data: the driver's game fills its copy to it.
        // `tank_at` counts the server's sets, so the same share again fills again.
        if client.is_some() {
            let s = rt.shared.borrow();
            crate::fuel::sync(m, |id| {
                let tank = s.entity_data.get(id, "tank").and_then(Json::as_f64)?;
                Some((tank, s.entity_data.get(id, "tank_at").and_then(Json::as_u64).unwrap_or(0)))
            });
            if let Some(v) = s.view.as_deref() {
                let plate_of = |id| s.entity_data.get(id, "plate").and_then(Json::as_str).and_then(crate::plate::normalize);
                crate::plate::sync(m, || crate::objects::vehicle_ids(v), plate_of, std::time::Instant::now());
            }
            // `fuel_empty_stops_engine`: an empty tank keeps the engine off.
            let on = s.view.as_deref().and_then(|v| v.world_now()).is_some_and(|w| w.fuel_empty_stops_engine == Some(true));
            crate::fuel::stall(m, on);
        }
        // A car stopped by an empty tank on a connection that ended.
        crate::fuel::release_pending(m);
        // The game's own HUD came or went: `hud_changed(visible)`. Hidden until
        // it is first seen, and a moment it can't be read changes nothing.
        if let Some(visible) = crate::money_hud::hud_visible() {
            if visible != rt.hud_visible.unwrap_or(false) {
                rt.fire_all(m, "hud_changed", &[Json::from(visible)]);
            }
            rt.hud_visible = Some(visible);
        }
        // No connection (disconnected, joining another): nothing of the last
        // server's runs (including server-placed props or pending downloads when no client resource ran).
        if client.is_none()
            && (!rt.running.is_empty()
                || !rt.parts.is_empty()
                || !rt.wanted.is_empty()
                || !rt.wanted_at.is_empty()
                || !rt.held.is_empty()
                || crate::map_objects::has_any())
        {
            for n in rt.names() {
                rt.stop_one(m, &n, false);
            }
            rt.wanted.clear();
            rt.wanted_at.clear();
            rt.held.clear();
            rt.forget_areas();
            // Withdraw the map now (active entries and hides); the placement tick keeps
            // confirming deletes and retrying unconfirmed cleanups after disconnect.
            crate::map_objects::clear(m);
            crate::map_parts::clear(m);
            // The flags written stay on cars the world keeps: put back by each
            // copy's handle now, not through the shared ids this leave clears.
            crate::car_emergency::let_go_all(m, &mut rt.emergency);
            #[cfg(windows)]
            crate::own_models::release(None);
        }
        take_off_ended_routes(m);
        let local_wanted = drain_local_wanted();
        if client.is_some() {
            for ev in local_wanted {
                rt.fire_local_wanted(m, ev);
            }
        }
        if let Some((id,stamp,anchors,slot)) = rt.visit.take() && let Some(c) = client {
            let v = c.view();
            let result = if v.id.is_some() && live_ped(m).is_some() && !crate::tp::pending()
                && crate::net::sample_clock().wrapping_sub(stamp) < 2000
                && v.history.get(&id).is_some_and(|h| h.iter().any(|(s,_)| anchors.contains(&Some((s.time,s.seq))))) {
                crate::tp::visit(m,&v,id,String::new(),true,slot).map(|_| "Admin travel starting.".to_string())
            } else { Err("Admin visit unavailable. Try again in Free Roam.".into()) };
            // Say why to the server too, so the admin who asked is told. A
            // move that starts says nothing: the server sees us arrive.
            if let Err(why) = &result { c.emit("moderation:refused", vec![why.as_str().into()]); }
            crate::ui::notify(m,&result.unwrap_or_else(|e| e),4000);
        }
        // Never call a resource VM from the browser callback thread. Keep total
        // work bounded and let the browser expire unanswered requests.
        let start = std::time::Instant::now();
        crate::nui::tick();
        // A page loaded (again) or unloaded: tell its resource, so state a page
        // only had in memory can be sent again (`nui_ready` with reloaded = true).
        for _ in 0..16 {
            let Some(note) = crate::nui::pop_note() else {
                break;
            };
            match note {
                crate::nui::Note::Ready { resource, reloaded } => {
                    if let Some(r) = rt.running.get(&resource) {
                        for e in r.vm.fire("nui_ready", &[Json::from(reloaded)]) {
                            say(m, &format!("[{resource}] {e}"), Tone::Warn);
                        }
                    }
                }
                crate::nui::Note::Unloaded { resource } => {
                    if let Some(r) = rt.running.get(&resource) {
                        for e in r.vm.fire("nui_unloaded", &[]) {
                            say(m, &format!("[{resource}] {e}"), Tone::Warn);
                        }
                    }
                }
                crate::nui::Note::Log(line) => m.log(&format!("resources: {line}")),
                crate::nui::Note::Notice(line) => {
                    m.log(&format!("resources: {line}"));
                    crate::ui::notify(m, &line, 20_000);
                }
            }
        }
        // The browser's calls the menu didn't get to (its tick returned early:
        // console up, a mode switch) are answered before the page gives up.
        crate::directory::refuse_old(
            crate::directory::CALL_WAIT,
            "NextM was busy and couldn't do that in time. Try again.",
        );
        for _ in 0..4 {
            let Some((owner, route, id, generation, data)) = crate::nui::pop_callback() else {
                break;
            };
            if owner == crate::directory::OWNER {
                crate::directory::enqueue(route, id, data);
            } else if let Some(r) = rt.running.get(&owner) {
                let target = owner.clone();
                let sent = from_page(&rt.shared, &owner, Some(generation), || {
                    r.vm.dispatch_nui(&route, &data, move |answer| {
                        crate::nui::reply(&target, id, answer)
                    })
                });
                if sent.is_err() {
                    crate::nui::reply(&owner, id, Err("NUI callback unavailable".into()));
                }
            } else {
                crate::nui::reply(&owner, id, Err("resource stopped".into()));
            }
            if start.elapsed() >= std::time::Duration::from_millis(2) {
                break;
            }
        }

        crate::fivem::new_frame();
        // The phone in the player's hand changed state (phone_held reads it
        // each tick): told before the frame's tick.
        // The player's language changed (`lang`, or the game's): `locale_changed(code)`.
        if let Some(code) = crate::lang::take_for_scripts() {
            rt.fire_all(m, "locale_changed", &[Json::from(code)]);
        }
        // A `wallet.add` the game has booked since: its HUD is told the new
        // totals now, which `money_changed` below also reads.
        crate::wallet::tell_hud_when_booked();
        // The game's own money changed: `money_changed(now, before)`. The
        // game is only watched once a resource listens; after a time with
        // nobody told (no listener, not connected) it starts afresh.
        if client.is_some() && rt.running.values().any(|r| r.vm.handles("money_changed")) {
            if let Some((now, before)) = crate::game_money::take_change(m) {
                let before = before.map_or(Json::Null, crate::game_money::Money::json);
                rt.fire_all(m, "money_changed", &[now.json(), before]);
            }
        } else {
            crate::game_money::pause();
        }
        if let Some(state) = crate::phone_held::take_change() {
            rt.fire_all(m, "phone_state", &[Json::from(state), Json::from(crate::phone_held::name(state))]);
        }
        // An ATM with a resource's page on its screen: opened, left, and what
        // the player pressed there, to that resource alone.
        if let Some((owner, events)) = crate::atm_screen::take_events() {
            for event in events {
                let Some(r) = rt.running.get(&owner) else {
                    break;
                };
                for e in r.vm.fire(event.name, &event.args) {
                    say(m, &format!("[{owner}] {e}"), Tone::Warn);
                }
            }
        }
        rt.input(m, empty_world);
        crate::nui::controller_tick(m);
        let names: Vec<String> = rt.running.keys().cloned().collect();
        for name in names {
            let Some(r) = rt.running.get(&name) else { continue };
            let mut errors = r.vm.fire("tick", &[]);
            errors.extend(r.vm.tick());
            if let Some((load, ..)) = rt.timing.get_mut(&name) { load.sample(&r.vm); }
            for e in errors {
                say(m, &format!("[{name}] {e}"), Tone::Warn);
            }
        }
        // The screen's darkness from the fades still held; none once their
        // resources are gone, so it is clear on the tick after a stop.
        show_fades(&rt.shared, m.seconds(), crate::ui::set_fade);
        rt.shared.borrow_mut().fx.apply(m);
        let selection = rt.shared.borrow_mut().menu.take();
        if let Some((owner, id)) = selection {
            if let Some(r) = rt.running.get(&owner) {
                for e in r.vm.fire("menu_select", &[Json::from(id)]) {
                    say(m, &format!("[{owner}] {e}"), Tone::Warn);
                }
            }
        }
        rt.flush(m, client);
        let mut shared = rt.shared.borrow_mut();
        let Shared { car_tool, repair, view, .. } = &mut *shared;
        if let Some(v) = view.as_ref() {
            crate::damage::tools::tick(m, v, car_tool.take(), repair);
        } else {
            *car_tool = None;
            *repair = None;
        }
        if let Some(on) = shared.god.take() {
            rt.god.want(on);
        }
        let asked = shared.ped_asks.want();
        drop(shared);
        rt.god.also(asked.invincible || crate::spectator::active() || crate::world_map::holding());
        rt.god.tick(m);
        crate::car_tune::tick(m, rt.shared.borrow().view.as_deref(), std::time::Instant::now());
        let defer_server_owners: Vec<String> = rt
            .wanted_at
            .iter()
            .filter(|(_, since)| since.elapsed() < std::time::Duration::from_secs(5))
            .map(|(name, _)| name.clone())
            .collect();
        crate::map_objects::tick(m, std::time::Instant::now(), &defer_server_owners);
        crate::map_parts::script_keep(m, std::time::Instant::now());
        crate::people_clear::keep_player_seen(m);
        crate::people_clear::tick_stopped(m);
        rt.ped_flags.tick(m, &asked);
        // The keys changed hands: the left shows the panel of the one on top.
        apply_all(m, &mut rt.shared.borrow_mut());
        for line in rt.shared.borrow_mut().marks_refused.take() {
            m.log(&line);
        }
        // The server's people near the player: one more set of placed people.
        // Kept as they are while the player's place can't be read.
        if crate::server_npcs::count() == 0 {
            rt.server_near = crate::server_npcs::Near::default();
        } else if let Some(me) = larp_mod_api::game::player_ped(m).and_then(|p| larp_mod_api::game::coords(m, p)) {
            rt.server_near = crate::server_npcs::near([me.x, me.y, me.z]);
        }
        {
            let mut s = rt.shared.borrow_mut();
            let s = &mut *s;
            crate::car_fireproof::tick(
                m,
                s.view.as_deref().filter(|_| client.is_some()),
                &mut s.fireproof,
                std::time::Instant::now(),
            );
            crate::server_npcs::feed(&rt.server_near, &mut s.placed_peds, &mut s.placed_clothes, &mut s.placed_prompts, &mut s.placed_extras);
        }
        {
            let s = rt.shared.borrow();
            let enabled = s.player_blips && rt.running.contains_key(crate::playerblips::RESOURCE);
            crate::low_fps::span("blips", || rt.player_blips.tick(m, enabled, s.view.as_deref()));
            crate::map_icons::tick(m);
            let race_on = rt.running.contains_key(crate::race::RESOURCE);
            let mut race_marks = if race_on { s.race_marks.clone() } else { Vec::new() };
            crate::map_icons::resolve(crate::race::RESOURCE, &mut race_marks);
            let mut by_resource = s.map_marks.clone();
            for (owner, marks) in &mut by_resource {
                crate::map_icons::resolve(owner, marks);
            }
            let mut mine = crate::race::merged(&by_resource);
            // One count of the map's Personal list for all who put blips in it.
            let companions = rt.player_blips.shown() + crate::fivem::companion_blips();
            crate::race::share_rows(companions, &mut race_marks, &mut mine);
            rt.race_marks.tick(m, race_on, &race_marks);
            rt.map_marks.tick(m, !mine.is_empty(), &mine);
            rt.map_numbers.tick(m, &s.map_numbers);
            let busy = console::is_open() || crate::menu::is_open() || crate::nui::captures_game_input() || s.holds_input();
            let feed = crate::minimap::Feed { view: s.view.as_deref(), players: enabled, race: &race_marks, marks: &mine, numbers: &s.map_numbers, busy };
            crate::low_fps::span("minimap", || crate::minimap::tick(m, &feed));
            if !std::mem::replace(&mut rt.looks_adopted, true) {
                crate::tailor::adopt(m);
            }
            rt.race_organizers.see(rt.placed_peds.others());
            let placed = || s.placed_peds.values().flatten().chain(&s.race_organizers);
            let copies = crate::puppets::made_looks();
            crate::tailor::tick(m, |key| placed().any(|w| w.look == Some(key)) || crate::skin::wants_look(key) || copies.contains(&key));

            rt.markers.step(m, &s.markers);
            crate::script_lights::step(m, s.view.as_deref(), &s.lights);
            crate::map_lights::step(m);
            crate::roads::tick(m, || current_waypoint(m));
            crate::car_emergency::tick(m, s.view.as_deref().filter(|_| client.is_some()), &s.emergency, &mut rt.emergency, std::time::Instant::now());
            rt.race_organizers.tick(m, rt.running.contains_key(crate::race::RESOURCE), &s.race_organizers, s.race_organizer_words.as_deref());
            let running = |owner: &str| owner == crate::server_npcs::OWNER || rt.running.contains_key(owner);
            rt.placed_peds.tick(m, &rt.race_organizers, &s.placed_peds, &s.placed_clothes, &s.placed_prompts, &s.placed_walks, running);
            crate::skin::people_asking(rt.race_organizers.asking() || rt.placed_peds.asking());
            let mut placed = rt.race_organizers.held();
            placed.extend(rt.placed_peds.held());
            crate::people_clear::set_placed(&placed);
            crate::shop_robbery::set_placed(placed);
            // What each placed person does beyond standing.
            let here: Vec<_> = s
                .placed_extras
                .iter()
                .flat_map(|(owner, extras)| {
                    rt.placed_peds.held_of(owner).into_iter().filter_map(|(i, ped)| Some((ped, *extras.get(i)?)))
                })
                .collect();
            rt.placed_done.tick(m, &here);
        }
        // A press on one of the server's people goes to the server, unless
        // it is F picking from the target list (the same press).
        if let Some(i) = rt.placed_peds.take_pressed(crate::server_npcs::OWNER)
            && let Some(&id) = rt.server_near.ids.get(i)
        {
            if rt.target_ui.keeps_use() {
                m.log(&format!("people: the server's person {id} pressed with F on the target list: not sent"));
            } else {
                m.log(&format!("people: the server's person {id} pressed"));
                rt.shared.borrow_mut().out.push(Out::Emit(crate::server_npcs::PRESS.to_owned(), vec![Json::from(id)]));
            }
        }
        // A press on one of the server's props goes to the server, unless it is F
        // picking from the target list (the same press).
        let me = larp_mod_api::game::player_ped(m).and_then(|p| larp_mod_api::game::coords(m, p)).map(|v| [v.x, v.y, v.z]);
        for id in rt.prop_prompts.tick(m, me) {
            if rt.target_ui.keeps_use() {
                m.log(&format!("props: the server's prop {id} pressed with F on the target list: not sent"));
            } else {
                m.log(&format!("props: the server's prop {id} pressed"));
                rt.shared.borrow_mut().out.push(Out::Emit(crate::prop_prompts::PRESS.to_owned(), vec![Json::from(id)]));
            }
        }
        // What the player looks at with the target key held, and the action
        // they picked: the server's goes to the server, a resource's to it.
        {
            let npcs: Vec<(larp_mod_api::Guid, u64)> = rt
                .placed_peds
                .held_of(crate::server_npcs::OWNER)
                .into_iter()
                .filter_map(|(i, ped)| Some((ped, *rt.server_near.ids.get(i)?)))
                .collect();
            let (busy, local) = {
                let s = rt.shared.borrow();
                let busy = s.text_switched
                    || s.holds_input()
                    || crate::console::is_open()
                    || crate::menu::is_open()
                    || crate::nui::captures_game_input();
                (busy, s.targets.clone())
            };
            let running = &rt.running;
            let picked = rt.target_ui.tick(m, &npcs, &local, busy, |owner, id, what| {
                running.get(owner).is_none_or(|r| !r.vm.handles("target_check") || r.vm.ask("target_check", &[Json::from(id), what.clone()]).0)
            });
            match picked {
                Some(crate::target::Picked::Server(id, what)) => {
                    rt.shared.borrow_mut().out.push(Out::Emit(crate::target::SELECT.to_owned(), vec![Json::from(id), what]));
                }
                Some(crate::target::Picked::Local(owner, id, what)) => {
                    if let Some(r) = rt.running.get(&owner) {
                        for e in r.vm.fire("target_selected", &[Json::from(id), what]) {
                            say(m, &format!("[{owner}] {e}"), Tone::Warn);
                        }
                    }
                }
                None => {}
            }
        }
        let looks = rt.placed_peds.looks(crate::outfit::preset_of);
        let states = rt.placed_peds.states();
        {
            let mut s = rt.shared.borrow_mut();
            s.placed_looks = looks;
            s.placed_states = states;
            s.placed_guids = rt.placed_peds.guids();
            for (owner, i, ask) in std::mem::take(&mut s.placed_spots) {
                let here = match ask {
                    SpotAsk::Nearest { at, radius, ms } => rt.placed_peds.use_spot(m, &owner, i, at, radius, ms),
                    SpotAsk::At { hash, at, heading, ms, sitting, teleport, degrees } => {
                        rt.placed_peds.scenario_at(m, &owner, i, hash, at, heading, ms, sitting, teleport, degrees)
                    }
                    SpotAsk::Wander { at, radius } => rt.placed_peds.wander(m, &owner, i, at, radius),
                };
                if !here {
                    m.log(&format!("placed people: {owner}'s number {} isn't here to use a spot", i + 1));
                }
            }
            for (owner, i, to) in std::mem::take(&mut s.placed_moves) {
                if !rt.placed_peds.put(m, &owner, i, [to[0], to[1], to[2]], to[3]) {
                    m.log(&format!("placed people: {owner}'s number {} isn't here to move", i + 1));
                }
            }
            let me = s.me.as_ref().map(|(id, _)| *id);
            rt.placed_peds.act(m, me, &mut s.placed_acts);
            s.placed_aimed = rt.placed_peds.aimed(m);
            if let Some(car) = s.race_seat.take() {
                // Out of the race (left, finished): a move to its grid not
                // yet started never comes.
                if car.is_none() { crate::tp::drop_asked(crate::race::RESOURCE); }
                rt.race_car.seat(car);
            }
            s.race_seated = rt.race_car.has_car();
            if let Some(on) = s.race_ghost.take() { rt.race_car.ghost(on); }
            if let Some(cars) = s.race_ghost_only.take() { rt.race_car.ghost_only(cars); }
            if let Some(on) = s.race_hold.take() { rt.race_car.hold(on); }
            let focus = rt.race_organizers.focused(m);
            if focus.map(|f| f.1) != rt.race_focus_how {
                if let Some((i, how)) = focus {
                    m.log(&format!("race: focused on organizer {} ({how})", i + 1));
                }
                rt.race_focus_how = focus.map(|f| f.1);
            }
            s.race_focus = focus.map(|f| f.0 + 1);
            if let Some(i) = rt.race_organizers.take_pressed()
                && !rt.target_ui.keeps_use()
            {
                s.race_organizer_pressed = Some(i + 1);
            }
            s.race_organizer_states = rt.race_organizers.states(s.race_organizer_words.is_some());
            if let Some(want) = s.race_prompt.take()
                && want.as_ref() != rt.race_prompt.as_ref().map(|p| &p.1)
            {
                if let Some((h, _)) = rt.race_prompt.take() {
                    crate::game_prompt::delete(m, h);
                }
                if let Some((words, action)) = want {
                    match crate::game_prompt::create(m, &words, action) {
                        Some(h) => rt.race_prompt = Some((h, (words, action))),
                        None => m.log("race: the game's prompt could not be made"),
                    }
                }
            }
            if let Some((h, _)) = rt.race_prompt
                && crate::game_prompt::pressed(m, h)
            {
                s.race_prompt_pressed = true;
            }
            // The menu's buttons are the game's: while chat or another of
            // sixm's pages has the keyboard, what is typed there is not for it.
            let elsewhere = s.text_switched
                || s.others_hold(crate::race::RESOURCE)
                || s.typist().is_some_and(|t| t != crate::race::RESOURCE)
                || s.covered(crate::race::RESOURCE)
                || crate::console::is_open()
                || crate::menu::is_open()
                || crate::nui::captures_game_input();
            // The target's list is not the race's: its keys are the target's.
            if let Some(b) = crate::list_menu::pressed(m)
                && !elsewhere
                && !rt.target_ui.owns_game_list()
            {
                s.race_menu_pressed = Some(b);
            }
            for ask in std::mem::take(&mut s.race_menu) {
                match ask {
                    MenuAsk::Open(rows, hl) => {
                        if let Err(e) = crate::list_menu::open(m, &rows, hl, None) {
                            m.log(&format!("race: the game's list menu did not open: {e}"));
                            s.race_menu_failed = true;
                        }
                    }
                    MenuAsk::Highlight(row) => crate::list_menu::highlight(m, row),
                    MenuAsk::Close => crate::list_menu::close(m),
                }
            }
            if let Some((at, now)) = s.race_respawn.take() { rt.race_car.respawn(at, now); }
            rt.race_car.tick(m, s.view.as_deref());
            let sh = &mut *s;
            crate::seat::tick(m, &mut sh.seat, sh.view.as_deref(), sh.race_seated);
            s.race_resets = rt.race_car.resets();
            for (owner, kind, title, line, seconds) in std::mem::take(&mut s.game_notices) {
                if let Some(old) = rt.notice_ids.remove(&(owner.clone(), kind.name)) {
                    crate::game_notice::clear(m, kind, old);
                }
                if let Some(id) = crate::game_notice::post(kind, &title, &line, seconds) {
                    rt.notice_ids.insert((owner, kind.name), id);
                }
            }
        }
        // Keep pre-sample callback/expiry switches through every tick handler.
        // A switch during a tick must not suppress next frame's fresh keys.
        rt.shared.borrow_mut().finish_input();
        // A script may have opened its panel while handling this tick's input.
        // Acquire immediately rather than exposing the opening press for a frame.
        if !rt.capturing && (rt.capture_requested() || crate::spectator::active()) {
            rt.capture(m, true);
            HOLDING.store(rt.capture_requested(), std::sync::atomic::Ordering::Relaxed);
        }
    });
}

/// Whether a running resource has its own `/tp`, which the console's `tp`
/// then goes through, so the server's rules for it hold there too.
pub fn takes_tp() -> bool {
    let mut takes = false;
    with_rt(|rt| takes = rt.takes_tp());
    takes
}

/// Runs a command line as a resource's `execute` would (`mod sixm execute`).
pub fn execute_line(line: &str) {
    with_rt(|rt| rt.shared.borrow_mut().out.push(Out::Execute(line.to_owned())));
}

/// Answers as `resource`'s page would (`mod sixm nui press`): tries a page's
/// buttons without a mouse.
pub fn press(resource: &str, route: &str, data: &str) -> Result<String, String> {
    let data = if data.is_empty() { Json::Object(Default::default()) } else { serde_json::from_str(data).map_err(|e| e.to_string())? };
    let answer: Rc<RefCell<Option<Result<Json, String>>>> = Rc::default();
    let a = answer.clone();
    let mut sent = Err(format!("{resource} isn't running"));
    with_rt(|rt| {
        if let Some(r) = rt.running.get(resource) {
            sent = from_page(&rt.shared, resource, crate::nui::input_generation(resource), || {
                r.vm.dispatch_nui(route, &data, move |v| *a.borrow_mut() = Some(v))
            }).map_err(|e| format!("{e:?}"));
        }
    });
    sent?;
    let said = answer.borrow().as_ref().map_or("no answer yet".into(), |v| format!("{v:?}"));
    Ok(said)
}

/// What `code` gives in `resource`'s scripts (`mod sixm eval`), to see why
/// one doesn't do what it should. Only this PC's own control file can ask.
pub fn eval(resource: &str, code: &str) -> Result<String, String> {
    with_rt(|rt| rt.running.get(resource).ok_or_else(|| format!("{resource} isn't running"))?.vm.eval(code).map(|v| v.to_string()))
}

/// Stops every resource, map objects included. The final stop when sixm unloads is
/// [`unload`]: nothing is left for another mod tick there, and map objects go through
/// [`crate::map_objects::unload`], which asks every known handle to go and hands the rest on.
#[allow(dead_code)]
pub fn stop_all(m: &Mod) {
    stop_all_inner(m, true);
}

fn stop_all_inner(m: &Mod, clear_map_objects: bool) {
    crate::script_map::refresh(None);
    with_rt(|rt| {
        for n in rt.names() {
            rt.stop_one(m, &n, false);
        }
        // No tick comes after this: the routes of the resources just
        // stopped go now, with the same checks.
        take_off_ended_routes(m);
        rt.shared.borrow_mut().player_data.clear();
        crate::attached::clear();
        rt.player_blips.clear(m);
        rt.race_marks.clear(m);
        rt.map_marks.clear(m);
        rt.map_numbers.clear(m);
        crate::map_icons::release_all();
        crate::labels::release_all();

        rt.shared.borrow_mut().markers.release_all();
        rt.shared.borrow_mut().lights.release_all();
        crate::map_lights::release_all();
        crate::minimap::release_all();
        rt.shared.borrow_mut().emergency.release_all();
        crate::car_emergency::let_go_all(m, &mut rt.emergency);
        crate::car_fireproof::clear(m, &mut rt.shared.borrow_mut().fireproof);
        rt.markers.clear(m);
        rt.race_organizers.clear(m);
        rt.server_near = Default::default();
        {
            let mut s = rt.shared.borrow_mut();
            let s = &mut *s;
            crate::server_npcs::feed(&rt.server_near, &mut s.placed_peds, &mut s.placed_clothes, &mut s.placed_prompts, &mut s.placed_extras);
        }
        rt.placed_peds.clear(m);
        rt.race_car.clear(m);
        rt.shared.borrow_mut().seat.clear();
        rt.shared.borrow_mut().ped_asks.clear();
        rt.ped_flags.clear(m);
        rt.god.clear_all(m);
        crate::wanted::cancel();
        crate::people_clear::release(m, "blocked_peds");
        crate::car_tune::clear(m);
        if clear_map_objects {
            crate::map_objects::clear(m);
        }
        crate::map_parts::clear(m);
        #[cfg(windows)]
        crate::own_models::release(None);
        crate::list_menu::close(m);
        if let Some((h, _)) = rt.race_prompt.take() {
            crate::game_prompt::delete(m, h);
        }
        crate::ui::show_race_hud(m, None);
        crate::race::set_lock(None);
        rt.shared.borrow_mut().fades.clear();
        show_fades(&rt.shared, m.seconds(), crate::ui::set_fade);
        {
            let mut s = rt.shared.borrow_mut();
            s.fx.clear();
            s.fx.apply(m);
        }
        rt.wanted.clear();
        rt.wanted_at.clear();
        rt.queue.clear();
        let _ = drain_local_wanted();
        crate::fivem::new_frame();
        rt.input(m, false);
        crate::nui::controller_tick(m);
        // Nothing is left to hand the keys back later: now, held or not.
        crate::game_input::set_look_held(false);
        if rt.capturing {
            m.capture_input(false);
            crate::game_input::set_blocked(false);
            rt.capturing = false;
        }
    });
}

/// FasterMP unloading: every resource stopped, and nothing left for a next tick.
pub fn unload(m: &Mod) {
    // Each step is named in the log before it runs: an unload that stands still is then known by
    // the last one named (two hot reloads stood still after the resources stopped, 2026-12-20).
    stop_all_inner(m, false);
    m.log("unload: interior sets, map parts");
    crate::interior_sets::unload(m);
    unload_map_parts(m);
    crate::minimap::unload();
    m.log("unload: map icons");
    crate::map_icons::finish(m);
    with_rt(|rt| {
        m.log("unload: race organizers, placed peds");
        rt.race_organizers.unload(m);
        rt.placed_peds.unload(m);
        rt.placed_done.unload();
        rt.target_ui.reset(m);
        m.log("unload: tailor, ped hiding");
        crate::tailor::unload(m);
        crate::ped_hide::unload(m);
    });
    m.log("unload: map objects");
    crate::map_objects::unload(m);
    crate::map_lights::release_all();
    m.log("unload: nudity, shops, doors");
    crate::hide_nudity::unload(m);
    crate::adult::unload(m);
    crate::shop_robbery::clear(m);
    crate::forced_doors::clear(m);
    crate::world_sync::clear(m);
    crate::shop_prices::unload();
    // The ranks the resources set get one try, with no tick to come.
    crate::attributes::tick(m, std::time::Instant::now());
}

/// What runs, for `mod sixm resources`.
pub fn player_blips_report(m: &Mod) -> String {
    with_rt(|rt| format!("{} | {} | {} | {} | {} | {} | Server people: known {} near {} | {} | {}", rt.player_blips.report(m, rt.shared.borrow().player_blips), rt.race_marks.report(m), rt.map_marks.map_report(), rt.markers.report(m, &rt.shared.borrow().markers), rt.race_organizers.report(), rt.placed_peds.report(), crate::server_npcs::count(), rt.server_near.ids.len(), rt.race_car.report(), rt.map_numbers.report()))
}

pub fn report() -> String {
    with_rt(|rt| {
        let mut lines: Vec<String> =
            rt.running.iter().map(|(n, r)| {
                let time = rt.timing.get(n).map_or(String::new(), |(load, start, _)| format!("{}, start {} ms",
                    load.per_second().map_or(String::new(), |d| format!(", scripts {:.1} ms/s", d.as_secs_f64() * 1e3)), start.as_millis()));
                format!("  {n} ({}): running, {} KiB{time}", &r.hash[..8], r.vm.memory() / 1024)
            }).collect();
        lines.extend(rt.parts.iter().map(|(n, p)| format!("  {n} ({}): map part, start {:.1} ms", p.hash.get(..8).unwrap_or(&p.hash), p.start.as_secs_f64() * 1e3)));
        lines.extend(rt.wanted.keys().map(|n| format!("  {n}: coming")));
        lines.extend(rt.held.iter().map(|(b, deps, _)| format!("  {}: waiting for {}", b.name, deps.join(", "))));
        format!("{} resources from the server\n{}", rt.running.len() + rt.parts.len(), lines.join("\n"))
    })
}

/// Each running resource's script time per second (once measured), how
/// long its start took and when it ended, for the low fps window. None while
/// another thread holds the resources: that window goes without them.
pub(crate) fn timing() -> Option<crate::low_fps::Scripts> {
    let rt = match RT.try_lock() {
        Ok(rt) => rt,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return None,
    };
    Some(rt.0.timing.iter().map(|(n, (load, start, ended))| (n.clone(), load.per_second(), *start, *ended)).collect())
}

/// Every key, mouse button and pad control that is down. When a menu closes
/// they stay its own until let go of: the click that closed it is no shot,
/// and doesn't open the microphone either.
fn held_controls(m: &Mod) -> [u64;5] {
    let mut bits = [0;5];
    for k in (1u32..=6).filter(|k| *k != 3).chain(8..=254) {
        if crate::keys::down(m, k) { bits[(k/64) as usize] |= 1 << (k%64); }
    }
    if let Some(p) = crate::pad_source::sample(m) {
        bits[4] = crate::focus_release::held_pad(p);
    }
    bits
}

/// The mouse buttons `mouse1` to `mouse5` (left, right, middle, back,
/// forward) as virtual keys. larp reports none of them as keys, so they are
/// read from Windows once a tick ([`mouse_buttons`]).
const MOUSE: [u32; 5] = [0x01, 0x02, 0x04, 0x05, 0x06];

/// Which mouse buttons are down, a bit each in [`MOUSE`]'s order.
fn mouse_buttons() -> u8 {
    MOUSE.iter().enumerate().fold(0, |bits, (i, k)| if crate::keys::mouse_down(*k) { bits | 1 << i } else { bits })
}

/// The bit of mouse button `vk` in [`mouse_buttons`], if it is one.
fn mouse_bit(vk: u32) -> Option<u8> {
    MOUSE.iter().position(|k| *k == vk).map(|i| 1 << i)
}

/// The pad as `input.pad` gives it: buttons as booleans, sticks -1 to 1
/// (up positive), triggers 0 to 1.
fn pad_table(lua: &Lua, p: larp_mod_api::RawPad) -> mlua::Result<Table> {
    use larp_mod_api::pad;
    let t = lua.create_table()?;
    t.set("connected", p.connected != 0)?;
    for (name, bit) in [
        ("a", pad::A), ("b", pad::B), ("x", pad::X), ("y", pad::Y),
        ("lb", pad::LEFT_SHOULDER), ("rb", pad::RIGHT_SHOULDER), ("ls", pad::LEFT_STICK), ("rs", pad::RIGHT_STICK),
        ("up", pad::UP), ("down", pad::DOWN), ("left", pad::LEFT), ("right", pad::RIGHT),
        ("menu", pad::MENU), ("view", pad::VIEW),
    ] {
        t.set(name, p.buttons & bit != 0)?;
    }
    let axis = |v: f32, lo: f32| if v.is_finite() { v.clamp(lo, 1.0) } else { 0.0 };
    for (name, v) in [("lx", p.left_x), ("ly", p.left_y), ("rx", p.right_x), ("ry", p.right_y)] {
        t.set(name, axis(v, -1.0))?;
    }
    t.set("lt", axis(p.left_trigger, 0.0))?;
    t.set("rt", axis(p.right_trigger, 0.0))?;
    Ok(t)
}

/// A key's name as its virtual key.
fn key(name: &str) -> Option<u32> {
    let n = name.to_ascii_lowercase();
    Some(match n.as_str() {
        "mouse1" => MOUSE[0],
        "mouse2" => MOUSE[1],
        "mouse3" => MOUSE[2],
        "mouse4" => MOUSE[3],
        "mouse5" => MOUSE[4],
        "enter" | "return" => vk::ENTER,
        "escape" | "esc" => vk::ESCAPE,
        "tab" => vk::TAB,
        "space" => vk::SPACE,
        "backspace" => vk::BACK,
        "up" => vk::UP,
        "down" => vk::DOWN,
        "left" => vk::LEFT,
        "right" => vk::RIGHT,
        "pageup" => vk::PAGE_UP,
        "pagedown" => vk::PAGE_DOWN,
        "home" => vk::HOME,
        "end" => vk::END,
        "shift" => vk::SHIFT,
        "ctrl" => vk::CTRL,
        "insert" => vk::INSERT,
        "delete" => vk::DELETE,
        "capital" | "capslock" => 0x14,
        "lalt" | "alt" => 0xA4,
        "rshift" => 0xA1,
        "rcontrol" => 0xA3,
        "minus" => 0xBD,
        "equals" => 0xBB,
        "lbracket" => 0xDB,
        "rbracket" => 0xDD,
        "backslash" => 0xDC,
        "semicolon" => 0xBA,
        "apostrophe" => 0xDE,
        "comma" => 0xBC,
        "period" => 0xBE,
        "numpadmultiply" => 0x6A,
        "numpadadd" => 0x6B,
        "numpadsubtract" => 0x6D,
        "numpaddecimal" => 0x6E,
        "numpaddivide" => 0x6F,
        _ if n.len() == 7 && n.starts_with("numpad") && n.as_bytes()[6].is_ascii_digit() => 0x60 + u32::from(n.as_bytes()[6] - b'0'),
        "slash" | "/" => 0xBF,
        "grave" | "backquote" | "`" => 0xC0,
        _ if n.len() == 1 && n.chars().all(|c| c.is_ascii_alphanumeric()) => vk::key(n.chars().next()?),
        _ if n.starts_with('f') => {
            let f: u32 = n[1..].parse().ok()?;
            if (1..=12).contains(&f) { vk::F1 + f - 1 } else { return None }
        }
        _ => return None,
    })
}

fn tone(v: &Value) -> Tone {
    match v {
        Value::String(s) => match s.to_str().map(|s| s.to_owned()).unwrap_or_default().as_str() {
            "heading" => Tone::Heading,
            "dim" => Tone::Dim,
            "value" => Tone::Value,
            "good" => Tone::Good,
            "warn" => Tone::Warn,
            "accent" => Tone::Accent,
            "red" => Tone::RED,
            _ => Tone::Text,
        },
        Value::Table(t) => {
            let c = |i: usize| t.raw_get::<f64>(i).unwrap_or(255.0).clamp(0.0, 255.0) as u8;
            Tone::Rgb(c(1), c(2), c(3))
        }
        _ => Tone::Text,
    }
}

fn surface(name: &str) -> mlua::Result<Surface> {
    match name {
        "left" | "menu" => Ok(Surface::Menu),
        "hud" | "right" => Ok(Surface::Hud),
        _ => Err(mlua::Error::runtime(format!("no surface `{name}` (left or hud)"))),
    }
}

/// A script's rows as a panel.
fn panel(columns: u16, rows: Table) -> mlua::Result<Panel> {
    let mut p = Panel::new(columns.clamp(4, 120));
    for row in rows.sequence_values::<Table>().take(40) {
        let row = row?;
        let band = match row.raw_get::<Option<String>>("band")?.as_deref() {
            Some("title") => Band::Title,
            Some("selected") => Band::Selected,
            Some("rule") => Band::Rule,
            Some("head") => Band::Head,
            _ => Band::Plain,
        };
        let mut spans = Vec::new();
        if let Some(list) = row.raw_get::<Option<Table>>("spans")? {
            for span in list.sequence_values::<Table>().take(32) {
                let span = span?;
                let col: u16 = span.raw_get::<Option<f64>>(1)?.unwrap_or(0.0).clamp(0.0, 200.0) as u16;
                let text: String = span.raw_get::<Option<String>>(2)?.unwrap_or_default().chars().take(200).collect();
                spans.push((col, text, tone(&span.raw_get::<Value>(3)?)));
            }
        }
        p.row(band, spans);
    }
    Ok(p)
}

/// Most extra gun hashes one server may allow.
const MAX_EXTRA_WEAPONS: usize = 256;

/// A server's extra gun hashes: 8 hex digits each, not zero, at most
/// `MAX_EXTRA_WEAPONS`. Lower-cased, duplicates dropped. Any bad entry refuses all.
fn allowed_weapons(list: &[String]) -> Result<Vec<String>, &'static str> {
    if list.len() > MAX_EXTRA_WEAPONS { return Err("too many extra weapons"); }
    let mut out = Vec::with_capacity(list.len());
    for id in list {
        if id.len() != 8 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("a weapon is 8 hex digits");
        }
        let id = id.to_ascii_lowercase();
        if id == "00000000" { return Err("a weapon is 8 hex digits"); }
        if !out.contains(&id) { out.push(id); }
    }
    Ok(out)
}

/// A tested hash, or one this server opted into.
fn weapon_allowed(verified: &[&str], extra: &[String], id: &str) -> bool {
    verified.contains(&id) || extra.iter().any(|e| e == id)
}

/// The item to hand the game for `id`, or why not. A tested hash goes
/// straight through. One the server added is also asked of this game first
/// (`known` is the title's own IS_WEAPON_VALID): the server's word is not
/// proof, so a hash this game doesn't know as a weapon never reaches the
/// grant. `Err(None)` is a hash nobody allowed; `Err(Some(line))` is a
/// server's extra this game refused, with the line for the log.
fn weapon_grant(
    verified: &[&str], extra: &[String], id: &str, known: impl FnOnce(u32) -> Option<bool>,
) -> Result<u64, Option<String>> {
    if !weapon_allowed(verified, extra, id) { return Err(None); }
    let Ok(item) = u32::from_str_radix(id, 16) else { return Err(None) };
    if verified.contains(&id) { return Ok(item.into()); }
    match known(item) {
        Some(true) => Ok(item.into()),
        Some(false) => Err(Some(format!("weapons: refused the server's {id}: not a weapon this game knows"))),
        None => Err(Some(format!("weapons: refused the server's {id}: the game could not check it"))),
    }
}

#[test]
fn a_servers_extra_weapon_is_checked_by_the_game_first() {
    let tested = ["362c337e"];
    let extra = allowed_weapons(&["a13bcf8e".to_string(), "deadbeef".to_string()]).unwrap();
    let asked = std::cell::Cell::new(0);
    let game = |known: Option<bool>| {
        let asked = &asked;
        move |item: u32| { asked.set(asked.get() + 1); assert_eq!(item, 0xa13b_cf8e); known }
    };
    // A tested one never asks the game.
    assert_eq!(weapon_grant(&tested, &extra, "362c337e", |_| panic!("asked")), Ok(0x362c_337e));
    // An extra the game knows goes through; one it doesn't, or can't check, is refused.
    assert_eq!(weapon_grant(&tested, &extra, "a13bcf8e", game(Some(true))), Ok(0xa13b_cf8e));
    let refused = weapon_grant(&tested, &extra, "a13bcf8e", game(Some(false))).unwrap_err().unwrap();
    assert!(refused.contains("not a weapon"), "{refused}");
    assert!(weapon_grant(&tested, &extra, "a13bcf8e", game(None)).unwrap_err().is_some());
    assert_eq!(asked.get(), 3);
    // Nobody allowed it: refused without asking the game.
    assert_eq!(weapon_grant(&tested, &extra, "7f0243fe", |_| panic!("asked")), Err(None));
    assert_eq!(weapon_grant(&tested, &[], "a13bcf8e", |_| panic!("asked")), Err(None));
}

#[test]
fn extra_weapons_are_checked_and_others_still_refused() {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(allowed_weapons(&s(&["A13BCF8E", "a13bcf8e", "7f0243fe"])).unwrap(), s(&["a13bcf8e", "7f0243fe"]));
    for bad in ["a13bcf8", "a13bcf8e0", "zz3bcf8e", "00000000", "", "+13bcf8e"] {
        assert!(allowed_weapons(&s(&[bad])).is_err(), "{bad}");
    }
    let many: Vec<String> = (0..=MAX_EXTRA_WEAPONS).map(|i| format!("{:08x}", i + 1)).collect();
    assert!(allowed_weapons(&many).is_err());
    assert!(allowed_weapons(&many[..MAX_EXTRA_WEAPONS]).is_ok());
    let tested = ["362c337e"];
    let extra = allowed_weapons(&s(&["a13bcf8e"])).unwrap();
    assert!(weapon_allowed(&tested, &[], "362c337e"));
    assert!(!weapon_allowed(&tested, &[], "a13bcf8e"));
    assert!(weapon_allowed(&tested, &extra, "a13bcf8e"));
    assert!(!weapon_allowed(&tested, &extra, "7f0243fe"));
}

// Sample on the deadline tick too: the title may have completed between frames.
fn equipment_result(
    deadline: bool, selected: &mut bool,
    held: impl Fn() -> bool, equip: impl FnOnce() -> bool,
) -> Option<&'static str> {
    if held() { return Some("Equipment selected."); }
    let just_selected = !*selected && equip();
    *selected |= just_selected;
    if !deadline { return None; }
    Some(if just_selected && held() {
        "Equipment selected."
    } else if *selected {
        "Couldn't confirm it was selected. Try choosing it again."
    } else {
        "Couldn't confirm delivery. You may already carry too many of that kind."
    })
}

#[test]
fn equipment_deadline_observes_the_last_frame() {
    let mut selected = false;
    assert_eq!(equipment_result(false, &mut selected, || false, || true), None);
    assert_eq!(equipment_result(true, &mut selected, || true, || panic!()), Some("Equipment selected."));
    assert!(equipment_result(true, &mut selected, || false, || panic!()).unwrap().contains("selected"));
    let arrived = std::cell::Cell::new(false);
    assert_eq!(equipment_result(true, &mut false, || arrived.get(), || {
        arrived.set(true);
        true
    }), Some("Equipment selected."));
    assert!(equipment_result(true, &mut false, || false, || false).unwrap().contains("may already"));
}

/// What `weapon_step` does with a weapon: by default it gives it (when not
/// carried yet) and puts it in the hand, as it always did. `"give"` only gives
/// it; `"select"` only puts one already carried, or bare hands, in the hand.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    GiveAndSelect,
    Give,
    Select,
}

impl Way {
    fn named(how: &str) -> Option<Way> {
        match how {
            "give" => Some(Way::Give),
            "select" => Some(Way::Select),
            _ => None,
        }
    }
}

/// The item for `id`, as [`weapon_grant`] allows it. Bare hands are no
/// grant: only selecting them is let through.
fn weapon_target(
    way: Way, verified: &[&str], extra: &[String], id: &str, known: impl FnOnce(u32) -> Option<bool>,
) -> Result<u64, Option<String>> {
    if way == Way::Select && id.eq_ignore_ascii_case("5595784f") {
        return Ok(UNARMED);
    }
    weapon_grant(verified, extra, id, known)
}

/// A give-only request, between polls: what the hand held before it, when the
/// weapon landed and when it was last put back (times since the request).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct GiveOnly {
    before: u64,
    landed: Option<std::time::Duration>,
    put_back: Option<std::time::Duration>,
    /// A put-back took: the hand was seen back as it was after one.
    undone: bool,
}

/// How long the hand is watched once the weapon has landed. Seen in the game
/// (2026-12-20, first version): a pistol given this way came to hand anyway,
/// with field 10 of the give descriptor ("equip mode") left 0. No value for
/// that field is known, so what was held is put back, as `wear_carried`
/// does for copies.
const GIVE_SETTLE: std::time::Duration = std::time::Duration::from_millis(1000);
/// The least time between two put-backs, so a draw already under way is not
/// asked over and over every frame.
const PUT_BACK_EVERY: std::time::Duration = std::time::Duration::from_millis(300);

/// Give only: asked once, and only when not carried yet. If the game draws it
/// anyway, what was in the hand (a weapon, or bare hands) is put back, until
/// the hand has stayed as it was for [`GIVE_SETTLE`] after it landed.
/// `hand` is the weapon in the hand, 0 or bare hands for none.
///
/// Only the game's own draw is undone: the first time the hand turns to
/// `item`, until a put-back takes. After that, `item` in the hand is the
/// player picking it from the wheel, and anything else in the hand is the
/// player's own switch: either ends it, and the hand is left alone.
#[allow(clippy::too_many_arguments)]
fn given_result(
    at: std::time::Duration, deadline: bool, first: bool, s: &mut GiveOnly, item: u64,
    has: impl Fn() -> bool, hand: impl Fn() -> u64, give: impl FnOnce(), put_back: impl FnOnce(u64),
) -> Option<&'static str> {
    let hand = || match hand() { 0 => UNARMED, w => w };
    if first {
        if has() { return Some("Already carried."); }
        s.before = hand();
        give();
        return None;
    }
    if !has() {
        return deadline.then_some("Couldn't confirm delivery. You may already carry too many of that kind.");
    }
    let landed = *s.landed.get_or_insert(at);
    let now = hand();
    if now == s.before {
        s.undone |= s.put_back.is_some();
        return (deadline || at.saturating_sub(landed) >= GIVE_SETTLE).then_some("Equipment given.");
    }
    if now != item || s.undone {
        // The player's own choice: theirs to keep.
        return Some("Equipment given.");
    }
    if deadline { return Some("Equipment given. Couldn't put back what you held."); }
    if s.put_back.is_none_or(|t| at.saturating_sub(t) >= PUT_BACK_EVERY) {
        s.put_back = Some(at);
        put_back(s.before);
    }
    None
}

/// Select only: a weapon already carried, or bare hands. Never gives one.
/// `select` asks the game once and says whether the player has the weapon.
fn selected_result(
    deadline: bool, asked: &mut bool, hands: bool, held: impl Fn() -> bool, select: impl FnOnce() -> bool,
) -> Option<&'static str> {
    let done = if hands { "Weapon put away." } else { "Equipment selected." };
    if held() { return Some(done); }
    if !*asked {
        if !select() { return Some("You don't carry that."); }
        *asked = true;
    }
    if !deadline { return None; }
    Some(if held() { done } else { "Couldn't confirm it was selected. Try choosing it again." })
}

#[test]
fn a_way_is_give_or_select_and_bare_hands_are_only_selected() {
    assert_eq!(Way::named("give"), Some(Way::Give));
    assert_eq!(Way::named("select"), Some(Way::Select));
    for bad in ["", "Give", "both", "hold"] {
        assert_eq!(Way::named(bad), None, "{bad:?}");
    }
    let tested = ["362c337e"];
    let asked = |_| panic!("asked");
    // Bare hands are no grant, in any case but selecting them.
    assert_eq!(weapon_target(Way::Select, &tested, &[], "5595784f", asked), Ok(UNARMED));
    assert_eq!(weapon_target(Way::Select, &tested, &[], "5595784F", asked), Ok(UNARMED));
    assert_eq!(weapon_target(Way::GiveAndSelect, &tested, &[], "5595784f", asked), Err(None));
    assert_eq!(weapon_target(Way::Give, &tested, &[], "5595784f", asked), Err(None));
    assert_eq!(weapon_target(Way::Select, &tested, &[], "05595784f", asked), Err(None));
    // Selecting a weapon follows the same list as giving it.
    assert_eq!(weapon_target(Way::Select, &tested, &[], "362c337e", asked), Ok(0x362c_337e));
    assert_eq!(weapon_target(Way::Select, &tested, &[], "a13bcf8e", asked), Err(None));
    assert_eq!(weapon_target(Way::Give, &tested, &[], "362c337e", asked), Ok(0x362c_337e));
}

#[test]
fn giving_only_never_selects_and_never_gives_twice() {
    use std::cell::Cell;
    let ms = std::time::Duration::from_millis;
    let gave = Cell::new(0);
    let give = || gave.set(gave.get() + 1);
    let no_put = |_| panic!("put back");
    const PISTOL: u64 = 0x1b06_d571;
    // Already carried: nothing given.
    let mut s = GiveOnly::default();
    assert_eq!(given_result(ms(0), false, true, &mut s, PISTOL, || true, || 0, give, no_put), Some("Already carried."));
    assert_eq!(gave.get(), 0);
    // Asked once, then polled until it arrives; the hand never moved.
    let mut s = GiveOnly::default();
    assert_eq!(given_result(ms(0), false, true, &mut s, PISTOL, || false, || 0, give, no_put), None);
    assert_eq!(s.before, UNARMED, "an empty hand is bare hands");
    assert_eq!(given_result(ms(16), false, false, &mut s, PISTOL, || false, || 0, give, no_put), None);
    assert_eq!(gave.get(), 1);
    // Landed: watched a while before it is said done.
    assert_eq!(given_result(ms(100), false, false, &mut s, PISTOL, || true, || UNARMED, give, no_put), None);
    assert_eq!(given_result(ms(1099), false, false, &mut s, PISTOL, || true, || UNARMED, give, no_put), None);
    assert_eq!(given_result(ms(1100), false, false, &mut s, PISTOL, || true, || UNARMED, give, no_put), Some("Equipment given."));
    assert_eq!(gave.get(), 1);
    // Never arrives.
    let mut s = GiveOnly::default();
    given_result(ms(0), false, true, &mut s, PISTOL, || false, || 0, || {}, no_put);
    assert!(given_result(ms(3000), true, false, &mut s, PISTOL, || false, || 0, give, no_put).unwrap().contains("may already"));
}

#[test]
fn a_given_weapon_that_comes_to_hand_is_put_back() {
    use std::cell::Cell;
    let ms = std::time::Duration::from_millis;
    const PISTOL: u64 = 0x1b06_d571;
    const KNIFE: u64 = 0x6b99_2eee;
    // Bare hands before: the drawn pistol is put away again, not every frame.
    let put = Cell::new(Vec::new());
    let put_back = |w| { let mut v = put.take(); v.push(w); put.set(v); };
    let mut s = GiveOnly::default();
    assert_eq!(given_result(ms(0), false, true, &mut s, PISTOL, || false, || UNARMED, || {}, |_| panic!()), None);
    assert_eq!(given_result(ms(50), false, false, &mut s, PISTOL, || true, || PISTOL, || {}, put_back), None);
    assert_eq!(given_result(ms(66), false, false, &mut s, PISTOL, || true, || PISTOL, || {}, put_back), None);
    assert_eq!(given_result(ms(350), false, false, &mut s, PISTOL, || true, || PISTOL, || {}, put_back), None);
    assert_eq!(put.take(), vec![UNARMED, UNARMED], "once, then again 300 ms later");
    // Back in hand: the settle time counts from when it landed.
    assert_eq!(given_result(ms(400), false, false, &mut s, PISTOL, || true, || UNARMED, || {}, |_| panic!()), None);
    assert_eq!(given_result(ms(1050), false, false, &mut s, PISTOL, || true, || 0, || {}, |_| panic!()), Some("Equipment given."));
    // A weapon held before goes back in the hand.
    let mut s = GiveOnly::default();
    given_result(ms(0), false, true, &mut s, PISTOL, || false, || KNIFE, || {}, |_| panic!());
    let back = Cell::new(0);
    assert_eq!(given_result(ms(30), false, false, &mut s, PISTOL, || true, || PISTOL, || {}, |w| back.set(w)), None);
    assert_eq!(back.get(), KNIFE);
    // Drawn late, after landing: still put back within the settle time.
    let mut s = GiveOnly::default();
    given_result(ms(0), false, true, &mut s, PISTOL, || false, || UNARMED, || {}, |_| panic!());
    assert_eq!(given_result(ms(30), false, false, &mut s, PISTOL, || true, || UNARMED, || {}, |_| panic!()), None);
    let back = Cell::new(0);
    assert_eq!(given_result(ms(600), false, false, &mut s, PISTOL, || true, || PISTOL, || {}, |w| back.set(w)), None);
    assert_eq!(back.get(), UNARMED);
    // Still in the hand at the deadline: given, and said.
    assert_eq!(
        given_result(ms(3000), true, false, &mut s, PISTOL, || true, || PISTOL, || {}, |_| panic!()),
        Some("Equipment given. Couldn't put back what you held."),
    );
}

#[test]
fn the_players_own_switch_is_not_put_back() {
    let ms = std::time::Duration::from_millis;
    const PISTOL: u64 = 0x1b06_d571;
    const KNIFE: u64 = 0x6b99_2eee;
    const BAT: u64 = 0x29e4_8687;
    let no_put = |_| panic!("put back");
    let start = |before| {
        let mut s = GiveOnly::default();
        given_result(ms(0), false, true, &mut s, PISTOL, || false, || before, || {}, no_put);
        s
    };
    // Holding a knife, they switch to a bat: left as it is, at once.
    let mut s = start(KNIFE);
    assert_eq!(given_result(ms(40), false, false, &mut s, PISTOL, || true, || BAT, || {}, no_put), Some("Equipment given."));
    // The game draws the pistol and it is put away; then they pick it from
    // the wheel: it stays in their hand.
    let mut s = start(UNARMED);
    let put = std::cell::Cell::new(0);
    assert_eq!(given_result(ms(40), false, false, &mut s, PISTOL, || true, || PISTOL, || {}, |w| put.set(w)), None);
    assert_eq!(put.get(), UNARMED);
    assert_eq!(given_result(ms(200), false, false, &mut s, PISTOL, || true, || UNARMED, || {}, no_put), None);
    assert_eq!(given_result(ms(500), false, false, &mut s, PISTOL, || true, || PISTOL, || {}, no_put), Some("Equipment given."));
    // Put away, then they switch to something else: theirs too.
    let mut s = start(UNARMED);
    given_result(ms(40), false, false, &mut s, PISTOL, || true, || PISTOL, || {}, |_| {});
    given_result(ms(200), false, false, &mut s, PISTOL, || true, || UNARMED, || {}, no_put);
    assert_eq!(given_result(ms(300), false, false, &mut s, PISTOL, || true, || KNIFE, || {}, no_put), Some("Equipment given."));
}

#[test]
fn selecting_only_needs_the_weapon_carried() {
    // Not carried: said at once, nothing given (select never gives).
    let mut asked = false;
    assert_eq!(selected_result(false, &mut asked, false, || false, || false), Some("You don't carry that."));
    // Carried: asked once, then polled until it is in the hand.
    let mut asked = false;
    let calls = std::cell::Cell::new(0);
    let select = || { calls.set(calls.get() + 1); true };
    assert_eq!(selected_result(false, &mut asked, false, || false, select), None);
    assert_eq!(selected_result(false, &mut asked, false, || false, || panic!("asked twice")), None);
    assert_eq!(selected_result(false, &mut asked, false, || true, || panic!()), Some("Equipment selected."));
    assert!(selected_result(true, &mut asked, false, || false, || panic!()).unwrap().contains("Couldn't confirm"));
    assert_eq!(calls.get(), 1);
    // Bare hands, already empty or emptied.
    assert_eq!(selected_result(false, &mut false, true, || true, || panic!()), Some("Weapon put away."));
    assert_eq!(selected_result(true, &mut true, true, || true, || panic!()), Some("Weapon put away."));
}

pub(crate) fn live_ped(m: &Mod) -> Option<larp_mod_api::Guid> {
    game::player_ped(m).filter(|p| !crate::story::must_switch(m,false)
        && !crate::combat::dead() && crate::tp::alive(m,*p))
}

impl Runtime {
    fn check_intent(&mut self, live: Option<larp_mod_api::Guid>) {
        if !self.intent.as_ref().is_some_and(|(_,_,at,p)| Some(*p) == live && at.elapsed().as_secs() < 2) {
            self.intent = None; self.visit = None;
        }
    }

    fn movement(&mut self, args: Vec<Json>) {
        let Ok((op,code,stamp,id,anchors)) =
            serde_json::from_value::<(String,String,u32,u32,[Option<(u32,u32)>;3])>(Json::Array(args)) else { return };
        if matches!(op.as_str(),"goto" | "bring") && self.intent.take().is_some_and(|(target,expected,_,_)|
            target == id && expected == code && (op == "goto") == code.is_empty()) {
            self.visit = Some((id,stamp,anchors,None));
        }
        // A request, not an arrival. The visit checks readiness and safety.
        if op == "summon" && code.is_empty() {
            self.visit = Some((id, stamp, anchors,None));
        }
        // Separate operation: old clients ignore it rather than stack at one point.
        if op == "summon_group" && let Some(spot) = group_spot(&code) {
            self.visit = Some((id, stamp, anchors,Some(spot)));
        }
    }

    fn change_server(&mut self) {
        self.check_intent(None);
        self.queue.clear();
        let _ = drain_local_wanted();
        // No page keeps another server's locally approved destinations while
        // the old resources wait for the switch tick to stop.
        crate::nui_net::set_server(None);
        self.changing_server = true;
    }

    fn finish_change(&mut self, mut stop: impl FnMut(&mut Self, &str)) -> bool {
        if !std::mem::take(&mut self.changing_server) { return false; }
        for name in self.names() {
            stop(self, &name);
        }
        self.wanted.clear();
        self.wanted_at.clear();
        self.held.clear();
        self.forget_areas();
        crate::part_pictures::new_server();
        // Stop handlers and commands queued before the switch belong to
        // the previous server. Keep the incoming receiver's events.
        let mut s = self.shared.borrow_mut();
        s.out.clear();
        s.typed.clear();
        // The previous server's player data, private values included: the
        // next server's resources must never read it. The old receiver's
        // disconnect event is dropped on a switch, so it can't do this.
        s.player_data.clear();
        s.entity_data.clear();
        crate::attached::clear();
        crate::car_lock::forget();
        crate::fuel::forget();
        crate::plate::forget();
        true
    }

    fn event(&mut self, m: &Mod, client: Option<&Client>, e: Event) {
        match e {
            Event::Connected { .. } => self.check_intent(None),
            Event::Disconnected(_) | Event::Refused(_) => {
                self.check_intent(None);
                self.server = None;
                crate::nui_net::set_server(None);
                self.shared.borrow_mut().player_data.clear();
                self.shared.borrow_mut().entity_data.clear();
                crate::attached::clear();
                crate::car_lock::forget();
                crate::fuel::forget();
                crate::plate::forget();
                // An ended connection ends its resources.
                for n in self.names() {
                    self.stop_one(m, &n, false);
                }
                self.wanted.clear();
                self.wanted_at.clear();
                self.held.clear();
                self.forget_areas();
                let _ = drain_local_wanted();
                crate::map_objects::clear(m);
                crate::map_parts::clear(m);
                // The flags written stay on cars the world keeps: put back by each
                // copy's handle now, not through the shared ids this leave clears.
                crate::car_emergency::let_go_all(m, &mut self.emergency);
                #[cfg(windows)]
                crate::own_models::release(None);
            }
            // A welcome names every resource that runs; it comes before the
            // client's Connected, so that one changes nothing here.
            Event::Resources(list) => {
                self.server = client.and_then(|c| c.with_view(|v| v.server.clone()));
                crate::nui_net::set_server(self.server.as_deref());
                let names: Vec<String> =
                    self.names().into_iter().filter(|n| !list.iter().any(|r| r.name == *n)).collect();
                for n in names {
                    self.stop(m, &n);
                }
                self.wanted.clear();
                self.wanted_at.clear();
                // Those held come again from the cache, and wait again.
                self.held.clear();
                // Area resources still near stay; the rest are chosen again.
                self.areas.clear();
                self.area_running.retain(|n| list.iter().any(|r| &r.name == n && crate::area_reach::area_of(r).is_some()));
                self.area_at = None;
                self.areas_new = Some(std::time::Instant::now());
                for r in list {
                    self.want(m, client, r);
                }
            }
            Event::Started(r) => self.want(m, client, r),
            Event::Stopped(name) => {
                self.wanted.remove(&name);
                self.wanted_at.remove(&name);
                self.areas.remove(&name);
                crate::area_reach::forget_far(&name);
                self.area_running.remove(&name);
                self.stop(m, &name);
            }
            Event::Bundle(b) if b.name.starts_with(larp_net::server::PICTURE) => {
                let digest = b.name[larp_net::server::PICTURE.len()..].to_owned();
                if crate::part_pictures::asked(&digest) && self.disk(m).is_some() {
                    let chosen = self.chosen_hashes();
                    if let Some(d) = &self.disk {
                        let _ = d.tx.send(DiskJob::PictureArrived(digest, b, chosen));
                    }
                }
            }
            Event::Bundle(b) => {
                if self.wanted.get(&b.name) != Some(&b.hash) {
                    m.log(&format!("resources: {} came unasked (or changed since); dropped", b.name));
                    return;
                }
                // An area part's files are checked and kept on the disk thread, and run when back.
                if self.areas.contains_key(&b.name) && self.disk(m).is_some() {
                    self.wanted.remove(&b.name);
                    self.wanted_at.remove(&b.name);
                    self.area_asks.came(&b.name, std::time::Instant::now());
                    let chosen = self.chosen_hashes();
                    if let Some(d) = &self.disk {
                        let _ = d.tx.send(DiskJob::Arrived(b, chosen));
                    }
                    return;
                }
                if !b.is_whole() {
                    self.wanted.remove(&b.name);
                    self.wanted_at.remove(&b.name);
                    say(m, &format!("resource {}: its files don't match their hash; not run", b.name), Tone::Warn);
                    return;
                }
                self.wanted.remove(&b.name);
                self.wanted_at.remove(&b.name);
                self.area_asks.came(&b.name, std::time::Instant::now());
                self.asks.came(&b.name, std::time::Instant::now());
                // The chosen area resources' files are never what the cache lets go of.
                let chosen: std::collections::HashSet<String> = self.area_running.iter()
                    .filter_map(|n| self.areas.get(n).map(|(r, _)| r.hash.clone()))
                    .chain(self.wanted.values().cloned())
                    .collect();
                keep(m, &b, &chosen);
                self.hold(m, b);
            }
            // The server's own: resources read it with `player_data.get`.
            Event::Script { name, args } if name == crate::player_data::EVENT => {
                let changes = self.shared.borrow_mut().player_data.apply(&args);
                for (id, key, value) in changes {
                    self.fire_all(m, "player_data", &[Json::from(id), Json::from(key), value]);
                }
            }
            // A change a script here asked for and the server refused.
            Event::Script { name, args } if name == crate::player_data::ANSWER => {
                if let Some((event, args)) = crate::player_data::refused(&args) {
                    self.fire_all(m, event, &args);
                }
            }
            // The same for shared objects: `entity_data.get`.
            Event::Script { name, args } if name == crate::player_data::ENTITY_EVENT => {
                let changes = self.shared.borrow_mut().entity_data.apply(&args);
                for (obj, key, value) in changes {
                    self.fire_all(m, "entity_data", &[Json::from(obj), Json::from(key), value]);
                }
            }
            // The server's own: server-placed map objects (`prop.place` / `prop.remove` / `prop.clear`).
            Event::Script { name, args } if name == crate::map_objects::SERVER_EVENT => {
                if crate::map_objects::supported(m) {
                    crate::map_objects::apply_server_event(m, &args);
                }
                crate::prop_prompts::apply(&args);
            }
            // The server's own: props on players, made by `held`. Only when
            // this connection negotiated them; else it's any resource's event.
            Event::Script { name, args }
                if crate::attached::ours(&name, client.map(|c| c.with_view(|v| v.mod_bits))) =>
            {
                crate::attached::apply(&args)
            }
            Event::Script { name, args } if name == "moderation:move" => {
                if self.running.contains_key("moderation") { self.movement(args); }
            }
            Event::Script { name, args } => {
                for (rname, r) in &self.running {
                    if r.vm.listens(&name) {
                        for e in r.vm.fire_net(&name, None, &args) {
                            say(m, &format!("[{rname}] {e}"), Tone::Warn);
                        }
                    }
                }
            }
            Event::Notice(text) => {
                say(m, &format!("server: {text}"), Tone::Warn);
                self.fire_all(m, "server_notice", &[Json::from(text)]);
            }
            Event::Joined(p) => self.fire_all(m, "player_joined", &[serde_json::json!({"id": p.id, "name": p.name})]),
            Event::Left(id) => {
                let name = self.shared.borrow().view.as_ref().and_then(|v| v.players.get(&id).map(|p| p.name.clone()));
                self.fire_all(m, "player_left", &[serde_json::json!({"id": id, "name": name})]);
            }
            Event::Died { id, killer, weapon } => {
                let (p, death) = self.death_args(id, killer, weapon);
                self.fire_all(m, "player_died", &[p, death]);
            }
            Event::Respawned(id) => {
                let p = self.player_args(id);
                self.fire_all(m, "player_respawned", &[p]);
            }
            _ => {}
        }
    }

    /// `{id, name}` of a player in view (`name` is nil once they are gone).
    fn player_args(&self, id: u32) -> Json {
        let name = self.shared.borrow().view.as_ref().and_then(|v| v.players.get(&id).map(|p| p.name.clone()));
        serde_json::json!({"id": id, "name": name})
    }

    /// What `player_died` gets: the player, and `{weapon, killer}` (no
    /// `killer` when the game named none).
    fn death_args(&self, id: u32, killer: Option<u32>, weapon: u64) -> (Json, Json) {
        let mut death = serde_json::json!({"weapon": weapon});
        if let Some(k) = killer {
            death["killer"] = Json::from(k);
        }
        (self.player_args(id), death)
    }

    fn fire_all(&self, m: &Mod, event: &str, args: &[Json]) {
        for (name, r) in &self.running {
            for e in r.vm.fire(event, args) {
                say(m, &format!("[{name}] {e}"), Tone::Warn);
            }
        }
    }

    fn fire_local_wanted(&self, m: &Mod, ev: LocalWantedEvent) {
        match ev {
            LocalWantedEvent::Changed { level, previous } => {
                self.fire_all(
                    m,
                    "wanted_changed",
                    &[serde_json::json!({ "level": level, "previous": previous })],
                );
            }
            LocalWantedEvent::Busted { pos, wanted } => {
                self.fire_all(
                    m,
                    "player_busted",
                    &[serde_json::json!({
                        "x": pos[0],
                        "y": pos[1],
                        "z": pos[2],
                        "wanted": wanted,
                    })],
                );
            }
            LocalWantedEvent::Died { killer, weapon, pos } => {
                let mut death = serde_json::json!({ "weapon": weapon });
                if let Some(k) = killer {
                    death["killer"] = Json::from(k);
                }
                if let Some([x, y, z]) = pos {
                    death["x"] = Json::from(x);
                    death["y"] = Json::from(y);
                    death["z"] = Json::from(z);
                }
                self.fire_all(m, "own_died", &[death]);
            }
            LocalWantedEvent::Respawned => self.fire_all(m, "own_respawned", &[]),
            LocalWantedEvent::Down(on) => self.fire_all(m, "own_down", &[Json::from(on)]),
        }
    }

    /// Runs resource `r` from the cache, or asks for it. An area resource only when it is near
    /// ([`Runtime::reach_areas`]).
    fn want(&mut self, m: &Mod, client: Option<&Client>, r: ResourceRef) {
        match crate::area_reach::area_of(&r) {
            Some(area) => {
                // A copy running from before it was an area resource (a restart with
                // `area = true` comes as a start, no stop): it goes, a few a tick, unless
                // the area is chosen and its new files take over.
                if self.runs_any(&r.name)
                    && !self.area_running.contains(&r.name)
                    && !self.area_leaving.contains(&r.name)
                {
                    self.area_leaving.push_back(r.name.clone());
                }
                let was = self.areas.insert(r.name.clone(), (r.clone(), area));
                if was.is_some_and(|(w, _)| w.hash != r.hash) {
                    crate::area_reach::forget_far(&r.name);
                }
                // Chosen again at once; one running now runs its new files, asked for (or taken
                // from the cache) with the others ([`Runtime::reach_areas`]).
                self.area_at = None;
                return;
            }
            None => {
                self.areas.remove(&r.name);
                crate::area_reach::forget_far(&r.name);
                self.area_running.remove(&r.name);
                self.area_bytes.remove(&r.name);
            }
        }
        self.fetch_or_start(m, client, r);
    }

    /// Forgets every area resource (the connection ended, or the server changed).
    fn forget_areas(&mut self) {
        self.area_leaving.clear();
        self.disk_ready.clear();
        self.disk_loading.clear();
        self.areas.clear();
        self.area_running.clear();
        self.area_asks.clear();
        self.asks.clear();
        self.area_bytes.clear();
        self.area_short = None;
        self.area_at = None;
    }

    /// The disk thread, started on first use.
    fn disk(&mut self, m: &Mod) -> Option<&Disk> {
        if self.disk.is_none() {
            self.disk = Disk::new(m.data_dir());
        }
        self.disk.as_ref()
    }

    /// The files of the chosen area resources and those asked for: never what the cache lets go of.
    fn chosen_hashes(&self) -> std::collections::HashSet<String> {
        self.area_running.iter()
            .filter_map(|n| self.areas.get(n).map(|(r, _)| r.hash.clone()))
            .chain(self.wanted.values().cloned())
            .collect()
    }

    /// Takes what the disk thread answered, and starts at most one area part a tick: each is a
    /// few milliseconds of the game's thread (its scripts' machine, its maps, its models).
    fn disk_done(&mut self, m: &Mod, client: &Client) {
        let answers: Vec<DiskDone> = self.disk.as_ref().map(|d| d.rx.try_iter().collect()).unwrap_or_default();
        for a in answers {
            match a {
                DiskDone::Loaded(r, b) => {
                    self.disk_loading.remove(&r.name);
                    if !self.still_chosen(&r) {
                        continue;
                    }
                    match b {
                        Some(b) => self.disk_ready.push_back(*b),
                        None => {
                            self.wanted.insert(r.name.clone(), r.hash.clone());
                            self.wanted_at.insert(r.name.clone(), std::time::Instant::now());
                            client.fetch(&r.name);
                        }
                    }
                }
                DiskDone::PictureMissing(d) => {
                    if crate::part_pictures::missing(&d, std::time::Instant::now()) {
                        client.fetch(&format!("{}{d}", larp_net::server::PICTURE));
                    }
                }
                DiskDone::PictureBad(d, why) => {
                    crate::part_pictures::came(&d);
                    m.log(&format!("resources: picture {} can't be worn ({why}): its models stay plain", d.get(..16).unwrap_or(&d)));
                }
                DiskDone::Arrived(Ok(b)) => self.disk_ready.push_back(*b),
                DiskDone::Arrived(Err(name)) => {
                    say(m, &format!("resource {name}: its files don't match their hash; not run"), Tone::Warn);
                }
            }
        }
        // Those left behind: a few a tick, not a whole district's in one frame.
        let mut stopped = 0;
        while stopped < 2 && let Some(n) = self.area_leaving.pop_front() {
            if self.area_running.contains(&n) {
                continue;
            }
            self.area_bytes.remove(&n);
            if self.runs_any(&n) {
                crate::timed(m, "resources/areas/stop", || self.stop(m, &n));
                stopped += 1;
            }
        }
        // The part under the player first, then those they come to first.
        while let Some(b) = crate::area_reach::nearest(&self.disk_ready, |b| &b.bundle.name).and_then(|at| self.disk_ready.remove(at)) {
            let r = self.areas.get(&b.bundle.name).map(|(r, _)| r.clone());
            if r.as_ref().is_some_and(|r| r.hash == b.bundle.hash && self.still_chosen(r)) {
                crate::timed(m, "resources/areas/start", || self.start_come(m, b));
                break;
            }
        }
    }

    /// Looks for, and asks for, the pictures the parts here name without holding them.
    fn ask_pictures(&mut self, m: &Mod, client: &Client) {
        use crate::part_pictures::Next;
        for who in crate::own_models::picture_lenders_run(|name| self.running.contains_key(name)) {
            m.log(&format!("resources: `{who}` doesn't run here: the map parts that wear its pictures show plain grey until it does"));
        }
        for next in crate::part_pictures::due(std::time::Instant::now(), crate::own_models::waits_for_picture) {
            match next {
                Next::Look(d) => if self.disk(m).is_some() && let Some(disk) = &self.disk {
                    let _ = disk.tx.send(DiskJob::Picture(d));
                },
                Next::Ask(d) => client.fetch(&format!("{}{d}", larp_net::server::PICTURE)),
            }
        }
    }

    /// Whether resource `name` runs, with files `hash` ([`Runtime::runs`]) or any.
    fn runs_any(&self, name: &str) -> bool {
        self.running.contains_key(name) || self.parts.contains_key(name)
    }
    fn runs(&self, name: &str, hash: &str) -> bool {
        self.running.get(name).is_some_and(|x| x.hash == hash) || self.parts.get(name).is_some_and(|x| x.hash == hash)
    }
    /// Every running resource, the big map's parts too.
    fn names(&self) -> Vec<String> {
        self.running.keys().chain(self.parts.keys()).cloned().collect()
    }

    /// Whether area resource `r` is still to run here, with these files.
    fn still_chosen(&self, r: &ResourceRef) -> bool {
        self.area_running.contains(&r.name)
            && self.areas.get(&r.name).is_some_and(|(x, _)| x.hash == r.hash)
            && !self.runs(&r.name, &r.hash)
    }

    /// Resources that run wherever the player is and are still to start here.
    fn others_coming(&self) -> usize {
        self.wanted.keys().filter(|n| !self.areas.contains_key(*n)).count() + self.held.len()
    }

    /// While the player is on the way to a place on the server's map: how many resources are
    /// still to start there.
    fn tell_loading(&self) {
        let Some(at) = crate::world_map::heading_to() else { return };
        crate::world_map::scripts(self.others_coming());
        // Not before the areas were chosen for that place.
        if !self.areas.is_empty() && (self.area_to != Some(at) || self.area_at.is_none()) {
            return;
        }
        let areas = self.area_running.iter().filter(|n| {
            self.areas.get(*n).is_some_and(|(r, a)| a.distance([at[0], at[1]]) <= crate::world_map::near()
                && !self.runs(n, &r.hash))
        }).count();
        crate::world_map::loading(at, areas + self.others_coming());
    }

    /// Runs the area resources near the player and stops those it left ([`crate::area_reach`]).
    fn reach_areas(&mut self, m: &Mod, client: &Client) {
        if self.areas.is_empty() && self.area_running.is_empty() {
            return;
        }
        // On the way to a place on the server's map: what is there, not where the player is yet.
        let to = crate::world_map::heading_to();
        if to != self.area_to {
            (self.area_to, self.area_at) = (to, None);
        }
        // Just joined: another resource still coming may say where players arrive.
        if self.areas_new.is_some_and(|t| to.is_none() && self.others_coming() > 0 && t.elapsed() < AREAS_WAIT) {
            return;
        }
        self.areas_new = None;
        // Not on the way to a place on the server's map: there the player only waits.
        let (way, every) = if to.is_some() { ([0.0; 2], crate::area_reach::EVERY_HELD) } else {
            crate::area_reach::way(crate::world::player_motion(m).map_or([0.0; 2], |v| [v.x, v.y]))
        };
        if self.area_at.is_some_and(|t| t.elapsed() < every) {
            return;
        }
        crate::own_models::hurry(to.is_some() || way != [0.0; 2]);
        self.area_at = Some(std::time::Instant::now());
        let at = to.map(|p| [p[0], p[1]])
            .or_else(|| larp_mod_api::game::player_ped(m).and_then(|p| larp_mod_api::game::coords(m, p)).map(|v| [v.x, v.y]));
        if let Some(at) = at {
            crate::area_reach::note_distances(self.areas.iter().map(|(n, (_, a))| (n, a)), at, way);
        }
        use crate::area_reach::Cost;
        // What each costs: the server's word, or what it really took here once it ran (the
        // larger, so an older server's areas are counted too).
        let areas: BTreeMap<String, (sixm_script::content::Area, Cost)> = self.areas.iter()
            .map(|(n, (r, a))| {
                let took = Cost { keys: crate::own_models::keys_of(n), bytes: self.area_bytes.get(n).copied().unwrap_or(0), pictures: 0 };
                (n.clone(), (*a, Cost::of(r).unwrap_or_default().max(took)))
            })
            .collect();
        // What the running ones hold now counts back in: the game's free room is what is left.
        // Pictures are the server's word, credited only for one that has loaded (its files in,
        // its models declared), and no more than the records really made (own_models).
        let held = self.area_running.iter().fold(Cost::default(), |h, n| {
            let keys = crate::own_models::keys_of(n);
            let bytes = self.area_bytes.get(n).copied();
            let said = self.areas.get(n).and_then(|(r, _)| Cost::of(r));
            h.plus(Cost::held(keys, bytes.unwrap_or(0), said, bytes.is_some() && keys > 0))
        });
        let mut budget = crate::own_models::area_budget(held);
        // Those waiting for their turn to stop give theirs back too.
        budget.returning += self.area_leaving.iter().filter(|n| !self.area_running.contains(*n))
            .map(|n| crate::own_models::keys_of(n)).sum::<u64>();
        if let Some(note) = crate::memory_room::note() { m.log(&note); }
        let choice = crate::area_reach::choose(&areas, &self.area_running, at, way, budget);
        let choice = crate::area_reach::keep_around(choice, &areas, &self.area_running, &crate::world_map::been(), budget);
        let chosen = choice.chosen;
        crate::own_models::need_keys(budget.returning != 0
            && (choice.short.is_some_and(|(l, _)| l == crate::area_reach::Limit::Keys)
                || budget.short_of_keys(chosen.iter().filter_map(|n| areas.get(n)).map(|(_, c)| c))));
        if let Some((limit, left)) = choice.short {
            if self.area_short != Some(limit) {
                m.log(&format!("resources: {left} area part(s) within reach left out, farthest first: limit reached: {} \
                    (room: {} keys, {} MiB, {} pictures)", limit.text(),
                    budget.keys.map_or("?".into(), |n| n.to_string()), budget.bytes.map_or("?".into(), |n| (n >> 20).to_string()),
                    budget.pictures.map_or("?".into(), |n| n.to_string())));
            }
        }
        self.area_short = choice.short.map(|(l, _)| l);
        if chosen != self.area_running || self.area_said.is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(30)) {
            self.area_said = Some(std::time::Instant::now());
            let nearest = at.and_then(|p| self.areas.values().map(|(_, a)| a.distance(p)).min_by(f32::total_cmp));
            m.log(&format!("resources: areas {} known, {} running, {} chosen; player {:?}, nearest {:?} m; room {} keys (and {} on their way back), {} MiB",
                self.areas.len(), self.area_running.len(), chosen.len(), at.map(|p| [p[0].round(), p[1].round()]),
                nearest.map(f32::round), budget.keys.map_or("?".into(), |n| n.to_string()), budget.returning,
                budget.bytes.map_or("?".into(), |n| (n >> 20).to_string())));
        }
        let gone: Vec<String> = self.area_running.difference(&chosen).cloned().collect();
        let new: Vec<String> = chosen.difference(&self.area_running).cloned().collect();
        self.area_running = chosen;
        for n in gone {
            self.wanted.remove(&n);
            self.wanted_at.remove(&n);
            if !self.area_leaving.contains(&n) {
                self.area_leaving.push_back(n);
            }
        }
        if !new.is_empty() {
            m.log(&format!("resources: {} area part(s) near: {}", new.len(), new.join(", ")));
        }
        // The chosen ones not running with their files, nearest first: taken from the cache or
        // asked for a few at a time, and asked for again while chosen if an ask looks lost.
        // Not those on the disk thread or ready to start.
        let mut missing: Vec<(f32, String)> = self.area_running.iter()
            .filter_map(|n| {
                let (r, a) = self.areas.get(n)?;
                (!self.runs(n, &r.hash) && !self.disk_loading.contains(n)
                    && !self.disk_ready.iter().any(|b| &b.bundle.name == n && b.bundle.hash == r.hash))
                    .then(|| (at.map_or(0.0, |p| crate::area_reach::rank(a, p, way)), n.clone()))
            })
            .collect();
        missing.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let missing: Vec<String> = missing.into_iter().map(|(_, n)| n).collect();
        for n in self.area_asks.due(&missing, self.disk_loading.len(), std::time::Instant::now()) {
            if let Some((r, _)) = self.areas.get(&n).cloned() {
                if self.runs(&r.name, &r.hash) {
                    continue;
                }
                // From the cache on the disk thread; asked of the server if it isn't there.
                if self.disk(m).is_some() {
                    self.disk_loading.insert(r.name.clone());
                    if let Some(d) = &self.disk {
                        let _ = d.tx.send(DiskJob::Load(r));
                    }
                } else {
                    self.fetch_or_start(m, Some(client), r);
                }
            }
        }
    }

    /// Runs resource `r` from the cache, or asks for it.
    fn fetch_or_start(&mut self, m: &Mod, client: Option<&Client>, r: ResourceRef) {
        if self.runs(&r.name, &r.hash)
            || self
                .held
                .iter()
                .any(|(b, ..)| b.name == r.name && b.hash == r.hash)
        {
            return;
        }
        match cached(m, &r) {
            Some(b) => self.hold(m, b),
            None => {
                self.wanted.insert(r.name.clone(), r.hash.clone());
                self.wanted_at.insert(r.name.clone(), std::time::Instant::now());
                if !self.areas.contains_key(&r.name) {
                    // With the others, a few at a time ([`Runtime::ask_wanted`]).
                    self.asks.forget(&r.name);
                } else if let Some(c) = client {
                    c.fetch(&r.name);
                }
            }
        }
    }

    /// Asks for the wanted resources that are not area resources, in the order they became
    /// wanted, and again for one whose ask looks lost: the server drops asks past its room.
    fn ask_wanted(&mut self, client: &Client) {
        let mut missing: Vec<(std::time::Instant, String)> = self.wanted_at.iter()
            .filter(|(n, _)| !self.areas.contains_key(*n))
            .map(|(n, at)| (*at, n.clone()))
            .collect();
        missing.sort();
        let missing: Vec<String> = missing.into_iter().map(|(_, n)| n).collect();
        for n in self.asks.due(&missing, 0, std::time::Instant::now()) {
            client.fetch(&n);
        }
    }

    fn stop(&mut self, m: &Mod, name: &str) {
        self.stop_one(m, name, true);
    }

    fn stop_one(&mut self, m: &Mod, name: &str, broadcast: bool) {
        self.held.retain(|(b, ..)| b.name != name);
        // Its map objects and hides go at the next looks, even for a resource with only map files.
        crate::map_objects::clear_prop_offsets(m, name);
        crate::map_objects::release(name);
        crate::map_lights::release(name);
        crate::world_map::release(m, name);
        crate::roads::release(name);
        crate::minimap::release(name);
        crate::stream_sounds::release(name);
        crate::map_parts::script_release(m, name);
        #[cfg(windows)]
        crate::own_models::release(Some(name));
        if name == "moderation" { self.check_intent(None); }
        self.timing.remove(name);
        if self.parts.remove(name).is_some() {
            // No scripts: nothing else is its.
            self.calls.withdraw(name);
            if broadcast { self.tell_stopping(m, name); }
            return;
        }
        let Some(r) = self.running.remove(name) else { return };
        // Not called from here on, not even by its own `resource_stopping`.
        self.calls.withdraw(name);
        self.refresh_commands();
        if name == larp_net::server::VOICE_RESOURCE {
            VOICE_RUNNING.store(false, std::sync::atomic::Ordering::Release);
            VOICE_WIDEBAND.store(false, std::sync::atomic::Ordering::Release);
        }
        for e in end_scripts(&r.vm, name) {
            say(m, &format!("[{name}] {e}"), Tone::Warn);
        }
        // A last handler can hide more parts. Free those slots before notifying the others.
        crate::map_parts::script_release(m, name);
        if broadcast { self.tell_stopping(m, name); }
        // The game's map parts it alone showed are hidden again: after its
        // last handlers ran, so one its `resource_stopping` loaded goes too.
        drop(r);
        release_map_parts(m, name);
        // Its Discord words go with it (after its last handlers ran).
        crate::discord::forget(name);
        // A move it asked for that has not started goes with it.
        crate::tp::drop_asked(name);
        let mut s = self.shared.borrow_mut();
        crate::game_picture::screen_page_off(name);
        crate::game_picture::photo_drop(name);
        if !(name.eq_ignore_ascii_case(crate::directory::OWNER) || name.eq_ignore_ascii_case(crate::console_ui::OWNER)) {
            crate::nui::unmount(name);
            crate::nui_net::remove(name);
        }
        // The chat's admin tags go with it: none stays on a nameplate.
        if name == crate::chat_ids::RESOURCE {
            crate::nameplates::clear_tags();
        }
        if name == crate::playerblips::RESOURCE {
            s.player_blips = false;
            self.player_blips.retire(m);
        }
        // Its map marks go with it; the next tick takes them off the map.
        s.map_marks.remove(name);
        s.map_numbers.release(name);
        crate::map_icons::release(name);
        // So do the people it placed: those that have stood their time at
        // once, the rest as they come.
        s.release_peds(name);
        self.placed_peds.clear_owner(m, name);

        // So do its labels.
        crate::labels::release(name);

        // And its ground markers: the next tick takes them down.
        s.markers.release(name);
        // And its lights: none is drawn from the next frame.
        s.lights.release(name);
        s.emergency.release(name);
        s.fireproof.release(name);
        // So does its hold on the respawn and any wanted cap it held.
        crate::combat::release_hold(name);
        crate::down::release(name);
        crate::combat::release_wanted_cap(name);
        // And the clothes it put on the player: their own go back.
        crate::outfit::script_release(name);
        // And its paired clips: one playing ends at once.
        crate::pose::pair::forget(&format!("{name}/"));
        // And a seat it asked for that has not landed.
        s.seat.forget(name);

        // And its fade of the screen: after `resource_stopping`, so one asked
        // for there goes too.
        s.fades.release(name);
        // And its car tune: the next tick puts the car's own values back.
        crate::car_tune::release(name);
        // As are its screen effects and filter.
        s.fx.release(name);
        // And the actions it put on things to pick.
        s.targets.borrow_mut().release(name);
        if name == crate::race::RESOURCE {
            s.race_marks.clear();
            s.race_organizers.clear();
            s.race_organizer_words = None;
            s.race_organizer_pressed = None;
            s.race_organizer_states.clear();
            s.race_menu_pressed = None;
            s.race_seat = None;
            s.race_seated = false;
            s.race_ghost = None;
            s.race_ghost_only = None;
            s.race_hold = None;
            s.race_respawn = None;
            s.race_menu.clear();
            crate::list_menu::close(m);
            s.race_prompt = None;
            s.race_focus = None;
            if let Some((h, _)) = self.race_prompt.take() {
                crate::game_prompt::delete(m, h);
            }
            crate::ui::show_race_hud(m, None);
            self.race_marks.clear(m);
            self.race_organizers.clear(m);
            self.race_car.clear(m);
            crate::race::set_lock(None);
        }
        crate::gamemode::release(m, name);
        crate::combat::release_game_spawn(m, name);
        crate::spectator::release(m, name);
        crate::props::release(m, name);
        // The game's people its `peds.hide_area` hid, unless another resource still hides them.
        crate::people_clear::release(m, name);
        if name == "car-tools" { s.car_tool = None; s.repair = None; }
        if name == crate::god::RESOURCE { s.god = None; self.god.clear(m); crate::wanted::cancel(); }
        // What it asked of the character is given back by the next tick.
        s.ped_asks.forget(name);
        // Its notices go with it: one asked for a long time (a tip held
        // while a menu is open) would otherwise stay with nothing to end it.
        s.game_notices.retain(|(owner, ..)| owner != name);
        let posted: Vec<(String, &'static str)> = self.notice_ids.keys().filter(|(owner, _)| owner == name).cloned().collect();
        for key in posted {
            if let (Some(id), Some(kind)) = (self.notice_ids.remove(&key), crate::game_notice::kind(key.1)) {
                crate::game_notice::clear(m, kind, id);
            }
        }
        s.release_input(name);
        let ks: Vec<u32> = s.panels.keys().copied().collect();
        for k in ks {
            s.take(k, name);
        }
        // What it showed goes; another resource's panel there comes back.
        apply_all(m, &mut s);
        drop(s);
        say(m, &format!("resource {name} stopped"), Tone::Dim);
    }

    /// Starts `b` once the resources it depends on that are still coming have started
    /// ([`Runtime::release_held`]), as FiveM starts a resource after its dependencies.
    fn hold(&mut self, m: &Mod, b: Bundle) {
        let deps = dependencies(&b);
        self.held.retain(|(h, ..)| h.name != b.name);
        self.held.push((b, deps, std::time::Instant::now()));
        let (b, deps, _) = self.held.last().unwrap();
        let waits: Vec<&str> = deps
            .iter()
            .map(String::as_str)
            .filter(|d| {
                *d != b.name
                    && (self.wanted.contains_key(*d)
                        || self.held.iter().any(|(h, ..)| h.name == *d))
            })
            .collect();
        if !waits.is_empty() {
            m.log(&format!(
                "resources: {} waits for {} to start",
                b.name,
                waits.join(", ")
            ));
        }
    }

    /// Starts the held resources that need not wait any longer ([`next_held`]).
    fn release_held(&mut self, m: &Mod) {
        while !self.held.is_empty() {
            let wanted = &self.wanted;
            let held: Vec<(&str, &[String], bool)> = self
                .held
                .iter()
                .map(|(b, deps, since)| {
                    (
                        b.name.as_str(),
                        deps.as_slice(),
                        since.elapsed() >= HOLD_MOST,
                    )
                })
                .collect();
            let Some(i) = next_held(&held, |n| wanted.contains_key(n)) else {
                return;
            };
            let (b, _, since) = self.held.remove(i);
            if since.elapsed() >= HOLD_MOST {
                m.log(&format!(
                    "resources: {} waited {} s for its dependencies; started anyway",
                    b.name,
                    HOLD_MOST.as_secs()
                ));
            }
            self.start(m, b);
        }
    }

    /// The other resources' scripts hear that `name` stops.
    fn tell_stopping(&self, m: &Mod, name: &str) {
        let stopped = [Json::from(name)];
        for (other, r) in &self.running {
            for e in r.vm.fire("other_resource_stopping", &stopped) {
                say(m, &format!("[{other}] {e}"), Tone::Warn);
            }
        }
    }

    /// The other resources' scripts hear that `name` runs, within this frame's budget for starts.
    fn tell_started(&mut self, m: &Mod, name: &str) {
        let started = [Json::from(name)];
        let until = *self
            .start_budget
            .get_or_insert_with(|| std::time::Instant::now() + sixm_script::Limits::CLIENT.per_call);
        for (other, r) in &self.running {
            if std::time::Instant::now() >= until {
                break;
            }
            if other != name {
                for e in r.vm.fire_until("other_resource_started", &started, until) {
                    say(m, &format!("[{other}] {e}"), Tone::Warn);
                }
            }
        }
    }

    /// Puts what a started resource's files say of its map in the game.
    fn place(&self, m: &Mod, name: &str, files: &std::sync::Arc<BTreeMap<String, String>>, c: Content) {
        if let Some(e) = &c.refused {
            say(m, &format!("[{name}] maps and models not used: {e}"), Tone::Warn);
        }
        #[cfg(windows)]
        crate::own_models::serve(name, files, c.models, self.areas.contains_key(name));
        #[cfg(not(windows))]
        let _ = c.models;
        crate::map_lights::load(m, name, c.lights);
        crate::minimap::load(m, name, c.minimap);
        crate::map_objects::load(m, name, c.maps);
        crate::roads::load(m, name, files);
    }

    /// Starts an area resource whose files the disk thread checked, and read if it is a part.
    fn start_come(&mut self, m: &Mod, c: Come) {
        match c.content {
            Some(content) if PARTS_ON.load(std::sync::atomic::Ordering::Relaxed) => self.start_part(m, c.bundle, content),
            _ => self.start(m, c.bundle),
        }
    }

    /// Starts a part of a big map ([`Part`]): its files were read off the game's thread.
    fn start_part(&mut self, m: &Mod, b: Bundle, content: Content) {
        let name = b.name.clone();
        if name.eq_ignore_ascii_case(crate::directory::OWNER) || name.eq_ignore_ascii_case(crate::console_ui::OWNER) {
            say(m, &format!("resource {name} not run: Reserved NextM system UI resource name"), Tone::Warn);
            return;
        }
        let began = std::time::Instant::now();
        if self.runs_any(&name) { self.stop(m, &name); }
        self.held.retain(|(b, ..)| b.name != name);
        self.area_bytes.insert(name.clone(), b.size() as u64);
        self.calls.publish_scriptless(&name);
        let (hash, files) = (b.hash, std::sync::Arc::new(b.files));
        self.place(m, &name, &files, content);
        // The files go with their last reader: the models' worker, or here when it has none to read.
        drop(files);
        self.parts.insert(name.clone(), Part { hash, start: began.elapsed() });
        self.tell_started(m, &name);
    }

    fn start(&mut self, m: &Mod, b: Bundle) {
        if b.scripts.is_empty() && self.areas.contains_key(&b.name) && PARTS_ON.load(std::sync::atomic::Ordering::Relaxed) {
            let content = Content::of(&b.files);
            return self.start_part(m, b, content);
        }
        let name = b.name.clone();
        self.stop(m, &name);
        if self.areas.contains_key(&name) {
            self.area_bytes.insert(name.clone(), b.size() as u64);
        }
        // Before its scripts: they may read it, and a teleport of theirs goes to its map.
        crate::world_map::load(m, &name, &b.files, self.areas.contains_key(&name));
        let began = std::time::Instant::now();
        let made = (|| -> Result<Vm, String> {
            let log_m = m.clone();
            let channel = name.clone();
            let vm = Vm::new(&name, Limits::CLIENT, move |l| {
                log_m.log(&l);
                console::line_from(&log_m, &channel, &l, Tone::Text);
            })?;
            vm.join(&self.calls);
            if name.eq_ignore_ascii_case(crate::directory::OWNER) || name.eq_ignore_ascii_case(crate::console_ui::OWNER) {
                return Err("Reserved NextM system UI resource name".into());
            }
            // A map part has nothing that calls any of the rest, and several start a minute on
            // a drive through a big map.
            if b.scripts.is_empty() && self.areas.contains_key(&name) {
                return Ok(vm);
            }
            self.api(m, &vm, &b)?;
            // `car.props` and `car.set_props`, made of `car.*` and `entity_data`.
            vm.load("car_props", sixm_script::CAR_PROPS)?;
            if let Some((page, assets)) = sixm_script::nui::unpack(&b.files, &b.scripts)? {
                let decision = crate::nui_net::request(
                    &m.data_dir(),
                    self.server.as_deref(),
                    &name,
                    sixm_script::nui::net_request_of(&b.files),
                );
                if let Some(disclosure) = decision.disclosure(&name) {
                    say(m, &disclosure, Tone::Warn);
                }
                crate::nui::configure_from(&m.data_dir());
                // Loaded into the shared browser view when first used.
                if let Err(e) = crate::nui::register(&name, &page, assets) {
                    m.log(&format!("resources: [{name}] NUI unavailable: {e}"));
                }
                // Keep the page loaded (true; loads it now) or let it unload when idle (false).
                let owner = name.clone();
                vm.function("", "SetNuiPersistent", move |_, keep: bool| {
                    Ok(crate::nui::set_persistent(&owner, keep).is_ok())
                })?;
                vm.enable_nui_callbacks()?;
                let owner = name.clone();
                vm.function("", "IsNuiReady", move |_, ()| {
                    Ok(crate::nui::page_ready(&owner))
                })?;
                // The page's sites in `[network.pages]`, once the player said yes to
                // FasterMP's own question. The script only has it asked.
                let owner = name.clone();
                let mm = m.clone();
                vm.function("", "RequestNuiNetwork", move |_, ()| {
                    Ok(match crate::nui_net::ask(&mm, &owner) {
                        Ok(()) => (true, None),
                        Err(why) => (false, Some(why)),
                    })
                })?;
                // Hide a page without unloading it, so it doesn't cover the pages below it
                // (each page is a full-window layer; only visible ones are drawn).
                let owner = name.clone();
                vm.function("", "SetNuiVisible", move |_, v: bool| {
                    Ok(crate::nui::visibility(&owner, v).is_ok())
                })?;
                // Place the page in part of the window (fractions 0..1), on top of the others
                // when pinned; SetNuiRect() with no numbers makes it full-window again.
                let owner = name.clone();
                type RectArgs = (
                    Option<f64>,
                    Option<f64>,
                    Option<f64>,
                    Option<f64>,
                    Option<bool>,
                );
                vm.function("", "SetNuiRect", move |_, (l, t, w, h, pinned): RectArgs| {
                    let Ok(rect) = crate::nui::rect_arg([l, t, w, h]) else {
                        return Ok(false);
                    };
                    Ok(crate::nui::rect(&owner, rect, pinned.unwrap_or(false)).is_ok())
                })?;
                let owner = name.clone();
                vm.function("", "IsNuiFocused", move |_, ()| {
                    Ok(crate::nui::owns_focus(&owner))
                })?;
                let owner = name.clone();
                vm.function("", "SendNUIMessage", move |_, v: Value| {
                    let data = sixm_script::nui::message(v)?;
                    Ok(match crate::nui::send(&owner, data) {
                        Ok(()) => (true, None),
                        Err(e) => (false, Some(e)),
                    })
                })?;
                let owner = name.clone();
                vm.function(
                    "",
                    "SetNuiFocus",
                    move |_, (keyboard, cursor): (bool, bool)| {
                        Ok(match crate::nui::focus(&owner, keyboard, cursor) {
                            Ok(()) => (true, None),
                            Err(e) => (false, Some(e)),
                        })
                    },
                )?;
                let owner = name.clone();
                vm.function("", "SetNuiFocusKeepInput", move |_, keep: bool| {
                    Ok(match crate::nui::keep_input(&owner, keep) {
                        Ok(()) => (true, None),
                        Err(e) => (false, Some(e)),
                    })
                })?;
            }

            let fivem = self.fivem(m, &vm, &b)?;
            for path in &b.scripts {
                let source = b.files.get(path).ok_or_else(|| format!("{path}: not sent"))?;
                if fivem { vm.load_fivem(path, source) } else { vm.load(path, source) }.map_err(|e| format!("{path}: {e}"))?;
            }
            if fivem {
                let missing = vm.fivem_missing(b.scripts.iter().filter_map(|p| b.files.get(p)).map(String::as_str));
                if !missing.is_empty() {
                    m.log(&format!("resources: [{name}] uses what sixm doesn't have: {}", missing.join(", ")));
                }
            }
            Ok(vm)
        })();
        match made {
            Ok(vm) => {
                // Only now: a resource that failed to start was never callable.
                let vm = Rc::new(vm);
                self.calls.publish(&vm);
                let errors = run_started(&self.shared, &vm);
                for e in errors {
                    say(m, &format!("[{name}] {e}"), Tone::Warn);
                }
                say(m, &format!("resource {name} running ({} scripts)", b.scripts.len()), Tone::Dim);
                let (hash, files) = (b.hash, std::sync::Arc::new(b.files));
                self.place(m, &name, &files, Content::of(&files));
                drop(files);
                let voice = name == larp_net::server::VOICE_RESOURCE;
                self.timing.insert(name.clone(), (sixm_script::Load::new(&vm), began.elapsed(), std::time::Instant::now()));
                self.running.insert(name.clone(), Running { vm, hash });
                if voice { VOICE_RUNNING.store(true, std::sync::atomic::Ordering::Release); }
                self.refresh_commands();
                self.tell_started(m, &name);
            }
            Err(e) => {
                // A script can ask for input, map marks or animations before a
                // later load fails. No running VM means stop() will never release them.
                crate::world_map::release(m, &name);
                crate::gamemode::release(m, &name);
                crate::combat::release_game_spawn(m, &name);
                crate::spectator::release(m, &name);
                crate::props::release(m, &name);
                crate::people_clear::release(m, &name);
                drop_claims(&self.shared, &name);
                // A panel it showed goes; another resource's there comes back.
                apply_all(m, &mut self.shared.borrow_mut());
                // And the map parts a script loaded before a later one failed.
                crate::map_parts::script_release(m, &name);
                release_map_parts(m, &name);
                if !(name.eq_ignore_ascii_case(crate::directory::OWNER) || name.eq_ignore_ascii_case(crate::console_ui::OWNER)) {
                    crate::nui::unmount(&name);
                    crate::nui_net::remove(&name);
                }
                say(m, &format!("resource {name} not run: {e}"), Tone::Warn);
            }
        }
    }

    fn capture_requested(&self) -> bool {
        self.shared.borrow_mut().expire_pages(crate::nui::input_generation);
        console::is_open() || crate::menu::is_open() || crate::nui::captures_game_input()
            || self.shared.borrow().holds_input() || crate::minimap::big_open()
    }

    /// What the player holds, on foot: `None` with nothing in their hands.
    fn drawn(m: &Mod) -> Option<(larp_mod_api::Guid, u64)> {
        let me = game::player_ped(m)?;
        if game::in_any_vehicle(m, me) != Some(false) || crate::combat::dead() { return None; }
        let weapon = crate::world::weapon(m, me);
        let away = m.call(larp_mod_api::natives::_IS_PED_CURRENT_WEAPON_HOLSTERED, &larp_mod_api::Args::new().guid(me))
            .is_some_and(|r| r.bool());
        (weapon != 0 && weapon != crate::world::UNARMED && !away).then_some((me, weapon))
    }

    /// A page open or closed leaves the weapon where it was: out, or away. The
    /// game puts it away when all its controls are off, and takes it out after.
    fn keep_weapon(&mut self, m: &Mod, keep: bool) {
        let now = std::time::Instant::now();
        if keep != self.capturing {
            if keep { self.armed = Self::drawn(m); }
            self.weapon_tries = 0;
            self.weapon_next = Some(now + std::time::Duration::from_millis(350));
        }
        if !keep { self.armed = self.armed.filter(|_| self.weapon_next.is_some_and(|t| now < t + std::time::Duration::from_secs(1))); }
        let Some((me, weapon)) = self.armed else { return };
        if self.weapon_next.is_some_and(|t| now < t) || self.weapon_tries >= 3 { return; }
        self.weapon_next = Some(now + std::time::Duration::from_millis(600));
        if game::player_ped(m) != Some(me) { self.armed = None; return; }
        // Taken away or put away by the bag itself (its "Use"): that stays.
        let same = crate::world::weapon(m, me) == weapon;
        if same && Self::drawn(m).is_none() && game::in_any_vehicle(m, me) == Some(false) {
            self.weapon_tries += 1;
            crate::world::equip(m, me, weapon, false);
        }
    }

    fn capture(&mut self, m: &Mod, keep: bool) {
        self.keep_weapon(m, keep);
        if keep != self.capturing {
            m.capture_input(keep);
            // Where the runner's capture does not keep the input from the
            // game (the stock runner with sixm_host), this does.
            crate::game_input::set_blocked(keep);
            if let Some(note) = crate::game_input::take_note() {
                for line in note.lines() { m.log(line); }
            }
            self.capturing = keep;
        }
        if keep && self.armed.is_some() {
            // With a weapon out, one by one what a page must not let through: all at once puts it away.
            for name in ARMED_BLOCKS {
                let Some(action) = crate::control_actions::action(name) else { continue };
                let args = larp_mod_api::Args::new().int(crate::control_actions::PLAYER).int(action as i32).bool(false);
                let _ = m.call(larp_mod_api::natives::DISABLE_CONTROL_ACTION, &args);
            }
            self.engine_gate = None;
        } else if keep {
            // Americas DISABLE_ALL_CONTROL_ACTIONS (EF835089D65467A5):
            // title+4BC9550 -> +4BED200 -> +37CF030 clears a byte mask
            // (enabled &= 0xff ^ mask). Zero is a no-op, not PLAYER_CONTROL.
            // Do not enable all on exit: other game systems own their controls.
            let gated = m.call(larp_mod_api::natives::DISABLE_ALL_CONTROL_ACTIONS,
                &larp_mod_api::Args::new().int(crate::focus_release::ALL_ACTIONS_MASK)).is_some();
            if self.engine_gate != Some(gated) {
                m.log(if gated { "input: modal engine gate accepted (mask=ff)" } else { "input: modal engine gate UNAVAILABLE; host-only capture may not isolate gameplay" });
                self.engine_gate = Some(gated);
            }
            // The camera's look too (mouse and right stick), as a FiveM page
            // focused with `SetNuiFocus(true, true)` stops it. Asked again
            // every frame the input is held; the game forgets it at the end of
            // the frame, so letting go gives look back with nothing to undo.
            crate::control_actions::keep(m, crate::control_actions::LOOK);
        } else {
            self.engine_gate = None;
        }
    }

    /// Whether the Windows title hook keeps hidden pad buttons from the
    /// title's pad reading (never on Linux).
    fn title_pad_hook(&self) -> bool {
        cfg!(windows) && !self.pad_hook_missing
    }

    /// Disables, for this frame, the game's actions on the D-pad directions
    /// in `buttons` ([`crate::control_actions::pad_actions`]).
    fn keep_pad_actions(&mut self, m: &Mod, buttons: u32) {
        let actions = crate::control_actions::pad_actions(buttons);
        if actions.is_empty() {
            self.pad_actions_taken = None;
            return;
        }
        let mut taken = true;
        for action in actions {
            let args = larp_mod_api::Args::new().int(crate::control_actions::PLAYER).int(action as i32).bool(false);
            taken &= m.call(larp_mod_api::natives::DISABLE_CONTROL_ACTION, &args).is_some();
        }
        if self.pad_actions_taken != Some(taken) {
            m.log(if taken { "input: D-pad kept from the game by its control actions" } else { "input: cannot disable the D-pad's control actions" });
            self.pad_actions_taken = Some(taken);
        }
    }

    /// `input.capture(true, { controls_only = true })`: the game's controls
    /// are off this frame (the same gate and look as a full capture), but no
    /// key is hidden from the host, other modules or sixm's own keys (chat,
    /// console, push to talk, Esc). The `allow` every holder shares is given
    /// back after the gate; `input.block` runs after this and still wins.
    /// Under a full capture (`keep`) the full capture's gate is enough and
    /// nothing is let through.
    fn controls_only(&mut self, m: &Mod, keep: bool) {
        let through = self.shared.borrow().controls_let_through();
        CONTROLS_OFF.store(through.is_some(), std::sync::atomic::Ordering::Relaxed);
        let Some(through) = through else {
            self.controls_only_taken = None;
            return;
        };
        if keep {
            return;
        }
        let gated = m.call(larp_mod_api::natives::DISABLE_ALL_CONTROL_ACTIONS,
            &larp_mod_api::Args::new().int(crate::focus_release::ALL_ACTIONS_MASK)).is_some();
        // The gate does not stop the camera's look on every runner: kept
        // off by its own actions, unless let through.
        for id in crate::control_actions::LOOK.iter().filter_map(|n| crate::control_actions::action(n)) {
            if !through.contains(&id) {
                let args = larp_mod_api::Args::new().int(crate::control_actions::PLAYER).int(id as i32).bool(false);
                m.call(larp_mod_api::natives::DISABLE_CONTROL_ACTION, &args);
            }
        }
        for id in through {
            let args = larp_mod_api::Args::new().int(crate::control_actions::PLAYER).int(id as i32).bool(true);
            m.call(larp_mod_api::natives::ENABLE_CONTROL_ACTION, &args);
        }
        if self.controls_only_taken != Some(gated) {
            m.log(if gated { "input: game controls off (controls only), keys left to everyone" } else { "input: cannot turn the game controls off (controls only)" });
            self.controls_only_taken = Some(gated);
        }
    }

    /// `input.block`: the game forgets a disabled action at the end of the
    /// frame, so every action any resource blocks is disabled again each
    /// frame; nothing is left to undo when the last resource lets go.
    fn block_controls(&mut self, m: &Mod) {
        let blocked = blocked_actions(&self.shared.borrow());
        crate::car_exit::enter_blocked(blocked.contains(&crate::script_markers::joaat("INPUT_ENTER")));
        crate::foot_keys::blocked(&blocked);
        // The game doesn't take a block of the camera's look: the mouse's
        // movement is kept from it instead (`game_input::set_look_held`).
        crate::game_input::set_look_held(holds_look(&blocked));
        if blocked.is_empty() {
            self.block_taken = None;
            return;
        }
        let mut taken = true;
        for action in blocked {
            let args = larp_mod_api::Args::new().int(crate::control_actions::PLAYER).int(action as i32).bool(false);
            taken &= m.call(larp_mod_api::natives::DISABLE_CONTROL_ACTION, &args).is_some();
        }
        if self.block_taken != Some(taken) {
            m.log(if taken { "input: game controls kept from the game" } else { "input: cannot keep game controls from the game" });
            self.block_taken = Some(taken);
        }
    }

    /// Sets sixm's hold on the keys and typed text from the console and the
    /// resources; hands the typed text out.
    fn input(&mut self, m: &Mod, empty_world: bool) {
        let console_open = console::is_open();
        let menu_open = crate::menu::is_open();
        // Drawn with egui, the menu takes the typed text itself.
        let directory_ready = crate::directory::ready() && !crate::menu::drawn_with_egui();
        let menu_text = crate::menu::wants_text() && !directory_ready;
        // FasterMP's own question lies over every page, and none is told a key or click.
        crate::nui::set_suspended(console_open || (menu_open && !directory_ready) || crate::menu::asking());
        let now = std::time::Instant::now();
        // A server's page that holds the input while it shows nothing gives it
        // back by itself (hidden, or it drew nothing at all).
        if let Some((owner, seen)) = crate::nui::release_stale(&mut self.stale_focus, now, !console_open && !menu_open) {
            let why = match seen {
                crate::stuck_input::Seen::Hidden => "hidden",
                _ => "blank",
            };
            m.log(&format!("input: {owner}'s page held the mouse and keys while {why}; given back to the game"));
            crate::stats::event(format!("ev=input_freed how=stale page={why}"));
        }
        // Holding Esc for a second takes the input back from any server screen
        // (a page, or a resource's own hold); a tap still goes to the page.
        let trapped = !console_open
            && !menu_open
            && (crate::nui::captures_game_input() || self.shared.borrow().holds_input());
        if self.esc_hold.tick(now, trapped, crate::keys::down(m, vk::ESCAPE)) {
            crate::nui::release_focus();
            let held = self.shared.borrow_mut().let_go_of_keys();
            m.log(&format!("input: Esc held; mouse and keys taken back from {}", if held.is_empty() { "a page".to_owned() } else { held.join(", ") }));
            crate::stats::event("ev=input_freed how=esc".to_owned());
            crate::ui::notify(m, "Controls back: the server's screen let go of your mouse and keys.", 4000);
        }
        let nui_capture = crate::nui::captures_game_input();
        let (other, text) = {
            // Forced release retires input even if the page is still mounted.
            // The ordinary held-control grace below still applies.
            let mut s = self.shared.borrow_mut();
            s.expire_pages(crate::nui::input_generation);
            (
                console_open || menu_open || nui_capture || s.holds_input() || crate::minimap::big_open(),
                // A box under a menu (`Shared::covered`) types nothing meanwhile.
                console_open || menu_text || (!menu_open && !nui_capture && s.typist().is_some()),
            )
        };
        // The hold ends only once every key is up: the Enter or Esc that
        // closed a box is still down that frame, and the title would take
        // it as a press of its own (Esc opens the pause menu).
        // (At most about two seconds, should a key read as stuck down.)
        let gesture = !other && crate::gestures::choosing();
        let capture = other || gesture || crate::spectator::active();
        let keep = if capture || !self.capturing {
            self.releasing.reset();
            capture
        } else {
            self.releasing.hold(std::time::Instant::now(), held_controls(m))
        };
        let owns_input = !other && (gesture || (keep && gesture_input()));
        GESTURE_INPUT.store(owns_input, std::sync::atomic::Ordering::Relaxed);
        self.capture(m, keep);
        // On Jaxe the stock switcher sees D-pad Right even when its named
        // actions are disabled. Only take the button from native gameplay.
        let block_character_switch = empty_world && !keep && crate::story::free(m)
            && crate::map_visibility::driving_clear();
        let mut hidden = hidden_pad_mask(&self.shared.borrow(), block_character_switch);
        if hidden & PAUSE_BUTTONS != 0 && crate::map_visibility::open() {
            // On the map the menu button would open the pause menu, not leave it: that
            // one stays hidden there. View and B, which do leave it, are the player's.
            let map = crate::map_visibility::which() == Some("map");
            hidden &= if map { !0x0002 } else { !PAUSE_BUTTONS };
        }
        if !self.capturing { hidden |= crate::foot_keys::hidden(); }
        let pressed = {
            let mut s = self.shared.borrow_mut();
            let step = s.pause_press.as_mut().and_then(|p| p.step(std::time::Instant::now(), self.capturing));
            let button = s.pause_press.map_or(0, |p| p.button);
            if step.is_none() { s.pause_press = None; }
            if step == Some(true) { button } else { 0 }
        } | if self.capturing { 0 } else { crate::foot_keys::button() };
        if pressed != self.pause_pressed {
            self.pause_pressed = pressed;
            if let Err(e) = crate::rig::title_hook::show(pressed) {
                m.log(&format!("input: cannot press a button for the game: {e}"));
            }
        }
        if hidden != self.pad_hidden {
            self.pad_hidden = hidden;
            #[cfg(not(windows))]
            let held: Result<(), String> = {
                crate::pengvin::hide_pad(hidden);
                Err("keeping buttons from the game needs the Windows title hook".into())
            };
            #[cfg(windows)]
            let held = crate::rig::title_hook::hide(hidden);
            self.pad_hook_missing = held.is_err();
            if let Err(e) = held {
                if hidden != 0 {
                    m.log(&format!("input: cannot keep gamepad buttons from the game: {e}; {}", PAD_FALLBACK));
                }
            }
        }
        #[cfg(not(windows))]
        let shortcuts = crate::pengvin::shortcut_buttons();
        #[cfg(windows)]
        let shortcuts = 0;
        let by_actions = pad_buttons_by_actions(self.title_pad_hook(), hidden, shortcuts, keep);
        self.keep_pad_actions(m, by_actions);
        self.controls_only(m, keep);
        self.block_controls(m);
        HOLDING.store(other || gesture || (self.capturing && !crate::spectator::active()) || text, std::sync::atomic::Ordering::Relaxed);
        TYPING.store(
            text && !console_open && !menu_text,
            std::sync::atomic::Ordering::Relaxed,
        );
        // They read the typing from the game's window: the helper leaves it there.
        crate::nui::set_typing(console_open || menu_open || text || crate::menu::choosing_keys());
        if text != self.texting {
            // The host will no longer let this mod drain after want_text(false).
            if !text { let _ = m.typed(); }
            m.want_text(text);
            self.texting = text;
        }
        // While sixm holds the input the message hook sees the typing; the
        // host may not, with the key presses kept from everyone.
        let ours = crate::game_input::take_typed();
        let typed: String = if text {
            let host: String = m.typed().into_iter().collect();
            ours.unwrap_or(host)
        } else {
            String::new()
        };
        let wheel = crate::ui::take_wheel_notches();
        {
            // For `input.wheel` and the mouse keys: only the game's own.
            let mut s = self.shared.borrow_mut();
            let front = crate::controller::foreground();
            s.turned = if front { wheel } else { 0 };
            let now = if front { mouse_buttons() } else { 0 };
            // Back in front with a button held: no press edge from the hold.
            s.mouse_was = if front && !s.mouse_front { now } else { s.mouse };
            s.mouse = now;
            s.mouse_front = front;
        }
        if console_open {
            console::typed(m, &typed);
        } else if menu_text {
            crate::menu::typed(&typed);
        }
        let typed = if resource_typing() { with_paste(typed, crate::ui::clipboard) } else { typed };
        self.shared.borrow_mut().feed_text(resource_typing(), &typed, wheel);
    }

    /// Sends what the scripts asked to, and runs their command lines.
    fn flush(&mut self, m: &Mod, client: Option<&Client>) {
        for _ in 0..4 {
            let out: Vec<Out> = std::mem::take(&mut self.shared.borrow_mut().out);
            if out.is_empty() {
                break;
            }
            for o in out {
                match o {
                    Out::Emit(name, args) => {
                        if let Some(c) = client {
                            c.emit(&name, args);
                        }
                    }
                    Out::Command(line) => match client {
                        Some(c) => {
                            let mut words = line.split_whitespace();
                            if let Some(cmd) = words.next().filter(|w| w.eq_ignore_ascii_case("goto") || w.eq_ignore_ascii_case("acceptbring")) {
                                let id = words.next().and_then(|s| s.strip_prefix('#')?.parse::<u32>().ok());
                                let code = if cmd.eq_ignore_ascii_case("goto") { Some("") } else { words.next() };
                                self.intent = id.zip(code).filter(|_| words.next().is_none()
                                    && self.running.contains_key("moderation") && c.joined())
                                    .and_then(|(id,code)| Some((id,code.to_owned(),std::time::Instant::now(),live_ped(m)?)));
                            }
                            c.command(&line)
                        },
                        None => say(m, "not connected", Tone::Warn),
                    },
                    Out::Execute(line) => self.execute(m, &line),
                    Out::Others(from, except, event, args) => {
                        for (name, r) in self.running.iter().filter(|(n, _)| **n != from && Some(n.as_str()) != except.as_deref()) {
                            for e in r.vm.fire(&event, &args) {
                                say(m, &format!("[{name}] {e}"), Tone::Warn);
                            }
                        }
                    }
                }
            }
        }
    }

    /// Keeps the running resources' commands for `commands()`.
    fn refresh_commands(&self) {
        let all = self
            .running
            .iter()
            .flat_map(|(rname, r)| r.vm.commands().into_iter().map(|c| (c, rname.clone())))
            .collect();
        self.shared.borrow_mut().commands = all;
    }

    /// Whether a running resource has its own `/tp`: then it decides what
    /// `/tp` does (the server's rules: to the waypoint, to a player, or an
    /// admin moving others), and `teleport.player` does the rest.
    fn takes_tp(&self) -> bool {
        self.running
            .values()
            .any(|r| r.vm.command_info("tp").is_some())
    }

    /// A command line: a client resource's command, else the server's.
    fn execute(&self, m: &Mod, line: &str) {
        let line = line.trim().trim_start_matches('/');
        let mut words = line.split_whitespace();
        let Some(name) = words.next() else { return };
        let args: Vec<String> = words.map(str::to_owned).collect();
        // sixm's own: client scripts cannot move the player.
        if name.eq_ignore_ascii_case("rebinds") || name.eq_ignore_ascii_case("settings") {
            crate::menu::open_rebinds(m,name.eq_ignore_ascii_case("rebinds"));
            return;
        }
        if name.eq_ignore_ascii_case("tp") && !self.takes_tp() {
            // Not now: the connection is locked while resources run.
            crate::tp::ask(&args.join(" "));
            return;
        }
        let me = self.shared.borrow().me.as_ref().map_or(0, |(id, _)| *id);
        for (rname, r) in &self.running {
            match r.vm.command(name, me, &args, line) {
                None => continue,
                Some(Err(e)) => say(m, &format!("[{rname}] /{name}: {e}"), Tone::Warn),
                Some(Ok(())) => {}
            }
            return;
        }
        self.shared.borrow_mut().out.push(Out::Command(line.to_owned()));
    }

    /// Gives a FiveM resource (the server says it is one) what its scripts
    /// expect. Whether it is one.
    fn fivem(&self, m: &Mod, vm: &Vm, b: &Bundle) -> Result<bool, String> {
        let Some(info) = b.files.get(sixm_script::fivem::INDEX) else { return Ok(false) };
        let info = serde_json::from_str(info).map_err(|_| "its FiveM manifest can't be read")?;
        let (shared, owner) = (self.shared.clone(), b.name.clone());
        vm.function("__fivem", "others", move |lua, (event, args): (String, Variadic<Value>)| {
            shared.borrow_mut().out.push(Out::Others(owner.clone(), None, event, to_json(lua, args)?));
            Ok(())
        })?;
        let (shared, owner) = (self.shared.clone(), b.name.clone());
        vm.function("__fivem", "others_except", move |lua, (except, event, args): (String, String, Variadic<Value>)| {
            shared.borrow_mut().out.push(Out::Others(owner.clone(), Some(except), event, to_json(lua, args)?));
            Ok(())
        })?;
        vm.fivem_kvp(kept_file(&m.data_dir(), self.server.as_deref(), &b.name)?)?;
        let shared = self.shared.clone();
        let view = self.shared.clone();
        crate::fivem::enable(m, vm, &info, move || shared.borrow().me.as_ref().map(|(id, _)| *id), move || view.borrow().view.clone())?;
        Ok(true)
    }

    /// The game's functions for a resource's scripts.
    fn api(&self, m: &Mod, vm: &Vm, b: &Bundle) -> Result<(), String> {
        // `net.time()` and `GetNetworkTime`: the server's clock, once it answered with it.
        sixm_script::net_time::set_source(vm, crate::net::network_time_ms)?;
        register_stamina(vm)?;
        register_hud(vm)?;
        let mm = m.clone();
        vm.function("stamina", "get", move |_, ()| {
            use larp_mod_api::script::ped;
            Ok(game::player_ped(&mm).map_or((None, None), |me| {
                stamina_read(
                    ped::get_ped_stamina(&mm, me),
                    ped::get_ped_max_stamina(&mm, me),
                )
            }))
        })?;
        condition_calls(vm, m)?;
        // Without a usable file (no certificate, no folder, or one it can't
        // read) it still starts, without `store`, and that file is kept.
        if let Err(e) = store_file(&m.data_dir(), self.server.as_deref(), &b.name)
            .and_then(|file| vm.store(file, STORE_MOST))
        {
            m.log(&format!("resources: [{}] no store: {e}", b.name));
        }
        if b.name == "sixm-ipl" {
            let shared = self.shared.clone();
            let connection = shared.clone();
            let game = m.clone();
            crate::ipl_test::bind(
                vm,
                m,
                move || shared.borrow().view.as_deref().is_some_and(crate::net::empty_world)
                    && crate::story::free(&game),
                move || connection.borrow().local_server,
            )?;
        }
        let name = b.name.clone();
        // A named VM can only replace its own page. Only the stock F3 VM
        // sees the directory and queues a fixed, owner-local event.
        let shared = self.shared.clone();
        let owner = name.clone();
        vm.function("ui", "page", move |lua, (arg, rev, id): (Value, Option<u64>, Option<String>)| {
            if owner == "peds" {
                let Value::String(op) = arg else { return Ok(Value::Boolean(false)) };
                let op = op.to_str()?.to_string();
                if let (Some(rev), Some(id)) = (rev, id) {
                    return Ok(Value::Boolean(shared.borrow_mut().menu.pick(op, rev, id)));
                }
                if op == "epoch" { return Ok(Value::Number(shared.borrow().menu.removed as f64)); }
                if op != "list" { return Ok(Value::Nil); }
                let snapshot = Json::Array(shared.borrow().menu.pages.iter().map(|(name,(rev,page))| {
                    serde_json::json!({"owner":name,"rev":rev,"title":page["title"],"rows":page["rows"]})
                }).collect());
                return to_lua(lua, &snapshot);
            }
            if matches!(arg, Value::Nil) {
                shared.borrow_mut().menu.withdraw(&owner);
                return Ok(Value::Boolean(true));
            }
            let Ok(page) = sixm_script::nui::message(arg) else { return Ok(Value::Boolean(false)) };
            Ok(Value::Boolean(shared.borrow_mut().menu.publish(&owner, page)))
        })?;
        vm.function("", "IsTitleOverlayOpen", |_, ()| Ok(crate::map_visibility::open()))?;
        vm.function("", "IsTitleMapOpen", |_, ()| Ok(crate::map_visibility::map_open()))?;
        conceal_api(vm)?;
        // Which families of the F9 console's tools this player may use here
        // (the server's `[console]`): all, from a server that didn't say.
        // The view the tick handed over, never NET (see ped.attach).
        let sh = self.shared.clone();
        vm.function("", "console_access", move |lua, ()| {
            let bits = sh.borrow().view.as_deref().and_then(|v| v.console).unwrap_or(larp_net::proto::console::ALL);
            sixm_script::to_lua(lua, &larp_net::proto::ConsoleAccess::table(bits))
        })?;
        // What the player's Discord shows while here, when the server has its
        // own Discord application (`[discord] app`): words, or nil for ours.
        // The view the tick handed over: never NET, which the tick holds.
        let shared = self.shared.clone();
        let owner = name.clone();
        vm.function("discord", "presence", move |_, words: Value| {
            // Read field by field, within the limits, before anything is
            // converted: a script can't make the game's thread walk a big table.
            let words = match words {
                Value::Nil => None,
                Value::Table(t) => {
                    let mut fields = serde_json::Map::new();
                    for pair in t.pairs::<Value, Value>() {
                        let (k, v) = pair?;
                        if fields.len() == crate::discord::FIELDS {
                            return Err(mlua::Error::runtime(format!(
                                "discord.presence: at most {} fields", crate::discord::FIELDS
                            )));
                        }
                        let (Value::String(k), Value::String(v)) = (k, v) else {
                            return Err(mlua::Error::runtime("discord.presence: names and words are text"));
                        };
                        if k.as_bytes().len() > 16 || v.as_bytes().len() > crate::discord::FIELD_BYTES {
                            return Err(mlua::Error::runtime("discord.presence: a field is too long"));
                        }
                        fields.insert(k.to_str()?.to_string(), Json::String(v.to_str()?.to_string()));
                    }
                    Some(crate::discord::words(&fields).map_err(mlua::Error::runtime)?)
                }
                _ => return Err(mlua::Error::runtime("discord.presence: a table of words, or nil")),
            };
            let app = shared.borrow().view.as_ref().and_then(|v| v.discord);
            Ok(crate::discord::presence(app, &owner, words))
        })?;
        // A Discord invite in the player's own browser, once they said yes to
        // FasterMP's own question: pages can't open windows or links.
        let owner = name.clone();
        let mm = m.clone();
        vm.function("discord", "invite", move |_, code: String| {
            Ok(match crate::discord::invite(&mm, &owner, &code) {
                Ok(()) => (true, None),
                Err(why) => (false, Some(why)),
            })
        })?;
        if name == larp_net::server::VOICE_RESOURCE {
            vm.function("voice", "wideband", move |_, ()| {
                VOICE_WIDEBAND.store(true, std::sync::atomic::Ordering::Release);
                Ok(())
            })?;
            let settings = m.clone();
            vm.function("voice", "settings", move |_, ()| {
                crate::menu::open_rebinds(&settings, false);
                Ok(())
            })?;
            // Who talked a moment ago: player `id`, or this one with none. Kept
            // for voice scripts after the range map went (documented API). Only
            // what the Players list already shows; someone muted is not lit.
            vm.function("voice", "talking", |_, id: Option<u32>| {
                Ok(voice_running()
                    && crate::voice::talking(id)
                    && !id.is_some_and(|id| crate::voice::mutes().contains(&id)))
            })?;
        }
        // The player list's microphone buttons, and `voice` so it can tell the
        // server who muted whom. Only `roster` can change mutes.
        if name == ROSTER_RESOURCE || name == larp_net::server::VOICE_RESOURCE {
            vm.function("voice", "mutes", |_, ()| Ok(voice_running().then(crate::voice::mutes)))?;
        }
        if name == ROSTER_RESOURCE {
            let shared = self.shared.clone();
            vm.function("voice", "mute", move |_, (id, mute): (u32, bool)| {
                let here = shared.borrow().view.as_ref().is_some_and(|v| v.players.contains_key(&id));
                if !here || !voice_running() { return Ok(false); }
                crate::voice::set_muted(id, mute);
                Ok(true)
            })?;
            let shared = self.shared.clone();
            volume_api(vm, move |id| shared.borrow().view.as_ref().is_some_and(|v| v.players.contains_key(&id)), voice_running)?;
        }
        // Dropping the VM drops the pending poll, never the player's existing inventory.
        if name == "weapons" {
            use crate::world;
            use larp_mod_api::{Args, natives as n};
            use std::time::{Duration, Instant};
            // Only local-player grants witnessed on this title, even on a custom server.
            const VERIFIED: &[&str] = &[
                "13a8dc79", "362c337e", "29e48687", "0208ac5f", "027df103",
                "ed6e6008", "6b992eee", "d39bacd9", "517ab3f0", "25eae03c",
                "c24e18bf", "82ace2d4", "eba4bbde", "9b1c613c", "ccca787d",
                // Added later, tested with two players (a script fired each through a game native):
                // assault rifle, W-10, Hind, spare pistol.
                "a13bcf8e", "241c85a2", "01b42dd9", "7f0243fe",
            ];
            // Extra hashes this server's weapons resource opted into ("untested"
            // rows). They live as long as this VM, so another server starts clean.
            let extra = Rc::new(RefCell::new(Vec::<String>::new()));
            let set = extra.clone();
            vm.function("", "weapon_allow", move |_, list: Vec<String>| {
                let list = allowed_weapons(&list).map_err(mlua::Error::runtime)?;
                *set.borrow_mut() = list;
                Ok(())
            })?;
            // The ways `weapon_step` takes besides giving and selecting, so the
            // resource can tell this game from an older one, which would give
            // and select whatever it is asked.
            vm.set("weapon_ways", vec!["give", "select"])?;
            let mm = m.clone();
            let pending = RefCell::new(None::<(larp_mod_api::Guid, Instant, bool, u64, Way, GiveOnly)>);
            vm.function("", "weapon_step", move |_, (key, how): (Option<String>, Option<String>)| {
                // Checked with or without a key; a poll (no key) goes on with
                // the way its request was made with.
                let way = match how.as_deref() {
                    None => Way::GiveAndSelect,
                    Some(how) => Way::named(how)
                        .ok_or_else(|| mlua::Error::runtime("weapon_step: the way is nil, \"give\" or \"select\""))?,
                };
                let mut slot = pending.borrow_mut();
                let old = slot.take();
                let Some(ped) = game::player_ped(&mm) else { return Ok("Not in the world yet.") };
                if crate::story::active(&mm) || crate::combat::dead() || world::is_dead(&mm, ped)
                    || !world::health(&mm, ped).is_some_and(|hp| hp > 0)
                    || game::in_any_vehicle(&mm, ped) != Some(false)
                {
                    return Ok("Equipment needs free roam, alive and on foot.");
                }
                let (start, selected, first, item, way, mut gave) = match (old, key.as_deref()) {
                    (None, Some(id)) => {
                        let known = |item: u32| {
                            mm.call(n::IS_WEAPON_VALID, &Args::new().uint(item)).map(|r| r.bool())
                        };
                        match weapon_target(way, VERIFIED, &extra.borrow(), id, known) {
                            Ok(item) => (Instant::now(), false, true, item, way, GiveOnly::default()),
                            Err(Some(line)) => {
                                mm.log(&line);
                                return Ok("This server's weapon isn't one your game knows.");
                            }
                            Err(None) => return Ok("Equipment change not confirmed."),
                        }
                    }
                    (Some((owner, start, selected, item, way, gave)), None) if owner == ped => {
                        (start, selected, false, item, way, gave)
                    }
                    _ => return Ok("Equipment change not confirmed."),
                };
                let mut selected = selected;
                let deadline = start.elapsed() >= Duration::from_secs(3);
                let held = || world::weapon(&mm, ped) == item;
                let result = match way {
                    Way::GiveAndSelect => equipment_result(
                        deadline, &mut selected, held, || world::equip(&mm, ped, item, first),
                    ),
                    Way::Give => given_result(
                        start.elapsed(), deadline, first, &mut gave, item,
                        || world::has_weapon(&mm, ped, item), || world::weapon(&mm, ped),
                        || world::give_weapon(&mm, ped, item as u32),
                        |before| { world::equip(&mm, ped, before, false); },
                    ),
                    Way::Select => selected_result(
                        deadline, &mut selected, item == UNARMED, held,
                        || world::equip(&mm, ped, item, false),
                    ),
                };
                if let Some(result) = result {
                    return Ok(result);
                }
                *slot = Some((ped, start, selected, item, way, gave));
                Ok("waiting")
            })?;
        }
        // Whether this player wants IDs by names in text chat (the settings).
        if name == crate::chat_ids::RESOURCE {
            vm.function("chat", "show_ids", |_, ()| Ok(crate::chat_ids::shown()))?;
            // Whether this player wants swearing starred out, and a line
            // with it starred out.
            vm.function("chat", "filter_swearing", |_, ()| {
                Ok(crate::chat_filter::on())
            })?;
            vm.function("chat", "masked", |_, text: String| {
                Ok(larp_net::names::masked(&text).into_owned())
            })?;
            // Admins' tags, for their nameplates.
            vm.function("chat", "set_tags", |_, list: Table| {
                crate::nameplates::set_tags(&list);
                Ok(())
            })?;
        }
        if name == crate::playerblips::RESOURCE {
            let shared = self.shared.clone();
            let supported = crate::playerblips::supported(m);
            vm.function("playerblips", "enable", move |_, enabled: bool| {
                if !supported { return Ok(false); }
                shared.borrow_mut().player_blips = enabled;
                Ok(true)
            })?;
        }
        if name == crate::race::RESOURCE {
            let shared = self.shared.clone();
            let supported = crate::race::supported(m);
            vm.function("race", "marks", move |_, list: Table| {
                let marks = crate::race::parse(&list)?;
                if !supported { return Ok(false); }
                let mut sh = shared.borrow_mut();
                // Its own blips, apart from map.marks: only its share is checked.
                let each = sh.marks_each();
                if let Err(why) = crate::mark_quota::check(crate::race::RESOURCE, marks.len(), each, &BTreeMap::new()) {
                    sh.marks_refused.note(crate::race::RESOURCE, &why);
                    return Err(mlua::Error::runtime(why));
                }
                sh.race_marks = marks;
                Ok(true)
            })?;
            // `race.organizers(list)`: a person standing at each
            // {x, y, z, heading, model} (a hex hash, else a raceway visitor).
            let shared = self.shared.clone();
            vm.function("race", "organizers", move |_, list: Table| {
                // The game's 64 are shared with the people other resources placed.
                use crate::race_organizers as org;
                let room = shared.borrow().race_room();
                let want = org::parse(&list, room)?;
                if !supported { return Ok(false); }
                let mut sh = shared.borrow_mut();
                // A press not yet read is the old list's number: dropped
                // when the list changes.
                if sh.race_organizers != want {
                    sh.race_organizer_pressed = None;
                    sh.race_organizer_states.clear();
                    sh.race_menu_pressed = None;
                }
                sh.race_organizers = want;
                Ok(true)
            })?;
            // `race.organizer_prompt(words)`: the game's own interaction on
            // each organizer, with these words (nil takes them off). False
            // where this build cannot make one.
            let shared = self.shared.clone();
            vm.function("race", "organizer_prompt", move |_, words: Option<String>| {
                if !crate::game_interaction::supported() {
                    return Ok(false);
                }
                shared.borrow_mut().race_organizer_words = words.filter(|w| !w.trim().is_empty());
                Ok(true)
            })?;
            // `race.organizer_states()`: each organizer asked for, in order:
            // "ready" (standing, with its interaction where one is asked
            // for), "failed", or "waiting" (not made yet).
            let shared = self.shared.clone();
            vm.function("race", "organizer_states", move |_, ()| Ok(shared.borrow().race_organizer_states.clone()))?;
            // `race.organizer_pressed()`: the organizer (its place in
            // `race.organizers`' list, from 1) whose interaction was pressed
            // since the last call, or nil.
            let shared = self.shared.clone();
            vm.function("race", "organizer_pressed", move |_, ()| Ok(shared.borrow_mut().race_organizer_pressed.take()))?;
            // `race.menu({row, ...}, highlight)`: the game's own list menu
            // with these rows (at most 12), the highlight from 1; nil closes
            // it. False when this build cannot show it, or an open failed
            // (then the caller draws its own).
            let shared = self.shared.clone();
            vm.function("race", "menu", move |_, (rows, hl): (Option<Vec<String>>, Option<usize>)| {
                let mut s = shared.borrow_mut();
                if !crate::list_menu::supported() || s.race_menu_failed {
                    return Ok(false);
                }
                s.race_menu.push(match rows {
                    Some(rows) if !rows.is_empty() && rows.len() <= crate::list_menu::MOST_ROWS => {
                        MenuAsk::Open(rows, hl.unwrap_or(1).saturating_sub(1))
                    }
                    Some(_) => return Ok(false),
                    None => MenuAsk::Close,
                });
                Ok(true)
            })?;
            // `race.focused()`: the organizer the player is focused on (its
            // place in `race.organizers`' list, from 1), or nil.
            let shared = self.shared.clone();
            vm.function("race", "focused", move |_, ()| Ok(shared.borrow().race_focus))?;
            // `race.prompt(words, button)`: the game's own prompt with these
            // words, on its "use" button or (`"focus"`) the one that focuses
            // on a person; nil takes it down. False where this build cannot
            // show one.
            let shared = self.shared.clone();
            vm.function("race", "prompt", move |_, (words, button): (Option<String>, Option<String>)| {
                if !crate::game_prompt::supported() {
                    return Ok(false);
                }
                let action = match button.as_deref() {
                    None | Some("use") => crate::game_prompt::USE,
                    Some("focus") => crate::game_prompt::FOCUS,
                    Some(_) => return Err(mlua::Error::runtime("race.prompt: button is \"use\" or \"focus\"")),
                };
                shared.borrow_mut().race_prompt = Some(words.filter(|w| !w.trim().is_empty()).map(|w| (w, action)));
                Ok(true)
            })?;
            // `race.prompt_pressed()`: whether the prompt's button went down
            // since the last call.
            let shared = self.shared.clone();
            vm.function("race", "prompt_pressed", move |_, ()| Ok(std::mem::take(&mut shared.borrow_mut().race_prompt_pressed)))?;
            // `race.menu_pressed()`: the game's menu button pressed since the
            // last call while the menu is open ("up", "down", "accept",
            // "back"), or nil.
            let shared = self.shared.clone();
            vm.function("race", "menu_pressed", move |_, ()| Ok(shared.borrow_mut().race_menu_pressed.take()))?;
            // `race.menu_ok()`: false once an open of the game's menu failed.
            let shared = self.shared.clone();
            vm.function("race", "menu_ok", move |_, ()| Ok(!shared.borrow().race_menu_failed))?;
            // `race.menu_highlight(row)`: moves the open menu's highlight
            // (from 1).
            let shared = self.shared.clone();
            vm.function("race", "menu_highlight", move |_, row: usize| {
                let mut s = shared.borrow_mut();
                s.race_menu.push(MenuAsk::Highlight(row.saturating_sub(1)));
                Ok(!s.race_menu_failed)
            })?;
            // `race.seat(object)`: put the player in that shared car (the
            // race's) once it is here; nil forgets it.
            let shared = self.shared.clone();
            vm.function("race", "seat", move |_, car: Option<u32>| {
                shared.borrow_mut().race_seat = Some(car);
                Ok(true)
            })?;
            // `race.ghost(on)`: the other cars here pass through the race's
            // car; off, each turns solid once it is out of it.
            let shared = self.shared.clone();
            vm.function("race", "ghost", move |_, on: bool| {
                shared.borrow_mut().race_ghost = Some(on);
                Ok(true)
            })?;
            // `race.ghost_only(ids)`: the race's cars (shared object ids),
            // the only ones `race.ghost` makes ghosts; nil, any here.
            let shared = self.shared.clone();
            vm.function("race", "ghost_only", move |_, cars: Option<Vec<u32>>| {
                shared.borrow_mut().race_ghost_only = Some(cars.map(|mut c| {
                    c.truncate(64);
                    c
                }));
                Ok(true)
            })?;
            // `race.hold(on)`: the race's car held still (until GO).
            let shared = self.shared.clone();
            vm.function("race", "hold", move |_, on: bool| {
                shared.borrow_mut().race_hold = Some(on);
                Ok(true)
            })?;
            // `race.respawn({x, y, z, heading}, now?)` or nil: where a racer
            // who gets out is put back, in their car, repaired; `now` puts
            // them there at once. Nil: put back in the car where it is.
            let shared = self.shared.clone();
            vm.function("race", "respawn", move |_, (t, now): (Option<Table>, Option<bool>)| {
                let at = match t {
                    None => None,
                    Some(t) => {
                        let (x, y, z, h): (f32, f32, f32, f32) = (t.get("x")?, t.get("y")?, t.get("z")?, t.get("heading")?);
                        if ![x, y, z, h].iter().all(|v| v.is_finite()) {
                            return Err(mlua::Error::runtime("race.respawn: x, y, z and heading must be numbers"));
                        }
                        Some(([x, y, z], h.rem_euclid(360.0)))
                    }
                };
                shared.borrow_mut().race_respawn = Some((at, now.unwrap_or(false)));
                Ok(true)
            })?;
            // `race.resets()`: how many times the racer was put back, and how
            // many of those found the car wrecked.
            let shared = self.shared.clone();
            vm.function("race", "resets", move |_, ()| Ok(shared.borrow().race_resets))?;
            // `race.hud{progress, place, racers, ms, running?}` or nil: the
            // race's numbers in the look of the game's race HUD. False where
            // sixm draws no such thing: show them another way.
            let mm = m.clone();
            vm.function("race", "hud", move |_, t: Option<Table>| {
                let hud = match t {
                    None => None,
                    Some(t) => {
                        let progress: f32 = t.get::<Option<f32>>("progress")?.unwrap_or(0.0);
                        let ms: f64 = t.get::<Option<f64>>("ms")?.unwrap_or(0.0);
                        Some(crate::ui::race_hud::RaceHud {
                            progress: if progress.is_finite() { progress.clamp(0.0, 1.0) } else { 0.0 },
                            place: t.get::<Option<u32>>("place")?.unwrap_or(1).clamp(1, 999),
                            racers: t.get::<Option<u32>>("racers")?.unwrap_or(1).clamp(1, 999),
                            ms: if ms.is_finite() { ms.clamp(0.0, 360_000_000.0) as u64 } else { 0 },
                            running: t.get::<Option<bool>>("running")?.unwrap_or(false),
                            at: std::time::Instant::now(),
                            lobby: false,
                            title: String::new(),
                            total_ms: 0,
                        })
                    }
                };
                Ok(crate::ui::show_race_hud(&mm, hud))
            })?;
            // `race.lobby{title, racers, ms?, total?}` or nil: before the
            // start, a box at the top right: the race, how many racers are
            // in, and a meter filling to the start `ms` away (of `total` the
            // lobby is open), counting down by itself; none without `ms`.
            let mm = m.clone();
            vm.function("race", "lobby", move |_, t: Option<Table>| {
                let hud = match t {
                    None => None,
                    Some(t) => {
                        let ms: Option<f64> = t.get("ms")?;
                        let ms = ms.filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 3_600_000.0) as u64);
                        let total: Option<f64> = t.get("total")?;
                        let title: String = t.get::<Option<String>>("title")?.unwrap_or_default();
                        Some(crate::ui::race_hud::RaceHud {
                            progress: 0.0,
                            place: 1,
                            racers: t.get::<Option<u32>>("racers")?.unwrap_or(1).clamp(1, 999),
                            ms: ms.unwrap_or(0),
                            running: ms.is_some(),
                            at: std::time::Instant::now(),
                            lobby: true,
                            title: title.chars().filter(|c| !c.is_control()).take(32).collect(),
                            total_ms: total.filter(|v| v.is_finite()).map_or(0, |v| v.clamp(0.0, 3_600_000.0) as u64),
                        })
                    }
                };
                Ok(crate::ui::show_race_hud(&mm, hud))
            })?;
            // `race.world{hour, minute, weather?, traffic?}` or nil: this
            // game's own time, weather and traffic while in a race.
            vm.function("race", "world", move |_, t: Option<Table>| {
                let lock = match t {
                    None => None,
                    Some(t) => {
                        let weather: Option<String> = t.get("weather")?;
                        let traffic: Option<bool> = t.get("traffic")?;
                        Some(crate::race::lock(t.get("hour")?, t.get("minute")?, weather.as_deref(), traffic.unwrap_or(true))
                            .map_err(mlua::Error::runtime)?)
                    }
                };
                crate::race::set_lock(lock);
                Ok(true)
            })?;
        }
        let shared = self.shared.clone();
        vm.function("net", "emit", move |lua, (event, args): (String, Variadic<Value>)| {
            shared.borrow_mut().out.push(Out::Emit(event, to_json(lua, args)?));
            Ok(())
        })?;
        let shared = self.shared.clone();
        vm.function("", "execute", move |_, line: String| {
            shared.borrow_mut().out.push(Out::Execute(line));
            Ok(())
        })?;

        map_marks(vm, &self.shared, crate::race::supported(m))?;
        {
            let m = m.clone();
            vm.function("map", "location", move |lua, (x, y, z): (Option<f64>, Option<f64>, Option<f64>)| {
                let at = match crate::location::place(x, y, z).map_err(mlua::Error::runtime)? {
                    Some(at) => Some(at),
                    None => crate::game::player_ped(&m).and_then(|p| crate::game::coords(&m, p)),
                };
                let Some(place) = at.and_then(|at| crate::location::at(&m, at)) else {
                    return Ok(mlua::Value::Boolean(false));
                };
                let t = lua.create_table()?;
                t.set("street", place.street)?;
                t.set("cross", place.cross)?;
                Ok(mlua::Value::Table(t))
            })?;
        }
        {
            // `world.interior(x?, y?, z?)`: `{id, room}` for our player, or
            // `{id}` for a place, inside one of the game's interiors; false
            // outside.
            let m = m.clone();
            vm.function("world", "interior", move |lua, (x, y, z): (Option<f64>, Option<f64>, Option<f64>)| {
                let (id, room) = match crate::interior::place(x, y, z).map_err(mlua::Error::runtime)? {
                    Some(at) => (crate::interior::at(&m, at), None),
                    None => match crate::game::player_ped(&m) {
                        Some(p) => (crate::interior::of(&m, p), Some(p)),
                        None => (0, None),
                    },
                };
                if id == 0 {
                    return Ok(mlua::Value::Boolean(false));
                }
                let t = lua.create_table()?;
                t.set("id", id)?;
                t.set("room", room.and_then(|p| crate::interior::room(&m, p)))?;
                Ok(mlua::Value::Table(t))
            })?;
        }
        {
            let m = m.clone();
            vm.function("world", "safe_spot", move |lua, (x, y, z, opts): (Option<f64>, Option<f64>, Option<f64>, Option<Table>)| {
                let at = match crate::safe_spot::place(x, y, z).map_err(mlua::Error::runtime)? {
                    Some(at) => Some(at),
                    None => crate::game::player_ped(&m).and_then(|p| crate::game::coords(&m, p)),
                };
                let pavement = match opts.map(|o| o.get::<Value>("pavement")).transpose()? {
                    None | Some(Value::Nil) => false,
                    Some(Value::Boolean(b)) => b,
                    Some(_) => return Err(mlua::Error::runtime("world.safe_spot: pavement is true or false")),
                };
                let Some(spot) = at.and_then(|at| crate::safe_spot::near(&m, at, pavement, 0)) else {
                    return Ok(Value::Nil);
                };
                let t = lua.create_table()?;
                t.set("x", spot.x)?;
                t.set("y", spot.y)?;
                t.set("z", spot.z)?;
                Ok(Value::Table(t))
            })?;
        }
        {
            let m = m.clone();
            // The ground's height at x, y, from z down (from high above
            // without one); nil when the game gives none.
            vm.function("world", "map", move |lua, ()| match crate::world_map::current() {
                Some(w) => sixm_script::to_lua(lua, &w.to_table()),
                None => Ok(Value::Nil),
            })?;
            let owner = name.clone();
            vm.function("world", "edges", move |_, on: bool| {
                crate::world_map::edges(&owner, on);
                Ok(true)
            })?;
            let (fm_fires, fm_ext) = (m.clone(), m.clone());
            vm.function("world", "ground", move |_, (x, y, z): (f64, f64, Option<f64>)| {
                let (x, y, z) = crate::ground::place(x, y, z).map_err(mlua::Error::runtime)?;
                Ok(crate::ground::under(&m, x, y, z))
            })?;
            vm.function(
                "world",
                "fires_near",
                move |lua, (x, y, z, radius): (f64, f64, f64, f64)| {
                    if !x.is_finite()
                        || !y.is_finite()
                        || !z.is_finite()
                        || x.abs() > 100_000.0
                        || y.abs() > 100_000.0
                        || z.abs() > 100_000.0
                    {
                        return Err(mlua::Error::runtime(
                            "world.fires_near: coordinates must be finite within +-100000",
                        ));
                    }
                    if !radius.is_finite() || !(0.5..=100.0).contains(&radius) {
                        return Err(mlua::Error::runtime(
                            "world.fires_near: radius must be 0.5..=100",
                        ));
                    }
                    let (count, closest) = crate::fire_sync::fires_near(
                        &fm_fires,
                        [x as f32, y as f32, z as f32],
                        radius as f32,
                    );
                    let out = lua.create_table()?;
                    out.set("count", count)?;
                    if let Some([cx, cy, cz]) = closest {
                        let pt = lua.create_table()?;
                        pt.set("x", cx)?;
                        pt.set("y", cy)?;
                        pt.set("z", cz)?;
                        out.set("closest", pt)?;
                    }
                    Ok(out)
                },
            )?;
            vm.function(
                "world",
                "extinguish_fire",
                move |_, (x, y, z, radius): (f64, f64, f64, f64)| {
                    if !x.is_finite()
                        || !y.is_finite()
                        || !z.is_finite()
                        || x.abs() > 100_000.0
                        || y.abs() > 100_000.0
                        || z.abs() > 100_000.0
                    {
                        return Err(mlua::Error::runtime(
                            "world.extinguish_fire: coordinates must be finite within +-100000",
                        ));
                    }
                    if !radius.is_finite() || !(0.5..=100.0).contains(&radius) {
                        return Err(mlua::Error::runtime(
                            "world.extinguish_fire: radius must be 0.5..=100",
                        ));
                    }
                    if !crate::story::free(&fm_ext) {
                        return Ok(false);
                    }
                    Ok(crate::fire_sync::extinguish_range(
                        &fm_ext,
                        [x as f32, y as f32, z as f32],
                        radius as f32,
                    ))
                },
            )?;
        }
        map_numbers(vm, &self.shared, crate::map_numbers::supported(m))?;
        // Only the PNGs: a bundle can also carry megabytes of models.
        let pngs = b.files.iter().filter(|(p, _)| p.to_ascii_lowercase().ends_with(".png")).map(|(p, d)| (p.clone(), d.clone())).collect();
        map_icon(vm, pngs, crate::race::supported(m)
            && crate::MAP_ICON_HOST_SUPPORTED.load(std::sync::atomic::Ordering::Acquire))?;
        placed_peds(vm, &self.shared, crate::race::supported(m))?;
        placed_pieces(vm, &self.shared, m)?;

        label_calls(vm)?;

        ground_markers(vm, &self.shared, crate::script_markers::supported(m))?;
        light_calls(vm, &self.shared, crate::script_lights::supported(m))?;
        prop_offset_calls(vm, m)?;
        prop_calls(
            vm,
            crate::map_objects::supported(m),
            crate::map_objects::hide_supported(m),
        )?;
        emergency_calls(vm, &self.shared, crate::car_emergency::supported(m))?;
        health_calls(vm, m)?;
        armour_calls(vm, m)?;
        attribute_calls(vm, m)?;
        outfit_calls(vm, m)?;
        pair_calls(vm, m)?;
        ped_calls(vm, &self.shared, m)?;
        ped_set(vm, &self.shared)?;
        wanted_calls(vm, &self.shared, m)?;

        seat_api(vm, &self.shared)?;
        seat_leave(vm, m)?;

        let clock = m.clone();
        screen_fade(vm, &self.shared, Rc::new(move || clock.seconds()), crate::ui::can_fade, crate::ui::fade_shown)?;
        // NextM: the server's own start screen is up, ours goes; whether ours was there.
        vm.function("screen", "uncover", |_, ()| Ok(crate::ui::cover::done()))?;
        screen_effects(vm, &self.shared, crate::screen_fx::supported(m))?;

        // `ui.game_notice(kind, title, line?, seconds?)`: the game's own
        // notice (banner, big, tip, toast or card). True when this build has
        // them (it is posted next frame, in place of this resource's last one
        // of that kind); false: show it another way.
        let (shared, owner) = (self.shared.clone(), name.clone());
        vm.function("ui", "game_notice", move |_, (kind, title, line, seconds): (String, String, Option<String>, Option<f32>)| {
            let k = crate::game_notice::kind(&kind).ok_or_else(|| mlua::Error::runtime("ui.game_notice: kind is banner, big, tip, toast or card"))?;
            if !crate::game_notice::supported() {
                return Ok(false);
            }
            let mut sh = shared.borrow_mut();
            // A runaway script fills no queue.
            if sh.game_notices.len() < 16 {
                sh.game_notices.push((owner.clone(), k, title, line.unwrap_or_default(), seconds));
            }
            Ok(true)
        })?;
        let (shared, mm, owner) = (self.shared.clone(), m.clone(), name.clone());
        vm.function("ui", "show", move |_, (surf, columns, rows): (String, u16, Table)| {
            let s = surface(&surf)?;
            let k = s as u32;
            // The console has the top right while it is open.
            if s == Surface::Hud && console::is_open() {
                return Ok(false);
            }
            let p = panel(columns, rows)?;
            let mut sh = shared.borrow_mut();
            sh.put(k, &owner, p);
            // Under another resource's open menu (the chat's lines under the
            // spawn menu) it waits there, and shows once that one closes.
            let mine = sh.top(k).is_some_and(|(o, _)| *o == owner);
            Ok(match sh.settle(k, mine) {
                Some(change) => apply(&mm, &mut sh, k, change) && mine,
                None => false,
            })
        })?;
        let (shared, mm, owner) = (self.shared.clone(), m.clone(), name.clone());
        vm.function("ui", "hide", move |_, surf: String| {
            let k = surface(&surf)? as u32;
            let mut sh = shared.borrow_mut();
            // Only its own: what was under it comes back.
            if sh.take(k, &owner)
                && let Some(change) = sh.settle(k, false)
            {
                apply(&mm, &mut sh, k, change);
            }
            Ok(())
        })?;
        let mm = m.clone();
        vm.function("ui", "notify", move |_, (text, ms): (String, Option<u32>)| {
            crate::ui::notify(&mm, &text.chars().take(300).collect::<String>(), ms.unwrap_or(4000).clamp(500, 15_000));
            Ok(())
        })?;

        input_claims(vm, &self.shared)?;
        game_switches(vm, m)?;
        let (shared, owner) = (self.shared.clone(), name.clone());
        vm.function("input", "typed", move |_, ()| {
            let mut s = shared.borrow_mut();
            // The text goes to a resource that asked for it, once.
            if crate::nui::captures_game_input() {
                return Ok(String::new());
            }
            Ok(s.read_text(&owner))
        })?;
        // While another resource takes the typing (a chat box), what is typed
        // is not this one's keys.
        let others_typing = {
            let (shared, me) = (self.shared.clone(), name.clone());
            Rc::new(move || {
                let s = shared.borrow();
                // Closing a box cannot give the same raw Enter to a later tick handler.
                s.text_switched || s.typist().is_some_and(|t| t != me)
            })
        };
        // Under a resource that took the keys since (the chat box under the
        // spawn menu), none are this one's.
        // Nor while the player uses an ATM with another resource's page on it.
        let covered = {
            let (shared, me) = (self.shared.clone(), name.clone());
            Rc::new(move || shared.borrow().covered(&me) || crate::atm_screen::covers(&me))
        };
        // The wheel, for the resource taking the typing (a chat box): up is
        // Page Up, down Page Down, so its history scrolls.
        let wheel = {
            let (shared, me) = (self.shared.clone(), name.clone());
            Rc::new(move |id: &str| {
                let s = shared.borrow();
                s.typing(&me)
                    && match id {
                        "page_up" | "pageup" => s.wheel > 0,
                        "page_down" | "pagedown" => s.wheel < 0,
                        _ => false,
                    }
            })
        };
        let (mm, busy, under) = (m.clone(), others_typing.clone(), covered.clone());
        vm.function("input", "pad_pressed", move |_, name: String| {
            Ok(!console::is_open() && !crate::menu::is_open() && !busy() && !under()
                && !crate::nui::captures_game_input() && crate::controller::pressed(&mm, &name))
        })?;
        let mm = m.clone();
        vm.function("input", "has_key", |_, key_name: String| Ok(key(&key_name).is_some()))?;
        // NextM: the player's own key for something a script does, else the script's.
        let chosen = m.clone();
        vm.function("input", "player_key", move |_, (id, label, default): (String, String, String)| {
            crate::player_keys::key(&chosen, &id, &label, &default, |k| key(k).is_some()).map_err(mlua::Error::runtime)
        })?;
        // A shortcut on a key that types nothing (F3) still works while a
        // chat box takes the typing: the box steps aside for it.
        let (actions, busy, turned, under) = (
            m.clone(),
            others_typing.clone(),
            wheel.clone(),
            covered.clone(),
        );
        vm.function("input", "action_pressed", move |_, id: String| {
            Ok(!console::is_open() && !crate::menu::is_open() && !crate::nui::captures_game_input() && !under()
                && if busy() { crate::keys::pressed_past_box(&actions, &id) }
                    else { crate::keys::resource_pressed(&actions,&id,false) || turned(&id) })
        })?;
        let (buttons, busy, under) = (m.clone(), others_typing.clone(), covered.clone());
        vm.function("input", "action_pad_pressed", move |_, id: String| {
            Ok(!console::is_open() && !crate::menu::is_open() && !crate::nui::captures_game_input() && !under()
                && (!busy() || crate::keys::types_nothing(&buttons, &id, true))
                && crate::keys::resource_pressed(&buttons,&id,true))
        })?;
        // What a box that takes the typing lets through: the same test as
        // `action_pressed` makes for every other resource meanwhile.
        let eligible = m.clone();
        vm.function("input", "action_types_nothing", move |_, (id, pad): (String, Option<bool>)| {
            Ok(crate::keys::types_nothing(&eligible, &id, pad.unwrap_or(false)))
        })?;
        let names = m.clone();
        vm.function("input", "action_key", move |_, id: String| {
            Ok(crate::keys::resource_key(&names,&id))
        })?;
        vm.function("hud", "visible", |_, ()| Ok(crate::money_hud::hud_visible()))?;
        // NextM: `hud.hide({names})` keeps widgets of the game's HUD away, by the hash of their names in
        // hex (nil or {}: none). False where this title build can't.
        let owner = vm.name().to_owned();
        vm.function("hud", "hide", move |_, names: Option<Vec<String>>| {
            let names = names.unwrap_or_default().iter()
                .map(|n| u32::from_str_radix(n.trim_start_matches("0x"), 16).ok().filter(|n| *n != 0)
                    .ok_or_else(|| mlua::Error::runtime(format!("hud.hide: `{n}` is not a name's hash"))))
                .collect::<mlua::Result<Vec<u32>>>()?;
            crate::money_hud::hide(&owner, names).map_err(mlua::Error::runtime)?;
            Ok(crate::money_hud::can_hide())
        })?;
        // NextM: `hud.hide_bars(on)` keeps the game's stamina and focus bars and its money away; stamina still runs
        // out. Returns whether each was found so far: cash, bank, stamina, focus.
        let owner = vm.name().to_owned();
        vm.function("hud", "hide_bars", move |_, on: bool| {
            crate::money_hud::hide_bars(&owner, on);
            let [cash, bank, stamina, focus] = crate::money_hud::bars_found();
            Ok((cash, bank, stamina, focus))
        })?;
        // NextM: `hud.scan(on)`, and `hud.seen()`: the names shown since it was last asked.
        vm.function("hud", "scan", |_, on: bool| {
            crate::money_hud::scan(on);
            Ok(())
        })?;
        vm.function("hud", "seen", |_, ()| {
            Ok(crate::money_hud::seen().iter().map(|n| format!("{n:08x}")).collect::<Vec<_>>())
        })?;
        // NextM: `hud.vitals()`: what the game's bars show of this player, each nil where it can't be read.
        let vitals = m.clone();
        vm.function("hud", "vitals", move |lua, ()| {
            let Some(ped) = game::player_ped(&vitals) else { return Ok(None) };
            let t = lua.create_table()?;
            t.set("health", crate::world::health(&vitals, ped))?;
            t.set("max_health", crate::world::max_health(&vitals, ped))?;
            t.set("armour", crate::world::armour(&vitals, ped))?;
            t.set("stamina", larp_mod_api::script::ped::get_ped_stamina(&vitals, ped).filter(|v| v.is_finite()))?;
            t.set("max_stamina", larp_mod_api::script::ped::get_ped_max_stamina(&vitals, ped).filter(|v| v.is_finite()))?;
            Ok(Some(t))
        })?;
        // NextM: whether the game shows kilometres (true) or miles; nil where it can't say.
        let units = m.clone();
        vm.function("hud", "metric", move |_, ()| {
            Ok(units
                .call(larp_mod_api::natives::_SHOULD_USE_METRIC_MEASUREMENTS_2, &larp_mod_api::Args::new())
                .map(|r| r.bool()))
        })?;
        vm.function("input", "overlay_busy", |_, ()| {
            Ok(holding_input() || console::is_open() || crate::menu::is_open()
                || crate::nui::captures_game_input() || crate::atm_screen::in_use())
        })?;
        let (busy, turned, under, buttons) = (others_typing.clone(), wheel, covered.clone(), self.shared.clone());
        vm.function("input", "pressed", move |_, k: String| {
            let vk = key(&k).ok_or_else(|| mlua::Error::runtime(format!("no key `{k}`")))?;
            let pressed = match mouse_bit(vk) {
                Some(bit) => {
                    let s = buttons.borrow();
                    s.mouse & bit != 0 && s.mouse_was & bit == 0
                }
                None => mm.key_pressed(crate::keys::on_layout(vk)) || turned(&k),
            };
            Ok(!console::is_open() && !crate::menu::is_open() && !crate::nui::captures_game_input() && !busy() && !under()
                && pressed)
        })?;
        let (mm, busy, under, buttons) = (m.clone(), others_typing.clone(), covered.clone(), self.shared.clone());
        vm.function("input", "down", move |_, k: String| {
            let vk = key(&k).ok_or_else(|| mlua::Error::runtime(format!("no key `{k}`")))?;
            let down = match mouse_bit(vk) {
                Some(bit) => buttons.borrow().mouse & bit != 0,
                None => mm.key_down(crate::keys::on_layout(vk)),
            };
            Ok(!console::is_open()
                && !crate::menu::is_open()
                && !crate::nui::captures_game_input()
                && !busy()
                && !under()
                && down)
        })?;
        // The controller and the wheel, under the same gates as the keys.
        let (busy, under) = (others_typing, covered);
        let open = Rc::new(move || {
            !console::is_open() && !crate::menu::is_open() && !crate::nui::captures_game_input() && !busy() && !under()
        });
        let (mm, may) = (m.clone(), open.clone());
        vm.function("input", "pad", move |lua, ()| {
            if !may() || !crate::controller::foreground() {
                return Ok(Value::Nil);
            }
            match crate::pad_source::sample(&mm) {
                Some(p) => Ok(Value::Table(pad_table(lua, p)?)),
                None => Ok(Value::Nil),
            }
        })?;
        let shared = self.shared.clone();
        vm.function("input", "wheel", move |_, ()| Ok(if open() { shared.borrow().turned } else { 0 }))?;

        let shared = self.shared.clone();
        let session = self.shared.clone();
        let mode = if crate::story::active(m) { "story" } else { "free" };
        vm.function("", "roster_session", move |lua, ()| {
            let s = session.borrow();
            let latency = s.view.as_ref().and_then(|v| v.server_rtt)
                .map(|r| r.as_millis().min(99_999) as u32);
            let server = crate::browse::current_name();
            to_lua(lua, &serde_json::json!({ "mode": mode, "latency": latency, "server": server }))
        })?;
        let data = self.shared.clone();
        vm.function("player_data", "get", move |lua, (id, key): (u32, String)| {
            match data.borrow().player_data.get(id, &key) {
                Some(v) => to_lua(lua, v),
                None => Ok(Value::Nil),
            }
        })?;
        let data = self.shared.clone();
        vm.function("entity_data", "get", move |lua, (obj, key): (u32, String)| {
            match data.borrow().entity_data.get(obj, &key) {
                Some(v) => to_lua(lua, v),
                None => Ok(Value::Nil),
            }
        })?;
        // player_data.ask(id, key, value, from?) / entity_data.ask(obj, key, value, from?):
        // asks the server to change it. It does if a script there opened the key
        // (`player_data.allow`) and it is ours; the change comes back as any.
        for (table, scope) in [("player_data", "player"), ("entity_data", "entity")] {
            let shared = self.shared.clone();
            vm.function(table, "ask", move |lua, (id, key, value, from): (u32, String, Value, Variadic<Value>)| {
                let mut args = vec![Json::from(scope), Json::from(id), Json::from(key)];
                let from = from.into_iter().next();
                args.extend(to_json(lua, Variadic::from_iter([value].into_iter().chain(from)))?);
                shared.borrow_mut().out.push(Out::Emit(crate::player_data::ASK.to_owned(), args));
                Ok(())
            })?;
        }
        vm.function("", "me", move |lua, ()| match &shared.borrow().me {
            Some((id, name)) => to_lua(lua, &serde_json::json!({"id": id, "name": name})),
            None => Ok(Value::Nil),
        })?;
        let shared = self.shared.clone();
        vm.function("", "commands", move |lua, ()| {
            let list: Vec<Json> = shared.borrow().commands.iter().filter(|(c, _)| !c.restricted)
                .map(|(c, resource)| serde_json::json!({"name": c.name, "help": c.help, "usage": c.usage, "details": c.details, "complete": c.complete, "resource": resource}))
                .collect();
            to_lua(lua, &Json::Array(list))
        })?;
        let shared = self.shared.clone();
        vm.function("", "players", move |lua, ()| {
            let s = shared.borrow();
            let mut list: Vec<Json> = Vec::new();
            if let Some((id, name)) = &s.me {
                list.push(serde_json::json!({"id": id, "name": name}));
            }
            if let Some(v) = &s.view {
                list.extend(v.players.values().map(|p| serde_json::json!({"id": p.id, "name": p.name})));
            }
            to_lua(lua, &Json::Array(list))
        })?;
        let (shared, mm) = (self.shared.clone(), m.clone());
        vm.function("", "player", move |lua: &Lua, id: u32| {
            let s = shared.borrow();
            let pos = |p: [f32; 3]| serde_json::json!({"x": p[0], "y": p[1], "z": p[2]});
            let j = match &s.me {
                Some((me, name)) if *me == id => {
                    let ped = game::player_ped(&mm);
                    let at = ped.and_then(|ped| game::coords(&mm, ped)).map(|v| pos([v.x, v.y, v.z]));
                    // Which way this player faces, for maps that turn with them.
                    let heading = ped.and_then(|ped| crate::world::heading(&mm, ped));
                    Some(serde_json::json!({"id": id, "name": name, "pos": at, "heading": heading}))
                }
                _ => s.view.as_ref().and_then(|v| {
                    // Another player's heading is the last their game sent.
                    v.players.get(&id).map(|p| {
                        let st = v.states.get(&id).map(|(st, _)| st);
                        serde_json::json!({"id": id, "name": p.name, "pos": st.map(|st| pos(st.pos)),
                            "aim": st.filter(|s| s.flags & (larp_net::flags::AIMING | larp_net::flags::SHOOTING) != 0 && s.aim != [0.; 3] && s.aim.iter().all(|n| n.is_finite())).map(|s| pos(s.aim)),
                            "heading": st.map(|st| st.heading).filter(|h| h.is_finite())})
                    })
                }),
            };
            match j {
                Some(j) => to_lua(lua, &j),
                None => Ok(Value::Nil),
            }
        })?;
        // Playing as another ped (`crate::skin`): the model as hex.
        vm.function("skin", "set", move |_, (model, preset): (String, Option<String>)| {
            let model = u64::from_str_radix(model.trim_start_matches("0x"), 16).map_err(|_| mlua::Error::runtime("not a model hash"))?;
            let preset = preset.map(|p| parse_preset(&p).ok_or_else(|| mlua::Error::runtime("not a preset key"))).transpose()?;
            crate::skin::become_model(model, preset);
            Ok(())
        })?;
        // The preset key of the look the player has now, to give back to `skin.set` later.
        let mm = m.clone();
        vm.function("skin", "preset", move |_, ()| {
            Ok(crate::skin::preset(&mm).flatten().map(|key| format!("{key:08x}")))
        })?;
        make_calls(vm, m)?;
        vm.function("skin", "reset", move |_, ()| {
            crate::skin::back();
            Ok(())
        })?;
        vm.function("skin", "current", move |_, ()| Ok(crate::skin::current().map(|model| format!("{model:016x}"))))?;
        // Ammo is the server's to hand out: a weapon arrives as the game gives
        // it, and a script fills the one in the player's hands when it wants
        // (a free-roam menu at once, a shop when ammo is bought).
        // The weapon a call is about: the one named, or the one in hand.
        let aimed = |m: &Mod, ped: larp_mod_api::Guid, hash: Option<String>| -> mlua::Result<Option<u32>> {
            match hash {
                Some(h) => weapon_hash(&h).map(|w| Some(w as u32)).ok_or_else(|| mlua::Error::runtime("a weapon's hash, as weapon.current gives it")),
                None => Ok(Some(crate::world::weapon(m, ped) as u32).filter(|w| *w != 0)),
            }
        };
        let mm = m.clone();
        vm.function("ammo", "fill", move |_, (amount, hash): (Option<i64>, Option<String>)| {
            let amount = match amount {
                None => None,
                Some(a) if (0..=AMMO_MOST).contains(&a) => Some(a as i32),
                Some(_) => return Err(mlua::Error::runtime("ammo is 0 to 9999")),
            };
            let Some(ped) = game::player_ped(&mm) else { return Ok(false) };
            Ok(aimed(&mm, ped, hash)?.is_some_and(|w| crate::world::fill_ammo(&mm, ped, w, amount)))
        })?;
        let mm = m.clone();
        vm.function("ammo", "count", move |_, hash: Option<String>| {
            let Some(ped) = game::player_ped(&mm) else { return Ok((None, None)) };
            let ammo = aimed(&mm, ped, hash)?.and_then(|w| crate::world::ammo_of(&mm, ped, w));
            Ok(ammo.map_or((None, None), |(count, most)| (Some(count), most)))
        })?;
        // Sets the count exactly, up or down: `ok, count` or `false, why`.
        let set = move |lua: &Lua, m: &Mod, hash: Option<String>, amount: &dyn Fn(i32) -> i64| -> mlua::Result<(bool, Value)> {
            let why = |w: &str| Ok((false, Value::String(lua.create_string(w)?)));
            let Some(ped) = game::player_ped(m) else { return why("no player") };
            let Some(w) = aimed(m, ped, hash)? else { return why("no ammo") };
            let Some((now, _)) = crate::world::ammo_of(m, ped, w) else { return why("no ammo") };
            Ok(match crate::world::set_ammo(m, ped, w, amount(now).clamp(0, AMMO_MOST) as i32) {
                crate::world::AmmoSet::Done(n) => (true, Value::Integer(n.into())),
                crate::world::AmmoSet::Kept(n) => (false, Value::Integer(n.into())),
                crate::world::AmmoSet::NoAmmo => return why("no ammo"),
            })
        };
        let mm = m.clone();
        vm.function("ammo", "set", move |lua, (amount, hash): (i64, Option<String>)| {
            if !(0..=AMMO_MOST).contains(&amount) {
                return Err(mlua::Error::runtime("ammo is 0 to 9999"));
            }
            set(lua, &mm, hash, &|_| amount)
        })?;
        let mm = m.clone();
        vm.function("ammo", "add", move |lua, (amount, hash): (i64, Option<String>)| {
            if !(-AMMO_MOST..=AMMO_MOST).contains(&amount) {
                return Err(mlua::Error::runtime("ammo.add takes -9999 to 9999"));
            }
            set(lua, &mm, hash, &|now| i64::from(now) + amount)
        })?;
        // The magazine of the weapon in hand: read, or set (the total stays).
        let mm = m.clone();
        vm.function("ammo", "clip", move |_, amount: Option<i64>| {
            let Some(ped) = game::player_ped(&mm) else { return Ok(Value::Nil) };
            Ok(match amount {
                None => crate::world::clip_of(&mm, ped).map_or(Value::Nil, |n| Value::Integer(n.into())),
                Some(a) if (0..=AMMO_MOST).contains(&a) => Value::Boolean(crate::world::set_clip(&mm, ped, a as i32)),
                Some(_) => return Err(mlua::Error::runtime("ammo is 0 to 9999")),
            })
        })?;

        // What this player holds. Read from the game each call; nothing is kept.
        let mm = m.clone();
        vm.function("weapon", "current", move |_, ()| {
            Ok(game::player_ped(&mm).and_then(|ped| weapon_hex(crate::world::weapon(&mm, ped))))
        })?;
        // Every weapon this player carries, in the hand or stowed, as their
        // game sends them to others (`world::carried`): hex hashes without
        // unarmed, or nil while the game says nothing.
        let mm = m.clone();
        vm.function("weapon", "carried", move |lua, ()| {
            let Some(list) = game::player_ped(&mm).and_then(|ped| crate::world::carried(&mm, ped)) else {
                return Ok(None);
            };
            let out = lua.create_table()?;
            for (i, w) in list.into_iter().enumerate() {
                out.raw_set(i + 1, format!("{w:08x}"))?;
            }
            Ok(Some(out))
        })?;
        // Takes a weapon from this player only: true, or false and why.
        let mm = m.clone();
        vm.function("weapon", "remove", move |_, weapon: String| {
            let hash = weapon_hash(&weapon)
                .ok_or_else(|| mlua::Error::runtime("weapon.remove: a weapon's hash, as weapon.current gives it"))?;
            if hash == UNARMED {
                return Ok((false, Some("bare hands")));
            }
            if !crate::story::free(&mm) {
                return Ok((false, Some("not in free roam")));
            }
            let Some(ped) = game::player_ped(&mm) else { return Ok((false, Some("no player"))) };
            // Not seen in the game yet: a weapon taken from the dead or from
            // a ped in a car (drawn for a drive-by). Refused until it is.
            if crate::combat::dead() || crate::world::is_dead(&mm, ped) {
                return Ok((false, Some("dead")));
            }
            if game::in_any_vehicle(&mm, ped) != Some(false) {
                return Ok((false, Some("in car")));
            }
            Ok(match crate::world::remove_weapon(&mm, ped, hash) {
                Some(true) => (true, None),
                Some(false) => (false, Some("the game would not take it")),
                None => (false, Some("not carried")),
            })
        })?;
        map_api(vm, &m)?;
        crate::interior_sets::api(vm, &m)?;
        anim_api(vm)?;
        car_api(vm, m)?;
        car_seats(vm, &self.shared, m)?;
        phone_api(vm)?;
        text_api(vm)?;
        radio_api(vm)?;
        sound_api(vm, m)?;
        crate::roads::bind(vm)?;
        let mm = m.clone();
        vm.function("", "waypoint", move |lua, ()| {
            use mlua::IntoLuaMulti;
            if let Some(point) = current_waypoint(&mm) {
                return (point.x, point.y, point.z).into_lua_multi(lua);
            }
            Value::Nil.into_lua_multi(lua)
        })?;
        // Going to a place (`crate::tp`, in stages when it is far).
        let from = b.name.clone();
        type To = (f32, f32, f32, Option<bool>, Option<Table>);
        let tm = m.clone();
        vm.function("teleport", "to", move |_, (x, y, z, ground, opts): To| {
            if ![x, y, z].iter().all(|v| v.is_finite() && v.abs() < 100_000.0) {
                return Err(mlua::Error::runtime("not a place"));
            }
            // No sky camera, and no longer than finding the ground takes.
            let direct = match &opts {
                Some(o) => o.get::<Option<bool>>("direct")?.unwrap_or(false),
                None => false,
            };
            // Exactly there at once: no trip at all (`/tp x y z`).
            let exact = match &opts {
                Some(o) => o.get::<Option<bool>>("exact")?.unwrap_or(false),
                None => false,
            };
            // The waypoint after the move: `true` takes off whatever waypoint
            // the player has, `"mine"` only one this resource set and still
            // has (as `map.waypoint_release()` does).
            let clear = match &opts {
                Some(o) => clear_waypoint_option(o.get::<Value>("clear_waypoint")?).map_err(mlua::Error::runtime)?,
                None => ClearWaypoint::No,
            };
            if exact {
                crate::tp::ask_exact(&tm, x, y, z, &from);
            } else if ground == Some(true) {
                crate::tp::ask_ground(x, y, direct, &from);
            } else {
                crate::tp::ask_at(x, y, z, direct, &from);
            }
            match clear {
                ClearWaypoint::No => {}
                ClearWaypoint::Any => {
                    if crate::waypoint_host::call(&tm, || larp_mod_api::script::map::set_waypoint_off(&tm)).is_some() {
                        *waypoint_set() = None;
                    }
                }
                ClearWaypoint::Mine => {
                    let now = current_waypoint(&tm).map(|p| [p.x, p.y]);
                    let mut set = waypoint_set();
                    let mine = waypoint_still_mine(set.as_ref(), &from, None, now);
                    if set.as_ref().is_some_and(|w| w.owner == from) {
                        *set = None;
                    }
                    drop(set);
                    if mine {
                        crate::waypoint_host::call(&tm, || larp_mod_api::script::map::set_waypoint_off(&tm));
                    }
                }
            }
            Ok(())
        })?;
        crate::props::register(vm, m, &name)?;
        vm.function("teleport", "busy", move |_, ()| Ok(crate::tp::pending()))?;
        let mm = m.clone();
        vm.function("ped", "health", move |_, ()| {
            Ok(crate::gamemode::health(&mm))
        })?;
        let mm = m.clone();
        vm.function("ped", "max_health", move |_, ()| {
            Ok(crate::gamemode::max_health(&mm))
        })?;
        let mm = m.clone();
        vm.function("ped", "set_health", move |_, value: f64| {
            if !value.is_finite() {
                return Err(mlua::Error::runtime("not a number"));
            }
            crate::gamemode::set_health(&mm, value.clamp(0.0, 100_000.0) as i32)
                .map_err(mlua::Error::runtime)
        })?;
        let mm = m.clone();
        vm.function("ped", "kill", move |_, ()| {
            crate::gamemode::kill(&mm).map_err(mlua::Error::runtime)
        })?;
        let (mm, owner) = (m.clone(), name.clone());
        vm.function("ped", "freeze", move |_, on: bool| {
            crate::gamemode::set_frozen(&mm, &owner, on).map_err(mlua::Error::runtime)
        })?;
        let (mm, owner) = (m.clone(), name.clone());
        vm.function(
            "ped",
            "respawn_at",
            move |_, (x, y, z, heading): (Option<f32>, Option<f32>, Option<f32>, Option<f32>)| {
                let place = match (x, y, z) {
                    (Some(x), Some(y), Some(z)) => {
                        let h = heading.unwrap_or(0.0);
                        if ![x, y, z, h]
                            .iter()
                            .all(|v| v.is_finite() && v.abs() < 100_000.0)
                        {
                            return Err(mlua::Error::runtime("not a place"));
                        }
                        Some((larp_mod_api::Vector3::new(x, y, z), h))
                    }
                    (None, None, None) => None,
                    _ => {
                        return Err(mlua::Error::runtime(
                            "x, y, z (and a heading), or nothing to clear",
                        ));
                    }
                };
                crate::combat::set_game_spawn(&mm, &owner, place);
                Ok(())
            },
        )?;
        // Hiding: the local ped, or this game's copy of another player.
        let owner = name.clone();
        vm.function("ped", "visible", move |_, on: bool| {
            crate::gamemode::set_hidden(&owner, crate::gamemode::Who::Me, !on).map_err(mlua::Error::runtime)
        })?;
        let (shared, owner) = (self.shared.clone(), name.clone());
        vm.function("ped", "player_visible", move |_, (id, on): (u32, bool)| {
            let me = shared.borrow().me.as_ref().map(|(me, _)| *me);
            let who = if me == Some(id) { crate::gamemode::Who::Me } else { crate::gamemode::Who::Player(id) };
            crate::gamemode::set_hidden(&owner, who, !on).map_err(mlua::Error::runtime)
        })?;
        // Only the name over another player's head (a disguise); one's own has none.
        let (shared, owner) = (self.shared.clone(), name.clone());
        vm.function("ped", "player_nameplate", move |_, (id, on): (u32, bool)| {
            if shared.borrow().me.as_ref().is_some_and(|(me, _)| *me == id) {
                return Ok(());
            }
            crate::gamemode::set_nameless(&owner, id, !on).map_err(mlua::Error::runtime)
        })?;
        let (mm, owner) = (m.clone(), name.clone());
        vm.function(
            "ped",
            "noclip",
            move |_, (on, opts): (bool, Option<mlua::Table>)| {
                let flight = match opts {
                    Some(t) => Some(crate::gamemode::Flight {
                        keys: t.get::<Option<bool>>("keys")?.unwrap_or(true),
                        speed: t.get::<Option<f32>>("speed")?.unwrap_or(f32::NAN),
                    }),
                    None => None,
                };
                crate::gamemode::set_noclip(&mm, &owner, on, flight).map_err(mlua::Error::runtime)
            },
        )?;
        vm.function(
            "ped",
            "fly",
            move |_, (forward, right, up, fast): (f32, f32, f32, Option<f32>)| {
                crate::gamemode::set_steer(forward, right, up, fast.unwrap_or(1.0))
                    .map_err(mlua::Error::runtime)
            },
        )?;
        vm.function("ped", "fly_velocity", move |_, (x, y, z): (f32, f32, f32)| {
            crate::gamemode::set_drift(x, y, z).map_err(mlua::Error::runtime)
        })?;
        let mm = m.clone();
        vm.function("ped", "vehicle", move |_, ()| {
            Ok(match crate::gamemode::vehicle(&mm) {
                None => Value::Nil,
                Some(None) => Value::Boolean(false),
                Some(Some(id)) => Value::Integer(id.into()),
            })
        })?;
        let mm = m.clone();
        vm.function("ped", "leave_vehicle", move |_, ()| {
            crate::gamemode::leave_vehicle(&mm).map_err(mlua::Error::runtime)
        })?;
        let (mm, sh) = (m.clone(), self.shared.clone());
        vm.function(
            "ped",
            "enter_vehicle",
            move |_, (id, seat): (u32, Option<i32>)| {
                let (view, race_has) = {
                    let s = sh.borrow();
                    (s.view.clone(), s.race_holds())
                };
                let seat = seat.unwrap_or(-1);
                crate::gamemode::enter_vehicle(&mm, view.as_deref(), id, seat, race_has)
                    .map_err(mlua::Error::runtime)
            },
        )?;
        let mm = m.clone();
        vm.function("ped", "weapon", move |_, ()| {
            Ok(crate::gamemode::weapon(&mm))
        })?;
        // `ped.shooting()`: a shot leaves our weapon this frame.
        let mm = m.clone();
        vm.function("ped", "shooting", move |_, ()| {
            Ok(game::player_ped(&mm).is_some_and(|ped| crate::world::shooting(&mm, ped)))
        })?;
        let mm = m.clone();
        vm.function("ped", "weapon_model", move |_, ()| {
            Ok(crate::gamemode::weapon_model(&mm))
        })?;
        let mm = m.clone();
        vm.function(
            "ped",
            "equip",
            move |_, (key, ammo): (String, Option<f64>)| {
                // Rounds a weapon given comes with: 1 to 9999.
                let ammo = ammo
                    .filter(|a| a.is_finite() && *a >= 1.0)
                    .map(|a| a.min(9999.0) as u32);
                crate::gamemode::equip(&mm, &key, ammo).map_err(mlua::Error::runtime)
            },
        )?;
        let mm = m.clone();
        vm.function("ped", "give_ammo", move |_, (key, ammo): (String, f64)| {
            let ammo = if ammo.is_finite() && ammo >= 1.0 {
                ammo.min(9999.0) as u32
            } else {
                0
            };
            crate::gamemode::give_ammo(&mm, &key, ammo).map_err(mlua::Error::runtime)
        })?;
        let mm = m.clone();
        vm.function("ped", "unequip", move |_, key: String| {
            crate::gamemode::unequip(&mm, &key).map_err(mlua::Error::runtime)
        })?;
        // Build tools: world places on the screen, and glows. (The camera is
        // upstream's `camera.get`; being kept from harm its `ped.set`.)
        let mm = m.clone();
        vm.function("world", "project", move |_, flat: Vec<f32>| {
            Ok(crate::gamemode::project(&mm, &flat))
        })?;
        let owner = name.clone();
        vm.function("world", "lights", move |_, list: Option<mlua::Table>| {
            let mut out = Vec::new();
            if let Some(list) = list {
                for l in list
                    .sequence_values::<mlua::Table>()
                    .take(crate::gamemode::MAX_LIGHTS)
                {
                    let l = l?;
                    let num = |k: &str, d: f32| -> mlua::Result<f32> {
                        Ok(l.get::<Option<f32>>(k)?.unwrap_or(d))
                    };
                    let byte = |k: &str| -> mlua::Result<u8> {
                        Ok(num(k, 255.0)?.clamp(0.0, 255.0) as u8)
                    };
                    out.push(crate::gamemode::Light {
                        at: [
                            num("x", f32::NAN)?,
                            num("y", f32::NAN)?,
                            num("z", f32::NAN)?,
                        ],
                        rgb: [byte("r")?, byte("g")?, byte("b")?],
                        range: num("range", 6.0)?,
                        intensity: num("intensity", 4.0)?,
                    });
                }
            }
            crate::gamemode::set_lights(&owner, out);
            Ok(())
        })?;
        let owner = vm.name().to_owned();
        vm.function("noclip", "set", move |_, on: bool| {
            crate::noclip::set(&owner, on);
            Ok(())
        })?;
        vm.function("noclip", "on", move |_, ()| Ok(crate::noclip::on()))?;
        // The speeds noclip flies at (m/s): no key, Shift, Alt, and the
        // longest one frame's step (m). Left out: the default; nothing at all:
        // back to the defaults.
        let owner = vm.name().to_owned();
        vm.function("noclip", "set_speeds", move |lua, t: Option<Table>| {
            let speeds = match t {
                Some(t) => {
                    let mut pairs = Vec::new();
                    for pair in t.pairs::<Value, Value>() {
                        let (k, v) = pair?;
                        let Value::String(k) = k else { return Err(mlua::Error::runtime("speeds are named: normal, fast, slow, step")) };
                        let v = match v {
                            Value::Integer(i) => Some(i as f64),
                            Value::Number(n) => Some(n),
                            _ => None,
                        };
                        pairs.push((k.to_str()?.to_owned(), v));
                    }
                    Some(crate::noclip::speeds_from(pairs).map_err(mlua::Error::runtime)?)
                }
                None => None,
            };
            crate::noclip::set_speeds(&owner, speeds);
            noclip_speeds(lua)
        })?;
        vm.function("noclip", "speeds", move |lua, ()| noclip_speeds(lua))?;
        // Whether this player may turn the sky camera off (`skycam off`): the
        // waypoint resource says so for the server's admins.
        vm.function("teleport", "sky_optional", move |_, may: bool| {
            crate::sky_cam::allow_off(may);
            Ok(())
        })?;
        // Going to a player, as `/tp <name or #id>` does: for a resource that
        // has its own `/tp`.
        vm.function("teleport", "player", move |_, who: String| {
            if who.trim().is_empty() || who.len() > 200 {
                return Err(mlua::Error::runtime("name a player"));
            }
            crate::tp::ask(&who);
            Ok(())
        })?;
        if b.name == "car-tools" {
            let shared = self.shared.clone();
            vm.function("", "car_tool", move |_, action: String| {
                if matches!(action.as_str(), "fix" | "flip") {
                    shared.borrow_mut().car_tool = Some(action);
                }
                Ok(())
            })?;
        }
        car_functions(vm, &self.shared, m)?;
        wallet_functions(vm, m)?;
        items_functions(vm, m)?;
        shop_functions(vm, m)?;
        let targets = self.shared.borrow().targets.clone();
        crate::target::api(vm, &targets)?;
        // The server's own radio station (`server_radio`): its name (nil with
        // none on the air, or with server radio switched off here), whether
        // the car is tuned to it, and tuning the car we drive.
        vm.function("station", "name", |_, ()| Ok(crate::server_radio::name()))?;
        vm.function("station", "tuned", |_, ()| Ok(crate::server_radio::tuned()))?;
        {
            let m = m.clone();
            vm.function("station", "tune", move |_, on: bool| {
                Ok(match crate::server_radio::tune(&m, on) {
                    Ok(()) => (true, None),
                    Err(why) => (false, Some(why)),
                })
            })?;
        }
        // Only the server's god resource, which lets admins alone ask.
        if b.name == crate::god::RESOURCE {
            let shared = self.shared.clone();
            vm.function("", "god", move |_, on: bool| {
                shared.borrow_mut().god = Some(on);
                crate::god::asked();
                Ok(())
            })?;
            // Whether it is on as the game has done it: nil while a change
            // is still pending (an off whose undo fails stays nil).
            vm.function("", "god_state", move |_, ()| Ok(crate::god::state()))?;
            // `/clearwanted`: our stars and the chase, on the next tick;
            // false outside free roam or without a character.
            let m = m.clone();
            vm.function("", "clear_wanted", move |_, ()| Ok(crate::wanted::ask_clear(&m)))?;
            // `/neverwanted`: stars held at 0 in free roam until it is off.
            vm.function("", "never_wanted", |_, on: bool| {
                crate::wanted::set_never(on);
                Ok(true)
            })?;
        }
        let files = b.files.clone();
        vm.function("files", "read", move |_, path: String| Ok(files.get(&path).cloned()))?;
        // A picture on a world texture, this player's view only.
        let (owner, files) = (b.name.clone(), b.files.clone());
        vm.function(
            "texture",
            "replace",
            move |lua: &Lua, (t, image): (Value, Value)| {
                crate::script_texture::replace(lua, &owner, &files, t, image)
            },
        )?;
        let owner = b.name.clone();
        vm.function("texture", "clear", move |lua: &Lua, t: Value| {
            crate::script_texture::clear(lua, &owner, t)
        })?;
        bind_locale(m, vm, b)?;
        vm.set("CLIENT", true)?;
        Ok(())
    }
}

/// An item hash as scripts write it: 1 to 8 hex digits, with or without 0x.
fn item_of(text: &str, what: &str) -> mlua::Result<u32> {
    let hex = text.trim_start_matches("0x");
    (1..=8)
        .contains(&hex.len())
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
        .ok_or_else(|| mlua::Error::runtime(format!("{what}: the item is 1 to 8 hex digits")))
}

fn count_of(n: f64, what: &str) -> mlua::Result<i64> {
    if n.is_finite() && n.fract() == 0.0 && n >= 1.0 && n <= crate::wallet::MOST as f64 {
        Ok(n as i64)
    } else {
        Err(mlua::Error::runtime(format!("{what}: the count is a whole number from 1")))
    }
}

/// An item's id as text: 32 hex digits.
fn id_text(id: &[u8; 16]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

/// An item's id back from [`id_text`]'s text.
fn id_of(text: &str, what: &str) -> mlua::Result<[u8; 16]> {
    let bad = || mlua::Error::runtime(format!("{what}: an item's id is 32 hex digits, as items.list gives it"));
    if text.len() != 32 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad());
    }
    let mut id = [0; 16];
    for (i, b) in id.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).map_err(|_| bad())?;
    }
    Ok(id)
}

/// Why the `items` calls can't be used now: only in free roam, with the world
/// up. Before that the game still puts the save's own things in place (seen: it
/// put the pistol back on the body).
fn items_wait(m: &Mod) -> Option<&'static str> {
    if !crate::story::free(m) {
        return Some("not in free roam");
    }
    let up = game::player_ped(m).is_some() && crate::world::screen_faded_in(m);
    if !up {
        return Some("the world isn't up yet");
    }
    crate::items_start::wait()
}

/// `items.list()`, `items.set(item, n, at?)` and `items.take(item, n)` (`items`):
/// what the player carries, in free roam only. What cannot be done answers
/// nil (or false) and why.
fn items_functions(vm: &Vm, m: &Mod) -> Result<(), String> {
    {
        let m = m.clone();
        vm.function("items", "list", move |lua, root: Option<usize>| {
            if let Some(why) = items_wait(&m) {
                return Ok((None, Some(why.to_owned())));
            }
            let stacks = match crate::items::list(root) {
                Ok(s) => s,
                Err(why) => return Ok((None, Some(why))),
            };
            let out = lua.create_table()?;
            for (i, s) in stacks.iter().enumerate() {
                let row = lua.create_table()?;
                row.set("root", s.root)?;
                row.set("depth", s.depth)?;
                row.set("item", format!("{:x}", s.item))?;
                row.set("slot", format!("{:x}", s.slot))?;
                row.set("n", s.quantity)?;
                row.set("id", id_text(&s.id))?;
                if s.parent != [0; 16] {
                    row.set("parent", id_text(&s.parent))?;
                }
                row.set("worn", s.worn)?;
                row.set("carried", s.carried)?;
                row.set("in_trunk", s.in_trunk)?;
                out.raw_set(i + 1, row)?;
            }
            Ok((Some(out), None))
        })?;
    }
    {
        let m = m.clone();
        vm.function("items", "set", move |_, (item, n, at): (String, f64, Option<mlua::Table>)| {
            let (item, n) = (item_of(&item, "items.set")?, count_of(n, "items.set")?);
            let hex = |key: &str| -> mlua::Result<Option<u32>> {
                match at.as_ref().map(|t| t.get::<Option<String>>(key)).transpose()?.flatten() {
                    Some(text) => item_of(&text, "items.set").map(Some),
                    None => Ok(None),
                }
            };
            let slot = hex("slot")?.unwrap_or(0);
            let pathset = hex("pathset")?.unwrap_or(0);
            if let Some(why) = items_wait(&m) {
                return Ok((false, Some(why.to_owned())));
            }
            Ok(match crate::items::set(item, n, slot, pathset) {
                Ok(()) => (true, None),
                Err(why) => (false, Some(why)),
            })
        })?;
    }
    items_one(vm, m)?;
    {
        let m = m.clone();
        vm.function("items", "take", move |_, (item, n): (String, f64)| {
            let (item, n) = (item_of(&item, "items.take")?, count_of(n, "items.take")?);
            if let Some(why) = items_wait(&m) {
                return Ok((None, Some(why.to_owned())));
            }
            Ok(match crate::items::take(item, n) {
                Ok(taken) => (Some(taken), None),
                Err(why) => (None, Some(why)),
            })
        })?;
    }
    Ok(())
}

/// The `items` calls for one entry, by its id: `add_to`, `remove`, `wear`, `carry`, `trunk`.
fn items_one(vm: &Vm, m: &Mod) -> Result<(), String> {
    fn said(done: Result<(), String>) -> (bool, Option<String>) {
        match done {
            Ok(()) => (true, None),
            Err(why) => (false, Some(why)),
        }
    }
    let mm = m.clone();
    vm.function("items", "add_to", move |_, (item, parent, slot, n): (String, String, String, Option<f64>)| {
        let (item, slot) = (item_of(&item, "items.add_to")?, item_of(&slot, "items.add_to")?);
        let (parent, n) = (id_of(&parent, "items.add_to")?, count_of(n.unwrap_or(1.0), "items.add_to")?);
        if let Some(why) = items_wait(&mm) { return Ok((None, Some(why.to_owned()))); }
        Ok(match crate::items::add_to(item, parent, slot, n) {
            Ok(put) => (Some(put), None),
            Err(why) => (None, Some(why)),
        })
    })?;
    let mm = m.clone();
    vm.function("items", "remove", move |_, (id, n): (String, Option<f64>)| {
        let (id, n) = (id_of(&id, "items.remove")?, count_of(n.unwrap_or(1.0), "items.remove")?);
        if let Some(why) = items_wait(&mm) { return Ok((false, Some(why.to_owned()))); }
        Ok(said(crate::items::remove(id, n)))
    })?;
    let mm = m.clone();
    vm.function("items", "wear", move |_, (id, on, slot): (String, bool, Option<String>)| {
        let id = id_of(&id, "items.wear")?;
        let slot = slot.map(|s| item_of(&s, "items.wear")).transpose()?.unwrap_or(0);
        if let Some(why) = items_wait(&mm) { return Ok((false, Some(why.to_owned()))); }
        Ok(said(crate::items::wear(&mm, id, slot, on)))
    })?;
    let mm = m.clone();
    vm.function("items", "carry", move |_, (id, on): (String, bool)| {
        let id = id_of(&id, "items.carry")?;
        if let Some(why) = items_wait(&mm) { return Ok((false, Some(why.to_owned()))); }
        Ok(said(crate::items::carry(&mm, id, on)))
    })?;
    let mm = m.clone();
    vm.function("items", "trunk", move |_, (id, on): (String, bool)| {
        let id = id_of(&id, "items.trunk")?;
        if let Some(why) = items_wait(&mm) { return Ok((false, Some(why.to_owned()))); }
        Ok(said(crate::items::trunk(id, on)))
    })
}

/// `wallet.get(bucket)` and `wallet.add(bucket, delta)`: the game's own money
/// ("cash", "bank" or "stash"), so a server's economy can be the money the
/// game's stores take (see `wallet`). Free roam only, where FasterMP's own
/// save is played and nothing reaches the player's story saves. A call that
/// cannot be done answers nil and why. Only "cash" can be changed.
fn wallet_functions(vm: &Vm, m: &Mod) -> Result<(), String> {
    let bucket_of = |name: &str, what: &str| {
        crate::wallet::Bucket::parse(name).ok_or_else(|| {
            mlua::Error::runtime(format!(
                "{what}: the bucket is \"cash\", \"bank\" or \"stash\""
            ))
        })
    };
    {
        let m = m.clone();
        vm.function("wallet", "get", move |_, bucket: Option<String>| {
            let bucket = bucket_of(bucket.as_deref().unwrap_or("cash"), "wallet.get")?;
            if !crate::story::free(&m) {
                return Ok((None, Some("not in free roam".to_owned())));
            }
            Ok(match crate::wallet::get(bucket) {
                Ok(n) => (Some(n), None),
                Err(why) => (None, Some(why)),
            })
        })?;
    }
    {
        let m = m.clone();
        vm.function("wallet", "owner", move |_, ()| {
            if !crate::story::free(&m) {
                return Ok((None, Some("not in free roam".to_owned())));
            }
            let Some(ped) = game::player_ped(&m) else {
                return Ok((None, Some("no player".to_owned())));
            };
            Ok(match crate::wallet::owner(ped) {
                Ok(n) => (Some(n), None),
                Err(why) => (None, Some(why)),
            })
        })?;
    }
    {
        let m = m.clone();
        vm.function("wallet", "add", move |_, (bucket, delta): (String, f64)| {
            let bucket = bucket_of(&bucket, "wallet.add")?;
            if !delta.is_finite()
                || delta.fract() != 0.0
                || delta.abs() > crate::wallet::MOST as f64
            {
                return Err(mlua::Error::runtime(
                    "wallet.add: delta is a whole number of dollars",
                ));
            }
            if !crate::story::free(&m) {
                return Ok((None, Some("not in free roam".to_owned())));
            }
            Ok(match crate::wallet::add(bucket, delta as i64) {
                Ok(n) => (Some(n), None),
                Err(why) => (None, Some(why)),
            })
        })?;
    }
    Ok(())
}

/// Where `shop.prices` writes the list, in FasterMP's own folder.
const PRICES_FILE: &str = "prices.txt";

/// An item hash given as 8 hex digits or a number.
fn shop_item(item: &mlua::Value, what: &str) -> mlua::Result<u32> {
    match item {
        mlua::Value::String(s) => {
            u32::from_str_radix(s.to_str()?.trim_start_matches("0x"), 16).ok()
        }
        mlua::Value::Integer(n) => u32::try_from(*n).ok(),
        mlua::Value::Number(n) if n.fract() == 0.0 && *n >= 0.0 && *n <= u32::MAX as f64 => {
            Some(*n as u32)
        }
        _ => None,
    }
    .ok_or_else(|| mlua::Error::runtime(format!("{what}: the item is a 32-bit hash (hex text or a number)")))
}

/// `shop.prices()`, `shop.price_of(item)` and `shop.price(item, price)`: the
/// game's own shop prices (see `shop_prices`). Free roam only.
fn shop_functions(vm: &Vm, m: &Mod) -> Result<(), String> {
    {
        let m = m.clone();
        vm.function("shop", "prices", move |_, ()| {
            if !crate::story::free(&m) {
                return Ok((None, Some("not in free roam".to_owned())));
            }
            Ok(match crate::shop_prices::write_list(&m.data_dir().join(PRICES_FILE)) {
                Ok(n) => (Some(n), None),
                Err(why) => (None, Some(why)),
            })
        })?;
    }
    {
        let m = m.clone();
        vm.function("shop", "price_of", move |_, item: mlua::Value| {
            let item = shop_item(&item, "shop.price_of")?;
            if !crate::story::free(&m) {
                return Ok(None);
            }
            Ok(crate::shop_prices::price_of(item))
        })?;
    }
    vm.function("shop", "changed", |_, ()| {
        Ok(crate::shop_prices::take_changed()
            .into_iter()
            .map(|item| format!("{item:08x}"))
            .collect::<Vec<_>>())
    })?;
    let owner = vm.name().to_owned();
    vm.function("shop", "price", move |_, (item, price): (mlua::Value, Option<f64>)| {
        let item = shop_item(&item, "shop.price")?;
        let price = match price {
            None => None,
            Some(p) if p.fract() == 0.0 && (0.0..=1_000_000_000.0).contains(&p) => Some(p as u32),
            Some(_) => {
                return Err(mlua::Error::runtime(
                    "shop.price: the price is whole dollars, 0 to 1,000,000,000",
                ));
            }
        };
        Ok(crate::shop_prices::set(&owner, item, price))
    })?;
    Ok(())
}

/// `locale.*` and `t` for a resource, with the language files it was sent
/// (`locales/<code>.json`) and its default; the language is the player's.
fn bind_locale(m: &Mod, vm: &Vm, b: &Bundle) -> Result<(), String> {
    use sixm_script::locale;
    let default = locale::index_default(b.files.get(locale::INDEX).map(String::as_str));
    let (strings, warnings) = locale::Strings::load(b.files.iter().map(|(p, t)| (p.as_str(), t.as_str())), &default);
    for w in warnings {
        m.log(&format!("resources: [{}] {w}", b.name));
        console::line_from(m, &b.name, &w, Tone::Warn);
    }
    locale::bind(vm, std::rc::Rc::new(strings), locale::Readers { here: std::rc::Rc::new(crate::lang::current), player: None })
}

/// `atm.takeover(on)`, `atm.screen_page(on)`, `atm.keep(on)`, `atm.leave()` and
/// `atm.using()`: the resource's page on the screen of the game's own ATM
/// (`atm_screen`).
fn atm_screens(vm: &Vm) -> Result<(), String> {
    let of = |act: fn(&str, bool) -> Result<bool, String>| {
        let owner = vm.name().to_owned();
        move |_: &mlua::Lua, on: bool| act(&owner, on).map_err(mlua::Error::runtime)
    };
    vm.function("atm", "takeover", of(crate::atm_screen::takeover))?;
    vm.function("atm", "screen_page", of(crate::atm_screen::screen_page))?;
    vm.function(
        "atm",
        "keep",
        of(|owner, on| Ok(crate::atm_screen::keep(owner, on))),
    )?;
    let owner = vm.name().to_owned();
    vm.function("atm", "leave", move |_, ()| {
        Ok(crate::atm_screen::leave(&owner))
    })?;
    let owner = vm.name().to_owned();
    vm.function("atm", "using", move |_, ()| {
        Ok(crate::atm_screen::used_by(&owner))
    })
}

/// The widest circle `car.clear_street` clears (m).
const STREET_REACH: f64 = 100.0;

/// What a page open over the game keeps from it while a weapon is out ([`Rt::capture`]).
const ARMED_BLOCKS: [&str; 22] = [
    "INPUT_ATTACK", "INPUT_ATTACK2", "INPUT_AIM", "INPUT_MELEE_ATTACK", "INPUT_MELEE_GRAPPLE", "INPUT_OPEN_WHEEL_MENU",
    "INPUT_JUMP", "INPUT_ENTER", "INPUT_DUCK", "INPUT_SPRINT", "INPUT_COVER", "INPUT_RELOAD", "INPUT_CONTEXT_A", "INPUT_CONTEXT_B",
    "INPUT_CONTEXT_X", "INPUT_CONTEXT_Y", "INPUT_MOVE_LR", "INPUT_MOVE_UD", "INPUT_MOVE_UP_ONLY", "INPUT_LOOK_LR", "INPUT_LOOK_UD", "INPUT_FRONTEND_PAUSE",
];

/// `car.repair()` and `car.flip()` for the car you drive, and `car.health()`
/// and `car.handling()` for the car you are in. A call that cannot be done
/// answers false and why.
/// `car.repair(car?)` and `car.flip(car?)` for the car you drive, or from
/// beside a shared car by its id, and `car.health(car?)` and `car.handling()`
/// for the car you are in. A call that cannot be done answers false and why.
/// No request is kept, so nothing is given back when the resource stops or
/// fails to start. `car.unlock_keys()` and `car.lock_keys()` too, by the same
/// rules (see `car_keys`): they keep only the clears after an unlock, which
/// go when the resource stops.
fn car_functions(vm: &Vm, shared: &Rc<RefCell<Shared>>, m: &Mod) -> Result<(), String> {
    let act = |name: &'static str, action: &'static str| {
        let (shared, m) = (shared.clone(), m.clone());
        move |_: &mlua::Lua, car: Option<Value>| {
            let car = crate::car_doors::car_id(&car.unwrap_or(Value::Nil), name).map_err(mlua::Error::runtime)?;
            let sh = shared.borrow();
            Ok(
                match crate::damage::tools::act(&m, sh.view.as_deref(), action, car) {
                    Ok(()) => (true, None),
                    Err(why) => (false, Some(why)),
                },
            )
        }
    };
    vm.function("car", "repair", act("car.repair", "fix"))?;
    vm.function("car", "flip", act("car.flip", "flip"))?;
    // Another player's game runs the car: asks the server for it, so the
    // calls above and below can change it. Nothing is held: the car is ours
    // as any car we ran last is, until someone else takes it.
    {
        let (shared, m) = (shared.clone(), m.clone());
        vm.function("car", "take", move |_, car: Value| {
            let id = crate::car_doors::car_id(&car, "car.take").map_err(mlua::Error::runtime)?
                .ok_or_else(|| mlua::Error::runtime("car.take: car is a shared car's id"))?;
            Ok(match crate::car_doors::take(&m, shared.borrow().view.as_deref(), id) {
                Ok(()) => (true, None),
                Err(why) => (false, Some(why)),
            })
        })?;
    }
    // The game's key lock on the car we drive, by `car.repair`'s rules for
    // whose car it is. Nothing is held but the two clears after an unlock,
    // which go when the resource stops.
    {
        let (shared, m, owner) = (shared.clone(), m.clone(), vm.name().to_owned());
        vm.function("car", "unlock_keys", move |_, ()| {
            let sh = shared.borrow();
            Ok(match crate::car_keys::unlock_keys(&m, sh.view.as_deref(), &owner) {
                Ok(()) => (true, None),
                Err(why) => (false, Some(why)),
            })
        })?;
    }
    {
        let (shared, m) = (shared.clone(), m.clone());
        vm.function("car", "lock_keys", move |_, ()| {
            let sh = shared.borrow();
            Ok(match crate::car_keys::lock_keys(&m, sh.view.as_deref()) {
                Ok(()) => (true, None),
                Err(why) => (false, Some(why)),
            })
        })?;
    }
    {
        // NextM: the game's own locked cars, and the car our player is getting into.
        let reach = |r: Option<f64>| r.filter(|r| r.is_finite()).map_or(4.0, |r| r.clamp(1.0, 8.0) as f32);
        let (sh, mm) = (shared.clone(), m.clone());
        vm.function("car", "locked_near", move |_, r: Option<f64>| {
            Ok(match crate::car_keys::locked_near(&mm, sh.borrow().view.as_deref(), reach(r)) {
                Ok(far) => (Value::Number(f64::from(far)), None),
                Err(why) => (Value::Boolean(false), Some(why)),
            })
        })?;
        let (sh, mm, owner) = (shared.clone(), m.clone(), vm.name().to_owned());
        vm.function("car", "pick", move |_, r: Option<f64>| {
            Ok(match crate::car_keys::pick(&mm, sh.borrow().view.as_deref(), reach(r), &owner) {
                Ok(()) => (true, None),
                Err(why) => (false, Some(why)),
            })
        })?;
        let mm = m.clone();
        vm.function("car", "entering", move |_, ()| Ok(crate::ride::entering(&mm).map_or((None, None), |(o, s)| (Some(o), Some(s)))))?;
    }
    let mm = m.clone();
    vm.function("car", "clear_street", move |_, (radius, at): (f64, Option<Table>)| {
        if !(1.0..=STREET_REACH).contains(&radius) {
            return Err(mlua::Error::runtime("car.clear_street: the radius is 1 to 100 metres"));
        }
        let at = at
            .map(|t| {
                let part = |k: &str| {
                    let v = t.get::<f64>(k).ok().filter(|v| v.is_finite());
                    v.map(|v| v as f32).ok_or_else(|| mlua::Error::runtime("car.clear_street: at is {x = , y = , z = }"))
                };
                Ok::<_, mlua::Error>(larp_mod_api::Vector3::new(part("x")?, part("y")?, part("z")?))
            })
            .transpose()?;
        Ok(match crate::race::clear_street(&mm, at, radius as f32) {
            Ok(cleared) => (Value::Integer(cleared as i64), None),
            Err(why) => (Value::Boolean(false), Some(why)),
        })
    })?;
    let pm = m.clone();
    // `peds.clear_area(radius, at?)`: the game's own people around `at` (none: the player) go.
    vm.function("peds", "clear_area", move |_, (radius, at): (f64, Option<Table>)| {
        let radius = crate::people_clear::radius(radius).map_err(mlua::Error::runtime)?;
        let at = at
            .map(|t| {
                let part = |k: &str| {
                    let v = t.get::<f64>(k).ok().filter(|v| v.is_finite());
                    v.map(|v| v as f32).ok_or_else(|| mlua::Error::runtime("peds.clear_area: at is {x = , y = , z = }"))
                };
                Ok::<_, mlua::Error>(larp_mod_api::Vector3::new(part("x")?, part("y")?, part("z")?))
            })
            .transpose()?;
        Ok(match crate::people_clear::clear(&pm, at, radius) {
            Ok(gone) => (Value::Integer(gone as i64), None),
            Err(why) => (Value::Boolean(false), Some(why)),
        })
    })?;
    let (hm, hider) = (m.clone(), vm.name().to_owned());
    // `peds.hide_area(radius, at?)`: the game's own people around `at` stay, unseen and still, so none come back.
    vm.function("peds", "hide_area", move |_, (radius, at): (f64, Option<Table>)| {
        let radius = crate::people_clear::radius(radius).map_err(mlua::Error::runtime)?;
        let at = at
            .map(|t| {
                let part = |k: &str| {
                    let v = t.get::<f64>(k).ok().filter(|v| v.is_finite());
                    v.map(|v| v as f32).ok_or_else(|| mlua::Error::runtime("peds.hide_area: at is {x = , y = , z = }"))
                };
                Ok::<_, mlua::Error>(larp_mod_api::Vector3::new(part("x")?, part("y")?, part("z")?))
            })
            .transpose()?;
        Ok(match crate::people_clear::hide(&hm, &hider, at, radius) {
            Ok(n) => (Value::Integer(n as i64), None),
            Err(why) => (Value::Boolean(false), Some(why)),
        })
    })?;
    let nm = m.clone();
    // `peds.near(radius, at?)`: the game's own people around `at` (none: the player), read only.
    vm.function("peds", "near", move |lua, (radius, at): (f64, Option<Table>)| {
        let radius = crate::people_clear::radius(radius).map_err(|_| mlua::Error::runtime("peds.near: the radius is above 0, at most 50 metres"))?;
        let at = at
            .map(|t| {
                let part = |k: &str| {
                    let v = t.get::<f64>(k).ok().filter(|v| v.is_finite());
                    v.map(|v| v as f32).ok_or_else(|| mlua::Error::runtime("peds.near: at is {x = , y = , z = }"))
                };
                Ok::<_, mlua::Error>(larp_mod_api::Vector3::new(part("x")?, part("y")?, part("z")?))
            })
            .transpose()?;
        match crate::people_clear::near(&nm, at, radius) {
            Ok(seen) => {
                let list = lua.create_table()?;
                for (i, s) in seen.iter().enumerate() {
                    let t = lua.create_table()?;
                    t.set("model", format!("{:016x}", s.model))?;
                    t.set("x", s.at.x)?;
                    t.set("y", s.at.y)?;
                    t.set("z", s.at.z)?;
                    t.set("heading", s.heading)?;
                    t.set("dead", s.dead)?;
                    list.set(i + 1, t)?;
                }
                Ok((Value::Table(list), None))
            }
            Err(why) => Ok((Value::Boolean(false), Some(why))),
        }
    })?;
    // `peds.stop(at, model, seconds?)` and `peds.go(at, model)`: one of the game's own
    // people (as `peds.near` lists them) stops and faces the player, then walks on.
    fn person_args(what: &str, at: &Table, model: &str) -> mlua::Result<(larp_mod_api::Vector3, u64)> {
        let part = |k: &str| {
            let v = at.get::<f64>(k).ok().filter(|v| v.is_finite() && v.abs() < 100_000.0);
            v.map(|v| v as f32).ok_or_else(|| mlua::Error::runtime(format!("peds.{what}: at is {{x = , y = , z = }}")))
        };
        let model = u64::from_str_radix(model.trim_start_matches("0x"), 16)
            .map_err(|_| mlua::Error::runtime(format!("peds.{what}: model is hex, as peds.near gives it")))?;
        Ok((larp_mod_api::Vector3::new(part("x")?, part("y")?, part("z")?), model))
    }
    let (on_shared, owner, om) = (shared.clone(), vm.name().to_owned(), m.clone());
    vm.function("peds", "on_spot", move |_, index: i64| {
        let ped = usize::try_from(index - 1).ok().and_then(|i| {
            on_shared.borrow().placed_guids.get(&owner).and_then(|l| l.get(i).copied().flatten())
        });
        let Some(ped) = ped else { return Ok(None) };
        let using = om.call(larp_mod_api::natives::IS_PED_USING_ANY_SCENARIO, &larp_mod_api::Args::new().guid(ped).int(0)).is_some_and(|r| r.bool());
        let task = om.call(larp_mod_api::natives::PED_HAS_USE_SCENARIO_TASK, &larp_mod_api::Args::new().guid(ped)).is_some_and(|r| r.bool());
        Ok(Some(if using { "on" } else if task { "going" } else { "no" }))
    })?;
    let sm = m.clone();
    vm.function("peds", "stop", move |_, (at, model, seconds): (Table, String, Option<f64>)| {
        let (at, model) = person_args("stop", &at, &model)?;
        let seconds = match seconds {
            None => 20.0,
            Some(v) if v.is_finite() && v >= 1.0 && v <= f64::from(crate::people_clear::STOP_LONGEST) => v as f32,
            Some(_) => return Err(mlua::Error::runtime("peds.stop: seconds is 1 to 120")),
        };
        Ok(match crate::people_clear::stop(&sm, at, model, seconds) {
            Ok(()) => (true, None),
            Err(why) => (false, Some(why)),
        })
    })?;
    let gm = m.clone();
    vm.function("peds", "go", move |_, (at, model): (Table, String)| {
        let (at, model) = person_args("go", &at, &model)?;
        Ok(crate::people_clear::go(&gm, at, model))
    })?;
    // `peds.hold_area(on)`: while kept up (called again within 1.5 s), the game makes no new people of its own.
    vm.function("peds", "hold_area", move |_, on: Option<bool>| {
        crate::people_clear::hold(on.unwrap_or(true));
        Ok(true)
    })?;
    car_door_functions(vm, shared, m)?;
    car_fireproof_function(vm, shared, m)?;
    car_dirt_functions(vm, shared, m)?;
    car_tune_functions(vm, shared, m)?;
    let handling_m = m.clone();
    {
        let (shared, m) = (shared.clone(), m.clone());
        // `car.fit(looks [, remove])`: true and how many items (removals and
        // additions) were sent to the game, or false and why. `looks` is a list of parts, or `{kit?, parts}` as
        // `car.looks()` and the server's `car_looks` give it.
        vm.function("car", "fit", move |lua, (looks, remove): (mlua::Table, Option<mlua::Table>)| {
            let answer = fit_args(&looks, remove.as_ref()).and_then(|(kit, add, remove)| {
                let sh = shared.borrow();
                crate::damage::tools::fit(&m, sh.view.as_deref(), kit, &add, &remove)
            });
            fit_answer(lua, answer)
        })?;
    }
    {
        let m = m.clone();
        // `car.looks()`: `{kit, parts = {{slot, item}, ...}}` in hex, the shape
        // `set_car_looks` takes, or nil.
        vm.function("car", "looks", move |lua, ()| {
            let Some((kit, parts)) = crate::damage::tools::looks(&m) else {
                return Ok(mlua::Value::Nil);
            };
            let t = lua.create_table()?;
            t.set("kit", format!("{kit:x}"))?;
            let list = lua.create_table()?;
            for (slot, item) in parts {
                list.push(lua.create_sequence_from([format!("{slot:x}"), format!("{item:x}")])?)?;
            }
            t.set("parts", list)?;
            Ok(mlua::Value::Table(t))
        })?;
    }
    {
        let m = m.clone();
        vm.function("car", "model", move |_, ()| Ok(crate::damage::tools::model(&m)))?;
    }
    {
        let m = m.clone();
        // `car.speed()`: metres a second and whether the engine runs, or nil.
        vm.function("car", "speed", move |_, ()| {
            Ok(crate::damage::tools::speed(&m).map_or((None, None), |(speed, on)| (Some(speed), Some(on))))
        })?;
    }
    {
        let m = m.clone();
        // `atm.near(radius?)`: the game's closest ATM, or nil.
        vm.function("atm", "near", move |lua, radius: Option<f64>| {
            let radius = crate::atm::radius(radius).map_err(mlua::Error::runtime)?;
            let Some(atm) = crate::atm::near(&m, radius) else { return Ok(None) };
            let t = lua.create_table()?;
            t.set("x", atm.at.x)?;
            t.set("y", atm.at.y)?;
            t.set("z", atm.at.z)?;
            t.set("heading", atm.heading)?;
            t.set("model", format!("{:016x}", atm.model))?;
            Ok(Some(t))
        })?;
    }
    atm_screens(vm)?;
    {
        let m = m.clone();
        // `world.raycast(from, to)`: the first thing on the line, ground included, or nil.
        vm.function("world", "raycast", move |lua, (from, to): (Table, Table)| {
            let xyz = |t: &Table| -> mlua::Result<[f64; 3]> { Ok([t.get("x")?, t.get("y")?, t.get("z")?]) };
            let (a, b) = crate::raycast::line(xyz(&from)?, xyz(&to)?).map_err(mlua::Error::runtime)?;
            let Some(hit) = crate::raycast::cast(&m, a, b) else { return Ok(None) };
            let t = lua.create_table()?;
            t.set("x", hit.at.x)?;
            t.set("y", hit.at.y)?;
            t.set("z", hit.at.z)?;
            let normal = lua.create_table()?;
            normal.set("x", hit.normal.x)?;
            normal.set("y", hit.normal.y)?;
            normal.set("z", hit.normal.z)?;
            t.set("normal", normal)?;
            if let Some(e) = hit.entity {
                t.set("entity", format!("{:016x}{:016x}", e.high, e.low))?;
            }
            Ok(Some(t))
        })?;
    }
    {
        let m = m.clone();
        // `pump.near(radius?)`: the game's closest fuel pump, or nil.
        vm.function("pump", "near", move |lua, radius: Option<f64>| {
            let radius = crate::pump::radius(radius).map_err(mlua::Error::runtime)?;
            let Some(pump) = crate::pump::near(&m, radius) else { return Ok(None) };
            let t = lua.create_table()?;
            t.set("x", pump.at[0])?;
            t.set("y", pump.at[1])?;
            t.set("z", pump.at[2])?;
            t.set("model", format!("{:016x}", pump.model))?;
            t.set("kind", pump.kind)?;
            Ok(Some(t))
        })?;
    }
    {
        let m = m.clone();
        // `world.parts(radius, at?)`: the game's own parts reaching into the sphere (none: around the
        // player), as `mod sixm parts` lists them: `{model = "0x...", kind, x?, y?, z?}`, or nil on a build
        // whose query isn't found.
        vm.function("world", "parts", move |lua, (radius, at): (f64, Option<Table>)| {
            if !(radius.is_finite() && radius > 0.0 && radius <= f64::from(crate::map_parts::MOST_RADIUS)) {
                return Err(mlua::Error::runtime("world.parts: a radius above 0, at most 50 m"));
            }
            let center = match at {
                Some(t) => {
                    let (x, y, z): (f64, f64, f64) = (t.get("x")?, t.get("y")?, t.get("z")?);
                    [x as f32, y as f32, z as f32]
                }
                None => match game::player_ped(&m).and_then(|p| game::coords(&m, p)) {
                    Some(v) => [v.x, v.y, v.z],
                    None => return Ok(None),
                },
            };
            let Some(parts) = crate::map_parts::near(center, radius as f32) else { return Ok(None) };
            let out = lua.create_table()?;
            for (i, p) in parts.iter().enumerate() {
                let t = lua.create_table()?;
                t.set("model", format!("0x{:016x}", p.model))?;
                t.set("kind", p.kind)?;
                if let Some([x, y, z]) = p.pos {
                    t.set("x", x)?;
                    t.set("y", y)?;
                    t.set("z", z)?;
                }
                out.set(i + 1, t)?;
            }
            Ok(Some(out))
        })?;
    }
    {
        let m = m.clone();
        // `world.doors(radius, at?)`: the game's loaded doors in the sphere (none: around the player),
        // nearest first, as `doorprobe` names them: `{id, x, y, z, distance, locked?, closed?}`, or nil on
        // a build whose door registry isn't found.
        vm.function("world", "doors", move |lua, (radius, at): (f64, Option<Table>)| {
            let radius = crate::door_probe::near_radius(radius).map_err(mlua::Error::runtime)?;
            let center = match at {
                Some(t) => {
                    let (x, y, z): (f64, f64, f64) = (t.get("x")?, t.get("y")?, t.get("z")?);
                    if !(x.is_finite() && y.is_finite() && z.is_finite()) {
                        return Err(mlua::Error::runtime("world.doors: at is {x, y, z}, finite numbers"));
                    }
                    larp_mod_api::Vector3::new(x as f32, y as f32, z as f32)
                }
                None => match game::player_ped(&m).and_then(|p| game::coords(&m, p)) {
                    Some(v) => v,
                    None => return Ok(None),
                },
            };
            let Ok(doors) = crate::door_probe::near(&m, center, radius) else { return Ok(None) };
            let out = lua.create_table()?;
            for (i, d) in doors.iter().enumerate() {
                let t = lua.create_table()?;
                t.set("id", format!("{:016x}", d.id))?;
                t.set("x", d.at.x)?;
                t.set("y", d.at.y)?;
                t.set("z", d.at.z)?;
                t.set("distance", d.distance)?;
                t.set("locked", d.locked)?;
                t.set("closed", d.closed)?;
                out.set(i + 1, t)?;
            }
            Ok(Some(out))
        })?;
    }
    {
        let (m, owner) = (m.clone(), vm.name().to_owned());
        // `world.hide(id, {model, x, y, z, radius})`: the game's own parts of that model in the sphere
        // stay hidden in this game (a map file's `hide`, at any time) until `world.unhide(id)` or the stop.
        vm.function("world", "hide", move |_, (id, t): (Value, Table)| {
            let id = match id {
                Value::String(s) => s.to_str().map(|s| s.to_owned()).map_err(|_| mlua::Error::runtime("world.hide: id is text or a number"))?,
                Value::Integer(n) => n.to_string(),
                _ => return Err(mlua::Error::runtime("world.hide: id is text or a number")),
            };
            if id.is_empty() || id.len() > 64 {
                return Err(mlua::Error::runtime("world.hide: id is 1 to 64 bytes"));
            }
            let model: String = t.get("model")?;
            let pos = [t.get::<f64>("x")?, t.get::<f64>("y")?, t.get::<f64>("z")?];
            let r = t.get::<Option<f64>>("radius")?.unwrap_or(1.0);
            let (model, pos, r) = crate::map_parts::script_spec(&model, pos, r).map_err(mlua::Error::runtime)?;
            Ok(match crate::map_parts::script_hide(&m, &owner, &id, model, pos, r) {
                Ok(()) => (true, None),
                Err(why) => (false, Some(why)),
            })
        })?;
    }
    {
        let (m, owner) = (m.clone(), vm.name().to_owned());
        // `world.unhide(id)`: what `world.hide(id, ...)` hid comes back.
        vm.function("world", "unhide", move |_, id: Value| {
            let id = match id {
                Value::String(s) => s.to_str().map(|s| s.to_owned()).unwrap_or_default(),
                Value::Integer(n) => n.to_string(),
                _ => return Ok(false),
            };
            Ok(crate::map_parts::script_unhide(&m, &owner, &id))
        })?;
    }
    {
        let owner = vm.name().to_owned();
        // `world.place({model, x, y, z, rx?, ry?, rz? | heading?, solid?, frozen?, distance?})`: an object only
        // this game has (furniture a client script streams itself), as a map file's: id, or nil and why.
        vm.function("world", "place", move |_, t: Table| {
            let model: String = t.get("model")?;
            let pos = [t.get::<f64>("x")?, t.get::<f64>("y")?, t.get::<f64>("z")?];
            let heading = t.get::<Option<f64>>("heading")?;
            let rz = t.get::<Option<f64>>("rz")?;
            if heading.is_some() && rz.is_some() {
                return Err(mlua::Error::runtime("world.place: rz or heading, not both"));
            }
            let rot = [
                t.get::<Option<f64>>("rx")?.unwrap_or(0.0),
                t.get::<Option<f64>>("ry")?.unwrap_or(0.0),
                rz.or(heading).unwrap_or(0.0),
            ];
            let solid = t.get::<Option<bool>>("solid")?.unwrap_or(true);
            let frozen = t.get::<Option<bool>>("frozen")?.unwrap_or(true);
            let distance = t.get::<Option<f64>>("distance")?.unwrap_or(150.0);
            let spec = crate::map_objects::script_spec(&model, pos, rot, solid, frozen, distance).map_err(mlua::Error::runtime)?;
            Ok(match crate::map_objects::script_place(&owner, spec) {
                Ok(id) => (Some(id), None),
                Err(why) => (None, Some(why)),
            })
        })?;
    }
    {
        let owner = vm.name().to_owned();
        // `world.remove(id)`: what `world.place` put there goes. Whether it was this resource's.
        vm.function("world", "remove", move |_, id: Value| {
            let id = match id {
                Value::Integer(n) if n > 0 => n as u64,
                Value::Number(n) if n.is_finite() && n > 0.0 && n.fract() == 0.0 => n as u64,
                _ => return Ok(false),
            };
            Ok(crate::map_objects::script_remove(&owner, id))
        })?;
    }
    let fuel_m = m.clone();
    let (sh, m) = (shared.clone(), m.clone());
    vm.function("car", "health", move |lua, car: Option<Value>| {
        let car = crate::car_doors::car_id(&car.unwrap_or(Value::Nil), "car.health").map_err(mlua::Error::runtime)?;
        let read = match car {
            None => crate::damage::tools::health(&m),
            Some(id) => crate::damage::tools::health_of(&m, sh.borrow().view.as_deref(), id),
        };
        let Some((body, parts)) = read else {
            return Ok(None);
        };
        let t = lua.create_table()?;
        t.set("body", body)?;
        t.set("parts", parts)?;
        Ok(Some(t))
    })?;
    let (sh, fm) = (shared.clone(), fuel_m.clone());
    vm.function("car", "fuel", move |_, car: Option<Value>| {
        let car = crate::car_doors::car_id(&car.unwrap_or(Value::Nil), "car.fuel").map_err(mlua::Error::runtime)?;
        let guid = match car {
            None => crate::fuel::own_car(&fm),
            Some(id) => sh.borrow().view.as_deref().and_then(|v| crate::objects::paint_vehicle(v, id)).map(|(g, ..)| g),
        };
        Ok(guid.and_then(|g| crate::fuel::read(&fm, g)))
    })?;
    // `car.plate(car?)`: the plate the game draws, 8 characters, or nil.
    let (sh, pm) = (shared.clone(), fuel_m.clone());
    vm.function("car", "plate", move |_, car: Option<Value>| {
        let car = crate::car_doors::car_id(&car.unwrap_or(Value::Nil), "car.plate").map_err(mlua::Error::runtime)?;
        let guid = match car {
            None => crate::fuel::own_car(&pm),
            Some(id) => sh.borrow().view.as_deref().and_then(|v| crate::objects::paint_vehicle(v, id)).map(|(g, ..)| g),
        };
        Ok(guid.and_then(|g| crate::plate::read(&pm, g)))
    })?;
    // `car.set_plate(text)`: on the car we drive, unless the server keeps its plate.
    let (sh, pm) = (shared.clone(), fuel_m.clone());
    vm.function("car", "set_plate", move |_, text: Value| {
        let text = match &text {
            Value::String(t) => crate::plate::wanted(&t.to_string_lossy()),
            _ => crate::plate::wanted(""),
        };
        let text = text.map_err(mlua::Error::runtime)?;
        let s = sh.borrow();
        let keeps = |car| {
            crate::objects::object_id_for_vehicle(car)
                .is_some_and(|id| s.entity_data.get(id, "plate").is_some_and(Json::is_string))
        };
        Ok(match crate::plate::set_own(&pm, &text, keeps) {
            Ok(()) => (true, None),
            Err(why) => (false, Some(why.why())),
        })
    })?;
    let fm = fuel_m;
    vm.function("car", "set_fuel", move |_, fraction: f64| {
        let fraction = crate::fuel::wanted(fraction).map_err(mlua::Error::runtime)?;
        Ok(match crate::fuel::set_own(&fm, fraction) {
            Ok(()) => (true, None),
            Err(why) => (false, Some(why.why())),
        })
    })?;
    vm.function("car", "handling", move |lua, ()| {
        Ok(match crate::car_handling_read::current(&handling_m) {
            Ok((reading, model)) => (
                mlua::Value::Table(handling_table(lua, &reading, model)?),
                None,
            ),
            Err(why) => (mlua::Value::Boolean(false), Some(why)),
        })
    })
}

/// `car.door([car,] door, open)` and `car.doors([car])`: a door of a car whose
/// state our game sends, and which doors are open (see `car_doors`). The
/// first answers true, or false and why. Nothing is held, and a call for a
/// door that is as asked costs the game nothing, so every frame is safe.
fn car_door_functions(vm: &Vm, shared: &Rc<RefCell<Shared>>, m: &Mod) -> Result<(), String> {
    let (sh, mm) = (shared.clone(), m.clone());
    vm.function("car", "door", move |_, (a, b, c): (Value, Value, Value)| {
        let (obj, door, open) =
            crate::car_doors::parse_door(&a, &b, &c).map_err(mlua::Error::runtime)?;
        let (view, now) = (sh.borrow(), std::time::Instant::now());
        let done = crate::car_doors::set(&mm, view.view.as_deref(), obj, door, open, now);
        Ok(match done {
            Ok(()) => (true, None),
            Err(why) => (false, Some(why.why())),
        })
    })?;
    let (sh, mm) = (shared.clone(), m.clone());
    vm.function("car", "doors", move |lua, obj: Value| {
        let obj = crate::car_doors::obj_id(&obj).map_err(mlua::Error::runtime)?;
        let view = sh.borrow();
        let Some(open) = crate::car_doors::read(&mm, view.view.as_deref(), obj) else {
            return Ok(None);
        };
        let t = lua.create_table()?;
        for (i, name) in crate::car_doors::names(open).into_iter().enumerate() {
            t.set(i + 1, name)?;
        }
        Ok(Some(t))
    })
}

/// `car.fireproof([car,] on)`: this resource keeps a car whose state our game
/// sends from burning or blowing up of itself, on the game's two switches for
/// it, until it lets go (`on` false), stops or fails to start, or the player
/// leaves (see `car_fireproof`). Answers true, or false and why. Damage is not
/// touched. A call for a car already held writes nothing more for half a
/// second, so every frame is safe.
fn car_fireproof_function(vm: &Vm, shared: &Rc<RefCell<Shared>>, m: &Mod) -> Result<(), String> {
    let (shared, m, owner) = (shared.clone(), m.clone(), vm.name().to_owned());
    vm.function("car", "fireproof", move |_, (a, b): (Value, Value)| {
        let (obj, on) = crate::car_doors::parse_fireproof(&a, &b).map_err(mlua::Error::runtime)?;
        let sh = &mut *shared.borrow_mut();
        let now = std::time::Instant::now();
        let view = sh.view.as_deref();
        let done = crate::car_fireproof::set(&m, view, &mut sh.fireproof, &owner, obj, on, now)
            .map_err(mlua::Error::runtime)?;
        Ok(match done {
            Ok(()) => (true, None),
            Err(why) => (false, Some(why.why())),
        })
    })
}

/// `car.dirt(car?)`, `car.set_dirt([car,] level)` and `car.wash(car?)`: a
/// car's dirt, 0 (clean) to 1 (see `car_dirt`). Reading is open to every
/// car here; a change goes on a car whose state our game sends, as for
/// `car.door`, and its looks take it to the others.
fn car_dirt_functions(vm: &Vm, shared: &Rc<RefCell<Shared>>, m: &Mod) -> Result<(), String> {
    let (sh, mm) = (shared.clone(), m.clone());
    vm.function("car", "dirt", move |_, car: Value| {
        let car = crate::car_doors::car_id(&car, "car.dirt").map_err(mlua::Error::runtime)?;
        Ok(crate::car_dirt::read_car(
            &mm,
            sh.borrow().view.as_deref(),
            car,
        ))
    })?;
    let (sh, mm) = (shared.clone(), m.clone());
    vm.function("car", "set_dirt", move |_, (a, b): (Value, Value)| {
        let (car, level) = crate::car_dirt::parse_set(&a, &b).map_err(mlua::Error::runtime)?;
        Ok(
            match crate::car_dirt::change_car(&mm, sh.borrow().view.as_deref(), car, Some(level)) {
                Ok(()) => (true, None),
                Err(why) => (false, Some(why)),
            },
        )
    })?;
    let (sh, mm) = (shared.clone(), m.clone());
    vm.function("car", "wash", move |_, car: Value| {
        let car = crate::car_doors::car_id(&car, "car.wash").map_err(mlua::Error::runtime)?;
        Ok(
            match crate::car_dirt::change_car(&mm, sh.borrow().view.as_deref(), car, None) {
                Ok(()) => (true, None),
                Err(why) => (false, Some(why)),
            },
        )
    })
}

/// `car.tune({power?, top?, grip?})` and `car.tuned()`: the power, the top
/// speed and the grip of the car you drive (see `car_tune`; `grip` corrects the
/// car's path every frame and is not tyre grip). The tune is kept while the
/// resource runs and goes with it, so a resource that stops or fails to start
/// leaves no car tuned (`Rt::stop`, `drop_claims`). `car.tune` answers true,
/// and why as a second value when part of it does not go on the vehicle driven
/// now: a `grip` (other than 1.0) out of a road car is dropped and the rest set,
/// and power and top speed out of a road car or motorbike are kept for the next.
fn car_tune_functions(vm: &Vm, shared: &Rc<RefCell<Shared>>, m: &Mod) -> Result<(), String> {
    let owner = vm.name().to_owned();
    let (shared, m) = (shared.clone(), m.clone());
    vm.function("car", "tune", move |_, v: Value| {
        let tune = crate::car_tune::parse(&v).map_err(mlua::Error::runtime)?;
        let (tune, why) = crate::car_tune::check(&m, shared.borrow().view.as_deref(), tune);
        crate::car_tune::set(&owner, tune);
        Ok((true, why))
    })?;
    vm.function("car", "tuned", |lua, ()| {
        let t = crate::car_tune::wanted();
        if t.is_empty() {
            return Ok(None);
        }
        let out = lua.create_table()?;
        out.set("power", t.power)?;
        out.set("top", t.top)?;
        out.set("grip", t.grip)?;
        Ok(Some(out))
    })
}

/// What `car.handling()` gives for one read: a table per section, each field a
/// plain number (a vector is `{x, y, z}`). `missing` lists sections this car's
/// map did not give, only when there are some. `probe` (addresses, as hex
/// strings) is there only when `SIXM_HANDLING_TRACE=1` was set at game start.
fn handling_table(
    lua: &mlua::Lua,
    r: &crate::car_handling_read::Reading,
    model: Option<u64>,
) -> mlua::Result<Table> {
    use crate::car_handling_read::Val;
    let out = lua.create_table()?;
    for (name, fields) in &r.sections {
        let section = lua.create_table()?;
        for (field, v) in fields {
            match v {
                Val::Num(n) => section.set(*field, f64::from(*n))?,
                Val::Whole(n) => section.set(*field, i64::from(*n))?,
                Val::Vec3([x, y, z]) => {
                    let t = lua.create_table()?;
                    t.set("x", f64::from(*x))?;
                    t.set("y", f64::from(*y))?;
                    t.set("z", f64::from(*z))?;
                    section.set(*field, t)?;
                }
            }
        }
        out.set(*name, section)?;
    }
    if !r.missing.is_empty() {
        out.set("missing", lua.create_sequence_from(r.missing.iter().copied())?)?;
    }
    if crate::car_handling_read::trace_on() {
        let p = &r.probe;
        let probe = lua.create_table()?;
        probe.set("model", model.map(|m| format!("{m:#x}")))?;
        probe.set("c17", format!("{:#x}", p.c17))?;
        probe.set("list", format!("{:#x}", p.list))?;
        probe.set("c10_is_drivetrain", p.c10_is_drivetrain)?;
        if let Some(words) = p.gear_words {
            probe.set("gear_words", lua.create_sequence_from(words.map(|w| format!("{w:#x}")))?)?;
        }
        probe.set("suspension_box", p.box_slot.map(|a| format!("{a:#x}")))?;
        if let Some(words) = p.box_array_words {
            let words = words.map(|w| format!("{w:#x}"));
            probe.set("box_array_words", lua.create_sequence_from(words)?)?;
        }
        probe.set("axle_word", p.axle_word.map(|w| format!("{w:#x}")))?;
        let slots = lua.create_table()?;
        for (name, at) in &p.slots {
            slots.set(*name, format!("{at:#x}"))?;
        }
        probe.set("slots", slots)?;
        out.set("probe", probe)?;
    }
    Ok(out)
}

/// What a script receives from `car.fit`: `true` and how many items were sent,
/// or `false` and why (nothing at all could be sent is a why, not `true, 0`).
fn fit_answer(lua: &mlua::Lua, answer: Result<usize, &'static str>) -> mlua::Result<(bool, mlua::Value)> {
    Ok(match answer {
        Ok(n) => (true, mlua::Value::Integer(n as i64)),
        Err(why) => (false, mlua::Value::String(lua.create_string(why)?)),
    })
}

/// `car.fit`'s arguments: an optional kit and the items to add and remove.
/// A list entry is a hex string (an item) or a `{slot, item}` pair.
fn fit_args(looks: &mlua::Table, remove: Option<&mlua::Table>) -> Result<(Option<u32>, Vec<u32>, Vec<u32>), &'static str> {
    let entries = |list: &mlua::Table| -> Result<Vec<Vec<String>>, &'static str> {
        let bad = "Each part is a hex string or a {slot, item} pair of hex strings.";
        // Length first: a table can hold one huge string 256 times over.
        let hash = |s: &mlua::String| -> Result<String, &'static str> {
            if s.as_bytes().len() > "0x00000000".len() {
                return Err(bad);
            }
            Ok(s.to_str().map_err(|_| bad)?.to_string())
        };
        if list.raw_len() > crate::damage::tools::MAX_FIT_ITEMS {
            return Err("Too many items.");
        }
        let mut out = Vec::new();
        for v in list.clone().sequence_values::<mlua::Value>() {
            if out.len() == crate::damage::tools::MAX_FIT_ITEMS {
                return Err("Too many items.");
            }
            out.push(match v.map_err(|_| bad)? {
                mlua::Value::String(s) => vec![hash(&s)?],
                mlua::Value::Table(t) => {
                    let mut part = Vec::with_capacity(2);
                    for v in t.sequence_values::<mlua::Value>() {
                        match v {
                            Ok(mlua::Value::String(s)) if part.len() < 2 => part.push(hash(&s)?),
                            _ => return Err(bad),
                        }
                    }
                    if part.is_empty() {
                        return Err(bad);
                    }
                    part
                }
                _ => return Err(bad),
            });
        }
        Ok(out)
    };
    let (kit, add) = match looks.raw_get::<mlua::Value>("parts").map_err(|_| "Give a list of parts.")? {
        mlua::Value::Table(parts) => {
            let kit = match looks.raw_get::<mlua::Value>("kit").map_err(|_| "The kit is a hex string.")? {
                mlua::Value::String(k) => Some(
                    (k.as_bytes().len() <= "0x00000000".len())
                        .then(|| k.to_str().ok().and_then(|k| crate::damage::tools::hex_hash(&k)))
                        .flatten()
                        .ok_or("The kit is not up to 8 hex digits.")?,
                ),
                mlua::Value::Nil => None,
                _ => return Err("The kit is a hex string."),
            };
            (kit, entries(&parts)?)
        }
        mlua::Value::Nil => {
            // A kit that is not checked would let the items go on any car.
            if !matches!(looks.raw_get::<mlua::Value>("kit"), Ok(mlua::Value::Nil)) {
                return Err("A kit goes with parts: {kit = ..., parts = {...}}.");
            }
            (None, entries(looks)?)
        }
        _ => return Err("Give a list of parts."),
    };
    let add = crate::damage::tools::fit_items(&add)?;
    let remove = match remove { Some(r) => crate::damage::tools::fit_items(&entries(r)?)?, None => Vec::new() };
    Ok((kit, add, remove))
}

#[test]
fn car_fit_takes_what_car_looks_and_car_looks_give() {
    let lua = mlua::Lua::new();
    let t = |code: &str| lua.load(code).eval::<mlua::Table>().unwrap();
    // A plain list of items, and a list to remove first.
    assert_eq!(fit_args(&t(r#"{"5945925", "0x2345c806"}"#), Some(&t(r#"{"888559ca"}"#))),
        Ok((None, vec![0x05945925, 0x2345c806], vec![0x888559ca])));
    // `car_looks` / `car.looks()` shape: kit and {slot, item} pairs, hex as `{:x}` writes it.
    assert_eq!(fit_args(&t(r#"{kit = "b15d46ff", parts = {{"805d8f10", "5945925"}, {"fdb508cb", "c3a1"}}}"#), None),
        Ok((Some(0xb15d46ff), vec![0x05945925, 0xc3a1], vec![])));
    assert!(fit_args(&t(r#"{1234}"#), None).is_err(), "numbers are not hex strings");
    assert!(fit_args(&t(r#"{kit = 5, parts = {}}"#), None).is_err(), "a kit as a number");
    assert!(fit_args(&t(r#"{kit = "zz", parts = {}}"#), None).is_err(), "a kit that is not hex");
    assert_eq!(fit_args(&t(r#"{kit = string.rep("a", 1000000), parts = {"5945925"}}"#), None),
        Err("The kit is not up to 8 hex digits."), "a kit over 10 bytes");
    assert!(fit_args(&t(r#"{parts = "5945925"}"#), None).is_err(), "parts that are not a list");
    assert!(fit_args(&t(r#"{kit = "b15d46ff", "5945925"}"#), None).is_err(), "a kit beside a plain list");
    assert!(fit_args(&t(r#"{kit = "b15d46ff"}"#), Some(&t(r#"{"888559ca"}"#))).is_err(), "a kit and only removals");
    assert!(fit_args(&t(r#"{{"1", "2", "3"}}"#), None).is_err(), "three hashes in one part");
    assert!(fit_args(&t(r#"{{"805d8f10", 5945925}}"#), None).is_err(), "a number in a pair");
    assert!(fit_args(&t(r#"{{}}"#), None).is_err(), "an empty part");
    let long = "Each part is a hex string or a {slot, item} pair of hex strings.";
    assert_eq!(fit_args(&t(r#"{"0x123456789"}"#), None), Err(long), "an item over 10 bytes");
    assert_eq!(fit_args(&t(r#"{{string.rep("a", 1000000), "5945925"}}"#), None), Err(long), "a slot over 10 bytes");
    assert_eq!(fit_args(&t(r#"{"5945925"}"#), Some(&t(r#"{string.rep("a", 1000000)}"#))), Err(long), "a removal over 10 bytes");
    assert!(fit_args(&t(r#"(function() local l = {} for i = 1, 257 do l[i] = "1" end return l end)()"#), None).is_err(), "more than 256 parts");
}

#[test]
fn a_script_gets_false_and_why_when_car_fit_could_send_nothing() {
    // `car.fit`'s own path after the car checks: its arguments, the calls (here
    // refused or let through as `sent` says), and the answer handed to Lua.
    let lua = mlua::Lua::new();
    let fit = lua.create_function(|lua, (looks, remove, sent): (mlua::Table, Option<mlua::Table>, String)| {
        let answer = fit_args(&looks, remove.as_ref()).and_then(|(_, add, remove)| {
            crate::damage::tools::send_items(&add, &remove, |_, item| match sent.as_str() {
                "all" => true,
                "none" => false,
                _ => item == 0x05945925,
            })
        });
        fit_answer(lua, answer)
    }).unwrap();
    lua.globals().set("fit", fit).unwrap();
    lua.load(r#"
        local ok, why = fit({"5945925", "c3a1"}, {"888559ca"}, "none")
        assert(ok == false and why == "Nothing could be sent.", "every call refused: " .. tostring(ok) .. " " .. tostring(why))
        ok, why = fit({"5945925"}, nil, "none")
        assert(ok == false and why == "Nothing could be sent.", "one item, refused")
        local n
        ok, n = fit({"5945925", "c3a1"}, {"888559ca"}, "all")
        assert(ok == true and n == 3, "all sent: " .. tostring(n))
        ok, n = fit({"5945925", "c3a1"}, nil, "some")
        assert(ok == true and n == 1, "one of two sent: " .. tostring(n))
        ok, why = fit({"zz"}, nil, "all")
        assert(ok == false and type(why) == "string", "bad looks are still false and why")
    "#).exec().unwrap();
}

/// Whether a map part was shown before the first resource showed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Before {
    Hidden,
    Shown,
    /// The game could not say: it is never hidden for us, in case it was
    /// the world's own.
    Unknown,
}

/// The map parts resources showed with `map.load`: for each, whether it was
/// shown before the first of them did, and the resources that hold it; and
/// the parts to hide again whose removal could not be issued yet, with when
/// each is tried next.
#[derive(Default)]
struct MapLoads {
    held: BTreeMap<u64, (Before, BTreeSet<String>)>,
    pending: BTreeMap<u64, std::time::Instant>,
}

impl MapLoads {
    /// `owner` showed part `k`, which was shown before (`shown`; None: the
    /// game could not say). A part still waiting to be hidden again was
    /// hidden before: it is ours again, not the world's.
    fn load(&mut self, owner: &str, k: u64, shown: Option<bool>) {
        let before = if self.pending.remove(&k).is_some() {
            Before::Hidden
        } else {
            match shown {
                Some(false) => Before::Hidden,
                Some(true) => Before::Shown,
                None => Before::Unknown,
            }
        };
        self.held.entry(k).or_insert_with(|| (before, BTreeSet::new())).1.insert(owner.to_owned());
    }
    /// A script hid part `k`, and the game took the call: no one holds it,
    /// nothing is left to hide.
    fn unloaded(&mut self, k: u64) {
        self.held.remove(&k);
        self.pending.remove(&k);
    }
    /// `owner` stopped at `now`: the parts to hide now, those no other
    /// resource holds that were surely hidden before. Each stays pending
    /// until [`MapLoads::hidden`]; a part the game does not take is tried
    /// again by [`MapLoads::due`], not by the next stop.
    fn release(&mut self, owner: &str, now: std::time::Instant) -> Vec<u64> {
        let (pending, mut parts) = (&mut self.pending, Vec::new());
        self.held.retain(|k, (before, owners)| {
            owners.remove(owner);
            if !owners.is_empty() { return true; }
            if *before == Before::Hidden {
                pending.insert(*k, now + MAP_PART_RETRY);
                parts.push(*k);
            }
            false
        });
        parts
    }
    /// The pending parts to try hiding again at `now`, at most `budget` of
    /// those whose turn came, the longest waiting first; each one's next
    /// turn is a [`MAP_PART_RETRY`] later, so the next call takes the others.
    fn due(&mut self, now: std::time::Instant, budget: usize) -> Vec<u64> {
        let mut ready: Vec<(std::time::Instant, u64)> =
            self.pending.iter().filter(|&(_, &at)| at <= now).map(|(&k, &at)| (at, k)).collect();
        ready.sort_unstable();
        let parts: Vec<u64> = ready.into_iter().take(budget).map(|(_, k)| k).collect();
        for &k in &parts {
            self.pending.insert(k, now + MAP_PART_RETRY);
        }
        parts
    }
    /// The removal of part `k` was issued.
    fn hidden(&mut self, k: u64) {
        self.pending.remove(&k);
    }
}

fn map_loads() -> std::sync::MutexGuard<'static, MapLoads> {
    static LOADS: std::sync::LazyLock<std::sync::Mutex<MapLoads>> = std::sync::LazyLock::new(Default::default);
    LOADS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Hides the parts in `parts` again; those the game did not take stay
/// pending ([`retry_map_parts`]).
fn hide_map_parts(m: &Mod, parts: Vec<u64>) {
    use larp_mod_api::{Args, natives as n};
    for k in parts {
        if m.call(n::REMOVE_IPL_HASH, &Args::new().u64(k)).is_some() {
            map_loads().hidden(k);
        }
    }
}

/// A resource stopped, failed to start, or the player left the server:
/// the map parts it alone showed are hidden again.
fn release_map_parts(m: &Mod, owner: &str) {
    let parts = map_loads().release(owner, std::time::Instant::now());
    hide_map_parts(m, parts);
}

/// How often hiding a part again is tried after the game did not take it.
const MAP_PART_RETRY: std::time::Duration = std::time::Duration::from_secs(1);
/// How many parts one tick tries to hide again, at most: a long list the
/// game did not take is tried over a few ticks, not all in one.
const MAP_PART_RETRIES_PER_TICK: usize = 16;

/// Each frame: tries again to hide the parts whose removal the game did not
/// take, each once a second and at most [`MAP_PART_RETRIES_PER_TICK`] in one
/// frame. Nothing most of the time.
fn retry_map_parts(m: &Mod, now: std::time::Instant) {
    let parts = map_loads().due(now, MAP_PART_RETRIES_PER_TICK);
    hide_map_parts(m, parts);
}

/// FasterMP unloading, after every resource stopped: each part still to
/// hide gets one last try, whenever its next was due, with no tick to come.
fn unload_map_parts(m: &Mod) {
    let parts = map_loads().due(std::time::Instant::now() + MAP_PART_RETRY, usize::MAX);
    hide_map_parts(m, parts);
}

/// `map.load(name)`, `map.unload(name)` and `map.loaded(name)`: map parts
/// the game ships but keeps hidden until a mission asks for them. The game
/// looks them up by a 64-bit key (REQUEST_IPL_HASH and IS_IPL_ACTIVE_HASH
/// take a qword), not by a 32-bit name hash. A part a resource showed is
/// hidden again when it stops ([`MapLoads`]).
fn map_api(vm: &Vm, m: &Mod) -> Result<(), String> {
    use larp_mod_api::{Args, natives as n};
    let key = |what: &'static str, s: String| map_part(what, &s).map_err(mlua::Error::runtime);
    let (mm, owner) = (m.clone(), vm.name().to_owned());
    vm.function("map", "load", move |_, part: String| {
        let k = key("map.load", part)?;
        // None when the game can't say: such a part is never hidden for us.
        let shown = mm.call(n::IS_IPL_ACTIVE_HASH, &Args::new().u64(k)).map(|r| r.bool());
        let ok = mm.call(n::REQUEST_IPL_HASH, &Args::new().u64(k)).is_some();
        if ok { map_loads().load(&owner, k, shown); }
        Ok(ok)
    })?;
    let mm = m.clone();
    vm.function("map", "unload", move |_, part: String| {
        let k = key("map.unload", part)?;
        // Who holds it is forgotten only once the game took the call.
        let ok = mm.call(n::REMOVE_IPL_HASH, &Args::new().u64(k)).is_some();
        if ok { map_loads().unloaded(k); }
        Ok(ok)
    })?;
    let mm = m.clone();
    vm.function("map", "loaded", move |_, part: String| {
        let k = key("map.loaded", part)?;
        Ok(mm.call(n::IS_IPL_ACTIVE_HASH, &Args::new().u64(k)).is_some_and(|r| r.bool()))
    })?;
    // The map itself, not the pause menu or another of its pages.
    vm.function("map", "is_open", |_, ()| Ok(crate::map_visibility::map_open()))?;
    // Opens the game's own map, as holding its map key does (`map_open`).
    let mm = m.clone();
    vm.function("map", "open", move |_, ()| {
        let held = holding_input() || console::is_open() || crate::menu::is_open() || crate::nui::captures_game_input();
        Ok(crate::map_open::open(&mm, held))
    })?;
    let (mm, owner) = (m.clone(), vm.name().to_owned());
    vm.function("map", "waypoint", waypoint_fn(move |place| {
        let ok = match place {
            Some((x, y, z)) => crate::waypoint_host::call(&mm, || larp_mod_api::script::map::set_new_waypoint_at_coord(&mm, x, y, z, 0)).is_some(),
            None => crate::waypoint_host::call(&mm, || larp_mod_api::script::map::set_waypoint_off(&mm)).is_some(),
        };
        if !ok {
            return (false, None);
        }
        let mut set = waypoint_set();
        let token = next_waypoint_token();
        *set = place.map(|(x, y, _)| Waypoint { owner: owner.clone(), at: [x, y], token, route: false });
        (true, place.map(|_| token))
    }))?;
    // `map.waypoint(x, y, z)` that lasts as long as the resource: when it
    // stops, the waypoint goes too, if it is still the one it set.
    let (mm, owner) = (m.clone(), vm.name().to_owned());
    vm.function("map", "route", move |_, (x, y, z): (f64, f64, f64)| {
        let Some((x, y, z)) = waypoint_place(&[Value::Number(x), Value::Number(y), Value::Number(z)]).map_err(mlua::Error::runtime)? else {
            return Ok((false, None));
        };
        if crate::waypoint_host::call(&mm, || larp_mod_api::script::map::set_new_waypoint_at_coord(&mm, x, y, z, 0)).is_none() {
            return Ok((false, None));
        }
        let token = next_waypoint_token();
        *waypoint_set() = Some(Waypoint { owner: owner.clone(), at: [x, y], token, route: true });
        Ok((true, Some(token)))
    })?;
    // Takes off the waypoint this resource set, only while it is still the
    // one the player has: not one the player or another resource set since.
    let (mm, owner) = (m.clone(), vm.name().to_owned());
    vm.function("map", "waypoint_release", move |_, token: Option<u64>| {
        let now = current_waypoint(&mm).map(|p| [p.x, p.y]);
        let mut set = waypoint_set();
        let mine = waypoint_still_mine(set.as_ref(), &owner, token, now);
        if set.as_ref().is_some_and(|w| w.owner == owner && token.is_none_or(|t| t == w.token)) {
            *set = None;
        }
        drop(set);
        Ok(mine && crate::waypoint_host::call(&mm, || larp_mod_api::script::map::set_waypoint_off(&mm)).is_some())
    })?;
    Ok(())
}

/// FiveM's `NetworkConcealPlayer(player, toggle)`: another player's copy out of
/// sight on this screen only, and kept so as it is made again. Ends with the
/// resource.
fn conceal_api(vm: &Vm) -> Result<(), String> {
    let owner = vm.name().to_owned();
    vm.function("", "NetworkConcealPlayer", move |_, (id, on): (u32, bool)| {
        crate::player_hide::ask(&owner, id, on).map_err(mlua::Error::runtime)
    })
}

/// The waypoint a resource set last with `map.waypoint`, where, and the
/// number that call returned: which resource, and which of its calls, may
/// take it off again with `map.waypoint_release`.
struct Waypoint {
    owner: String,
    at: [f32; 2],
    token: u64,
    /// Set by `map.route`: it goes when its resource stops.
    route: bool,
}

/// The routes of stopped resources, by number, to take off at the next
/// tick (stopping has no game to call).
static ROUTES_ENDED: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());

/// Resource `owner` stops: the route it set with `map.route`, if it is
/// still the waypoint it set, goes at the next tick. A waypoint it set
/// with `map.waypoint` stays, as the player's.
fn end_route(owner: &str) {
    if let Some(w) = waypoint_set().as_ref().filter(|w| w.owner == owner && w.route) {
        ROUTES_ENDED.lock().unwrap_or_else(|e| e.into_inner()).push(w.token);
    }
}

/// Takes off the routes of resources that stopped, each only while it is
/// still the waypoint that resource set.
fn take_off_ended_routes(m: &Mod) {
    take_off_ended_routes_with(|| current_waypoint(m).map(|p| [p.x, p.y]), || {
        crate::waypoint_host::call(m, || larp_mod_api::script::map::set_waypoint_off(m));
    });
}

/// `take_off_ended_routes` with the game's waypoint read by `now` and
/// taken off by `off`.
fn take_off_ended_routes_with(now: impl Fn() -> Option<[f32; 2]>, off: impl Fn()) {
    let ended = std::mem::take(&mut *ROUTES_ENDED.lock().unwrap_or_else(|e| e.into_inner()));
    for token in ended {
        let now = now();
        let mut set = waypoint_set();
        let Some(owner) = set.as_ref().filter(|w| w.token == token).map(|w| w.owner.clone()) else { continue };
        let still = waypoint_still_mine(set.as_ref(), &owner, Some(token), now);
        *set = None;
        drop(set);
        if still {
            off();
        }
    }
}

/// The number of the next waypoint set: it only goes up, whatever is
/// cleared, so an old route's number never names a newer waypoint.
fn next_waypoint_token() -> u64 {
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    LAST.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

/// A map part a resource showed is hidden when it stops, unless another
/// running resource showed it too or it was shown before (or the game could
/// not say); one a script hid is no one's.
#[test]
fn a_stopped_resources_map_parts_are_hidden_again() {
    let mut l = MapLoads::default();
    let now = std::time::Instant::now();
    l.load("a", 1, Some(false));
    l.load("b", 1, Some(false));
    l.load("a", 2, Some(false));
    l.load("a", 3, Some(true));
    l.load("a", 6, None);
    l.load("b", 4, Some(false));
    assert_eq!(l.release("a", now), vec![2], "1 is b's too, 3 was shown before, 6 may be the world's");
    l.hidden(2);
    assert_eq!(l.release("a", now), Vec::<u64>::new());
    l.unloaded(4);
    assert_eq!(l.release("b", now), vec![1]);
    l.hidden(1);
    // Shown before the first load: kept even when a later load saw it shown by us.
    l.load("c", 5, Some(true));
    l.load("d", 5, Some(true));
    assert!(l.release("c", now).is_empty() && l.release("d", now).is_empty());
}

/// A removal the game did not take keeps the part to hide, tried again a
/// second later, and a load meanwhile takes it back as ours.
#[test]
fn a_part_whose_removal_failed_stays_to_hide() {
    let mut l = MapLoads::default();
    let now = std::time::Instant::now();
    l.load("a", 7, Some(false));
    assert_eq!(l.release("a", now), vec![7]);
    // Not hidden: tried again a second later, not at another resource's stop.
    assert!(l.release("other", now).is_empty());
    assert!(l.due(now, MAP_PART_RETRIES_PER_TICK).is_empty());
    assert_eq!(l.due(now + MAP_PART_RETRY, MAP_PART_RETRIES_PER_TICK), vec![7]);
    // Loaded again before it went: hidden before, so ours to hide.
    l.load("b", 7, Some(true));
    assert!(l.pending.is_empty());
    assert_eq!(l.release("b", now), vec![7]);
    l.hidden(7);
    assert!(l.release("b", now).is_empty());
    assert!(l.due(now + MAP_PART_RETRY * 2, MAP_PART_RETRIES_PER_TICK).is_empty());
}

/// Many parts the game did not hide are tried again over a few ticks, at most
/// [`MAP_PART_RETRIES_PER_TICK`] in one, the longest waiting first, and each
/// once a second, so each one gets its turn; one hidden or loaded again
/// meanwhile is not tried.
#[test]
fn map_part_retries_are_spread_over_ticks() {
    let (mut l, per_tick) = (MapLoads::default(), MAP_PART_RETRIES_PER_TICK);
    let now = std::time::Instant::now();
    for k in 1..=20 {
        l.load("a", k, Some(false));
    }
    assert_eq!(l.release("a", now).len(), 20, "a stop tries all its parts at once");
    assert!(l.due(now, per_tick).is_empty(), "then a second later");
    let now = now + MAP_PART_RETRY;
    assert_eq!(l.due(now, per_tick), (1..=16).collect::<Vec<u64>>());
    assert_eq!(l.due(now, per_tick), vec![17, 18, 19, 20], "the next tick: the others");
    assert!(l.due(now, per_tick).is_empty(), "each once a second");
    l.hidden(1);
    l.load("b", 2, Some(true));
    assert_eq!(l.due(now + MAP_PART_RETRY, 20), (3..=20).collect::<Vec<u64>>());
    // The longest waiting first, whatever its key.
    let mut l = MapLoads::default();
    l.load("a", 9, Some(false));
    l.release("a", now);
    l.load("a", 1, Some(false));
    l.release("a", now + MAP_PART_RETRY);
    let later = now + MAP_PART_RETRY * 2;
    assert_eq!((l.due(later, 1), l.due(later, 1)), (vec![9], vec![1]));
}

/// An unload gives every part still to hide one last try: however many there
/// are, and those tried or released just before too.
#[test]
fn an_unload_tries_every_part_still_to_hide() {
    let mut l = MapLoads::default();
    let now = std::time::Instant::now();
    for k in 1..=40 {
        l.load("a", k, Some(false));
    }
    assert_eq!(l.release("a", now).len(), 40);
    let now = now + MAP_PART_RETRY;
    assert_eq!(l.due(now, MAP_PART_RETRIES_PER_TICK).len(), MAP_PART_RETRIES_PER_TICK);
    l.load("b", 41, Some(false));
    assert_eq!(l.release("b", now), vec![41]);
    // What `unload_map_parts` asks for, at `now`.
    let mut last = l.due(now + MAP_PART_RETRY, usize::MAX);
    last.sort_unstable();
    assert_eq!(last, (1..=41).collect::<Vec<u64>>());
}

/// A route goes with its resource, only while it is still that route's
/// waypoint; a waypoint set with `map.waypoint` stays.
#[test]
fn a_stopped_resources_route_is_marked_to_go_only_while_it_is_its_own() {
    let _one = WAYPOINT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let ended = || std::mem::take(&mut *ROUTES_ENDED.lock().unwrap_or_else(|e| e.into_inner()));
    ended();
    *waypoint_set() = Some(Waypoint { owner: "routes-a".into(), at: [1.0, 2.0], token: 900, route: true });
    end_route("routes-b");
    assert!(ended().is_empty(), "another resource's");
    end_route("routes-a");
    assert_eq!(ended(), vec![900]);
    *waypoint_set() = Some(Waypoint { owner: "routes-a".into(), at: [1.0, 2.0], token: 901, route: false });
    end_route("routes-a");
    assert!(ended().is_empty(), "map.waypoint's stays");
    *waypoint_set() = None;
}

/// The waypoint tests share the one waypoint record: one at a time.
#[cfg_attr(not(test), allow(dead_code))]
static WAYPOINT_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// An ended route goes at once when asked: the final stop asks right
/// after stopping every resource, with no tick to come. A waypoint set
/// between the stop and that call stays.
#[test]
fn ended_routes_go_when_taken_off_and_a_newer_waypoint_stays() {
    use std::cell::Cell;
    let _one = WAYPOINT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let _ = std::mem::take(&mut *ROUTES_ENDED.lock().unwrap_or_else(|e| e.into_inner()));
    let offs = Cell::new(0);
    *waypoint_set() = Some(Waypoint { owner: "routes-c".into(), at: [5.0, 6.0], token: 950, route: true });
    end_route("routes-c");
    take_off_ended_routes_with(|| Some([5.0, 6.0]), || offs.set(offs.get() + 1));
    assert_eq!(offs.get(), 1);
    assert!(waypoint_set().is_none());
    // Stopped, then another waypoint set before the route was taken off.
    *waypoint_set() = Some(Waypoint { owner: "routes-c".into(), at: [5.0, 6.0], token: 951, route: true });
    end_route("routes-c");
    *waypoint_set() = Some(Waypoint { owner: "routes-d".into(), at: [9.0, 9.0], token: 952, route: false });
    take_off_ended_routes_with(|| Some([9.0, 9.0]), || offs.set(offs.get() + 1));
    assert_eq!(offs.get(), 1, "the newer one stays");
    assert!(waypoint_set().is_some());
    *waypoint_set() = None;
}

#[test]
fn a_waypoint_number_is_never_given_twice() {
    let _one = WAYPOINT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let a = next_waypoint_token();
    // A clear in between changes nothing: the next is still newer.
    *waypoint_set() = None;
    let b = next_waypoint_token();
    assert!(b > a);
}

/// `teleport.to`'s `opts.clear_waypoint`.
#[derive(Debug, PartialEq)]
enum ClearWaypoint {
    No,
    /// Whatever waypoint the player has.
    Any,
    /// Only the one this resource set and the player still has.
    Mine,
}

fn clear_waypoint_option(v: Value) -> Result<ClearWaypoint, &'static str> {
    match v {
        Value::Nil | Value::Boolean(false) => Ok(ClearWaypoint::No),
        Value::Boolean(true) => Ok(ClearWaypoint::Any),
        Value::String(s) if s.as_bytes() == b"mine" => Ok(ClearWaypoint::Mine),
        _ => Err("teleport.to: opts.clear_waypoint is true, false or \"mine\""),
    }
}

#[test]
fn teleport_clear_waypoint_option_is_checked() {
    let lua = mlua::Lua::new();
    let s = |v: &str| Value::String(lua.create_string(v).unwrap());
    assert_eq!(clear_waypoint_option(Value::Nil), Ok(ClearWaypoint::No));
    assert_eq!(clear_waypoint_option(Value::Boolean(false)), Ok(ClearWaypoint::No));
    assert_eq!(clear_waypoint_option(Value::Boolean(true)), Ok(ClearWaypoint::Any));
    assert_eq!(clear_waypoint_option(s("mine")), Ok(ClearWaypoint::Mine));
    assert!(clear_waypoint_option(s("all")).is_err());
    assert!(clear_waypoint_option(Value::Integer(1)).is_err());
}

fn waypoint_set() -> std::sync::MutexGuard<'static, Option<Waypoint>> {
    static SET: std::sync::Mutex<Option<Waypoint>> = std::sync::Mutex::new(None);
    SET.lock().unwrap_or_else(|e| e.into_inner())
}

/// The player's waypoint now, as `waypoint()` reads it.
pub(crate) fn current_waypoint(m: &Mod) -> Option<larp_mod_api::Vector3> {
    let active = m.call(larp_mod_api::natives::IS_WAYPOINT_ACTIVE, &larp_mod_api::Args::new()).map(|r| r.int());
    read_marker(active, || larp_mod_api::script::map::get_waypoint_coords(m))
}

/// Whether the player's waypoint `now` is still the one `owner` set: no
/// other resource set one since, and it is where they put it (within a
/// metre; the game may move its height). Taken off or moved by the player:
/// not theirs any more. With `token`, only the waypoint of the call that
/// returned it: not a later one the same resource set.
fn waypoint_still_mine(set: Option<&Waypoint>, owner: &str, token: Option<u64>, now: Option<[f32; 2]>) -> bool {
    match (set, now) {
        (Some(w), Some(now)) => {
            w.owner == owner && token.is_none_or(|t| t == w.token) && (w.at[0] - now[0]).hypot(w.at[1] - now[1]) <= 1.0
        }
        _ => false,
    }
}

#[test]
fn a_resource_takes_off_only_the_waypoint_it_still_has() {
    let mine = Some(Waypoint { owner: "police".to_string(), at: [100.0, -50.0], token: 7, route: false });
    assert!(waypoint_still_mine(mine.as_ref(), "police", None, Some([100.4, -50.2])));
    assert!(waypoint_still_mine(mine.as_ref(), "police", Some(7), Some([100.0, -50.0])));
    // An older call's number: the resource set this one since (a blip's
    // route, then a waypoint of its own), and the old route leaves it.
    assert!(!waypoint_still_mine(mine.as_ref(), "police", Some(6), Some([100.0, -50.0])));
    // Another resource set the last one, or none was set.
    assert!(!waypoint_still_mine(mine.as_ref(), "taxi", None, Some([100.0, -50.0])));
    assert!(!waypoint_still_mine(None, "police", None, Some([100.0, -50.0])));
    // The player moved it or took it off.
    assert!(!waypoint_still_mine(mine.as_ref(), "police", None, Some([300.0, 20.0])));
    assert!(!waypoint_still_mine(mine.as_ref(), "police", None, None));
}

/// `map.waypoint` as Lua calls it: the arguments are checked as they came,
/// before `set` touches the waypoint, so a stray nil or extra argument
/// raises instead of clearing or moving the player's waypoint.
fn waypoint_fn(set: impl Fn(Option<(f32, f32, f32)>) -> (bool, Option<u64>)) -> impl Fn(&Lua, Variadic<Value>) -> mlua::Result<(bool, Option<u64>)> {
    move |_, args| Ok(set(waypoint_place(&args).map_err(mlua::Error::runtime)?))
}

/// `map.waypoint(x, y, z)` sets the player's waypoint, as a click on the
/// pause map does; the game draws its GPS route there while the player is
/// in a vehicle (none on foot); `map.waypoint()` takes it away. Exactly three numbers or nothing: no nil, string or extra.
fn waypoint_place(args: &[Value]) -> Result<Option<(f32, f32, f32)>, &'static str> {
    let num = |v: &Value| match *v {
        Value::Integer(i) => Some(i as f64),
        Value::Number(n) => Some(n),
        _ => None,
    }.filter(|n| n.is_finite() && n.abs() < 100_000.0);
    match args {
        [] => Ok(None),
        [x, y, z] => match (num(x), num(y), num(z)) {
            (Some(x), Some(y), Some(z)) => Ok(Some((x as f32, y as f32, z as f32))),
            _ => Err("map.waypoint: x, y and z, or nothing"),
        },
        _ => Err("map.waypoint: x, y and z, or nothing"),
    }
}

#[test]
fn map_waypoint_leaves_the_waypoint_alone_on_a_bad_call() {
    // The registered function itself, with `set` recording what the game would get.
    use std::{cell::RefCell, rc::Rc};
    let lua = Lua::new();
    let waypoint = Rc::new(RefCell::new(Some((1., 2., 3.))));
    let w = waypoint.clone();
    let f = lua.create_function(waypoint_fn(move |place| { *w.borrow_mut() = place; (true, None) })).unwrap();
    lua.globals().set("waypoint", f).unwrap();
    let call = |src: &str| lua.load(src).eval::<bool>();
    assert_eq!(call("return waypoint(-1731, -3975.8, 0.4)").unwrap(), true);
    assert_eq!(*waypoint.borrow(), Some((-1731., -3975.8, 0.4)));
    for bad in [
        "waypoint(nil)", "waypoint(nil, nil, nil)", "waypoint(1, 2, nil)", "waypoint(1, nil, 3)",
        "waypoint(1, 2, 3, 4)", "waypoint(1, 2, 3, nil)", "waypoint(nil, nil, nil, nil)", "waypoint(1, 2)", "waypoint(1)",
        "waypoint('1', 2, 3)", "waypoint(1, 2, '3')", "waypoint(true, 2, 3)", "waypoint({}, 2, 3)",
        "waypoint(0/0, 2, 3)", "waypoint(1, math.huge, 3)", "waypoint(1, 2, -100000)",
    ] {
        assert!(lua.load(bad).exec().is_err(), "{bad} should raise");
        assert_eq!(*waypoint.borrow(), Some((-1731., -3975.8, 0.4)), "{bad} changed the waypoint");
    }
    assert_eq!(call("return waypoint()").unwrap(), true);
    assert_eq!(*waypoint.borrow(), None);
}

/// `anim.play(dict, clip, {mode, duration, cancel_on_move})`,
/// `anim.stop([blend, dict, clip])`, `anim.playing()`, `anim.is(dict, clip)` and
/// `anim.face(dict, clip)`: a clip on our own ped only, by
/// its names. The others see it through the pose; which clips a server
/// allows is the server's to say.
fn anim_api(vm: &Vm) -> Result<(), String> {
    let owner = vm.name().to_owned();
    vm.function(
        "anim",
        "play",
        move |_, (dict, clip, opts): (String, String, Option<Table>)| {
            let how = match opts {
                Some(t) => anim_how(&t)?,
                None => crate::anim::How::default(),
            };
            crate::anim::request(&owner, &dict, &clip, how).map_err(mlua::Error::runtime)?;
            Ok(true)
        },
    )?;
    let owner = vm.name().to_owned();
    vm.function(
        "anim",
        "stop",
        move |_, (blend, dict, clip): (Option<f32>, Option<String>, Option<String>)| {
            let blend = blend.unwrap_or(1.);
            Ok(match (dict, clip) {
                // Both: what this resource played, a clip or a scenario.
                (None, None) => {
                    let clip = crate::anim::request_stop(&owner, blend);
                    crate::scenario::request_stop(&owner) || clip
                }
                (Some(dict), Some(clip)) => {
                    crate::anim::request_stop_named(&owner, blend, &dict, &clip)
                }
                _ => {
                    return Err(mlua::Error::runtime(
                        "anim.stop: a dictionary and a clip, or neither",
                    ));
                }
            })
        },
    )?;
    let owner = vm.name().to_owned();
    vm.function("anim", "playing", move |_, ()| {
        Ok(crate::anim::playing_for(&owner))
    })?;
    let owner = vm.name().to_owned();
    vm.function("anim", "is", move |_, (dict, clip): (String, String)| {
        Ok(crate::anim::is_for(&owner, &dict, &clip))
    })?;
    vm.function("anim", "face", |_, (dict, clip): (String, String)| {
        crate::talk_face::request(&dict, &clip).map_err(mlua::Error::runtime)?;
        Ok(true)
    })?;
    let owner = vm.name().to_owned();
    vm.function(
        "anim",
        "scenario",
        move |_, (hash, opts): (Value, Option<Table>)| {
            let hash = match hash {
                Value::Nil => return Ok(crate::scenario::request_stop(&owner)),
                other => scenario_hash(&other)?,
            };
            let enter = match opts {
                None => true,
                Some(t) => match t.get::<Value>("enter")? {
                    Value::Nil => true,
                    Value::Boolean(b) => b,
                    _ => return Err(mlua::Error::runtime("anim.scenario: enter is true or false")),
                },
            };
            crate::scenario::request(&owner, hash, enter);
            Ok(true)
        },
    )?;
    let owner = vm.name().to_owned();
    vm.function("anim", "scenario_is", move |_, hash: Value| {
        Ok(crate::scenario::is_for(&owner, scenario_hash(&hash)?))
    })
}

/// A scenario hash from a script: "0x03F4C5C7", "03f4c5c7" or a number.
fn scenario_hash(v: &Value) -> mlua::Result<u32> {
    let hash = match v {
        Value::String(s) => s.to_str().ok().and_then(|s| crate::scenario::parse_text(&s)),
        Value::Integer(n) => crate::scenario::parse_number(*n as f64),
        Value::Number(n) => crate::scenario::parse_number(*n),
        _ => None,
    };
    hash.ok_or_else(|| mlua::Error::runtime("anim.scenario: a hash, 8 hex digits or a number from 1 to 0xFFFFFFFF"))
}

/// `anim.play`'s options: `mode` "loop" (default) or "once", `duration` in
/// whole ms, `cancel_on_move`, `prop`, `flags`, `secondary`.
fn anim_how(t: &Table) -> mlua::Result<crate::anim::How> {
    let bad = |what: &str| mlua::Error::runtime(what.to_owned());
    let once = match t.get::<Value>("mode")? {
        Value::Nil => false,
        Value::String(s) if s.to_str()? == "loop" => false,
        Value::String(s) if s.to_str()? == "once" => true,
        _ => return Err(bad("mode: \"loop\" or \"once\"")),
    };
    let duration = match t.get::<Value>("duration")? {
        Value::Nil => None,
        Value::Integer(ms) => Some(u32::try_from(ms).map_err(|_| bad("duration: 1 to 600000 ms"))?),
        Value::Number(ms) if ms.fract() == 0. && (0. ..=f64::from(u32::MAX)).contains(&ms) => {
            Some(ms as u32)
        }
        _ => return Err(bad("duration: whole ms, 1 to 600000")),
    };
    let cancel_on_move = match t.get::<Value>("cancel_on_move")? {
        Value::Nil => false,
        Value::Boolean(b) => b,
        _ => return Err(bad("cancel_on_move: true or false")),
    };
    let prop = match t.get::<Value>("prop")? {
        Value::Nil => None,
        Value::Table(p) => {
            let model: String = p
                .get("model")
                .map_err(|_| bad("prop.model: a 64-bit model as hex"))?;
            let model = u64::from_str_radix(model.trim_start_matches("0x"), 16)
                .map_err(|_| bad("prop.model: a 64-bit model as hex"))?;
            let bone: i64 = p.get("bone").map_err(|_| bad("prop.bone: a bone number"))?;
            let bone = u16::try_from(bone).map_err(|_| bad("prop.bone: 0 to 4095"))?;
            Some(larp_net::proto::Prop {
                model,
                bone,
                offset: None,
                rotation: None,
            })
        }
        _ => return Err(bad("prop: {model = hex, bone = number}")),
    };
    let flags = match t.get::<Value>("flags")? {
        Value::Nil => None,
        Value::Integer(n) => Some(u32::try_from(n).map_err(|_| bad("flags: whole number from 0 to 0xFFFFFFFF"))?),
        Value::Number(n) if n.is_finite() && n.fract() == 0. && (0. ..=f64::from(u32::MAX)).contains(&n) => {
            Some(n as u32)
        }
        _ => return Err(bad("flags: whole number from 0 to 0xFFFFFFFF")),
    };
    let secondary = match t.get::<Value>("secondary")? {
        Value::Nil => false,
        Value::Boolean(b) => b,
        _ => return Err(bad("secondary: true or false")),
    };
    Ok(crate::anim::How {
        duration,
        once,
        cancel_on_move,
        prop,
        flags,
        secondary,
    })
}

/// `car.lights(opts)`, `car.lights()` and `car.engine(on)`: the lights, the
/// emergency light pattern and the engine of the car our player drives.
/// `opts` takes `headlights` (true or false), `indicators` ("off", "left",
/// "right" or "hazard") and `siren` (the pattern, 0 to 5: the lights only,
/// the sound is the driver's own siren button). A part left out is not this
/// resource's, and `car.lights({})` lets go of all of them. True when held,
/// false when we do not drive a car or a race has it. A resource's hold goes
/// when it stops, and when we leave the driver's seat. `car.lights()` reads
/// the car's lights, or nil. Both are cheap to call every frame.
/// `car.key_locked()` reads the game's key lock on the car we are in (see
/// `car_keys`); `car_functions` has the calls that change it.
fn car_api(vm: &Vm, m: &Mod) -> Result<(), String> {
    let (mm, owner) = (m.clone(), vm.name().to_owned());
    vm.function("car", "lights", move |lua, opts: Option<Table>| {
        let Some(opts) = opts else {
            let Some(now) = crate::car_lights::read(&mm) else {
                return Ok(Value::Nil);
            };
            let t = lua.create_table()?;
            if let Some(on) = now.headlights {
                t.set("headlights", on)?;
            }
            if let Some(mode) = now.indicators {
                t.set("indicators", indicator_name(mode))?;
            }
            if let Some(high) = now.high_beams { t.set("high_beams", high)?; }
            if let Some(level) = now.siren {
                t.set("siren", level)?;
            }
            return Ok(Value::Table(t));
        };
        let want = car_lights_from(&opts).map_err(mlua::Error::runtime)?;
        Ok(Value::Boolean(crate::car_lights::ask_lights(
            &mm, &owner, want,
        )))
    })?;
    let owner = vm.name().to_owned();
    // What this resource holds now, as `car.lights` takes it: one call can
    // change one part and keep the rest, for as long as the hold lasts.
    vm.function("car", "lights_held", move |lua, ()| {
        let held = crate::car_lights::held(&owner);
        let t = lua.create_table()?;
        if let Some(on) = held.headlights { t.set("headlights", on)?; }
        if let Some(high) = held.high_beams { t.set("high_beams", high)?; }
        if let Some(mode) = held.indicators { t.set("indicators", indicator_name(mode))?; }
        if let Some(level) = held.siren { t.set("siren", level)?; }
        Ok(t)
    })?;
    let (mm, owner) = (m.clone(), vm.name().to_owned());
    // A real boolean holds the engine; nil releases it without starting.
    vm.function("car", "engine", move |_, on: Value| {
        let on = match on {
            Value::Nil => None,
            Value::Boolean(on) => Some(on),
            _ => return Err(mlua::Error::runtime("car.engine: true, false, or nil to release")),
        };
        Ok(crate::car_lights::ask_engine(&mm, &owner, on))
    })?;
    // The game's key lock on the car we are in, read from any seat.
    let mm = m.clone();
    vm.function("car", "key_locked", move |_, ()| Ok(crate::car_keys::locked(&mm)))?;
    // Whether the local driver is pressing the horn (keyboard or controller).
    let mm = m.clone();
    vm.function("car", "horn", move |_, ()| Ok(crate::car_lights::horn(&mm)))?;
    Ok(())
}

/// `car.seats()`. Our own id comes from the resources' shared state, never
/// NET: scripts run inside the network's tick, which holds that lock, so
/// asking for it here waits on itself and the game hangs.
fn car_seats(vm: &Vm, shared: &Rc<RefCell<Shared>>, m: &Mod) -> Result<(), String> {
    // Who sits where in the car we are in: seat -1 (the driver) first.
    let mm = m.clone();
    let sh = shared.clone();
    vm.function("car", "seats", move |lua, ()| {
        let me = sh.borrow().me.as_ref().map(|(me, _)| *me);
        let Some(seats) = crate::damage::tools::seats(&mm, me) else {
            return Ok(Value::Nil);
        };
        let t = lua.create_table()?;
        for (seat, rider) in (-1i64..).zip(seats) {
            use crate::damage::tools::Rider;
            let v = match rider {
                Rider::Empty => Value::Boolean(false),
                Rider::Npc => Value::String(lua.create_string("npc")?),
                Rider::Player(id) => Value::Integer(i64::from(id)),
            };
            t.raw_set(seat, v)?;
        }
        Ok(Value::Table(t))
    })
}

fn indicator_name(mode: crate::vehicle_lights::IndicatorMode) -> &'static str {
    use crate::vehicle_lights::IndicatorMode;
    match mode {
        IndicatorMode::Off => "off",
        IndicatorMode::Left => "left",
        IndicatorMode::Right => "right",
        IndicatorMode::Hazard => "hazard",
    }
}

/// `car.lights`'s options. Anything else is a mistake, not a guess.
fn car_lights_from(t: &Table) -> Result<crate::car_lights::Lights, String> {
    use crate::vehicle_lights::IndicatorMode;
    let mut lights = crate::car_lights::Lights::default();
    for pair in t.pairs::<Value, Value>() {
        let (key, value) = pair.map_err(|e| e.to_string())?;
        let Value::String(key) = key else {
            return Err("car.lights: options are headlights, high_beams, indicators and siren".into());
        };
        match (&*key.to_str().map_err(|e| e.to_string())?, value) {
            ("headlights", Value::Boolean(on)) => lights.headlights = Some(on),
            ("headlights", _) => return Err("car.lights: headlights is true or false".into()),
            ("high_beams", Value::Boolean(on)) => lights.high_beams = Some(on),
            ("high_beams", _) => return Err("car.lights: high_beams is true or false".into()),
            ("indicators", Value::String(s)) => {
                lights.indicators = Some(match &*s.to_str().map_err(|e| e.to_string())? {
                    "off" => IndicatorMode::Off,
                    "left" => IndicatorMode::Left,
                    "right" => IndicatorMode::Right,
                    "hazard" => IndicatorMode::Hazard,
                    _ => return Err(INDICATORS.into()),
                });
            }
            ("indicators", _) => return Err(INDICATORS.into()),
            ("siren", Value::Integer(n)) if (0..=5).contains(&n) => lights.siren = Some(n as u8),
            ("siren", Value::Number(n)) if n.fract() == 0. && (0. ..=5.).contains(&n) => {
                lights.siren = Some(n as u8);
            }
            ("siren", _) => return Err("car.lights: siren is a whole number from 0 to 5".into()),
            _ => return Err("car.lights: options are headlights, high_beams, indicators and siren".into()),
        }
    }
    Ok(lights)
}

const INDICATORS: &str = "car.lights: indicators is \"off\", \"left\", \"right\" or \"hazard\"";

/// `voice.radio_held()`, for every resource: true while this player talks on
/// the radio, that is while the frames being taken go out as radio, with either
/// Radio key; then a second value says which, `"radio"` or `"radio2"`. A read
/// only: it takes no input and cannot open the microphone, which only a held
/// Radio key does. False with voice off or no `voice` resource, and with a
/// server that never armed the key.
fn radio_api(vm: &Vm) -> Result<(), String> {
    vm.function("voice", "radio_held", |_, ()| {
        Ok(radio_read(voice_running(), crate::voice::radio_key()))
    })
}

/// `voice.volume(id, level?)`, `roster` only, like `voice.mute`: how loud
/// this player hears player `id`, theirs alone. Nobody else hears the
/// change and the talker is not told; a mute still wins. With a level (0 to
/// 2, 1 as sent) it is set until the session ends: true, or false where they
/// are not here or there is no voice. Without, it is read: nil in those cases.
fn volume_api(vm: &Vm, here: impl Fn(u32) -> bool + 'static, running: impl Fn() -> bool + 'static) -> Result<(), String> {
    vm.function("voice", "volume", move |_, (id, level): (u32, mlua::Value)| {
        // A number only: Lua would turn "1" into one.
        let level = match level {
            mlua::Value::Nil => None,
            mlua::Value::Number(l) => Some(crate::voice::volume_level(l)),
            mlua::Value::Integer(l) => Some(crate::voice::volume_level(l as f64)),
            _ => Some(None),
        }
        .map(|l| l.ok_or_else(|| mlua::Error::runtime("voice.volume: a level from 0 to 2")))
        .transpose()?;
        let reachable = running() && here(id);
        Ok(match level {
            None if reachable => mlua::Value::Number(crate::voice::volume(id)),
            None => mlua::Value::Nil,
            Some(level) => {
                if reachable { crate::voice::set_volume(id, level); }
                mlua::Value::Boolean(reachable)
            }
        })
    })
}

/// What `voice.radio_held()` returns: whether the player talks on the radio, then with which key.
/// Only `true` comes with a key; `false` has none.
fn radio_read(running: bool, key: Option<&'static str>) -> (bool, Option<&'static str>) {
    let key = key.filter(|_| running);
    (key.is_some(), key)
}

/// `sound.play(file, opts?)`, `sound.stop(id)`, `sound.move(id, at)` and
/// `sound.playing(id)`: the resource's own `.opus` files from its `stream/`
/// folder ([`crate::stream_sounds`]), heard by this player only. Nothing goes
/// to other players: each player's own copy of the script plays its own.
fn sound_api(vm: &Vm, m: &Mod) -> Result<(), String> {
    fn point(t: &Table, what: &str) -> mlua::Result<[f32; 3]> {
        let get = |k: &str| t.get::<Option<f64>>(k).ok().flatten().filter(|v| v.is_finite());
        match (get("x"), get("y"), get("z")) {
            (Some(x), Some(y), Some(z)) => Ok([x as f32, y as f32, z as f32]),
            _ => Err(mlua::Error::runtime(format!("{what}: at is {{x = , y = , z = }}"))),
        }
    }
    let mm = m.clone();
    let owner = vm.name().to_owned();
    vm.function("sound", "play", move |_, (file, opts): (String, Option<Table>)| {
        let mut o = crate::stream_sounds::Options::default();
        if let Some(t) = opts {
            if let Some(at) = t.get::<Option<Table>>("at")? {
                o.at = Some(point(&at, "sound.play")?);
            }
            if let Some(r) = t.get::<Option<f64>>("range")? {
                let max = f64::from(crate::stream_sounds::RANGE_MAX);
                if !(1.0..=max).contains(&r) {
                    return Err(mlua::Error::runtime(format!("sound.play: range is 1 to {max} metres")));
                }
                o.range = r as f32;
            }
            if let Some(v) = t.get::<Option<f64>>("volume")? {
                if !(0.0..=1.0).contains(&v) {
                    return Err(mlua::Error::runtime("sound.play: volume is 0 to 1"));
                }
                o.volume = v as f32;
            }
            o.looped = t.get::<Option<bool>>("loop")?.unwrap_or(false);
            // Strict: a number or a string for walls is a mistake, not a yes.
            match t.get::<Value>("walls")? {
                Value::Nil => {}
                Value::Boolean(on) => o.walls = on,
                _ => return Err(mlua::Error::runtime("sound.play: walls is true or false")),
            }
            if o.walls && o.at.is_none() {
                return Err(mlua::Error::runtime("sound.play: walls needs at, a place to hear through walls from"));
            }
        }
        Ok(match crate::stream_sounds::play(&mm, &owner, &file, o) {
            Ok(id) => (Value::Integer(i64::from(id)), None),
            Err(why) => (Value::Boolean(false), Some(why)),
        })
    })?;
    let owner = vm.name().to_owned();
    vm.function("sound", "stop", move |_, id: i64| {
        Ok(u32::try_from(id).is_ok_and(|id| crate::stream_sounds::stop(&owner, id)))
    })?;
    let owner = vm.name().to_owned();
    vm.function("sound", "move", move |_, (id, at): (i64, Table)| {
        let at = point(&at, "sound.move")?;
        Ok(u32::try_from(id).is_ok_and(|id| crate::stream_sounds::place(&owner, id, at)))
    })?;
    let owner = vm.name().to_owned();
    vm.function("sound", "playing", move |_, id: i64| {
        Ok(u32::try_from(id).is_ok_and(|id| crate::stream_sounds::playing(&owner, id)))
    })
}

/// `phone.available()`, `phone.take(app, on)` and `phone.events()`: the
/// game's own phone. A resource takes a stock app (its tile id as 8 hex
/// digits): launching it opens nothing in the game and comes to the
/// resource as a `taken` event, so it can show its own app in its place.
/// Purely local; what an app does is still the server's to decide.
fn phone_api(vm: &Vm) -> Result<(), String> {
    vm.function("phone", "available", |_, ()| Ok(crate::game_phone::available()))?;
    // The phone in the player's hand: its state number (-1 away) and the
    // state's name, nil for a number not seen yet; nil, nil before the game
    // has been read.
    vm.function("phone", "state", |_, ()| {
        Ok(crate::phone_held::state().map_or((None, None), |s| (Some(s), crate::phone_held::name(s))))
    })?;
    let owner = vm.name().to_owned();
    vm.function("phone", "take", move |_, (app, on): (String, Option<bool>)| {
        let app = crate::game_phone::parse_app(&app)
            .ok_or_else(|| mlua::Error::runtime("app: the tile id as 8 hex digits"))?;
        crate::game_phone::take(&owner, app, on.unwrap_or(true)).map_err(mlua::Error::runtime)
    })?;
    // An app of the resource's in the game phone's home grid: `name` its key,
    // `words` the tile's name, `icon` a stock app whose icon it shows. Its
    // launch comes as a `taken` event with the returned id. With `screen` (a
    // stock app's id) the tile opens that app's screen instead: its rows come
    // as `row`/`select` events of the returned id, and `phone.screen_texts`
    // gives it its words while it is open.
    let owner = vm.name().to_owned();
    vm.function(
        "phone",
        "app_add",
        move |_, (name, words, icon, screen): (String, String, Option<String>, Option<String>)| {
            let stock = |v: Option<String>, what: &str| match v {
                Some(i) => crate::game_phone::parse_app(&i)
                    .filter(|a| crate::game_phone::known_stock(*a))
                    .ok_or_else(|| mlua::Error::runtime(format!("{what}: a stock app's id as 8 hex digits"))),
                None => Ok(0),
            };
            let screen = stock(screen, "screen")?;
            let icon = match stock(icon, "icon")? {
                0 => screen,
                i => i,
            };
            crate::game_home::app_add(&owner, &name, &words, icon, false, screen)
                .map(|id| format!("{id:08x}"))
                .map_err(mlua::Error::runtime)
        },
    )?;
    // A picture from a PNG the resource sent as base64 text (bundles carry
    // text): its key, for `phone.app_icon`. Local to this game only.
    let owner = vm.name().to_owned();
    vm.function("phone", "picture", move |_, (name, data): (String, String)| {
        use base64::Engine as _;
        if data.len() > 1_400_000 {
            return Err(mlua::Error::runtime("picture: at most 1 MB of PNG"));
        }
        let clean: String = data.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(clean.as_bytes())
            .map_err(|e| mlua::Error::runtime(format!("picture: not base64: {e}")))?;
        crate::game_picture::load(&owner, &name, &bytes)
            .map(|key| format!("{key:016x}"))
            .map_err(mlua::Error::runtime)
    })?;
    // The phone opens straight into this app of the resource's (a skin):
    // the home screen is never stayed on. nil gives the home screen back.
    let owner = vm.name().to_owned();
    vm.function("phone", "skin", move |_, name: Option<String>| {
        crate::game_home::set_skin(&owner, name.as_deref()).map_err(mlua::Error::runtime)
    })?;
    // The resource's own NUI page on the phone's screen: a picture of
    // its own, to show in a borrowed Gallery's viewer, that the page is drawn
    // into while it changes. nil puts the page back over the game.
    let owner = vm.name().to_owned();
    vm.function("phone", "screen_page", move |_, name: Option<String>| {
        match name {
            Some(name) => crate::game_picture::screen_page(&owner, &name)
                .map(|key| Some(format!("{key:016x}")))
                .map_err(mlua::Error::runtime),
            None => {
                crate::game_picture::screen_page_off(&owner);
                Ok(None)
            }
        }
    })?;
    // The phone's own screen shows the resource's screen page (phone.screen_page)
    // from the next time the phone is taken out, whatever the phone, with no
    // app or Gallery in between: true, or false for the game's screen again.
    let owner = vm.name().to_owned();
    vm.function("phone", "takeover", move |_, on: bool| {
        crate::game_picture::takeover(&owner, on).map_err(mlua::Error::runtime)
    })?;
    // With the screen taken over: a stock app (8 hex digits: "25584db6" Camera,
    // "590c3b27" Snapmatic) kept selected on the stock phone underneath, nil for
    // none. `phone.native_go()` lets the next launch (the player's Enter) open
    // it; `phone.native_open()` says whether it is open now (nothing is held back
    // while it is, until it goes back to its home or the phone is put away).
    // Only the resource holding the phone's screen (phone.takeover) chooses it.
    let owner = vm.name().to_owned();
    vm.function("phone", "native", move |_, app: Option<String>| {
        if !crate::game_picture::holds_takeover(&owner) {
            return Ok(false);
        }
        let v = match app.as_deref() {
            None | Some("") => 0,
            Some(t) => u32::from_str_radix(t.trim_start_matches("0x"), 16).map_err(|_| mlua::Error::runtime("phone.native: 8 hex digits"))?,
        };
        if v != 0 && !crate::game_phone::STOCK_APPS.contains(&v) {
            return Err(mlua::Error::runtime("phone.native: not a stock app"));
        }
        crate::game_phone::NATIVE_APP.store(v, std::sync::atomic::Ordering::Release);
        if v == 0 {
            crate::game_phone::NATIVE_GO.store(false, std::sync::atomic::Ordering::Release);
        }
        Ok(true)
    })?;
    let owner = vm.name().to_owned();
    vm.function("phone", "native_go", move |_, on: Option<bool>| {
        if !crate::game_picture::holds_takeover(&owner) {
            return Ok(false);
        }
        crate::game_phone::NATIVE_GO.store(on.unwrap_or(true), std::sync::atomic::Ordering::Release);
        Ok(true)
    })?;
    // A photo of the game's frame as the game drew it (none of the servers'
    // pages or menus on it): `phone.photo()` asks (false while one is under way),
    // `phone.photo_poll()` gives nil until it is ready, then the PNG as base64
    // text (at most 1280 wide), or false and why.
    let owner = vm.name().to_owned();
    vm.function("phone", "photo", move |_, max_width: Option<u32>| Ok(crate::game_picture::photo_start(&owner, max_width.unwrap_or(1280).clamp(64, 1280))))?;
    let owner = vm.name().to_owned();
    vm.function("phone", "photo_poll", move |_, ()| {
        Ok(match crate::game_picture::photo_poll(&owner) {
            None => (None, None),
            Some(Ok(b64)) => (Some(b64), None),
            Some(Err(e)) => (None, Some(e)),
        })
    })?;
    vm.function("phone", "native_open", |_, ()| Ok(crate::game_phone::NATIVE_OPEN.load(std::sync::atomic::Ordering::Acquire)))?;
    let owner = vm.name().to_owned();
    vm.function("phone", "app_icon", move |_, (name, key): (String, String)| {
        let key = u64::from_str_radix(key.trim_start_matches("0x"), 16)
            .ok()
            .filter(|k| *k != 0)
            .ok_or_else(|| mlua::Error::runtime("key: a picture's key from phone.picture"))?;
        crate::game_home::app_icon(&owner, &name, key).map_err(mlua::Error::runtime)
    })?;
    // A picture of the borrowed screen (the title's key) shown as one of ours
    // (a key from phone.picture) while the app is open; nil: the title's again.
    let owner = vm.name().to_owned();
    vm.function("phone", "screen_picture", move |_, (name, from, to): (String, String, Option<String>)| {
        let key = |k: &str| u64::from_str_radix(k.trim_start_matches("0x"), 16).ok().filter(|k| *k != 0);
        let from = key(&from).ok_or_else(|| mlua::Error::runtime("from: the screen's picture key, 16 hex digits"))?;
        let to = match to {
            Some(t) => key(&t).ok_or_else(|| mlua::Error::runtime("to: a picture's key from phone.picture"))?,
            None => 0,
        };
        crate::game_home::screen_picture(&owner, &name, from, to).map_err(mlua::Error::runtime)
    })?;
    // The albums an app borrowing the Gallery shows, and nothing else: a list
    // of { title = words, cover = key?, photos = { key, ... } } (keys from
    // phone.picture; no cover: the first photo).
    let owner = vm.name().to_owned();
    vm.function("phone", "screen_gallery", move |_, (name, albums): (String, mlua::Table)| {
        let key = |k: &str| u64::from_str_radix(k.trim_start_matches("0x"), 16).ok().filter(|k| *k != 0);
        let mut list = Vec::new();
        for album in albums.sequence_values::<mlua::Table>() {
            let album = album?;
            let title: String = album.get("title")?;
            let cover = match album.get::<Option<String>>("cover")? {
                Some(c) => key(&c).ok_or_else(|| mlua::Error::runtime("cover: a picture's key from phone.picture"))?,
                None => 0,
            };
            let mut photos = Vec::new();
            if let Some(t) = album.get::<Option<mlua::Table>>("photos")? {
                for p in t.sequence_values::<String>() {
                    photos.push(key(&p?).ok_or_else(|| mlua::Error::runtime("photos: keys from phone.picture"))?);
                }
            }
            list.push((title, cover, photos));
        }
        crate::game_home::screen_gallery(&owner, &name, list).map_err(mlua::Error::runtime)
    })?;
    // Extra rows (0 to 2) the app's borrowed Settings screen shows.
    let owner = vm.name().to_owned();
    vm.function("phone", "screen_rows", move |_, (name, extra): (String, u8)| {
        crate::game_home::screen_rows(&owner, &name, extra).map_err(mlua::Error::runtime)
    })?;
    // The rows of an app's list page (its row 1 opens it): up to 11 words,
    // an empty table for no list.
    let owner = vm.name().to_owned();
    vm.function("phone", "screen_list", move |_, (name, rows): (String, mlua::Table)| {
        let mut list = Vec::new();
        for words in rows.sequence_values::<String>() {
            let words = words?;
            if words.len() > 256 {
                return Err(mlua::Error::runtime("rows: at most 256 bytes each"));
            }
            list.push(words);
        }
        crate::game_home::screen_list(&owner, &name, list).map_err(mlua::Error::runtime)
    })?;
    // The words an app's borrowed screen shows while it is open: a table of
    // label (8 hex digits or a name) = words.
    let owner = vm.name().to_owned();
    vm.function("phone", "screen_texts", move |_, (name, texts): (String, mlua::Table)| {
        let mut list = Vec::new();
        for pair in texts.pairs::<String, String>() {
            let (label, words) = pair?;
            let label = crate::game_text::parse_label(&label).ok_or_else(|| mlua::Error::runtime("label: 8 hex digits or a label name"))?;
            if words.len() > 256 {
                return Err(mlua::Error::runtime("words: at most 256 bytes"));
            }
            list.push((label, words));
        }
        crate::game_home::screen_texts(&owner, &name, list).map_err(mlua::Error::runtime)
    })?;
    let owner = vm.name().to_owned();
    vm.function("phone", "app_remove", move |_, name: String| Ok(crate::game_home::app_remove(&owner, &name)))?;
    // The player's phone model (a 64-bit model hash as 16 hex digits), pinned so
    // the phone is the same each time it comes out; nil lets the game pick again.
    // Returns the model pinned now, or nil.
    // The phone another player holds, as their copy shows it here (what they
    // chose with phone.model, passed on by the resource, e.g. through player_data).
    let owner = vm.name().to_owned();
    vm.function("phone", "copy_model", move |_, (id, model): (u32, Option<String>)| {
        let m = match model.as_deref() {
            None | Some("") => None,
            Some(h) => Some(u64::from_str_radix(h.trim_start_matches("0x"), 16).map_err(|_| mlua::Error::runtime("phone.copy_model: id, 16 hex digits or nil"))?),
        };
        Ok(crate::phone_model::set_remote(&owner, id, m))
    })?;
    let owner = vm.name().to_owned();
    vm.function("phone", "model", move |_, model: Option<String>| {
        let m = match model.as_deref() {
            None | Some("") => None,
            Some(h) => Some(u64::from_str_radix(h.trim_start_matches("0x"), 16).map_err(|_| mlua::Error::runtime("phone.model: 16 hex digits, or nil"))?),
        };
        crate::phone_model::set(Some(&owner), m).map_err(mlua::Error::runtime)?;
        Ok(crate::phone_model::pinned().map(|m| format!("{m:016x}")))
    })?;
    let owner = vm.name().to_owned();
    vm.function("phone", "hide", move |_, (app, on): (String, Option<bool>)| {
        let app = crate::game_phone::parse_app(&app)
            .filter(|a| crate::game_phone::known_stock(*a))
            .ok_or_else(|| mlua::Error::runtime("app: a stock app's id as 8 hex digits"))?;
        crate::game_home::hide(&owner, app, on.unwrap_or(true)).map_err(mlua::Error::runtime)
    })?;
    // The choices made in `app` (a stock app id or one of the resource's
    // own tiles' ids) stop reaching the game and come as `select` events.
    let owner = vm.name().to_owned();
    vm.function("phone", "capture", move |_, (app, on): (String, Option<bool>)| {
        let app = crate::game_phone::parse_app(&app).ok_or_else(|| mlua::Error::runtime("app: 8 hex digits"))?;
        crate::game_phone::capture(&owner, app, on.unwrap_or(true)).map_err(mlua::Error::runtime)
    })?;
    let owner = vm.name().to_owned();
    vm.function("phone", "events", move |lua, ()| {
        let list = lua.create_table()?;
        for (i, e) in crate::game_phone::events_for(&owner).into_iter().enumerate() {
            let t = lua.create_table()?;
            t.set("kind", e.kind.name())?;
            t.set("app", format!("{:08x}", e.app))?;
            t.set("index", e.raw[1])?;
            t.set("id", format!("{:08x}", e.raw[2]))?;
            t.set("list", e.list)?;
            list.set(i + 1, t)?;
        }
        Ok(list)
    })
}

/// `text.set(label, words)`, `text.clear(label)` and `text.get(label)`: the
/// game's own texts with other words (an app's name in the game's phone, the
/// rows of a screen it borrows). A label is 8 hex digits or its name. Each
/// label is one resource's at a time; all go back when it stops. Local only.
fn text_api(vm: &Vm) -> Result<(), String> {
    let bad = || mlua::Error::runtime("label: 8 hex digits or a label name");
    let owner = vm.name().to_owned();
    vm.function("text", "set", move |_, (label, words): (String, String)| {
        let label = crate::game_text::parse_label(&label).ok_or_else(bad)?;
        crate::game_text::set(&owner, label, &words).map_err(mlua::Error::runtime)
    })?;
    let owner = vm.name().to_owned();
    vm.function("text", "clear", move |_, label: String| {
        let label = crate::game_text::parse_label(&label).ok_or_else(bad)?;
        Ok(crate::game_text::clear(&owner, label))
    })?;
    vm.function("text", "get", move |_, label: String| {
        let label = crate::game_text::parse_label(&label).ok_or_else(bad)?;
        Ok(crate::game_text::get(label))
    })?;
    vm.function("text", "label", |_, words: String| {
        crate::game_text::label(&words).map(|h| format!("{h:08x}")).map_err(mlua::Error::runtime)
    })?;
    vm.function("text", "hash", |_, name: String| {
        Ok(crate::game_text::parse_label(&name).map(|h| format!("{h:08x}")))
    })
}

#[cfg(test)]
mod car_tests;

#[cfg(test)]
mod ragdoll_tests;

#[cfg(test)]
mod seat_leave_tests {
    use super::{leave_flag, leave_jump, leave_refusal};

    #[test]
    fn only_a_boolean_jump_is_taken() {
        let lua = mlua::Lua::new();
        let jump = |src: &str| match lua.load(src).eval::<Option<mlua::Table>>() {
            Ok(t) => leave_jump(t),
            Err(e) => panic!("{e}"),
        };
        assert_eq!(jump("nil").ok(), Some(false));
        assert_eq!(jump("{}").ok(), Some(false));
        assert_eq!(jump("{jump = false}").ok(), Some(false));
        assert_eq!(jump("{jump = true}").ok(), Some(true));
        for bad in ["{jump = 1}", "{jump = 'yes'}", "{eject = true}", "{true}", "{jump = true, x = 1}"] {
            let err = jump(bad).unwrap_err().to_string();
            assert!(err.contains("seat.leave"), "{bad}: {err}");
        }
    }

    #[test]
    fn jumping_out_is_flag_16_and_the_default_is_the_games_own_way() {
        assert_eq!(leave_flag(false), 0);
        assert_eq!(leave_flag(true), 16);
    }

    #[test]
    fn only_a_seated_player_free_to_move_is_asked_out() {
        assert_eq!(leave_refusal(Some(true), false, false, None), None);
        assert_eq!(leave_refusal(Some(false), false, false, None), Some("not in a vehicle"));
        assert_eq!(leave_refusal(None, false, false, None), Some("no native"));
        assert_eq!(leave_refusal(Some(true), true, false, None), Some("moving"));
        assert_eq!(leave_refusal(Some(true), false, true, None), Some("racing"));
        assert_eq!(leave_refusal(Some(true), false, false, Some("dead")), Some("dead"));
        // On foot says so, whatever else holds.
        assert_eq!(leave_refusal(Some(false), true, true, Some("dead")), Some("not in a vehicle"));
    }
}

#[cfg(test)]
mod ped_water_tests {
    use super::water_depth;

    #[test]
    fn the_depth_is_always_a_number_from_0_to_1() {
        assert_eq!(water_depth(Some(0.0)), 0.0);
        assert_eq!(water_depth(Some(0.5)), 0.5);
        assert_eq!(water_depth(Some(1.0)), 1.0);
        // No answer from the game reads dry.
        assert_eq!(water_depth(None), 0.0);
        // A reading out of range or not a number stays in range.
        assert_eq!(water_depth(Some(-1.0)), 0.0);
        assert_eq!(water_depth(Some(1.7)), 1.0);
        assert_eq!(water_depth(Some(f32::NAN)), 0.0);
        assert_eq!(water_depth(Some(f32::INFINITY)), 0.0);
    }
}

#[cfg(test)]
mod dirt_tests;

#[cfg(test)]
mod door_tests;

#[cfg(test)]
mod tune_tests;
#[cfg(test)]
mod key_tests;
#[cfg(test)]
mod store_tests;
#[cfg(test)]
mod interior_tests;

#[cfg(test)]
pub(crate) mod input_tests {
    #[test]
    fn the_games_menu_counts_no_key_another_resource_holds() {
        let mut s = super::Shared::default();
        assert!(!s.others_hold("race"));
        s.capture.insert("race".into(), super::Claim::default());
        assert!(!s.others_hold("race"), "its own hold is no one else's");
        s.capture.insert("pedpicker".into(), super::Claim::default());
        assert!(s.others_hold("race"), "a panel over the menu has the keys");
        s.capture.clear();
        s.text.insert("chat".into(), super::Claim::default());
        assert!(s.others_hold("race"));
    }

    #[test]
    fn movement_never_crosses_lives_or_connections() {
        let mut rt = super::Runtime::default();
        let ped = larp_mod_api::Guid { low: 1, high: 0 };
        let arm = || Some((7,"42".to_owned(),std::time::Instant::now(),ped));
        let event = || vec![Json::from("bring"),"42".into(),1.into(),7.into(),serde_json::json!([[1050,30],[1000,29],[0,9]])];
        rt.intent = arm(); rt.change_server();
        assert!(rt.intent.is_none());
        for live in [None, Some(larp_mod_api::Guid { low: 2, high: 0 })] {
            rt.intent = arm(); rt.check_intent(live);
            rt.movement(event());
            assert!(rt.visit.is_none());
        }
        rt.intent = arm(); rt.check_intent(Some(ped));
        rt.movement(event());
        let (id,stamp,anchors,slot) = rt.visit.take().unwrap();
        assert_eq!(slot, None);
        assert_eq!((id,stamp),(7,1));
        assert!(anchors.contains(&Some((0,9))) && !anchors.contains(&Some((0,8))));
        rt.movement(event()); assert!(rt.visit.is_none());
        rt.intent = Some((7,String::new(),std::time::Instant::now(),ped));
        let mut go = event(); go[0] = "goto".into(); go[1] = "".into();
        rt.movement(go); assert_eq!(rt.visit.take(),Some((7,1,anchors,None)));
        // An admin's move needs no intent here; a visit or invitation still does.
        let mut summon = event();
        summon[0] = "summon".into();
        summon[1] = "".into();
        rt.movement(summon.clone());
        assert_eq!(rt.visit.take(), Some((7, 1, anchors, None)));
        let mut go = event();
        go[0] = "goto".into();
        go[1] = "".into();
        rt.movement(go);
        rt.movement(event());
        assert!(rt.visit.is_none());
        summon[1] = "42".into();
        rt.movement(summon);
        assert!(rt.visit.is_none());
    }

    #[test]
    fn switching_receivers_keeps_only_incoming_events() {
        use super::{Event, Runtime, Out};
        let mut rt = Runtime::default();
        rt.wanted.insert("chat".into(), "same".into());
        let (vm, _) = editor();
        rt.running.insert(
            "chat".into(),
            super::Running {
                vm: Rc::new(vm),
                hash: "same".into(),
            },
        );
        rt.queue.push(Event::Notice("old".into()));
        rt.shared.borrow_mut().out.push(Out::Command("old".into()));
        rt.change_server();
        rt.queue.push(Event::Resources(vec![]));
        rt.finish_change(|rt, name| {
            assert_eq!(rt.running.remove(name).unwrap().hash, "same");
            rt.shared.borrow_mut().out.push(Out::Command("stopping".into()));
        });
        assert!(rt.running.is_empty());
        assert!(matches!(rt.queue.as_slice(), [Event::Resources(_)]));
        assert!(rt.wanted.is_empty() && rt.shared.borrow().out.is_empty());
        rt.wanted.insert("chat".into(), "same".into());
        rt.finish_change(|_, _| unreachable!());
        assert_eq!(rt.wanted.len(), 1);
    }

    #[test]
    fn a_server_change_forgets_the_old_servers_player_data() {
        use super::Runtime;
        use serde_json::json;
        let mut rt = Runtime::default();
        let set = [json!("set"), json!(4), json!("salary"), json!(4200)];
        rt.shared.borrow_mut().player_data.apply(&set);
        rt.shared.borrow_mut().entity_data.apply(&[json!("set"), json!(70), json!("owner"), json!(4)]);
        assert!(rt.shared.borrow().player_data.get(4, "salary").is_some());
        // Switching servers: the old receiver's disconnect never arrives.
        rt.change_server();
        rt.finish_change(|_, _| {});
        assert!(rt.shared.borrow().player_data.get(4, "salary").is_none(),
            "the next server's resources must not read the previous server's values");
        assert!(rt.shared.borrow().entity_data.get(70, "owner").is_none(), "nor its objects' data");
        // What the new server sends after the switch is kept.
        rt.shared.borrow_mut().player_data.apply(&[json!("set"), json!(4), json!("job"), json!("taxi")]);
        rt.finish_change(|_, _| unreachable!());
        assert!(rt.shared.borrow().player_data.get(4, "job").is_some());
    }

    use super::{
        Change, HEALTH_LIMIT, Json, Limits, LocalWantedEvent, REVIVE_RANGE, Rc, RefCell, Shared,
        Vm, from_page, health_amount, input_claims, label_calls, map_marks, map_numbers, map_part, ped_set,
        placed_peds, revive_point, run_started, wanted_calls, wanted_level_arg, weapon_hex,
    };
    use larp_mod_api::{Panel, Surface, Tone, Vector3};

    #[test]
    fn newest_editor_owns_enter_even_when_read_last() {
        let (a, shared) = editor();
        let b = Vm::new("second", Limits::CLIENT, |_| {}).unwrap();
        input_claims(&b, &shared).unwrap();
        a.load("open", "input.text(true)").unwrap();
        shared.borrow_mut().typed.push('\r');
        b.load("open", "input.text(true)").unwrap();
        a.load("repeat", "input.text(true)").unwrap();
        {
            let mut s = shared.borrow_mut();
            assert!(s.typed.is_empty());
            s.typed.push('\r');
            assert_eq!(s.read_text("editor"), "");
            assert_eq!(s.read_text("second"), "\r");
            assert_eq!(s.read_text("second"), "");
            s.typed.push('\r');
        }
        b.load("close", "input.text(false)").unwrap();
        let mut s = shared.borrow_mut();
        assert_eq!(s.read_text("editor"), "");
        s.typed.push('x');
        assert_eq!(s.read_text("editor"), "x");
    }

    #[test]
    fn host_sample_cannot_cross_expiry_or_callback_switch() {
        let (a, shared) = editor();
        a.load("open", "input.text(true)").unwrap();
        shared.borrow_mut().finish_input();
        let b = Vm::new("second", Limits::CLIENT, |_| {}).unwrap();
        input_claims(&b, &shared).unwrap();
        from_page(&shared, b.name(), Some(1), || b.load("open", "input.text(true)").unwrap());
        let mut s = shared.borrow_mut();
        s.feed_text(true, "\r", 1);
        assert!(s.text_switched && s.read_text("second").is_empty() && s.wheel == 0);
        s.finish_input();
        s.feed_text(true, "x", 1);
        assert_eq!(s.read_text("second"), "x");
        s.expire_pages(|_| None);
        s.feed_text(true, "\r", -1);
        assert!(s.text_switched && s.read_text("editor").is_empty() && s.wheel == 0);
        s.finish_input();
        s.feed_text(true, "y", 0);
        assert_eq!(s.read_text("editor"), "y");
        s.feed_text(false, "\r", 0);
        assert!(s.read_text("editor").is_empty());
    }

    #[test]
    fn phone_state_gives_the_number_and_the_name_of_a_state_seen() {
        let vm = Vm::new("phone", Limits::CLIENT, |_| {}).unwrap();
        super::phone_api(&vm).unwrap();
        let read = |state| {
            crate::phone_held::set_read(state);
            vm.eval("local n, name = phone.state() return tostring(n) .. ' ' .. tostring(name)").unwrap()
        };
        assert_eq!(read(None), "nil nil");
        assert_eq!(read(Some(13)), "13 camera");
        assert_eq!(read(Some(-1)), "-1 away");
        assert_eq!(read(Some(7)), "7 nil");
        crate::phone_held::set_read(None);
    }

    fn editor() -> (Vm, Rc<RefCell<Shared>>) {
        let vm = Vm::new("editor", Limits::CLIENT, |_| {}).unwrap();
        let shared = Rc::new(RefCell::new(Shared::default()));
        input_claims(&vm, &shared).unwrap();
        (vm, shared)
    }

    #[test]
    fn a_clip_asked_for_while_stopping_or_before_a_failed_start_goes() {
        let _turn = crate::anim::OWN_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let (vm, shared) = editor();
        super::anim_api(&vm).unwrap();
        vm.load("handlers", r#"on("resource_stopping", function() anim.play("dict", "clip") end)"#).unwrap();
        assert!(super::end_scripts(&vm, "editor").is_empty());
        assert!(!crate::anim::playing_for("editor"), "asked while stopping, after the release");
        vm.load("loading", r#"anim.play("dict", "clip")"#).unwrap();
        assert!(crate::anim::playing_for("editor"));
        super::drop_claims(&shared, "editor");
        assert!(!crate::anim::playing_for("editor"), "a start that failed leaves no clip");
    }

    #[test]
    fn anim_play_and_peds_play_validate_hex_hashes_flags_and_secondary() {
        let _turn = crate::anim::OWN_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let (vm, shared) = editor();
        super::anim_api(&vm).unwrap();
        super::placed_peds(&vm, &shared, true).unwrap();

        // anim.play accepts hex dict/clip, flags, and secondary.
        vm.load(
            "anim_ok",
            r#"
            assert(anim.play("0x1a2b3c4d", "0XDEADbeef", { mode = "once", secondary = true }))
            assert(anim.play("0x1a2b3c4d", "0x22223333", { flags = 48 }))
            assert(anim.play("dict", "clip", { flags = 0x4031, secondary = false }))
            "#,
        )
        .unwrap();
        super::drop_claims(&shared, "editor");

        // Reject signed hex strings, zero hex, and bad flags/secondary types.
        for (code, want) in [
            (r#"anim.play("0x+1", "clip")"#, "dictionary:"),
            (r#"anim.play("dict", "0x-1")"#, "clip:"),
            (r#"anim.play("0x0", "clip")"#, "dictionary:"),
            (r#"anim.play("dict", "clip", { flags = -1 })"#, "flags:"),
            (r#"anim.play("dict", "clip", { flags = 1.5 })"#, "flags:"),
            (r#"anim.play("dict", "clip", { secondary = 1 })"#, "secondary:"),
            (r#"peds.play(1, "dict", "clip", { flags = 48 })"#, "flags and secondary"),
            (r#"peds.play(1, "dict", "clip", { secondary = true })"#, "flags and secondary"),
            (r#"peds.play(1, "0x+1", "clip")"#, "dictionary:"),
        ] {
            let err = vm.load("bad", code).unwrap_err().to_string();
            assert!(err.contains(want), "{code}: {err}");
        }

        // peds.play accepts valid 0x hex dict/clip hashes (returns false, "no such person" when none placed).
        vm.load(
            "peds_hex_ok",
            r#"
            local ok, why = peds.play(1, "0x1a2b3c4d", "0XDEADbeef", { mode = "once" })
            assert(ok == false and type(why) == "string", tostring(why))
            "#,
        )
        .unwrap();
    }

    /// What a FiveM resource's stop handler raises waits in its VM for a
    /// tick that never comes: it is told with the other errors of its end.
    #[test]
    fn an_error_in_a_fivem_stop_handler_is_told() {
        let vm = Vm::new("fivem-stop-error", Limits::CLIENT, |_| {}).unwrap();
        vm.set("CLIENT", true).unwrap();
        vm.enable_fivem(&sixm_script::fivem::Info::default())
            .unwrap();
        let script = "AddEventHandler('onResourceStop', function() error('not saved') end)";
        vm.load_fivem("client.lua", script).unwrap();
        let errors = super::end_scripts(&vm, "fivem-stop-error");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("not saved"), "{errors:?}");
    }

    #[test]
    fn failed_start_rolls_back_before_the_next_sibling() {
        let (vm, shared) = editor();
        shared.borrow_mut().capture.insert("menu".into(), Default::default());
        let state = shared.clone();
        vm.function("", "captured", move |_, ()| Ok(state.borrow().capture.contains_key("editor"))).unwrap();
        vm.load("handlers", r#"
            on("resource_started", function() input.text(true) end)
            on("resource_started", function() input.capture(true); error("bad") end)
            on("resource_started", function() assert(not captured()) end)
        "#).unwrap();
        assert_eq!(run_started(&shared, &vm).len(), 1);
        let s = shared.borrow();
        assert!(s.capture.contains_key("menu"));
        assert!(!s.capture.contains_key("editor"));
        assert!(s.text.contains_key("editor"));
    }

    #[test]
    fn a_failed_start_takes_its_map_marks_off() {
        let vm = Vm::new("taxi", Limits::CLIENT, |_| {}).unwrap();
        let shared = Rc::new(RefCell::new(Shared::default()));
        map_marks(&vm, &shared, true).unwrap();
        let other = crate::race::mark(5.0, 6.0, 7.0, "after", Some("Stop"), None).unwrap();
        shared
            .borrow_mut()
            .map_marks
            .insert("bus".into(), vec![other]);
        // The first script puts a mark up; a later one fails to load.
        vm.load(
            "first",
            r#"assert(map.marks({{x=1, y=2, z=3, kind="next", label="Pickup"}}))"#,
        )
        .unwrap();
        assert!(vm.load("second", "error('bad')").is_err());
        assert!(shared.borrow().map_marks.contains_key("taxi"));
        shared.borrow_mut().release_failed_start("taxi");
        let s = shared.borrow();
        assert!(!s.map_marks.contains_key("taxi"));
        // Another resource's marks stay.
        let left = crate::race::merged(&s.map_marks);
        assert_eq!(
            left.iter().map(|w| w.label.as_str()).collect::<Vec<_>>(),
            ["Stop"]
        );
    }

    #[test]
    fn a_failed_start_takes_its_panel_and_prices_away() {
        let shared = RefCell::new(Shared::default());
        let panel = || larp_mod_api::Panel::new(20);
        {
            let mut s = shared.borrow_mut();
            s.put(1, "failed-bus", panel());
            s.put(1, "failed-taxi", panel());
            s.settle_all();
            assert_eq!(s.surfaces.get(&1).map(String::as_str), Some("failed-taxi"));
        }
        const ITEM: u32 = 0xfa11_ed01;
        assert!(crate::shop_prices::set("failed-taxi", ITEM, Some(5)));
        assert!(!crate::shop_prices::set("failed-bus", ITEM, Some(6)), "taxi's while it runs");
        super::drop_claims(&shared, "failed-taxi");
        let mut s = shared.borrow_mut();
        assert_eq!(s.top(1).map(|(o, _)| o.as_str()), Some("failed-bus"));
        assert!(matches!(s.settle_all().as_slice(), [(1, Change::Show(_))]), "what was under it comes back");
        assert!(crate::shop_prices::set("failed-bus", ITEM, Some(6)), "free for another resource");
        crate::shop_prices::release("failed-bus");
    }

    fn ped_set_script(name: &str, shared: &Rc<RefCell<Shared>>) -> Vm {
        let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
        ped_set(&vm, shared).unwrap();
        vm
    }

    fn want(frozen: bool, invincible: bool, pace: Option<f32>) -> crate::ped_flags::Want {
        crate::ped_flags::Want {
            frozen,
            invincible,
            pace,
        }
    }

    #[test]
    fn ped_set_keeps_what_a_resource_asks_and_nil_gives_it_all_back() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let asked = || shared.borrow().ped_asks.want();
        let cuffs = ped_set_script("cuffs", &shared);
        let zone = ped_set_script("zone", &shared);
        let ok = |vm: &Vm, code| assert_eq!(vm.eval(code).unwrap(), true, "{code}");
        ok(&cuffs, "ped.set({frozen = true, move = 0.6})");
        ok(&zone, "ped.set({invincible = true})");
        assert_eq!(asked(), want(true, true, Some(0.6)));
        // A call changes what it names: the rest stays as it was asked.
        ok(&cuffs, "ped.set({frozen = false})");
        assert_eq!(asked(), want(false, true, Some(0.6)));
        // An integer pace is a number too, and 1 is the game's own.
        ok(&cuffs, "ped.set({move = 1})");
        assert_eq!(asked().pace, None);
        // nil gives back what this resource asked, and only that.
        ok(&cuffs, "ped.set({frozen = true})");
        ok(&cuffs, "ped.set(nil)");
        assert_eq!(asked(), want(false, true, None));
    }

    #[test]
    fn ped_set_says_the_pace_has_no_effect_yet_and_nothing_else() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = ped_set_script("cuffs", &shared);
        let said = |code: &str| vm.eval(&format!("local ok, why = {code} return tostring(ok) .. ' ' .. tostring(why)")).unwrap();
        assert_eq!(said("ped.set({move = 0.6})"), format!("true {PACE_UNSEEN_TEST}"));
        assert_eq!(said("ped.set({frozen = true, move = 1.15})"), format!("true {PACE_UNSEEN_TEST}"));
        // The game's own pace, and the asks that were seen working, say nothing more.
        assert_eq!(said("ped.set({move = 1})"), "true nil");
        assert_eq!(said("ped.set({frozen = true, invincible = true})"), "true nil");
        assert_eq!(said("ped.set(nil)"), "true nil");
        // The pace is still kept.
        vm.eval("ped.set({move = 0.8})").unwrap();
        assert_eq!(shared.borrow().ped_asks.want().pace, Some(0.8));
    }

    const PACE_UNSEEN_TEST: &str = "move: no effect on your own character seen in the game yet";

    #[test]
    fn ped_set_raises_on_what_it_does_not_take_and_keeps_nothing() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = ped_set_script("cuffs", &shared);
        for code in [
            "ped.set({invisible = true})",
            "ped.set({frozen = 1})",
            "ped.set({invincible = 'yes'})",
            "ped.set({move = 0.49})",
            "ped.set({move = 1.16})",
            "ped.set({move = 0})",
            "ped.set({move = 0/0})",
            "ped.set({move = 1/0})",
            "ped.set({move = '1'})",
            "ped.set({1})",
            "ped.set({frozen = true, move = 2})",
            "ped.set(true)",
        ] {
            assert!(vm.eval(code).is_err(), "{code}");
            assert_eq!(
                shared.borrow().ped_asks.want(),
                want(false, false, None),
                "{code}"
            );
        }
        assert_eq!(vm.eval("ped.set({})").unwrap(), true);
    }

    #[test]
    fn what_a_resource_asked_of_the_player_goes_when_its_start_fails() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = ped_set_script("cuffs", &shared);
        let other = ped_set_script("zone", &shared);
        other.eval("ped.set({move = 1.1})").unwrap();
        // The first script asks; a later one fails to load.
        let asks = "ped.set({frozen = true, invincible = true, move = 0.7})";
        vm.load("first", asks).unwrap();
        assert!(vm.load("second", "error('bad')").is_err());
        assert_eq!(shared.borrow().ped_asks.want(), want(true, true, Some(0.7)));
        shared.borrow_mut().release_failed_start("cuffs");
        // Another resource's stays.
        assert_eq!(
            shared.borrow().ped_asks.want(),
            want(false, false, Some(1.1))
        );
    }

    #[test]
    fn a_weapon_is_given_as_bare_hex_and_zero_is_nothing() {
        assert_eq!(weapon_hex(0x362c_337e).as_deref(), Some("362c337e"));
        assert_eq!(weapon_hex(0x0208_ac5f).as_deref(), Some("0208ac5f"), "padded as the weapons resource's names");
        assert_eq!(weapon_hex(0), None);
    }

    #[test]
    fn health_set_takes_whole_finite_numbers_in_range() {
        assert_eq!(health_amount(0.0), Ok(0));
        assert_eq!(health_amount(150.4), Ok(150));
        // Only 0 kills: a small number above 0 is at least 1.
        assert_eq!(health_amount(0.4), Ok(1));
        assert_eq!(health_amount(f64::MIN_POSITIVE), Ok(1));
        assert_eq!(health_amount(1.4), Ok(1));
        assert_eq!(health_amount(HEALTH_LIMIT), Ok(100_000));
        let bad = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, -0.5];
        for v in bad.into_iter().chain([HEALTH_LIMIT + 1.0, 1e300]) {
            assert!(health_amount(v).is_err(), "{v}");
        }
    }

    #[test]
    fn health_revive_takes_a_whole_point_or_none() {
        assert_eq!(revive_point(None, None, None), Ok(None));
        assert_eq!(
            revive_point(Some(1.0), Some(-2.5), Some(3.0)),
            Ok(Some(Vector3::new(1.0, -2.5, 3.0)))
        );
        // Part of a point is a mistake, not a guess.
        assert!(revive_point(Some(1.0), None, None).is_err());
        assert!(revive_point(Some(1.0), Some(2.0), None).is_err());
        assert!(revive_point(None, Some(2.0), Some(3.0)).is_err());
        let bad = [f64::NAN, f64::INFINITY, REVIVE_RANGE + 1.0, -REVIVE_RANGE - 1.0];
        for v in bad {
            for at in [(v, 0.0, 0.0), (0.0, v, 0.0), (0.0, 0.0, v)] {
                let point = revive_point(Some(at.0), Some(at.1), Some(at.2));
                assert!(point.is_err(), "{at:?}");
            }
        }
    }

    #[test]
    fn map_parts_are_named_or_keyed() {
        assert_eq!(map_part("map.load", "d2ac78ddcc22801d"), Ok(0xd2ac_78dd_cc22_801d));
        assert_eq!(map_part("map.load", "0xD2AC78DDCC22801D"), Ok(0xd2ac_78dd_cc22_801d));
        assert_eq!(map_part("map.load", "int_ufo_1"), Ok(crate::game_picture::key_for("int_ufo_1")));
        for bad in ["", "two words", "x".repeat(129).as_str()] {
            assert!(map_part("map.unload", bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_failed_start_lets_go_of_its_respawn_hold() {
        // Holds are one list for the whole client, so the names are this
        // test's own: another test's resources cannot touch them.
        let ped = larp_mod_api::Guid { low: 9, high: 1 };
        let mut shared = Shared::default();
        crate::combat::hold_for_test("health-test-taxi", ped);
        crate::combat::hold_for_test("health-test-bus", ped);
        assert!(crate::combat::holding("health-test-taxi"));
        shared.release_failed_start("health-test-taxi");
        assert!(!crate::combat::holding("health-test-taxi"));
        // Another resource's hold stays.
        assert!(crate::combat::holding("health-test-bus"));
        crate::combat::release_hold("health-test-bus");
        assert!(!crate::combat::holding("health-test-bus"));
    }

    /// `camera.get()` gives degrees, with the heading turned into 0 to 360.
    #[test]
    fn the_camera_is_given_in_degrees() {
        use crate::world::Camera;
        let j = super::camera_json(&Camera {
            at: larp_mod_api::Vector3::new(1.0, 2.0, 3.0),
            pitch: -std::f32::consts::FRAC_PI_4,
            heading: -std::f32::consts::FRAC_PI_2,
            fov: 50.0,
        });
        let near = |k: &str, want: f64| assert!((j[k].as_f64().unwrap() - want).abs() < 1e-4, "{k}: {j}");
        near("x", 1.0);
        near("y", 2.0);
        near("z", 3.0);
        near("pitch", -45.0);
        near("heading", 270.0);
        near("fov", 50.0);
    }

    /// With no game to ask, `camera.get()` is nil and does not error.
    #[test]
    fn camera_get_is_nil_without_a_game() {
        use super::Runtime;
        let m = larp_mod_api::Mod::new(&bare_host::API, "camera-get-test").unwrap();
        let mut rt = Runtime::default();
        let bundle = larp_net::Bundle::new(
            "camera-get",
            vec!["main.luau".into()],
            [("main.luau".to_owned(), "seen = camera.get() == nil".to_owned())].into(),
        );
        rt.start(&m, bundle);
        assert_eq!(rt.running["camera-get"].vm.eval("return { seen }").unwrap(), serde_json::json!([true]));
    }

    /// A map part starts without the scripts' functions (it has no scripts), the same files as
    /// any other resource with them, and neither under a name that is FasterMP's own.
    #[test]
    fn a_map_part_starts_without_what_only_scripts_use() {
        use super::Runtime;
        let m = larp_mod_api::Mod::new(&bare_host::API, "map-part-test").unwrap();
        let mut rt = Runtime::default();
        let area = sixm_script::content::Area { low: [0.0; 2], high: [100.0; 2], reach: 100.0 };
        for name in ["town_1", "town_plain", crate::directory::OWNER] {
            let b = larp_net::Bundle::new(name, vec![], Default::default());
            if name != "town_plain" { rt.areas.insert(name.into(), (b.reference(), area)); }
            rt.start(&m, b);
        }
        assert!(rt.parts.contains_key("town_1") && !rt.running.contains_key("town_1"), "no script machine");
        assert!(rt.calls.has("town_1") && rt.runs_any("town_1"), "the scripts that ask see it run");
        assert_eq!(rt.running["town_plain"].vm.eval("return { teleport ~= nil }").unwrap(), serde_json::json!([true]));
        assert!(!rt.runs_any(crate::directory::OWNER));
        assert_eq!(rt.names(), ["town_plain", "town_1"]);
        rt.stop(&m, "town_1");
        assert!(!rt.runs_any("town_1") && !rt.calls.has("town_1"));
    }

    /// `world.clock()` reads all seven of the game's clock natives, as the game gives them.
    #[test]
    fn the_world_clock_is_the_games() {
        use crate::vehicle_lights::tests::fake_host;
        use larp_mod_api::natives as n;
        let m = fake_host::test_mod();
        for (native, value) in [
            (n::GET_CLOCK_HOURS, 22),
            (n::GET_CLOCK_MINUTES, 5),
            (n::GET_CLOCK_SECONDS, 59),
            (n::GET_CLOCK_DAY_OF_WEEK, 4),
            (n::GET_CLOCK_DAY_OF_MONTH, 31),
            (n::GET_CLOCK_MONTH, 9),
            (n::GET_CLOCK_YEAR, 2019),
        ] {
            fake_host::answer(native, value);
        }
        let c = crate::world::calendar(&m).expect("the game answered");
        assert_eq!(
            super::clock_json(&c),
            serde_json::json!({"hour": 22, "minute": 5, "second": 59, "weekday": 4, "day": 31, "month": 9, "year": 2019})
        );
    }

    /// With no game to ask, `world.clock()` is nil and does not error.
    #[test]
    fn world_clock_is_nil_without_a_game() {
        use super::Runtime;
        let m = larp_mod_api::Mod::new(&bare_host::API, "world-clock-test").unwrap();
        let mut rt = Runtime::default();
        let bundle = larp_net::Bundle::new(
            "world-clock",
            vec!["main.luau".into()],
            [("main.luau".to_owned(), "seen = world.clock() == nil".to_owned())].into(),
        );
        rt.start(&m, bundle);
        assert_eq!(rt.running["world-clock"].vm.eval("return { seen }").unwrap(), serde_json::json!([true]));
    }

    /// A start is timed, scripts and all, and its figures go when it stops.
    #[test]
    fn a_start_is_timed_until_the_resource_stops() {
        use super::Runtime;
        let m = larp_mod_api::Mod::new(&bare_host::API, "start-time-test").unwrap();
        let mut rt = Runtime::default();
        let bundle = larp_net::Bundle::new(
            "slow-start",
            vec!["main.luau".into()],
            [("main.luau".to_owned(), "local t = os.clock() + 0.03 while os.clock() < t do end".to_owned())].into(),
        );
        rt.start(&m, bundle);
        let (load, start, _) = rt.timing["slow-start"];
        assert!(start >= std::time::Duration::from_millis(30) && load.per_second().is_none(), "{start:?}");
        rt.stop(&m, "slow-start");
        assert!(rt.timing.is_empty());
    }

    #[test]
    fn start_notifications_share_one_lifecycle_budget() {
        use super::Runtime;
        let m = larp_mod_api::Mod::new(&bare_host::API, "start-budget-test").unwrap();
        let mut rt = Runtime::default();
        let bundle = |name: &str, code: &str| {
            larp_net::Bundle::new(
                name,
                vec!["main.luau".into()],
                [("main.luau".to_owned(), code.to_owned())].into(),
            )
        };

        rt.start(&m, bundle("a-slow", r#"
            seen = 0
            on("other_resource_started", function(other)
                seen = seen + 1
                if other == "c-trigger" then
                    while true do end
                end
            end)
        "#));
        // Time enough on the busiest computer: only a-slow's endless loop uses a budget up.
        rt.start_budget = Some(std::time::Instant::now() + std::time::Duration::from_secs(60));
        rt.start(&m, bundle("b-after", r#"
            seen = 0
            on("other_resource_started", function(_)
                seen = seen + 1
            end)
        "#));

        // As at a frame's start: the budget begins with the first notification, so what starting a
        // resource takes on a busy computer isn't in it. a-slow, told first, uses all of it.
        rt.start_budget = None;
        rt.start(&m, bundle("c-trigger", "-- empty"));
        assert_eq!(rt.running["a-slow"].vm.eval("return seen").unwrap(), serde_json::json!(2));
        assert_eq!(rt.running["b-after"].vm.eval("return seen").unwrap(), serde_json::json!(0));

        // A second start in the same batch also respects the already-exhausted shared budget.
        rt.start(&m, bundle("d-second", "-- empty"));
        assert_eq!(rt.running["a-slow"].vm.eval("return seen").unwrap(), serde_json::json!(2));
        assert_eq!(rt.running["b-after"].vm.eval("return seen").unwrap(), serde_json::json!(0));
    }

    #[test]
    fn start_notifications_preserve_export_publication_order() {
        use super::Runtime;
        let m = larp_mod_api::Mod::new(&bare_host::API, "start-order-test").unwrap();
        let mut rt = Runtime::default();
        let bundle = |name: &str, code: &str| {
            larp_net::Bundle::new(
                name,
                vec!["main.luau".into()],
                [("main.luau".to_owned(), code.to_owned())].into(),
            )
        };

        rt.start(&m, bundle("listener", r#"
            got = nil
            on("other_resource_started", function(other)
                if other == "provider" then
                    got = call("provider", "ping", 41)
                end
            end)
        "#));
        rt.start(&m, bundle("provider", r#"
            provide("ping", function(n) return n + 1 end)
            on("resource_started", function()
                self_call = call("provider", "ping", 9)
            end)
        "#));

        assert_eq!(rt.running["provider"].vm.eval("return self_call").unwrap(), serde_json::json!(10));
        assert_eq!(rt.running["listener"].vm.eval("return got").unwrap(), serde_json::json!(42));
    }

    /// A FiveM resource waits for the resources its manifest names as `dependency` that are
    /// still coming, as FiveM starts it after them: the small ones' files come first.
    #[test]
    fn a_resource_starts_after_its_dependencies() {
        use super::Runtime;
        let m = larp_mod_api::Mod::new(&bare_host::API, "dependency-order-test").unwrap();
        let mut rt = Runtime::default();
        rt.server = Some("ab".repeat(32));
        let bundle = |name: &str, deps: &[&str]| {
            let info = sixm_script::fivem::Info {
                meta: [(
                    "dependency".to_owned(),
                    deps.iter().map(|d| d.to_string()).collect(),
                )]
                .into(),
                ..Default::default()
            };
            larp_net::Bundle::new(
                name,
                vec!["client.lua".into()],
                [
                    ("client.lua".to_owned(), "started = true".to_owned()),
                    (
                        sixm_script::fivem::INDEX.to_owned(),
                        serde_json::to_string(&info).unwrap(),
                    ),
                ]
                .into(),
            )
        };
        let core = bundle("dep-core", &[]);
        rt.wanted.insert("dep-core".into(), core.hash.clone());
        rt.hold(
            &m,
            bundle("dep-addon", &["dep-core", "/server:5848", "dep-not-sent"]),
        );
        rt.release_held(&m);
        assert!(
            !rt.running.contains_key("dep-addon"),
            "waits while its dependency is coming"
        );
        rt.wanted.remove("dep-core");
        rt.hold(&m, core);
        rt.release_held(&m);
        assert!(rt.held.is_empty());
        assert!(
            rt.timing["dep-core"].2 <= rt.timing["dep-addon"].2,
            "the dependency started first"
        );
        for name in ["dep-core", "dep-addon"] {
            assert_eq!(
                rt.running[name].vm.eval("return started").unwrap(),
                serde_json::json!(true)
            );
        }

        // A dependency whose files never come (its ask dropped, its hash wrong, stopped)
        // holds it no longer.
        rt.wanted.insert("dep-gone".into(), "0".repeat(64));
        rt.hold(&m, bundle("dep-second", &["dep-gone"]));
        rt.release_held(&m);
        assert!(!rt.running.contains_key("dep-second"));
        rt.wanted.remove("dep-gone");
        rt.release_held(&m);
        assert!(rt.running.contains_key("dep-second"));
        for name in ["dep-core", "dep-addon", "dep-second"] {
            rt.stop(&m, name);
        }
    }

    #[test]
    fn held_resources_start_in_dependency_order() {
        use super::next_held;
        let deps = |d: &[&str]| d.iter().map(|d| d.to_string()).collect::<Vec<String>>();
        let (none, core, a, b, gone) = (
            deps(&[]),
            deps(&["core"]),
            deps(&["a"]),
            deps(&["b"]),
            deps(&["gone"]),
        );
        let coming = |n: &str| n == "core";
        // One waiting for a resource still coming lets the next go first.
        assert_eq!(
            next_held(&[("addon", &core, false), ("other", &none, false)], coming),
            Some(1)
        );
        assert_eq!(next_held(&[("addon", &core, false)], coming), None);
        // Held too long, it starts anyway.
        assert_eq!(next_held(&[("addon", &core, true)], coming), Some(0));
        // A dependency held itself is waited for; one not coming (not sent, a failed start,
        // itself) is not.
        assert_eq!(
            next_held(&[("addon", &a, false), ("a", &gone, false)], coming),
            Some(1)
        );
        assert_eq!(next_held(&[("a", &a, false)], coming), Some(0));
        // A cycle starts in the order it came, unless it waits on one still coming.
        assert_eq!(
            next_held(&[("b", &a, false), ("a", &b, false)], coming),
            Some(0)
        );
        let a_and_core = deps(&["a", "core"]);
        assert_eq!(
            next_held(
                &[
                    ("b", &a, false),
                    ("a", &b, false),
                    ("c", &a_and_core, false)
                ],
                coming
            ),
            Some(0)
        );
        let b_and_core = deps(&["b", "core"]);
        assert_eq!(
            next_held(&[("b", &a, false), ("a", &b_and_core, false)], coming),
            None
        );
    }

    #[test]
    fn server_switch_teardown_skips_cross_resource_stop_events() {
        use super::Runtime;
        let m = larp_mod_api::Mod::new(&bare_host::API, "switch-stop-test").unwrap();
        let mut rt = Runtime::default();
        let bundle = |name: &str, code: &str| {
            larp_net::Bundle::new(
                name,
                vec!["main.luau".into()],
                [("main.luau".to_owned(), code.to_owned())].into(),
            )
        };
        rt.start(&m, bundle("res-a", r#"
            own, other = 0, 0
            on("resource_stopping", function() own = own + 1 end)
            on("other_resource_stopping", function() other = other + 1 end)
        "#));
        rt.start(&m, bundle("res-b", r#"
            own, other = 0, 0
            on("resource_stopping", function() own = own + 1 end)
            on("other_resource_stopping", function() other = other + 1 end)
        "#));
        let a_vm = rt.running["res-a"].vm.clone();
        let b_vm = rt.running["res-b"].vm.clone();

        rt.change_server();
        rt.finish_change(|rt, name| rt.stop_one(&m, name, false));

        assert!(rt.running.is_empty());
        assert_eq!(a_vm.eval("return { own, other }").unwrap(), serde_json::json!([1, 0]));
        assert_eq!(b_vm.eval("return { own, other }").unwrap(), serde_json::json!([1, 0]));
    }

    #[test]
    fn disconnect_tick_teardown_skips_cross_resource_stop_events() {
        use super::{with_rt, Runtime};
        let _mode = ModeTurn::take();
        let m = larp_mod_api::Mod::new(&bare_host::API, "disconnect-tick-test").unwrap();
        let bundle = |name: &str, code: &str| {
            larp_net::Bundle::new(
                name,
                vec!["main.luau".into()],
                [("main.luau".to_owned(), code.to_owned())].into(),
            )
        };
        let (a_vm, b_vm) = with_rt(|rt| {
            *rt = Runtime::default();
            rt.start(&m, bundle("res-a", r#"
                own, other = 0, 0
                on("resource_stopping", function() own = own + 1 end)
                on("other_resource_stopping", function() other = other + 1 end)
            "#));
            rt.start(&m, bundle("res-b", r#"
                own, other = 0, 0
                on("resource_stopping", function() own = own + 1 end)
                on("other_resource_stopping", function() other = other + 1 end)
            "#));
            (rt.running["res-a"].vm.clone(), rt.running["res-b"].vm.clone())
        });

        super::tick(&m, None, None, false);

        with_rt(|rt| assert!(rt.running.is_empty()));
        assert_eq!(a_vm.eval("return { own, other }").unwrap(), serde_json::json!([1, 0]));
        assert_eq!(b_vm.eval("return { own, other }").unwrap(), serde_json::json!([1, 0]));
    }

    /// Resources in the game call each other's functions once they run, and
    /// not before they have started well or after they stop.
    #[test]
    fn resources_call_each_other_while_they_run() {
        use super::Runtime;
        use serde_json::json;
        let m = larp_mod_api::Mod::new(&bare_host::API, "calls-test").unwrap();
        let mut rt = Runtime::default();
        let bundle = |name: &str, script: &str| {
            larp_net::Bundle::new(
                name,
                vec!["main.luau".into()],
                [("main.luau".to_owned(), script.to_owned())].into(),
            )
        };
        let ask = |rt: &Runtime, who: &str, what: &str| {
            rt.running[who]
                .vm
                .eval(&format!("local r, why = {what} return {{ r, why }}"))
                .unwrap()
        };
        rt.start(
            &m,
            bundle(
                "calls-bank",
                "provide('balance', function(who) return 40 end)",
            ),
        );
        rt.start(
            &m,
            bundle("calls-shop", "provide('hello', function() return 'hi' end)"),
        );
        assert_eq!(
            ask(&rt, "calls-shop", "call('calls-bank', 'balance')"),
            json!([40])
        );
        assert_eq!(
            ask(&rt, "calls-bank", "call('calls-shop', 'hello')"),
            json!(["hi"])
        );
        // A resource that provided before its start failed is not reachable.
        rt.start(
            &m,
            bundle(
                "calls-late",
                "provide('hi', function() return 1 end)\nerror('not today')",
            ),
        );
        assert!(!rt.running.contains_key("calls-late"));
        assert_eq!(
            ask(&rt, "calls-shop", "call('calls-late', 'hi')"),
            json!([null, "calls-late is not running"])
        );
        // Stopped: not reachable. Started again: reachable.
        rt.stop(&m, "calls-bank");
        assert_eq!(
            ask(&rt, "calls-shop", "call('calls-bank', 'balance')"),
            json!([null, "calls-bank is not running"])
        );
        rt.start(
            &m,
            bundle(
                "calls-bank",
                "provide('balance', function(who) return 40 end)",
            ),
        );
        assert_eq!(
            ask(&rt, "calls-shop", "call('calls-bank', 'balance')"),
            json!([40])
        );
        // A restart is the new code. A restart that fails leaves nothing running in the game (it stops the old first).
        rt.start(
            &m,
            bundle(
                "calls-bank",
                "provide('balance', function(who) return 41 end)",
            ),
        );
        assert_eq!(
            ask(&rt, "calls-shop", "call('calls-bank', 'balance')"),
            json!([41])
        );
        rt.start(&m, bundle("calls-bank", "this is not a script"));
        assert_eq!(
            ask(&rt, "calls-shop", "call('calls-bank', 'balance')"),
            json!([null, "calls-bank is not running"])
        );
        // Every resource stopping, as when the game leaves a server.
        for name in ["calls-shop"] {
            rt.stop(&m, name);
        }
        assert!(rt.running.is_empty());
    }

    /// A host that answers nothing: enough for `Runtime::stop`, which only
    /// asks the game to take down what a resource showed.
    pub(crate) mod bare_host {
        use larp_mod_api::{Api, CommandFn, RawPad, RawRow, ScriptStartFn, TickFn, VERSION};
        use std::ffi::{c_char, c_void};

        extern "C" fn invoke(_: u64, _: *const u64, _: u32, _: *mut u64) -> bool {
            false
        }
        extern "C" fn log(_: *const c_char, _: *const c_char) {}
        extern "C" fn register(_: TickFn, _: *mut c_void) {}
        extern "C" fn key(_: u32) -> bool {
            false
        }
        extern "C" fn exists(_: u64) -> bool {
            false
        }
        extern "C" fn ticks() -> u64 {
            0
        }
        extern "C" fn command(_: *const c_char, _: CommandFn, _: *mut c_void) {}
        extern "C" fn reply(_: *const c_char) {}
        extern "C" fn panel(_: u32, _: u16, _: *const RawRow, _: u32) -> bool {
            false
        }
        extern "C" fn hide(_: u32) {}
        extern "C" fn notify(_: *const c_char, _: u32) {}
        extern "C" fn toggle(_: bool) {}
        extern "C" fn pad(_: *mut RawPad) -> bool {
            false
        }
        extern "C" fn data() -> *const c_char {
            c"".as_ptr()
        }
        extern "C" fn seconds() -> f64 {
            0.0
        }
        extern "C" fn script(_: ScriptStartFn, _: *mut c_void) {}
        extern "C" fn typed(_: *mut u32, _: u32) -> u32 {
            0
        }
        pub static API: Api = BARE;
        /// The same table, for a host that answers a few natives itself.
        pub const BARE: Api = Api {
            size: std::mem::size_of::<Api>() as u32,
            version: VERSION,
            log,
            on_tick: register,
            invoke,
            key_pressed: key,
            key_down: key,
            native_exists: exists,
            tick_count: ticks,
            on_command: command,
            reply,
            show_panel: panel,
            hide_panel: hide,
            notify,
            capture_input: toggle,
            pad,
            pad_pressed: key,
            data_dir: data,
            on_unload: register,
            seconds,
            on_script_start: script,
            bare_content: toggle,
            want_text: toggle,
            typed,
        };
    }

    /// A game whose map parts (IPLs) are a set: `map.load` shows one,
    /// `map.unload` hides it. Its probe or its removal can be made to fail.
    mod ipl_host {
        use larp_mod_api::{Api, natives as n};
        use std::cell::RefCell;
        use std::collections::BTreeSet;

        #[derive(Default)]
        pub struct Game {
            pub shown: BTreeSet<u64>,
            pub probe_fails: bool,
            pub remove_fails: bool,
        }

        thread_local! {
            pub static GAME: RefCell<Game> = RefCell::new(Game::default());
        }

        extern "C" fn invoke(hash: u64, args: *const u64, count: u32, out: *mut u64) -> bool {
            if count == 0 {
                return false;
            }
            let k = unsafe { *args };
            GAME.with_borrow_mut(|g| match hash {
                n::IS_IPL_ACTIVE_HASH if !g.probe_fails => {
                    unsafe { out.write(u64::from(g.shown.contains(&k))) };
                    true
                }
                n::REQUEST_IPL_HASH => {
                    g.shown.insert(k);
                    true
                }
                // Only a part shown here: the parts left to hide are one list
                // for the whole client, and another test's game must not take
                // this one's.
                n::REMOVE_IPL_HASH if !g.remove_fails => g.shown.remove(&k),
                _ => false,
            })
        }

        pub static API: Api = Api { invoke, ..super::bare_host::BARE };

        pub fn game<T>(f: impl FnOnce(&mut Game) -> T) -> T {
            GAME.with_borrow_mut(f)
        }
    }

    fn ipl_bundle(name: &str, scripts: &[(&str, &str)]) -> larp_net::Bundle {
        larp_net::Bundle::new(
            name,
            scripts.iter().map(|(p, _)| (*p).to_owned()).collect(),
            scripts.iter().map(|(p, c)| ((*p).to_owned(), (*c).to_owned())).collect(),
        )
    }

    #[test]
    fn stopping_a_shop_releases_even_prices_set_by_its_last_handler() {
        use super::{Running, Runtime};
        use crate::shop_prices::{release, set};

        let m = larp_mod_api::Mod::new(&bare_host::API, "stop-shop-test").unwrap();
        let mut rt = Runtime::default();
        let vm = Rc::new(Vm::new("closing-shop", Limits::CLIENT, |_| {}).unwrap());
        super::shop_functions(&vm, &m).unwrap();
        vm.load(
            "shop",
            r#"
            assert(shop.price("fa11ed02", 5))
            on("resource_stopping", function()
                updated = shop.price("fa11ed02", 7)
            end)
            "#,
        )
        .unwrap();
        rt.running.insert(
            vm.name().into(),
            Running {
                vm: vm.clone(),
                hash: "same".into(),
            },
        );
        assert!(set("other-shop", 0xfa11_ed03, Some(8)));
        assert!(!set("next-shop", 0xfa11_ed02, Some(6)));
        rt.stop(&m, vm.name());
        assert_eq!(vm.eval("updated").unwrap(), true, "the final handler ran");
        assert!(
            !set("next-shop", 0xfa11_ed03, Some(6)),
            "another shop stays"
        );
        assert!(set("next-shop", 0xfa11_ed02, Some(6)), "the item is free");
        release("other-shop");
        release("next-shop");
    }

    #[test]
    fn a_world_hide_from_the_last_handler_goes_with_its_resource() {
        use crate::map_parts::{script_hide, script_unhide};
        let _mode = ModeTurn::take();
        let m = larp_mod_api::Mod::new(&bare_host::API, "world-hide-stop").unwrap();
        let mut rt = super::Runtime::default();
        let name = "hide-stopping";
        let script = r#"
            on("resource_stopping", function()
                saved = world.hide("desk", {model="0x2222222222222222", x=1, y=2, z=3})
            end)
        "#;
        rt.start(&m, ipl_bundle(name, &[("main.luau", script)]));
        let vm = rt.running[name].vm.clone();
        script_hide(&m, "hide-neighbour", "desk", 42, [0.0; 3], 1.0).unwrap();
        rt.stop(&m, name);
        let left = script_unhide(&m, name, "desk");
        assert!(script_unhide(&m, "hide-neighbour", "desk"));
        assert_eq!(vm.eval("saved").unwrap(), true, "the final hide succeeded");
        assert!(!left, "the final hide outlived the resource");
    }

    #[test]
    fn a_world_hide_is_undone_when_a_later_script_fails() {
        use crate::map_parts::{script_hide, script_unhide};
        let _mode = ModeTurn::take();
        let m = larp_mod_api::Mod::new(&recording_host::API, "world-hide-fail").unwrap();
        let mut rt = super::Runtime::default();
        let name = "hide-failing-start";
        let script = r#"assert(world.hide("desk", {model="0x2222222222222222", x=1, y=2, z=3}))"#;
        script_hide(&m, "hide-other", "desk", 43, [0.0; 3], 1.0).unwrap();
        let scripts = [
            ("a.luau", script),
            ("b.luau", "error('failed after hiding')"),
        ];
        rt.start(&m, ipl_bundle(name, &scripts));
        let left = script_unhide(&m, name, "desk");
        assert!(script_unhide(&m, "hide-other", "desk"));
        assert!(!rt.running.contains_key(name));
        let logs = recording_host::logs();
        assert!(
            logs.iter().any(|l| l.contains("failed after hiding")),
            "{logs:?}"
        );
        assert!(!left, "the failed start left its hide behind");
    }

    #[test]
    fn stopping_makes_room_for_another_resources_hide_before_notifying_it() {
        use crate::map_parts::{SCRIPT_MOST, script_hide, script_unhide};
        let _mode = ModeTurn::take();
        let m = larp_mod_api::Mod::new(&bare_host::API, "world-hide-room").unwrap();
        let mut rt = super::Runtime::default();
        let (owner, other) = ("hide-full", "hide-listener");
        let stop = r#"
            on("resource_stopping", function()
                saved = world.hide("late", {model="0x2222222222222222", x=1, y=2, z=3})
            end)
        "#;
        let listen = r#"
            on("other_resource_stopping", function(name)
                if name == "hide-full" then
                    saved = world.hide("desk", {model="0x3333333333333333", x=4, y=5, z=6})
                end
            end)
        "#;
        rt.start(&m, ipl_bundle(owner, &[("main.luau", stop)]));
        rt.start(&m, ipl_bundle(other, &[("main.luau", listen)]));
        let stopped = rt.running[owner].vm.clone();
        let listener = rt.running[other].vm.clone();
        for id in 0..SCRIPT_MOST {
            script_hide(&m, owner, &id.to_string(), 42, [0.0; 3], 1.0).unwrap();
        }
        rt.stop(&m, owner);
        let late = script_unhide(&m, owner, "late");
        let kept = script_unhide(&m, other, "desk");
        rt.stop(&m, other);
        assert_eq!(listener.eval("saved").unwrap(), true, "listener got a slot");
        assert_eq!(stopped.eval("saved").unwrap(), true, "final hide succeeded");
        assert!(kept, "the listener keeps its own hide");
        assert!(!late, "the final hide outlived the resource");
    }

    /// A part a resource's `resource_stopping` loads is hidden with the
    /// rest: the parts go after its last handlers ran.
    #[test]
    fn a_part_loaded_while_stopping_is_hidden_too() {
        use super::Runtime;
        let m = larp_mod_api::Mod::new(&ipl_host::API, "ipl-stop-test").unwrap();
        ipl_host::game(|g| *g = Default::default());
        let mut rt = Runtime::default();
        rt.start(&m, ipl_bundle("ipl-stopper", &[("main.luau", r#"
            map.load("00000000000a0001")
            on("resource_stopping", function() map.load("00000000000a0002") end)
        "#)]));
        assert!(ipl_host::game(|g| g.shown.contains(&0xa_0001)));
        rt.stop(&m, "ipl-stopper");
        assert!(ipl_host::game(|g| g.shown.is_empty()), "{:x?}", ipl_host::game(|g| g.shown.clone()));
    }

    /// A start that fails after a script loaded a part hides it again.
    #[test]
    fn a_failed_start_hides_the_parts_it_loaded() {
        use super::Runtime;
        let m = larp_mod_api::Mod::new(&ipl_host::API, "ipl-fail-test").unwrap();
        ipl_host::game(|g| *g = Default::default());
        let mut rt = Runtime::default();
        rt.start(&m, ipl_bundle("ipl-failing", &[
            ("a.luau", r#"map.load("00000000000b0001")"#),
            ("b.luau", r#"error("broken")"#),
        ]));
        assert!(!rt.running.contains_key("ipl-failing"));
        assert!(ipl_host::game(|g| g.shown.is_empty()), "{:x?}", ipl_host::game(|g| g.shown.clone()));
    }

    /// A part the game could not say was hidden is left as it is; one whose
    /// removal the game did not take is hidden once it does, and gets one
    /// last try when FasterMP unloads; `map.unload` that the game did not
    /// take keeps the part ours to hide.
    #[test]
    fn uncertain_parts_stay_and_failed_removals_are_tried_again() {
        use super::Runtime;
        let m = larp_mod_api::Mod::new(&ipl_host::API, "ipl-retry-test").unwrap();
        ipl_host::game(|g| *g = Default::default());
        let mut rt = Runtime::default();
        // Unknown before: the world's own, perhaps.
        ipl_host::game(|g| { g.probe_fails = true; g.shown.insert(0xc_0001); });
        rt.start(&m, ipl_bundle("ipl-unsure", &[("main.luau", r#"map.load("00000000000c0001")"#)]));
        ipl_host::game(|g| g.probe_fails = false);
        rt.stop(&m, "ipl-unsure");
        assert!(ipl_host::game(|g| g.shown.contains(&0xc_0001)), "left as it was");
        // The removal fails at the stop, and at an unload before it.
        rt.start(&m, ipl_bundle("ipl-stuck", &[("main.luau", r#"
            map.load("00000000000c0002")
            map.load("00000000000c0003")
        "#)]));
        ipl_host::game(|g| g.remove_fails = true);
        let unloaded = rt.running["ipl-stuck"].vm.eval(r#"return map.unload("00000000000c0003")"#).unwrap();
        assert_eq!(unloaded, serde_json::json!(false));
        rt.stop(&m, "ipl-stuck");
        assert!(ipl_host::game(|g| g.shown.contains(&0xc_0002) && g.shown.contains(&0xc_0003)));
        ipl_host::game(|g| g.remove_fails = false);
        let t = std::time::Instant::now() + std::time::Duration::from_secs(5);
        super::retry_map_parts(&m, t);
        assert!(ipl_host::game(|g| !g.shown.contains(&0xc_0002) && !g.shown.contains(&0xc_0003)), "hidden once the game took it");
        // FasterMP unloading: no tick follows, so one refused a moment ago
        // is tried again at once.
        rt.start(&m, ipl_bundle("ipl-unloading", &[("main.luau", r#"map.load("00000000000c0004")"#)]));
        ipl_host::game(|g| g.remove_fails = true);
        rt.stop(&m, "ipl-unloading");
        ipl_host::game(|g| g.remove_fails = false);
        assert!(ipl_host::game(|g| g.shown.contains(&0xc_0004)), "refused at the stop");
        super::unload_map_parts(&m);
        assert!(ipl_host::game(|g| !g.shown.contains(&0xc_0004)), "hidden at the unload");
        ipl_host::game(|g| g.shown.remove(&0xc_0001));
    }

    /// A game with a few people of its own, by guid and model, that keeps
    /// what it is told to do to them.
    mod people_host {
        use larp_mod_api::{Api, Guid, natives as n};
        use std::cell::RefCell;
        use std::collections::HashMap;

        #[derive(Default)]
        pub struct Game {
            /// Who is there, and of which model.
            pub people: HashMap<Guid, u64>,
            /// In order: the native, the person, and the words after the person.
            pub told: Vec<(u64, Guid, Vec<u64>)>,
        }

        thread_local! {
            static GAME: RefCell<Game> = RefCell::new(Game::default());
        }

        extern "C" fn invoke(hash: u64, args: *const u64, count: u32, out: *mut u64) -> bool {
            if count < 2 {
                return false;
            }
            // SAFETY: the ABI gives `count` argument words.
            let words = unsafe { std::slice::from_raw_parts(args, count as usize) };
            let ped = Guid { low: words[0], high: words[1] };
            GAME.with_borrow_mut(|g| {
                let model = g.people.get(&ped).copied();
                let answer = match hash {
                    n::DOES_ENTITY_EXIST => u64::from(model.is_some()),
                    n::GET_ENTITY_MODEL => match model {
                        Some(model) => model,
                        None => return false,
                    },
                    n::SET_ENTITY_VISIBLE
                    | n::SET_ENTITY_COLLISION
                    | n::FREEZE_ENTITY_POSITION
                    | n::SET_ENTITY_INVINCIBLE
                    | n::SET_BLOCKING_OF_NON_TEMPORARY_EVENTS
                    | n::DISABLE_PED_PAIN_AUDIO => {
                        g.told.push((hash, ped, words[2..].to_vec()));
                        0
                    }
                    _ => return false,
                };
                // SAFETY: the ABI supplies four return words.
                unsafe { out.write(answer) };
                true
            })
        }

        pub static API: Api = Api { invoke, ..super::bare_host::BARE };

        pub fn game<T>(f: impl FnOnce(&mut Game) -> T) -> T {
            GAME.with_borrow_mut(f)
        }
    }

    /// What `people_host` keeps of one hidden person given back: seen, solid,
    /// free, hurtable, reacting and heard.
    fn given_back(ped: larp_mod_api::Guid) -> Vec<(u64, larp_mod_api::Guid, Vec<u64>)> {
        use larp_mod_api::natives as n;
        [
            (n::SET_ENTITY_VISIBLE, vec![1, 0]),
            (n::SET_ENTITY_COLLISION, vec![1, 1]),
            (n::FREEZE_ENTITY_POSITION, vec![0]),
            (n::SET_ENTITY_INVINCIBLE, vec![0]),
            (n::SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, vec![0]),
            (n::DISABLE_PED_PAIN_AUDIO, vec![0]),
        ]
        .into_iter()
        .map(|(hash, words)| (hash, ped, words))
        .collect()
    }

    /// [`given_back`] for a person a resource placed: all but the invincibility
    /// and event blocking, which stay as the placed path set them.
    fn placed_given_back(ped: larp_mod_api::Guid) -> Vec<(u64, larp_mod_api::Guid, Vec<u64>)> {
        use larp_mod_api::natives as n;
        let kept = [n::SET_ENTITY_INVINCIBLE, n::SET_BLOCKING_OF_NON_TEMPORARY_EVENTS];
        given_back(ped).into_iter().filter(|(hash, ..)| !kept.contains(hash)).collect()
    }

    /// The game's people a resource hid with `peds.hide_area` are given back
    /// when it stops. Not one another resource still hides, one the game no
    /// longer has, or one whose guid names a person of another model by now.
    #[test]
    fn stopping_a_resource_gives_back_the_people_it_hid() {
        // The hidden people are one list for the whole client: these names
        // and guids are this test's own.
        let m = larp_mod_api::Mod::new(&people_host::API, "hide-stop-test").unwrap();
        let g = |low| larp_mod_api::Guid { low, high: 0x1204_0001 };
        let (resident, both, gone, reused, clerk) = (g(1), g(2), g(3), g(4), g(5));
        people_host::game(|game| {
            *game = Default::default();
            game.people.extend([(resident, 0xa1), (both, 0xa1), (reused, 0xb2), (clerk, 0xa1)]);
        });
        let mut rt = super::Runtime::default();
        for (name, people) in [("hide-stop-house", vec![resident, both, gone, reused]), ("hide-stop-shop", vec![both, clerk])] {
            running(&mut rt, name);
            for ped in people {
                // No model was read for `gone` when it was hidden, and none can
                // be now: only the game saying it isn't there keeps it out.
                crate::people_clear::hid_for_test(name, ped, (ped != gone).then_some(0xa1));
            }
        }
        rt.stop(&m, "hide-stop-house");
        assert_eq!(people_host::game(|game| std::mem::take(&mut game.told)), given_back(resident));
        rt.stop(&m, "hide-stop-shop");
        let told = people_host::game(|game| std::mem::take(&mut game.told));
        assert_eq!(told, [given_back(both), given_back(clerk)].concat());
    }

    /// A start that fails after a script hid the game's people gives them back.
    #[test]
    fn a_failed_start_gives_back_the_people_it_hid() {
        let m = larp_mod_api::Mod::new(&people_host::API, "hide-fail-test").unwrap();
        let resident = larp_mod_api::Guid { low: 1, high: 0x1204_0002 };
        people_host::game(|game| {
            *game = Default::default();
            game.people.insert(resident, 0xa1);
        });
        // As a script's `peds.hide_area` before a later script failed: only the
        // game can say who is around, so the test notes the person itself.
        crate::people_clear::hid_for_test("hide-failing", resident, Some(0xa1));
        let mut rt = super::Runtime::default();
        rt.start(&m, ipl_bundle("hide-failing", &[("main.luau", r#"error("broken")"#)]));
        assert!(!rt.running.contains_key("hide-failing"));
        assert_eq!(people_host::game(|game| std::mem::take(&mut game.told)), given_back(resident));
    }

    /// A hidden guid that a resource's placed person has by now is given back
    /// seen, solid and free, but keeps the invincibility and event blocking the
    /// placed path gave them when it found them, which it doesn't set again.
    #[test]
    fn a_placed_person_on_a_hidden_guid_stays_unhurt_and_ignoring_the_world() {
        let m = larp_mod_api::Mod::new(&people_host::API, "hide-placed-test").unwrap();
        let g = |low| larp_mod_api::Guid { low, high: 0x1458_0001 };
        let (maid, resident) = (g(1), g(2));
        people_host::game(|game| {
            *game = Default::default();
            game.people.extend([(maid, 0xa1), (resident, 0xa1)]);
        });
        for ped in [maid, resident] {
            crate::people_clear::hid_for_test("hide-placed-house", ped, Some(0xa1));
        }
        crate::people_clear::keep_player_seen_for_test(&m, &[maid]);
        let told = people_host::game(|game| std::mem::take(&mut game.told));
        assert_eq!(told, placed_given_back(maid));
        // The resident nobody placed stays hidden until the house stops, then
        // gets all six back; the maid isn't given back a second time.
        let mut rt = super::Runtime::default();
        running(&mut rt, "hide-placed-house");
        rt.stop(&m, "hide-placed-house");
        assert_eq!(people_host::game(|game| std::mem::take(&mut game.told)), given_back(resident));
    }

    /// The same when the resource that hid them stops first: after the tick
    /// that found the placed person, before the next one gives them back.
    #[test]
    fn a_stop_before_the_next_tick_leaves_a_placed_person_unhurt() {
        let m = larp_mod_api::Mod::new(&people_host::API, "hide-placed-stop-test").unwrap();
        let g = |low| larp_mod_api::Guid { low, high: 0x1458_0002 };
        let (maid, resident) = (g(1), g(2));
        people_host::game(|game| {
            *game = Default::default();
            game.people.extend([(maid, 0xa1), (resident, 0xa1)]);
        });
        for ped in [maid, resident] {
            crate::people_clear::hid_for_test("hide-placed-stop", ped, Some(0xa1));
        }
        crate::people_clear::release_for_test(&m, "hide-placed-stop", &[maid]);
        let told = people_host::game(|game| std::mem::take(&mut game.told));
        assert_eq!(told, [placed_given_back(maid), given_back(resident)].concat());
    }

    #[test]
    fn stopping_a_resource_lets_go_of_its_respawn_hold() {
        // Holds are one list for the whole client, so the names are this
        // test's own: another test's resources cannot touch them.
        let ped = larp_mod_api::Guid { low: 9, high: 2 };
        let m = larp_mod_api::Mod::new(&bare_host::API, "stop-hold-test").unwrap();
        use super::{Running, Runtime};
        let mut rt = Runtime::default();
        for name in ["health-stop-taxi", "health-stop-bus"] {
            let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
            rt.running.insert(
                name.into(),
                Running {
                    vm: Rc::new(vm),
                    hash: "same".into(),
                },
            );
            crate::combat::hold_for_test(name, ped);
        }
        assert!(crate::combat::holding("health-stop-taxi"));
        rt.stop(&m, "health-stop-taxi");
        assert!(!rt.running.contains_key("health-stop-taxi"));
        assert!(!crate::combat::holding("health-stop-taxi"));
        // Another resource's hold stays.
        assert!(crate::combat::holding("health-stop-bus"));
        rt.stop(&m, "health-stop-bus");
        assert!(!crate::combat::holding("health-stop-bus"));
    }

    /// `ped.respawn_at`: what a resource gave is not left for the next death
    /// once it is gone, in whichever way.
    #[test]
    fn a_respawn_place_goes_with_the_resource_that_gave_it() {
        let _mode = ModeTurn::take();
        let m = larp_mod_api::Mod::new(&bare_host::API, "respawn-place-test").unwrap();
        let mut rt = super::Runtime::default();
        // One place is kept for the whole client: only this test gives any.
        let whose = crate::combat::game_spawn_owner;
        let mut start = |name, script| rt.start(&m, ipl_bundle(name, &[("main.luau", script)]));
        start("respawn-broken", r#"ped.respawn_at(1, 2, 3) error("broken")"#);
        assert_eq!(whose(), None, "it never ran");
        start("respawn-hunt", "ped.respawn_at(1, 2, 3)");
        start("respawn-taxi", "");
        rt.stop(&m, "respawn-taxi");
        assert_eq!(whose().as_deref(), Some("respawn-hunt"), "another resource's stop leaves it");
        rt.stop(&m, "respawn-hunt");
        assert_eq!(whose(), None);
    }

    #[test]
    fn stopping_a_resource_lets_its_player_up() {
        // The down state is one for the whole client: these names are this test's own.
        let m = larp_mod_api::Mod::new(&bare_host::API, "stop-down-test").unwrap();
        use super::{Running, Runtime};
        let mut rt = Runtime::default();
        for name in ["down-stop-taxi", "down-stop-bus"] {
            let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
            rt.running.insert(name.into(), Running { vm: Rc::new(vm), hash: "same".into() });
            crate::down::ask(name, true, true);
        }
        rt.stop(&m, "down-stop-taxi");
        assert!(!crate::down::asking("down-stop-taxi"));
        assert!(crate::down::asking("down-stop-bus"), "another resource's stays");
        rt.stop(&m, "down-stop-bus");
        assert!(!crate::down::asking("down-stop-bus"));
    }

    #[test]
    fn stopping_a_resource_gives_back_what_it_asked_of_the_player() {
        use super::{Running, Runtime};
        let m = larp_mod_api::Mod::new(&bare_host::API, "ped-set-stop-test").unwrap();
        let mut rt = Runtime::default();
        for name in ["cuffs", "zone"] {
            let vm = ped_set_script(name, &rt.shared);
            vm.eval("ped.set({frozen = true, invincible = true, move = 0.8})")
                .unwrap();
            let hash = "same".into();
            rt.running.insert(
                name.into(),
                Running {
                    vm: Rc::new(vm),
                    hash,
                },
            );
        }
        rt.stop(&m, "cuffs");
        // The other still asks; the one that stopped asks nothing.
        assert!(rt.shared.borrow().ped_asks.want().frozen);
        rt.stop(&m, "zone");
        assert_eq!(rt.shared.borrow().ped_asks.want(), want(false, false, None));
    }

    /// The one look a client may want is global, so the tests that use it
    /// take turns.
    fn dressing_resource(owner: &str) -> std::sync::MutexGuard<'static, ()> {
        let turn = crate::outfit::OWN_TESTS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::outfit::script_reset_for_test();
        crate::outfit::script_want_for_test(owner);
        assert!(crate::outfit::script_wants(owner));
        turn
    }

    fn running(rt: &mut super::Runtime, name: &str) {
        let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
        rt.running.insert(
            name.into(),
            super::Running {
                vm: vm.into(),
                hash: "same".into(),
            },
        );
    }

    #[test]
    fn stopping_a_resource_lets_go_of_the_look_it_dressed_the_player_in() {
        let m = larp_mod_api::Mod::new(&bare_host::API, "outfit-stop-test").unwrap();
        let mut rt = super::Runtime::default();
        let _turn = dressing_resource("outfit-shop");
        running(&mut rt, "outfit-shop");
        running(&mut rt, "outfit-other");
        // Another resource stopping leaves it alone.
        rt.stop(&m, "outfit-other");
        assert!(crate::outfit::script_wants("outfit-shop"));
        rt.stop(&m, "outfit-shop");
        assert!(!crate::outfit::script_wants("outfit-shop"));
        assert!(crate::outfit::script_putting_back());
        crate::outfit::script_reset_for_test();
    }

    #[test]
    fn a_start_that_failed_after_dressing_the_player_lets_go_of_the_look() {
        let _turn = dressing_resource("outfit-failed");
        let shared = Rc::new(RefCell::new(Shared::default()));
        super::drop_claims(&shared, "outfit-other");
        assert!(crate::outfit::script_wants("outfit-failed"));
        super::drop_claims(&shared, "outfit-failed");
        assert!(!crate::outfit::script_wants("outfit-failed"));
        assert!(crate::outfit::script_putting_back());
        crate::outfit::script_reset_for_test();
    }

    #[test]
    fn ending_the_connection_lets_go_of_every_look_a_resource_dressed() {
        let _placer = prop_placer_turn();
        let m = larp_mod_api::Mod::new(&bare_host::API, "outfit-leave-test").unwrap();
        let mut rt = super::Runtime::default();
        let _turn = dressing_resource("outfit-leave");
        running(&mut rt, "outfit-leave");
        rt.event(&m, None, super::Event::Disconnected("left".into()));
        assert!(rt.running.is_empty());
        assert!(!crate::outfit::script_wants("outfit-leave"));
        assert!(crate::outfit::script_putting_back());
        crate::outfit::script_reset_for_test();
    }

    /// The next server's player 31 is somebody else, and it may have no
    /// script that touches phones at all.
    #[test]
    fn a_phone_a_resource_chose_goes_with_it() {
        use crate::phone_model::{MODELS, OWN_TESTS, of_player, pinned};
        let _turn = OWN_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let m = larp_mod_api::Mod::new(&bare_host::API, "phone-stop-test").unwrap();
        let mut rt = super::Runtime::default();
        let start = |rt: &mut super::Runtime, name: &str, code: &str| {
            let files = [("main.luau".to_owned(), code.to_owned())].into();
            let bundle = larp_net::Bundle::new(name, vec!["main.luau".into()], files);
            rt.start(&m, bundle);
            rt.running.contains_key(name)
        };
        let shop = r#"
            phone.model("a2690c9f7f092251")
            phone.copy_model(31, "63dcbe3a4dd2be9c")
            phone.copy_model(32, "63dcbe3a4dd2be9c")
        "#;
        let copy = r#"phone.copy_model(33, "63dcbe3a4dd2be9c")"#;
        let pin = r#"phone.model("63dcbe3a4dd2be9c")"#;
        let (black, silver) = (Some(MODELS[1]), Some(MODELS[3]));
        let now = || (pinned(), [31, 32, 33].map(of_player));

        assert!(start(&mut rt, "phone-shop", shop));
        assert!(start(&mut rt, "phone-gift", copy));
        assert_eq!(now(), (silver, [black; 3]));
        // Player 32 goes to another zone, which reads as leaving: back from it
        // the phone is still theirs. A stopped resource takes only what it gave.
        rt.event(&m, None, super::Event::Left(32));
        rt.stop(&m, "phone-gift");
        assert_eq!(now(), (silver, [black, black, None]));
        // The last to pin has the pin: the shop's stop leaves it alone.
        assert!(start(&mut rt, "phone-gift", pin));
        rt.stop(&m, "phone-shop");
        assert_eq!(now(), (black, [None; 3]));

        assert!(start(&mut rt, "phone-shop", shop));
        let _placer = prop_placer_turn();
        rt.event(&m, None, super::Event::Disconnected("left".into()));
        assert_eq!(now(), (None, [None; 3]), "off the server");
        let broken = format!("{shop} error('no')");
        assert!(!start(&mut rt, "phone-shop", &broken));
        assert_eq!(now(), (None, [None; 3]), "it never ran");

        // Typed in the console it is no resource's.
        crate::game_phone::command(&m, &["model", "63dcbe3a4dd2be9c"]).unwrap();
        assert!(start(&mut rt, "phone-gift", ""));
        rt.stop(&m, "phone-gift");
        assert_eq!(pinned(), black);
        crate::game_phone::command(&m, &["model", "off"]).unwrap();
        assert_eq!(pinned(), None);
    }

    #[test]
    fn a_script_that_errors_after_asking_keeps_its_look_only_until_the_resource_stops() {
        let m = larp_mod_api::Mod::new(&bare_host::API, "outfit-error-test").unwrap();
        let mut rt = super::Runtime::default();
        let _turn = dressing_resource("outfit-crashy");
        running(&mut rt, "outfit-crashy");
        // A handler that raises does not stop the resource, and does not
        // leave a look behind that nothing can end.
        assert!(
            rt.running["outfit-crashy"]
                .vm
                .load("boom", "error('boom')")
                .is_err()
        );
        assert!(crate::outfit::script_wants("outfit-crashy"));
        rt.stop(&m, "outfit-crashy");
        assert!(!crate::outfit::script_wants("outfit-crashy"));
        crate::outfit::script_reset_for_test();
    }

    #[test]
    fn skin_make_takes_pieces_as_peds_place_does_and_one_change_at_a_time() {
        let m = larp_mod_api::Mod::new(&bare_host::API, "make-lua-test").unwrap();
        let vm = Vm::new("make-lua", Limits::CLIENT, |_| {}).unwrap();
        super::make_calls(&vm, &m).unwrap();
        crate::skin::reset_for_test();
        vm.load(
            "make",
            r#"
            assert(skin.made() == nil)
            for _, bad in {{'xyz'}, {}, 'c83bab95', {''}} do
                assert(not pcall(skin.make, '0c5b4035', bad))
            end
            assert(not pcall(skin.make, 'not hex', {'c83bab95'}))
            assert(skin.made() == nil, "nothing asked")
            assert(skin.make('0x0c5b4035', {'c83bab95', '5f119040:1e2f0834'}))
            assert(skin.made() == "making")
            local ok, why = skin.make('0c5b4035', {'c83bab95'})
            assert(not ok and why == "changing already")
            "#,
        )
        .unwrap();
        // The look is kept for it while it is wanted.
        let pieces = crate::outfit::made::pieces(&["c83bab95".into(), "5f119040:1e2f0834".into()]).unwrap();
        let key = crate::tailor::order(0x0c5b_4035, pieces);
        assert!(crate::skin::wants_look(key));
        crate::skin::reset_for_test();
    }

    #[test]
    fn skin_outfit_answers_false_with_a_reason_and_raises_on_the_wrong_kind_of_value() {
        let m = larp_mod_api::Mod::new(&bare_host::API, "outfit-lua-test").unwrap();
        let vm = Vm::new("outfit-lua", Limits::CLIENT, |_| {}).unwrap();
        super::outfit_calls(&vm, &m).unwrap();
        super::pair_calls(&vm, &m).unwrap();
        let _turn = crate::outfit::OWN_TESTS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::outfit::script_reset_for_test();
        vm.load(
            "looks",
            r#"
            -- Paired clips: a bad clip is refused with a reason, a missing one cannot play.
            local loaded, err = pair.load("x", "not base64!")
            assert(loaded == false and err:find("base64"), err)
            local played, perr = pair.play("nothing", 1)
            assert(played == false and perr:find("no such clip"), perr)
            assert(pair.state() == nil)
            local big = {}
            for i = 1, 40 do big[i] = i end
            local ok, why = skin.outfit({items = big})
            assert(ok == false and why:find("at most 32"), why)
            ok, why = skin.outfit({items = {}})
            assert(ok == false and why:find("no items"), why)
            -- The body alone: refused unless the server allows adult content.
            for _, all in ipairs({true, "top"}) do
                ok, why = skin.outfit({items = {}, replace = all})
                assert(ok == false and why:find("adult_content"), why)
            end
            assert(not pcall(skin.outfit, {items = {}, replace = "socks"}))
            ok, why = skin.adult_allowed()
            assert(ok == false and why:find("adult_content"), why)
            skin.outfit_release()
            assert(skin.nudity_hidden() == false)
            assert(skin.states("5f119040") == nil, "no catalogue without a game")
            assert(pcall(skin.states, "shirt") == false)
            ok, why = skin.outfit({items = {"0x11"}, variants = {{"0x12", 5}}})
            assert(ok == false and why:find("not in the items"), why)
            -- Fine to ask, nothing to dress on a game with no player.
            ok, why = skin.outfit({items = {"0x11", 18, "00000013"}, variants = {{"0x11", "0x5"}}})
            assert(ok == false and type(why) == "string", why)
            local look, again = skin.outfit()
            assert(look == nil and type(again) == "string")
            local on, asked = skin.outfit_done()
            assert(on == 0 and asked == 0)
            for _, bad in ipairs({"x", 5, {items = {0}}, {items = {{}}}, {items = {"zz"}},
                    {items = {"123456789"}}, {items = {-1}}, {items = 5}, {items = {1.5}},
                    {items = {1}, variants = {{1}}}, {items = {1}, variants = {5}}}) do
                assert(not pcall(skin.outfit, bad), tostring(bad))
            end
        "#,
        )
        .unwrap();
        crate::outfit::script_reset_for_test();
    }

    /// A clip playing is one resource's: another that sets a speed is told
    /// none of its own plays, and the clip goes on as fast as it did.
    #[test]
    fn a_paired_clips_speed_is_set_only_by_the_resource_playing_it() {
        use crate::pose::pair::{self, Body};
        let m = larp_mod_api::Mod::new(&bare_host::API, "pair-speed-test").unwrap();
        let script = |name: &str| {
            let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
            super::pair_calls(&vm, &m).unwrap();
            vm
        };
        let (dance, other) = (script("pair-dance"), script("pair-other"));
        // The test above looks at the clip on our own body, holding the first.
        let _own = crate::outfit::OWN_TESTS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _near = pair::NPC_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        // One bone, for one frame.
        dance
            .load(
                "play",
                r#"
                assert(pair.load("waltz", "eNrz8A5wZGRkZGBg+ODIyMAOpBn+//9X/98eAD/KBxo="))
                assert(pair.play("waltz", 1))
                "#,
            )
            .unwrap();
        // `pair.play_near` finds nobody here: what it does with the one it finds.
        pair::play_on(
            Body::Npc,
            None,
            "pair-dance/waltz",
            0,
            0.0,
            1.0,
            true,
            [0.0; 3],
            None,
        )
        .unwrap();
        let mut seen = Vec::new();
        for (set, body) in [("pair.speed", Body::Own), ("pair.speed_near", Body::Npc)] {
            for vm in [&other, &dance] {
                let took = vm.eval(&format!("return {set}(2)")).unwrap();
                seen.push((
                    set,
                    vm.name(),
                    took == serde_json::json!(true),
                    pair::speed_of(body),
                ));
            }
        }
        pair::forget("pair-dance/");
        assert_eq!(
            seen,
            [
                ("pair.speed", "pair-other", false, Some(1.0)),
                ("pair.speed", "pair-dance", true, Some(2.0)),
                ("pair.speed_near", "pair-other", false, Some(1.0)),
                ("pair.speed_near", "pair-dance", true, Some(2.0)),
            ]
        );
    }

    fn people_vm(name: &str, supported: bool) -> (Vm, Rc<RefCell<Shared>>) {
        let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
        let shared = Rc::new(RefCell::new(Shared::default()));
        placed_peds(&vm, &shared, supported).unwrap();
        (vm, shared)
    }

    /// `n` people at `x`, 0, 0 as a Lua list.
    fn people(n: usize, x: usize) -> String {
        format!(
            "(function() local t = {{}} for i = 1, {n} do t[i] = {{x={x} + i, y=0, z=0, model='0c5b4035'}} end return t end)()"
        )
    }

    /// A placed person may play one of the game's scenarios: its hash, 1 to 8
    /// hex digits or a whole number. Another scenario for the same people is not
    /// a change of people: nobody is made again, and no second is waited for.
    #[test]
    fn peds_place_takes_a_scenario_without_making_again() {
        use crate::server_npcs::Extras;
        let (vm, shared) = people_vm("shop", true);
        vm.load(
            "scenario",
            r#"
            assert(peds.place({{x=1, y=2, z=3, model='0c5b4035', scenario='03f4c5c7'}, {x=4, y=5, z=6, model='0c5b4035'}}))
            for _, bad in {'', '0', 'xyz', '123456789', 0, -1, 1.5, true} do
                assert(not pcall(peds.place, {{x=1, y=2, z=3, model='0c5b4035', scenario=bad}}), tostring(bad))
            end
            "#,
        )
        .unwrap();
        let smoking = Extras { scenario: Some(0x03f4_c5c7), ..Extras::PLACED };
        assert_eq!(shared.borrow().placed_extras["shop"], vec![smoking, Extras::PLACED]);
        let stamp = shared.borrow().placed_changed["shop"];
        vm.load("again", "assert(peds.place({{x=1, y=2, z=3, model='0c5b4035'}, {x=4, y=5, z=6, model='0c5b4035', scenario=7}}))").unwrap();
        assert_eq!(shared.borrow().placed_extras["shop"], vec![Extras::PLACED, Extras { scenario: Some(7), ..Extras::PLACED }]);
        assert_eq!(shared.borrow().placed_changed["shop"], stamp, "not made again");
        vm.load("clear", "assert(peds.clear())").unwrap();
        assert!(!shared.borrow().placed_extras.contains_key("shop"));
    }

    #[test]
    fn peds_place_takes_a_look_made_to_measure_and_turns_without_making_again() {
        let (vm, shared) = people_vm("shop", true);
        vm.load(
            "made",
            r#"
            function who(heading, face)
                return {{x=1, y=2, z=3, heading=heading, model='0c5b4035', pieces={face or 'c83bab95', '5f119040:1e2f0834'}}}
            end
            assert(peds.place(who(0)))
            local states, missing = peds.states()
            assert(#states == 1 and states[1] == "waiting" and missing[1] == false)
            for _, bad in {{'xyz'}, {}, {'1', '1:2'}, 'c83bab95', {''}} do
                assert(not pcall(peds.place, {{x=1, y=2, z=3, model='0c5b4035', pieces=bad}}))
            end
            assert(not pcall(peds.place, {{x=1, y=2, z=3, model='0c5b4035', preset='00000001', pieces={'1'}}}))
            "#,
        )
        .unwrap();
        let stamp = shared.borrow().placed_changed["shop"];
        // Turned as often as a mouse moves: the same person.
        vm.load("turn", "for i = 1, 90 do assert(peds.place(who(i))) end").unwrap();
        assert_eq!(shared.borrow().placed_peds["shop"][0].heading, 90.0);
        assert_eq!(shared.borrow().placed_changed["shop"], stamp);
        // Another face is another person, within the limit.
        vm.load("face", "assert(not peds.place(who(90, '00000001')))").unwrap();
        // The list read back says who can't be made, and what is missing.
        shared.borrow_mut().placed_states.insert(
            "shop".into(),
            vec![crate::race_organizers::PlacedState::Failed(Some(crate::tailor::Failed { why: "", unknown: vec![0xab] }))],
        );
        vm.load("failed", "local s, m = peds.states() assert(s[1] == 'failed' and m[1][1] == '000000ab')").unwrap();
    }

    #[test]
    fn peds_place_keeps_a_list_and_the_same_list_again_does_nothing() {
        let (vm, shared) = people_vm("shop", true);
        vm.load(
            "first",
            "assert(peds.place({{x=1, y=2, z=3, heading=90, model='0c5b4035'}}))",
        )
        .unwrap();
        assert_eq!(shared.borrow().placed_peds["shop"].len(), 1);
        let stamp = shared.borrow().placed_changed["shop"];
        // A script that says the same thing every frame costs the game
        // nothing: no new list, no new stamp, and no refusal.
        vm.load(
            "again",
            "for i = 1, 1000 do assert(peds.place({{x=1, y=2, z=3, heading=90, model='0c5b4035'}})) end",
        )
        .unwrap();
        assert_eq!(shared.borrow().placed_changed["shop"], stamp);
        assert_eq!(shared.borrow().placed_peds["shop"].len(), 1);
        // Clearing when nothing is placed is fine too.
        let (other, other_shared) = people_vm("bus", true);
        other.load("clear", "assert(peds.clear()); assert(peds.place({}))").unwrap();
        assert!(other_shared.borrow().placed_peds.is_empty());
        assert!(other_shared.borrow().placed_changed.is_empty());
    }

    #[test]
    fn peds_chase_and_attack_ask_a_placed_person_to_go_after_a_player_here() {
        use crate::placed_acts::{Act, Pursuit};
        let (vm, shared) = people_vm("shop", true);
        shared.borrow_mut().me = Some((3, "Me".into()));
        vm.load(
            "pursue",
            r#"
            local ok, why = peds.chase(1, 3)
            assert(ok == false and type(why) == "string", "nobody placed yet")
            assert(peds.place({{x=1, y=2, z=3, model='0c5b4035'}, {x=4, y=5, z=6, model='0c5b4035'}}))
            ok, why = peds.chase(1, 9)
            assert(ok == false and why == "no such player here", why)
            assert(peds.chase(1, 3, {speed = "sprint", distance = 4}) == true)
            assert(peds.attack(2, 3, {weapon = "362c337e", ammo = 30}) == true)
            for _, bad in {
                function() peds.chase(1) end,
                function() peds.chase(1, -1) end,
                function() peds.chase(1, 1.5) end,
                function() peds.chase(1, 3, {speed = "fly"}) end,
                function() peds.chase(1, 3, {distance = 0}) end,
                function() peds.chase(1, 3, {distance = 51}) end,
                function() peds.chase(1, 3, {car = "yes"}) end,
                function() peds.chase(1, 3, {weapon = "362c337e"}) end,
                function() peds.attack(1, 3, {weapon = "deadbeef"}) end,
                function() peds.attack(1, 3, {weapon = "362c337e", ammo = 0}) end,
                function() peds.attack(1, 3, {ammo = 5}) end,
                function() peds.attack(1, 3, {speed = "run"}) end,
            } do
                assert(not pcall(bad))
            end
            assert(peds.act(2, "stand") == true)
            "#,
        )
        .unwrap();
        let sh = shared.borrow();
        let acts = &sh.placed_acts["shop"];
        let want = Pursuit {
            target: 3,
            attack: false,
            car: false,
            speed: 3.0,
            distance: 4.0,
            weapon: None,
        };
        assert!(matches!(acts[0], Some(a) if a.act() == Act::Pursue(want)));
        assert!(acts[1].is_none(), "standing ended the attack");
    }

    #[test]
    fn peds_act_and_play_ask_a_placed_person_by_number() {
        let (vm, shared) = people_vm("shop", true);
        vm.load(
            "acts",
            r#"
            local ok, why = peds.act(1, "hands_up")
            assert(ok == false and type(why) == "string", "nobody placed yet")
            assert(peds.place({{x=1, y=2, z=3, model='0c5b4035'}, {x=4, y=5, z=6, model='0c5b4035'}}))
            for _, n in {0, 3, -1} do assert(peds.act(n, "cower") == false) end
            for _, act in {"stand", "cower", "hands_up"} do assert(peds.act(2, act) == true) end
            assert(peds.play(1, "mp_common", "givetake1_a") == true)
            assert(peds.play(1, "mp_common", "givetake1_a", {mode = "once", duration = 500}) == true)
            for _, bad in {
                function() peds.act(1, "flee") end,
                function() peds.act(1) end,
                function() peds.act("clerk", "cower") end,
                function() peds.act(1.5, "cower") end,
                function() peds.play(1, "mp_common") end,
                function() peds.play(1, "two words", "a") end,
                function() peds.play(1, "a", "b", {duration = 0}) end,
                function() peds.play(1, "a", "b", {cancel_on_move = true}) end,
                function() peds.play(1, "a", "b", {prop = {model = "1", bone = 1}}) end,
            } do
                assert(not pcall(bad))
            end
            "#,
        )
        .unwrap();
        assert_eq!(shared.borrow().placed_acts["shop"].iter().flatten().count(), 2);
        // Turned where they stand: the same people, still at it.
        vm.load(
            "turn",
            "assert(peds.place({{x=1, y=2, z=3, heading=90, model='0c5b4035'}, {x=4, y=5, z=6, model='0c5b4035'}}))",
        )
        .unwrap();
        assert!(shared.borrow().placed_acts.contains_key("shop"));
        // Another list, no list, and a resource that stops: nothing is asked any more.
        shared.borrow_mut().placed_changed.clear();
        vm.load("other", &format!("assert(peds.place({}))", people(2, 7))).unwrap();
        assert!(shared.borrow().placed_acts.is_empty());
        vm.load("clear", "assert(peds.act(1, 'cower')); peds.clear(); assert(not peds.act(1, 'cower'))").unwrap();
        assert!(shared.borrow().placed_acts.is_empty());
        shared.borrow_mut().placed_changed.clear();
        vm.load("again", &format!("assert(peds.place({})); assert(peds.act(1, 'cower'))", people(1, 0))).unwrap();
        shared.borrow_mut().release_peds("shop");
        assert!(shared.borrow().placed_acts.is_empty());
        let (old, _) = people_vm("shop", false);
        old.load("unsupported", "local ok, why = peds.act(1, 'cower') assert(ok == false and why)").unwrap();
    }

    #[test]
    fn peds_aimed_is_the_resources_own_person_until_its_list_goes() {
        let (vm, shared) = people_vm("shop", true);
        vm.load("place", &format!("assert(peds.aimed() == nil); assert(peds.place({}))", people(2, 0))).unwrap();
        shared.borrow_mut().placed_aimed = Some(("bus".into(), 0));
        vm.load("others", "assert(peds.aimed() == nil); peds.clear()").unwrap();
        assert!(shared.borrow().placed_aimed.is_some(), "another resource's");
        shared.borrow_mut().placed_aimed = Some(("shop".into(), 1));
        vm.load("mine", "assert(peds.aimed() == 2); peds.clear(); assert(peds.aimed() == nil)").unwrap();
    }

    #[test]
    fn peds_place_refuses_a_change_made_again_within_a_second() {
        let (vm, shared) = people_vm("shop", true);
        vm.load("first", &format!("assert(peds.place({}))", people(2, 0))).unwrap();
        // A different list a moment later: false, and why; the old list stays.
        vm.load(
            "second",
            &format!(
                "local ok, why = peds.place({}) assert(ok == false and why:find('second')) \
                 local ok2 = peds.place({{}}) assert(ok2 == false)",
                people(3, 10)
            ),
        )
        .unwrap();
        assert_eq!(shared.borrow().placed_peds["shop"].len(), 2);
        // Once it has aged a second, the change goes through.
        let aged = std::time::Instant::now() - crate::race_organizers::CHANGE_EVERY;
        shared.borrow_mut().placed_changed.insert("shop".into(), aged);
        vm.load("third", &format!("assert(peds.place({}))", people(3, 10))).unwrap();
        assert_eq!(shared.borrow().placed_peds["shop"].len(), 3);
        // Taking them away is never refused, however soon it comes.
        vm.load("clear", "assert(peds.clear())").unwrap();
        assert!(!shared.borrow().placed_peds.contains_key("shop"));
    }

    #[test]
    fn peds_place_dresses_its_people_and_new_clothes_dont_make_them_again() {
        let (vm, shared) = people_vm("shop", true);
        let one = |items: &str| format!("{{{{x=1, y=2, z=3, model='0c5b4035', items={{{items}}}, variants={{{{'0000001a', '000000c1'}}}}}}}}");
        vm.load("first", &format!("assert(peds.place({}))", one("'0000001a', '0000002b'"))).unwrap();
        {
            let sh = shared.borrow();
            assert!(sh.placed_peds["shop"][0].dressed);
            let look = sh.placed_clothes["shop"][0].as_ref().unwrap();
            assert_eq!(look.items, vec![0x1a, 0x2b]);
            assert_eq!(look.variants, vec![(0x1a, 0xc1)]);
        }
        let stamp = shared.borrow().placed_changed["shop"];
        // Other clothes at once: the person stays, refused only within a quarter of a second.
        let aged = std::time::Instant::now() - crate::race_organizers::DRESS_EVERY;
        shared.borrow_mut().placed_dressed.insert("shop".into(), aged);
        vm.load("other", &format!("assert(peds.place({}))", one("'0000001a', '0000003c'"))).unwrap();
        assert_eq!(shared.borrow().placed_changed["shop"], stamp, "not made again");
        assert_eq!(shared.borrow().placed_clothes["shop"][0].as_ref().unwrap().items, vec![0x1a, 0x3c]);
        vm.load(
            "soon",
            &format!("local ok, why = peds.place({}) assert(ok == false and why:find('quarter'))", one("'0000001a'")),
        )
        .unwrap();
        assert_eq!(shared.borrow().placed_clothes["shop"][0].as_ref().unwrap().items, vec![0x1a, 0x3c]);
        // The same clothes again every frame: nothing changes, nothing is refused.
        vm.load("again", &format!("for i = 1, 100 do assert(peds.place({})) end", one("'0000001a', '0000003c'"))).unwrap();
        // Without clothes it is another person: its own clothes don't come back.
        let aged = std::time::Instant::now() - crate::race_organizers::CHANGE_EVERY;
        shared.borrow_mut().placed_changed.insert("shop".into(), aged);
        vm.load("bare", "assert(peds.place({{x=1, y=2, z=3, model='0c5b4035'}}))").unwrap();
        assert!(!shared.borrow().placed_peds["shop"][0].dressed);
        assert_ne!(shared.borrow().placed_changed["shop"], aged);
        assert!(shared.borrow().placed_clothes["shop"][0].is_none());
        vm.load("clear", "assert(peds.clear())").unwrap();
        assert!(!shared.borrow().placed_clothes.contains_key("shop"));
    }

    #[test]
    fn peds_use_spot_asks_for_the_games_spot_near_a_place() {
        let (vm, shared) = people_vm("home", true);
        vm.load("place", "assert(peds.place({{x=1, y=2, z=3, model='0c5b4035'}}))").unwrap();
        vm.load("sit", "assert(peds.use_spot(1, {x=2, y=2, z=3}))").unwrap();
        assert_eq!(shared.borrow().placed_spots, vec![("home".to_owned(), 0, super::SpotAsk::Nearest { at: [2.0, 2.0, 3.0], radius: 2.0, ms: -1 })]);
        vm.load("again", "assert(peds.use_spot(1, {x=3, y=2, z=3}, 1.5, 30))").unwrap();
        assert_eq!(shared.borrow().placed_spots, vec![("home".to_owned(), 0, super::SpotAsk::Nearest { at: [3.0, 2.0, 3.0], radius: 1.5, ms: 30_000 })], "only the last");
        vm.load("sofa", "assert(peds.scenario_at(1, 'A16BAC02', {x=4, y=2, z=3, heading=90}, {sitting=true}))").unwrap();
        assert_eq!(
            shared.borrow().placed_spots,
            vec![("home".to_owned(), 0, super::SpotAsk::At { hash: 0xA16B_AC02, at: [4.0, 2.0, 3.0], heading: 90.0, ms: -1, sitting: true, teleport: false, degrees: true })],
            "one ask a person: the scenario replaces the spot"
        );
        vm.load("wander", "assert(peds.wander(1, {x=1, y=2, z=3}, 6))").unwrap();
        assert_eq!(shared.borrow().placed_spots, vec![("home".to_owned(), 0, super::SpotAsk::Wander { at: [1.0, 2.0, 3.0], radius: 6.0 })]);
        vm.load("bad", "assert(not pcall(peds.scenario_at, 1, 'xyz', {x=1, y=2, z=3}))").unwrap();
        vm.load("badw", "assert(not pcall(peds.wander, 1, {x=1, y=2, z=3}, 80))").unwrap();
        vm.load("nobody", "local ok, why = peds.use_spot(2, {x=1, y=2, z=3}) assert(ok == false and why:find('number'))").unwrap();
        vm.load("radius", "assert(not pcall(peds.use_spot, 1, {x=1, y=2, z=3}, 20))").unwrap();
        vm.load("far", "assert(not pcall(peds.use_spot, 1, {x=500, y=2, z=3}))").unwrap();
    }

    #[test]
    fn peds_move_asks_for_a_placed_person_near_where_they_were_made() {
        let (vm, shared) = people_vm("home", true);
        vm.load("place", "assert(peds.place({{x=1, y=2, z=3, heading=90, model='0c5b4035'}}))").unwrap();
        vm.load("sit", "assert(peds.move(1, {x=4, y=2, z=3.5, heading=180}))").unwrap();
        assert_eq!(shared.borrow().placed_moves, vec![("home".to_owned(), 0, [4.0, 2.0, 3.5, 180.0])]);
        // Asked again before it was carried out: only the last one.
        vm.load("again", "assert(peds.move(1, {x=5, y=2, z=3}))").unwrap();
        assert_eq!(shared.borrow().placed_moves, vec![("home".to_owned(), 0, [5.0, 2.0, 3.0, 90.0])], "the list's heading without one");
        vm.load("nobody", "local ok, why = peds.move(2, {x=1, y=2, z=3}) assert(ok == false and why:find('number'))").unwrap();
        vm.load("far", "assert(not pcall(peds.move, 1, {x=500, y=2, z=3}))").unwrap();
        vm.load("bad", "assert(not pcall(peds.move, 1, {x=1, y=2}))").unwrap();
    }

    #[test]
    fn peds_place_walks_take_a_speed_from_walk_to_sprint() {
        let (vm, shared) = people_vm("runner", true);
        vm.load("run", "assert(peds.place({{x=1, y=2, z=3, model='0c5b4035', walk={x=11, y=2, z=3, speed=2}}}))").unwrap();
        assert_eq!(shared.borrow().placed_walks["runner"], vec![Some([11.0, 2.0, 3.0, 2.0])]);
        for bad in ["0", "4", "'fast'"] {
            let line = format!("local ok = pcall(peds.place, {{{{x=1, y=2, z=3, model='0c5b4035', walk={{x=11, y=2, z=3, speed={bad}}}}}}}) assert(not ok)");
            vm.load("bad", &line).unwrap();
        }
    }

    #[test]
    fn peds_place_walks_its_people_without_making_them_again() {
        let (vm, shared) = people_vm("corner", true);
        let one = |walk: &str| format!("{{{{x=1, y=2, z=3, model='0c5b4035'{walk}}}}}");
        vm.load("first", &format!("assert(peds.place({}))", one(""))).unwrap();
        assert_eq!(shared.borrow().placed_walks["corner"], vec![None]);
        let stamp = shared.borrow().placed_changed["corner"];
        // Somewhere to walk: the same person, not made again, at once.
        vm.load("go", &format!("assert(peds.place({}))", one(", walk={x=11, y=2, z=3}"))).unwrap();
        assert_eq!(shared.borrow().placed_changed["corner"], stamp, "not made again");
        assert_eq!(shared.borrow().placed_walks["corner"], vec![Some([11.0, 2.0, 3.0, 1.0])]);
        // Another target within a quarter of a second is refused; the same one again never is.
        vm.load(
            "soon",
            &format!("local ok, why = peds.place({}) assert(ok == false and why:find('quarter'))", one(", walk={x=1, y=12, z=3}")),
        )
        .unwrap();
        vm.load("again", &format!("for i = 1, 50 do assert(peds.place({})) end", one(", walk={x=11, y=2, z=3}"))).unwrap();
        let aged = std::time::Instant::now() - crate::race_organizers::WALK_EVERY;
        shared.borrow_mut().placed_walked.insert("corner".into(), aged);
        vm.load("back", &format!("assert(peds.place({}))", one(""))).unwrap();
        assert_eq!(shared.borrow().placed_walks["corner"], vec![None], "asked to walk nowhere: stops");
        // Too far, or not a place: refused before anything changes.
        vm.load("far", &format!("assert(not pcall(peds.place, {}))", one(", walk={x=1, y=500, z=3}"))).unwrap();
        vm.load("bad", &format!("assert(not pcall(peds.place, {}))", one(", walk={x='a', y=2, z=3}"))).unwrap();
        vm.load("bad2", &format!("assert(not pcall(peds.place, {}))", one(", walk=5"))).unwrap();
        vm.load("clear", "assert(peds.clear())").unwrap();
        assert!(!shared.borrow().placed_walks.contains_key("corner"));
    }

    #[test]
    fn peds_place_refuses_clothes_skin_outfit_would() {
        let (vm, shared) = people_vm("shop", true);
        let err = |code: &str| vm.load("bad", code).unwrap_err().to_string();
        assert!(err("peds.place({{x=1, y=2, z=3, model='0c5b4035', items={}}})").contains("no items"));
        assert!(err("peds.place({{x=1, y=2, z=3, model='0c5b4035', items={'0000001a'}, variants={{'0000002b', '00000001'}}}})")
            .contains("not in the items"));
        assert!(err("peds.place({{x=1, y=2, z=3, model='0c5b4035', items='0000001a'}})").contains("list"));
        assert!(!shared.borrow().placed_peds.contains_key("shop"));
    }

    #[test]
    fn peds_place_refuses_a_bad_list_and_keeps_the_old_one() {
        let (vm, shared) = people_vm("shop", true);
        vm.load("first", &format!("assert(peds.place({}))", people(1, 0))).unwrap();
        let err = |code: &str| vm.load("bad", code).unwrap_err().to_string();
        assert!(err(&format!("peds.place({})", people(17, 0))).contains("at most 16"));
        assert!(err("peds.place({{x=1, y=2, z=3}})").contains("model"));
        assert!(err("peds.place({{x=1, y=2, z=3, model='zz'}})").contains("hex"));
        assert!(!err("peds.place('x')").is_empty());
        assert_eq!(shared.borrow().placed_peds["shop"].len(), 1);
    }

    #[test]
    fn peds_place_shares_the_games_sixty_four_with_the_race_and_other_resources() {
        let (vm, shared) = people_vm("shop", true);
        let one = crate::race_organizers::Want { at: [0.0; 3], heading: 0.0, model: 1, preset: None, dressed: false, look: None };
        let want = |n: usize| vec![one; n];
        {
            let mut s = shared.borrow_mut();
            s.race_organizers = want(40);
            s.placed_peds.insert("bus".into(), want(8));
        }
        // 40 + 8 + 16 is the 64: it fits.
        vm.load("fits", &format!("assert(peds.place({}))", people(16, 0))).unwrap();
        // Another resource, one more: refused, and why; nothing of its is kept.
        let cab = Vm::new("cab", Limits::CLIENT, |_| {}).unwrap();
        placed_peds(&cab, &shared, true).unwrap();
        cab.load("full", &format!("local ok, why = peds.place({}) assert(ok == false and why:find('64'))", people(1, 100)))
            .unwrap();
        assert!(!shared.borrow().placed_peds.contains_key("cab"));
        assert!(!shared.borrow().placed_changed.contains_key("cab"), "a refusal does not count as a change");
        // The shop gives a person back: that one fits, and the one after not.
        shared.borrow_mut().placed_changed.clear();
        vm.load("fewer", &format!("assert(peds.place({}))", people(15, 0))).unwrap();
        cab.load("one", &format!("assert(peds.place({}))", people(1, 100))).unwrap();
        shared.borrow_mut().placed_changed.remove("cab");
        cab.load("two", &format!("local ok = peds.place({}) assert(ok == false)", people(2, 100))).unwrap();
        // The race's own list is cut to what is left, never the other way.
        assert_eq!(shared.borrow().race_room(), 64 - 15 - 1 - 8);
    }

    #[test]
    fn the_race_has_the_games_sixty_four_less_what_resources_placed() {
        let mut shared = Shared::default();
        assert_eq!(shared.race_room(), 64);
        let one = crate::race_organizers::Want { at: [0.0; 3], heading: 0.0, model: 1, preset: None, dressed: false, look: None };
        shared.placed_peds.insert("shop".into(), vec![one; 30]);
        assert_eq!(shared.race_room(), 34);
        shared.placed_peds.insert("bus".into(), vec![one; 16]);
        assert_eq!(shared.race_room(), 18);
        // More than the game has (never placed, as `fits` refuses it) is no room, not a wrap.
        shared.placed_peds.insert("cab".into(), vec![one; 60]);
        assert_eq!(shared.race_room(), 0);
    }

    #[test]
    fn peds_place_without_the_natives_keeps_nothing() {
        let (vm, shared) = people_vm("shop", false);
        vm.load("first", &format!("local ok, why = peds.place({}) assert(ok == false and why)", people(2, 0))).unwrap();
        assert!(shared.borrow().placed_peds.is_empty());
        assert!(shared.borrow().placed_changed.is_empty());
    }

    #[test]
    fn a_failed_start_takes_its_people_away_and_leaves_the_others() {
        let (vm, shared) = people_vm("taxi", true);
        let other = crate::race_organizers::Want { at: [1.0; 3], heading: 0.0, model: 2, preset: None, dressed: false, look: None };
        shared.borrow_mut().placed_peds.insert("bus".into(), vec![other]);
        // The first script places people; a later one fails to load.
        vm.load("first", &format!("assert(peds.place({}))", people(2, 0))).unwrap();
        assert!(vm.load("second", "error('bad')").is_err());
        assert!(shared.borrow().placed_peds.contains_key("taxi"));
        shared.borrow_mut().release_failed_start("taxi");
        let s = shared.borrow();
        assert!(!s.placed_peds.contains_key("taxi") && !s.placed_changed.contains_key("taxi"));
        assert_eq!(s.placed_peds["bus"], [other]);
    }

    #[test]
    fn stopping_a_resource_takes_its_people_away_and_leaves_the_others() {
        use super::{Running, Runtime};
        use crate::race_organizers::Want;
        let m = larp_mod_api::Mod::new(&bare_host::API, "stop-people-test").unwrap();
        let mut rt = Runtime::default();
        let taxi = larp_mod_api::Guid { low: 7, high: 1 };
        let bus = larp_mod_api::Guid { low: 8, high: 1 };
        let want = Want { at: [0.0; 3], heading: 0.0, model: 1, preset: None, dressed: false, look: None };
        for (name, ped) in [("people-stop-taxi", taxi), ("people-stop-bus", bus)] {
            let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
            placed_peds(&vm, &rt.shared, true).unwrap();
            vm.load("place", &format!("assert(peds.place({}))", people(1, 0))).unwrap();
            rt.running.insert(name.into(), Running { vm: vm.into(), hash: "same".into() });
            rt.placed_peds.stand(name, want, ped);
        }
        assert_eq!(rt.shared.borrow().placed_peds.len(), 2);
        rt.stop(&m, "people-stop-taxi");
        assert!(!rt.running.contains_key("people-stop-taxi"));
        {
            let s = rt.shared.borrow();
            assert!(!s.placed_peds.contains_key("people-stop-taxi"));
            assert!(!s.placed_changed.contains_key("people-stop-taxi"));
            assert!(s.placed_peds.contains_key("people-stop-bus"));
        }
        // Its person no longer stands for it: waiting to be removed, which
        // only happens to one that nothing else of sixm has.
        assert_eq!(rt.placed_peds.counts("people-stop-taxi"), (0, 1));
        assert_eq!(rt.placed_peds.counts("people-stop-bus"), (1, 0));
        // Leaving the server: every set is given up.
        rt.stop(&m, "people-stop-bus");
        rt.placed_peds.clear(&m);
        assert_eq!(rt.placed_peds.counts("people-stop-bus"), (0, 1));
        assert!(rt.shared.borrow().placed_peds.is_empty());
        // FasterMP unloading: nothing is left for a next turn.
        rt.placed_peds.unload(&m);
        assert_eq!(rt.placed_peds.counts("people-stop-taxi"), (0, 0));
    }

    #[test]
    fn turning_people_doesnt_keep_the_ones_before_them_longer() {
        use crate::race_organizers::{Organizers, Placed, Want};
        use std::collections::BTreeMap;
        let m = larp_mod_api::Mod::new(&bare_host::API, "turn-test").unwrap();
        let want = |x, heading| Want { at: [x, 0.0, 0.0], heading, model: 5, preset: None, dressed: false, look: Some(1) };
        let race = Organizers::default();
        let mut placed = Placed::default();
        let mut turn = |placed: &mut Placed, w| {
            placed.tick(&m, &race, &BTreeMap::from([("shop".to_owned(), vec![w])]), &BTreeMap::new(), &BTreeMap::new(), &BTreeMap::new(), |_| true);
            placed.waiting_until("shop")
        };
        placed.stand("shop", want(0.0, 0.0), larp_mod_api::Guid { low: 41, high: 1 });
        let first = turn(&mut placed, want(1.0, 0.0));
        assert_eq!(first.len(), 1, "in sight until the next one is");
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert_eq!(turn(&mut placed, want(1.0, 90.0)), first, "only turned");
        assert!(turn(&mut placed, want(2.0, 90.0)) > first, "someone else is asked for");
    }

    #[test]
    fn each_set_is_told_of_the_races_people_and_request_every_turn() {
        use crate::race_organizers::{Organizers, Placed, Want};
        use std::collections::BTreeMap;
        let m = larp_mod_api::Mod::new(&bare_host::API, "tick-told-test").unwrap();
        let (race_ped, shop_ped) = (larp_mod_api::Guid { low: 21, high: 1 }, larp_mod_api::Guid { low: 22, high: 1 });
        let want = Want { at: [0.0; 3], heading: 0.0, model: 1, preset: None, dressed: false, look: None };
        let mut placed = Placed::default();
        placed.stand("shop", want, shop_ped);
        let wants = BTreeMap::from([("shop".to_owned(), vec![want])]);
        let mut race = Organizers::default();
        race.stand(want, race_ped);
        placed.tick(&m, &race, &wants, &BTreeMap::new(), &BTreeMap::new(), &BTreeMap::new(), |_| true);
        let (held, asking) = placed.told_of("shop").unwrap();
        assert_eq!(held, std::collections::HashSet::from([race_ped]), "the race's person, not its own");
        assert!(!asking);
        // The race waiting on the game for a person holds the set back.
        race.ask_for_test(Want { at: [5.0; 3], ..want });
        placed.tick(&m, &race, &wants, &BTreeMap::new(), &BTreeMap::new(), &BTreeMap::new(), |_| true);
        assert!(placed.told_of("shop").unwrap().1, "the race's request in flight");
        // Both stay as they were: the set's person is still standing.
        assert_eq!(placed.counts("shop"), (1, 0));
    }

    #[test]
    fn a_resource_that_is_not_running_has_no_set_and_its_people_are_taken_down() {
        use crate::race_organizers::{Organizers, Placed, Want};
        use std::collections::BTreeMap;
        let m = larp_mod_api::Mod::new(&bare_host::API, "tick-running-test").unwrap();
        let ped = larp_mod_api::Guid { low: 23, high: 1 };
        let want = Want { at: [0.0; 3], heading: 0.0, model: 1, preset: None, dressed: false, look: None };
        let race = Organizers::default();
        let mut placed = Placed::default();
        // A list left behind by a resource that is not running makes no set.
        let wants = BTreeMap::from([("ghost".to_owned(), vec![want])]);
        placed.tick(&m, &race, &wants, &BTreeMap::new(), &BTreeMap::new(), &BTreeMap::new(), |_| false);
        assert!(!placed.has_set("ghost"));
        // A running resource gets one, and keeps its person while it runs.
        placed.stand("shop", want, ped);
        let wants = BTreeMap::from([("shop".to_owned(), vec![want])]);
        placed.tick(&m, &race, &wants, &BTreeMap::new(), &BTreeMap::new(), &BTreeMap::new(), |_| true);
        assert_eq!(placed.counts("shop"), (1, 0));
        // It stops with its list still there: its person is let go of, not kept.
        placed.tick(&m, &race, &wants, &BTreeMap::new(), &BTreeMap::new(), &BTreeMap::new(), |_| false);
        assert_eq!(placed.counts("shop"), (0, 1));
    }

    /// A VM named `name` with `label.*`, as a resource has them.
    fn labeller(name: &str) -> Vm {
        let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
        label_calls(&vm).unwrap();
        vm
    }

    #[test]
    fn label_set_and_clear_take_a_string_or_a_whole_number() {
        let vm = labeller("label-test-calls");
        vm.load(
            "first",
            r#"
            label.set("door", {x=1, y=2, z=3, text="Open"})
            label.set("door", {x=1, y=2, z=3, text="Open"})
            assert(not pcall(label.set, 7, {x=1, y=2, z=3, text="Seven", range=500}))
            label.set(7, {x=1, y=2, z=3, text="Seven", range=50, color={0, 100, 255}, size=1.5, height=2})
            label.set(8.0, {x=1, y=2, z=3, text="Eight"})
            assert(label.clear("nothing") == false)
            "#,
        )
        .unwrap();
        // "door" twice is one; 8.0 is the whole number 8.
        assert_eq!(crate::labels::count("label-test-calls"), 3);
        vm.load(
            "second",
            r#"
            assert(label.clear("door") == true)
            assert(label.clear("door") == false)
            assert(label.clear(7) == true)
            assert(label.clear(8) == true)
            "#,
        )
        .unwrap();
        assert_eq!(crate::labels::count("label-test-calls"), 0);
    }

    #[test]
    fn label_set_refuses_what_it_cannot_draw() {
        let vm = labeller("label-test-refused");
        vm.load(
            "bad",
            r#"
            local ok = {x=1, y=2, z=3, text="Hi"}
            local function bad(id, t) assert(not pcall(label.set, id, t)) end
            bad(true, ok)
            bad(1.5, ok)
            bad(0/0, ok)
            bad("", ok)
            bad(string.rep("i", 65), ok)
            bad("a", {x=1, y=2, z=3})
            bad("a", {x=1, y=2, z=3, text=""})
            bad("a", {x=1, y=2, z=3, text=string.rep("t", 65)})
            bad("a", {x=1, y=2, text="Hi"})
            bad("a", {x=1/0, y=2, z=3, text="Hi"})
            bad("a", {x=1, y=2, z=3, text="Hi", range=0})
            bad("a", {x=1, y=2, z=3, text="Hi", range=-1})
            assert(not pcall(label.set, "a"))
            "#,
        )
        .unwrap();
        assert_eq!(crate::labels::count("label-test-refused"), 0);
    }

    #[test]
    fn a_resource_has_32_labels_and_the_33rd_is_refused() {
        let vm = labeller("label-test-limit");
        vm.load(
            "fill",
            r#"
            for i = 1, 32 do label.set(i, {x=i, y=0, z=0, text="x"}) end
            assert(not pcall(label.set, 33, {x=0, y=0, z=0, text="x"}))
            -- One that is there can change, and room opens when one goes.
            label.set(1, {x=9, y=0, z=0, text="y"})
            label.clear(2)
            label.set(33, {x=0, y=0, z=0, text="x"})
            "#,
        )
        .unwrap();
        assert_eq!(crate::labels::count("label-test-limit"), 32);
        crate::labels::release("label-test-limit");
    }

    #[test]
    fn two_resources_can_both_use_the_id_shop() {
        let (a, b) = (labeller("label-test-a"), labeller("label-test-b"));
        a.load("a", r#"label.set("shop", {x=1, y=2, z=3, text="A"})"#)
            .unwrap();
        b.load("b", r#"label.set("shop", {x=4, y=5, z=6, text="B"})"#)
            .unwrap();
        assert_eq!(crate::labels::count("label-test-a"), 1);
        assert_eq!(crate::labels::count("label-test-b"), 1);
        // One's clear leaves the other's.
        a.load("a2", r#"assert(label.clear("shop"))"#).unwrap();
        assert_eq!(crate::labels::count("label-test-a"), 0);
        assert_eq!(crate::labels::count("label-test-b"), 1);
        crate::labels::release("label-test-b");
    }

    #[test]
    fn a_failed_start_takes_its_labels_away_and_leaves_the_others() {
        let (taxi, bus) = (labeller("label-test-taxi"), labeller("label-test-bus"));
        bus.load("bus", r#"label.set(1, {x=1, y=2, z=3, text="Stop"})"#)
            .unwrap();
        taxi.load("first", r#"label.set(1, {x=1, y=2, z=3, text="Rank"})"#)
            .unwrap();
        assert!(taxi.load("second", "error('bad')").is_err());
        assert_eq!(crate::labels::count("label-test-taxi"), 1);
        let shared = Rc::new(RefCell::new(Shared::default()));
        shared.borrow_mut().release_failed_start("label-test-taxi");
        assert_eq!(crate::labels::count("label-test-taxi"), 0);
        assert_eq!(crate::labels::count("label-test-bus"), 1);
        crate::labels::release("label-test-bus");
    }

    #[test]
    fn stopping_or_disconnecting_takes_a_resources_labels_away() {
        let m = larp_mod_api::Mod::new(&bare_host::API, "label-stop-test").unwrap();
        use super::{Running, Runtime};
        let mut rt = Runtime::default();
        for name in [
            "label-test-stop-a",
            "label-test-stop-b",
            "label-test-stop-c",
        ] {
            let vm = labeller(name);
            vm.load("l", r#"label.set(1, {x=1, y=2, z=3, text="Here"})"#)
                .unwrap();
            rt.running.insert(
                name.into(),
                Running {
                    vm: vm.into(),
                    hash: "same".into(),
                },
            );
        }
        rt.stop(&m, "label-test-stop-a");
        assert_eq!(crate::labels::count("label-test-stop-a"), 0);
        assert_eq!(crate::labels::count("label-test-stop-b"), 1);
        // The player leaves the server: what is running stops.
        let _placer = prop_placer_turn();
        rt.event(&m, None, larp_net::Event::Disconnected("gone".into()));
        assert_eq!(crate::labels::count("label-test-stop-b"), 0);
        assert_eq!(crate::labels::count("label-test-stop-c"), 0);
        assert!(rt.running.is_empty());
    }

    fn seat_vm(name: &str, shared: &Rc<RefCell<Shared>>) -> Vm {
        let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
        super::seat_api(&vm, shared).unwrap();
        vm
    }

    /// What `seat.put(args)` answers, as "true/nil" or "false/why".
    fn seat_put(vm: &Vm, args: &str) -> String {
        let lua = "(function() local ok, why = seat.put(ARGS) return tostring(ok) .. '/' .. tostring(why) end)()";
        let said = vm.eval(&lua.replace("ARGS", args)).unwrap();
        said.as_str().unwrap().to_owned()
    }

    #[test]
    fn seat_put_keeps_one_request_and_refuses_what_it_must() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let taxi = seat_vm("taxi", &shared);
        let bus = seat_vm("bus", &shared);
        assert_eq!(seat_put(&taxi, "7"), "true/nil");
        // A new request from the same resource replaces the first.
        assert_eq!(seat_put(&taxi, "7, -1"), "true/nil");
        assert!(shared.borrow().seat.pending());
        // Another resource is refused while this one's is kept.
        let refused = "false/another resource is seating the player";
        assert_eq!(seat_put(&bus, "8"), refused);
        // Nil forgets only the asker's own.
        assert_eq!(seat_put(&bus, "nil"), "true/nil");
        assert!(shared.borrow().seat.pending());
        assert_eq!(seat_put(&taxi, "nil"), "true/nil");
        assert!(!shared.borrow().seat.pending());
        // The seat is -1 (the driver's) to the last passenger seat, a whole number.
        assert_eq!(seat_put(&taxi, "7, 14"), "true/nil");
        for bad in ["7, 15", "7, -2", "7, 1.5", "7, 'front'", "-1", "'car'"] {
            let code = format!("seat.put({bad})");
            assert!(taxi.load("bad", &code).is_err(), "{bad}");
        }
        assert!(shared.borrow().seat.pending(), "a bad call changes nothing");
    }

    #[test]
    fn seat_put_is_refused_while_the_race_has_the_seat_and_dropped_when_it_takes_it() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let taxi = seat_vm("taxi", &shared);
        // `race.seat(7)` called this frame, not yet seen by the tick.
        shared.borrow_mut().race_seat = Some(Some(7));
        assert_eq!(seat_put(&taxi, "5"), "false/a race has the player's seat");
        assert!(!shared.borrow().seat.pending());
        // `race.seat(nil)` this frame frees it, whatever the last frame said.
        {
            let mut s = shared.borrow_mut();
            s.race_seated = true;
            s.race_seat = Some(None);
        }
        assert_eq!(seat_put(&taxi, "5"), "true/nil");
        // Seen by the last frame's tick, nothing new this frame.
        {
            let mut s = shared.borrow_mut();
            s.seat.clear();
            s.race_seat = None;
        }
        assert_eq!(seat_put(&taxi, "5"), "false/a race has the player's seat");
        // The race lets go: it can ask again.
        shared.borrow_mut().race_seated = false;
        assert_eq!(seat_put(&taxi, "5"), "true/nil");
        // `race.seat(7)` this frame takes the request away on the tick, with no try.
        let mut s = shared.borrow_mut();
        s.race_seat = Some(Some(7));
        let race = s.race_holds();
        assert!(race);
        let now = std::time::Instant::now();
        let no_look = |_, _| unreachable!("no look while the race has it");
        let act = s.seat.step(now, race, false, no_look);
        assert_eq!(act, crate::seat::Act::Nothing);
        assert!(!s.seat.pending());
    }

    #[test]
    fn a_failed_start_or_a_stop_forgets_only_that_resources_seat() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let taxi = seat_vm("taxi", &shared);
        assert_eq!(seat_put(&taxi, "7"), "true/nil");
        shared.borrow_mut().release_failed_start("bus");
        // Another resource's failed start leaves it.
        assert!(shared.borrow().seat.pending());
        shared.borrow_mut().release_failed_start("taxi");
        assert!(!shared.borrow().seat.pending());
        // A stop: the same, through the runtime.
        let m = larp_mod_api::Mod::new(&bare_host::API, "seat-stop-test").unwrap();
        use super::{Running, Runtime};
        let mut rt = Runtime::default();
        let mut asked = Vec::new();
        for (name, car) in [("seat-stop-taxi", "7"), ("seat-stop-bus", "8")] {
            let vm = seat_vm(name, &rt.shared);
            asked.push(seat_put(&vm, car));
            let hash = "same".into();
            rt.running.insert(name.into(), Running { vm: vm.into(), hash });
        }
        // The first is kept; the second is refused while it is.
        let refused = "false/another resource is seating the player";
        assert_eq!(asked, ["true/nil", refused]);
        // Stopping the one that did not ask leaves the request.
        rt.stop(&m, "seat-stop-bus");
        assert!(rt.shared.borrow().seat.pending());
        rt.stop(&m, "seat-stop-taxi");
        assert!(!rt.shared.borrow().seat.pending());
    }

    /// A game that seats our player: who is in which seat of which car (by the
    /// car's `low`), and each move it was told to make of them (None: on foot).
    mod seats_host {
        use larp_mod_api::{Api, Guid, natives as n};
        use std::cell::RefCell;
        use std::collections::BTreeMap;

        pub const ME: Guid = Guid { low: 1, high: 0x1402 };
        pub const OTHER: Guid = Guid { low: 2, high: 0x1402 };
        const CAR_HIGH: u64 = 0x1402_0001;

        pub fn car(low: u64) -> Guid {
            Guid { low, high: CAR_HIGH }
        }

        #[derive(Default)]
        pub struct Game {
            pub seats: BTreeMap<(u64, i32), Guid>,
            pub moves: Vec<Option<(u64, i32)>>,
            /// Our player is ragdolled: never put in a seat like that.
            pub limp: bool,
        }

        impl Game {
            fn put(&mut self, at: Option<(u64, i32)>) {
                self.moves.push(at);
                self.seats.retain(|_, who| *who != ME);
                self.seats.extend(at.map(|at| (at, ME)));
            }
        }

        thread_local! {
            static GAME: RefCell<Game> = RefCell::new(Game::default());
        }

        pub fn game<T>(f: impl FnOnce(&mut Game) -> T) -> T {
            GAME.with_borrow_mut(f)
        }

        extern "C" fn invoke(hash: u64, args: *const u64, count: u32, out: *mut u64) -> bool {
            // SAFETY: by the ABI, `count` slots and room for four results.
            let args = unsafe { std::slice::from_raw_parts(args, count as usize) };
            let out = unsafe { std::slice::from_raw_parts_mut(out, 4) };
            out.fill(0);
            game(|g| {
                let mut guid = |g: Guid| (out[0], out[1]) = (g.low, g.high);
                let sits = g.seats.iter().find(|(_, who)| **who == ME).map(|(at, _)| at.0);
                match hash {
                    n::PLAYER_PED_ID => guid(ME),
                    n::IS_PED_IN_ANY_VEHICLE => out[0] = sits.is_some().into(),
                    n::GET_VEHICLE_PED_IS_USING => guid(sits.map_or(Guid::NONE, car)),
                    n::GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS => out[0] = 3,
                    n::GET_PED_IN_VEHICLE_SEAT => {
                        let who = g.seats.get(&(args[0], args[2] as i32));
                        guid(who.copied().unwrap_or(Guid::NONE));
                    }
                    n::DOES_ENTITY_EXIST => out[0] = 1,
                    n::IS_PED_RAGDOLL => out[0] = g.limp.into(),
                    n::IS_ENTITY_DEAD | n::GET_ENTITY_COORDS => {}
                    n::SET_PED_INTO_VEHICLE => g.put(Some((args[2], args[4] as i32))),
                    n::SET_ENTITY_COORDS => g.put(None),
                    _ => return false,
                }
                true
            })
        }

        pub static API: Api = Api { invoke, ..super::bare_host::BARE };
    }

    /// Our player (1), a resource that seats them, and shared car `id`, bound
    /// here, whose owner the test names. Bound cars are one list for the whole
    /// client: each test has an id of its own.
    struct Boarding {
        rt: super::Runtime,
        id: u32,
        _mode: ModeTurn,
    }

    impl Boarding {
        fn new(id: u32, owner: u32) -> Boarding {
            let _mode = ModeTurn::take();
            seats_host::game(|g| *g = Default::default());
            let object = larp_net::NetObject {
                auto_place: false,
                id,
                owner,
                kind: larp_net::ObjectKind::Vehicle,
                model: 1,
                pos: [0.0; 3],
                heading: 0.0,
                tag: 0,
                parked_source: None,
                street: None,
                paint_epoch: None,
                paint: None,
                owner_epoch: 0,
                looks: None,
                preset: None,
            };
            crate::objects::bind_for_test(&object, seats_host::car(id.into()));
            let mut view = larp_net::View { id: Some(1), ..Default::default() };
            view.objects.insert(id, object);
            let m = larp_mod_api::Mod::new(&seats_host::API, "enter-vehicle-test").unwrap();
            let mut rt = super::Runtime::default();
            rt.start(&m, ipl_bundle("boarding", &[("main.luau", "")]));
            rt.shared.borrow_mut().view = Some(std::sync::Arc::new(view));
            Boarding { rt, id, _mode }
        }

        /// One `ped.enter_vehicle(car, seat)`, with what player 2 says just in.
        fn ask(&self, seat: i32) -> bool {
            self.view(|view| {
                let now = std::time::Instant::now();
                view.states.values_mut().for_each(|(_, at)| *at = now);
            });
            let script = format!("ped.enter_vehicle({}, {seat})", self.id);
            self.rt.running["boarding"].vm.eval(&script).unwrap().as_bool().unwrap()
        }

        fn view(&self, change: impl FnOnce(&mut larp_net::View)) {
            change(std::sync::Arc::make_mut(self.rt.shared.borrow_mut().view.as_mut().unwrap()));
        }

        /// The same until it is true, as a script does: a teleport another
        /// test asked for answers false for as long as it lasts.
        fn sits(&self, seat: i32) -> bool {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                if self.ask(seat) {
                    return true;
                }
                if std::time::Instant::now() >= until {
                    return false;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }

        /// Player 2 says they are in this seat of the car; None: they are out.
        fn other_says(&self, seat: Option<i8>) {
            use larp_net::flags;
            let state = seat.map(|seat| larp_net::PlayerState {
                seat,
                seat_parent: self.id,
                flags: flags::IN_VEHICLE | if seat < 0 { flags::DRIVER } else { 0 },
                ..Default::default()
            });
            self.view(|view| {
                let (name, key) = ("Sam".into(), "ab".into());
                view.players.insert(2, larp_net::PlayerInfo { id: 2, name, key, fluxer: None });
                view.states.clear();
                view.states.extend(state.map(|state| (2, (state, std::time::Instant::now()))));
            });
        }

        /// The moves since the last look, those into this car by their seat.
        fn moves(&self) -> Vec<Option<i32>> {
            let moves = seats_host::game(|g| std::mem::take(&mut g.moves));
            moves.into_iter().map(|at| at.map(|(_, seat)| seat)).collect()
        }
    }

    impl Drop for Boarding {
        fn drop(&mut self) {
            crate::objects::unbind_for_test(self.id);
        }
    }

    #[test]
    fn a_passenger_asked_to_drive_moves_over_once_the_wheel_is_free() {
        let car = Boarding::new(9141, 2);
        // Player 2 drives; their copy is not in the seat on this screen yet.
        car.other_says(Some(-1));
        assert!(!car.ask(-1), "somebody drives it");
        assert_eq!(car.moves(), []);
        assert!(car.sits(0));
        assert_eq!(car.moves(), [Some(0)]);
        // In the car is not in the seat asked for.
        assert!(!car.ask(-1), "still a passenger");
        assert!(car.ask(0));
        assert_eq!(car.moves(), []);
        car.other_says(None);
        seats_host::game(|g| g.limp = true);
        assert!(!car.ask(-1), "not moved, so still a passenger");
        seats_host::game(|g| g.limp = false);
        assert!(car.sits(-1));
        assert_eq!(car.moves(), [Some(-1)]);
        assert!(car.ask(-1));
        assert_eq!(car.moves(), [], "seated already: the game is not asked again");
    }

    #[test]
    fn a_seat_that_cannot_be_had_leaves_the_player_in_the_car_they_are_in() {
        let car = Boarding::new(9142, 2);
        seats_host::game(|g| {
            g.seats.extend([((7, -1), seats_host::ME), ((9142, 1), seats_host::OTHER)]);
        });
        car.other_says(Some(2));
        // Taken here, taken by what its player says, no such seat, and the
        // wheel of another player's car with somebody in it: `seat.put`'s rules.
        for seat in [1, 2, 3, -1] {
            assert!(!car.ask(seat), "seat {seat}");
        }
        car.rt.shared.borrow_mut().race_seat = Some(Some(7));
        assert!(!car.ask(0), "a race has their seat");
        assert_eq!(car.moves(), []);
        // Let go by the race: out of the one car, then into the other.
        car.rt.shared.borrow_mut().race_seat = None;
        assert!(car.sits(0));
        assert_eq!(car.moves(), [None, Some(0)]);
        // A race on, they still sit where they were asked to.
        car.rt.shared.borrow_mut().race_seat = Some(Some(7));
        assert!(car.ask(0));
        assert_eq!(car.moves(), []);
    }

    #[test]
    fn the_owner_takes_the_wheel_with_a_passenger_in_the_car() {
        let car = Boarding::new(9143, 1);
        seats_host::game(|g| g.seats.insert((9143, 0), seats_host::OTHER));
        assert!(car.sits(-1));
        assert_eq!(car.moves(), [Some(-1)]);
    }

    /// A resource's VM with `screen.fade`, a clock the test sets and egui
    /// able to draw (or not).
    fn fader(
        name: &str,
        shared: &Rc<RefCell<Shared>>,
        can: fn() -> bool,
    ) -> (Vm, Rc<std::cell::Cell<f64>>) {
        let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
        let clock = Rc::new(std::cell::Cell::new(0.0));
        let now = clock.clone();
        super::screen_fade(&vm, shared, Rc::new(move || now.get()), can, || SHOWN.with(|s| s.get())).unwrap();
        (vm, clock)
    }

    thread_local! {
        /// Whether the test's egui draws frames now.
        static SHOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    }

    fn dark(shared: &Rc<RefCell<Shared>>, now: f64) -> f32 {
        shared.borrow_mut().fades.alpha(now)
    }

    #[test]
    fn screen_fade_refuses_what_is_not_a_fade() {
        assert_eq!(super::fade_args(0.0, 0.0), Ok((0.0, 0.0)));
        assert_eq!(super::fade_args(1.0, 10_000.0), Ok((1.0, 10_000.0)));
        for to in [-0.1, 1.1, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(super::fade_args(to, 100.0).is_err(), "to {to}");
        }
        for ms in [-1.0, 10_000.5, f64::NAN, f64::INFINITY] {
            assert!(super::fade_args(0.5, ms).is_err(), "ms {ms}");
        }
        // From a script: it raises, and nothing is kept.
        let shared = Rc::new(RefCell::new(Shared::default()));
        let (vm, _) = fader("scene", &shared, || true);
        let bad = [
            "2, 100", "-1, 100", "0.5, -5", "0.5, 60000", "0/0, 100", "0.5, 1/0", "'a', 100", "0.5", "",
        ];
        for args in bad {
            let args = if args.is_empty() { String::new() } else { format!(", {args}") };
            let code = format!("assert(not pcall(screen.fade{args}))");
            vm.load("bad", &code).unwrap_or_else(|e| panic!("{args}: {e}"));
        }
        assert!(shared.borrow().fades.is_empty());
    }

    #[test]
    fn screen_fade_is_asked_for_and_gives_the_cover_over_time() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let (vm, clock) = fader("scene", &shared, || true);
        clock.set(5.0);
        vm.load("a", "assert(screen.fade(1, 1000) == true)").unwrap();
        assert!(shared.borrow().fades.has("scene"));
        assert_eq!(dark(&shared, 5.0), 0.0);
        assert!((dark(&shared, 5.5) - 0.5).abs() < 1e-4);
        assert_eq!(dark(&shared, 6.0), 1.0);
        // Back to clear from black.
        clock.set(7.0);
        vm.load("b", "assert(screen.fade(0, 2000))").unwrap();
        assert!((dark(&shared, 8.0) - 0.5).abs() < 1e-4);
        assert_eq!(dark(&shared, 9.0), 0.0);
        assert!(shared.borrow().fades.is_empty(), "clear again keeps nothing");
    }

    /// `screen.faded()` is the cover as drawn: none when it could not be
    /// drawn, the same after a repeated ask, and clear once it lifts itself.
    #[test]
    fn screen_faded_is_the_cover_as_it_is_drawn() {
        let read = |vm: &Vm| -> (f64, f64) {
            let v = vm.eval("return { screen.faded() }").unwrap();
            (v[0].as_f64().unwrap(), v[1].as_f64().unwrap())
        };
        let shared = Rc::new(RefCell::new(Shared::default()));
        let (vm, clock) = fader("scene", &shared, || true);
        assert_eq!(read(&vm), (0.0, 0.0));
        vm.load("a", "screen.fade(1, 1000)").unwrap();
        clock.set(0.5);
        assert_eq!(read(&vm), (0.5, 1.0));
        // Asked again, the cover goes on as it was.
        vm.load("b", "screen.fade(1, 1000)").unwrap();
        clock.set(1.0);
        assert_eq!(read(&vm), (1.0, 1.0));
        // Held past the safety bound, it lifts: clearing, and going clear.
        clock.set(1.0 + crate::ui::fade::HOLD + 0.5);
        let (a, to) = read(&vm);
        assert!(a > 0.0 && a < 1.0 && to == 0.0, "lifting: {a} {to}");
        clock.set(1.0 + crate::ui::fade::HOLD + 2.0);
        assert_eq!(read(&vm), (0.0, 0.0));
        // Another resource's cover is not this one's.
        let (other, _) = fader("other", &shared, || true);
        assert_eq!(read(&other), (0.0, 0.0));
        // Where egui does not draw, nothing is asked and nothing shows.
        let shared = Rc::new(RefCell::new(Shared::default()));
        let (blind, _) = fader("scene", &shared, || false);
        assert_eq!(blind.eval("return screen.fade(1, 0)").unwrap(), serde_json::json!(false));
        assert_eq!(read(&blind), (0.0, 0.0));
        // Taken before the first frame, and drawing then fails: never black.
        let shared = Rc::new(RefCell::new(Shared::default()));
        let (early, _) = fader("scene", &shared, || true);
        SHOWN.with(|s| s.set(false));
        assert_eq!(early.eval("return screen.fade(1, 0)").unwrap(), serde_json::json!(true));
        assert_eq!(read(&early), (0.0, 0.0), "taken is not drawn");
        SHOWN.with(|s| s.set(true));
        assert_eq!(read(&early), (1.0, 1.0), "drawn from the first frame");
        SHOWN.with(|s| s.set(false));
        assert_eq!(read(&early), (0.0, 0.0), "drawing failed: not black");
        SHOWN.with(|s| s.set(true));
    }

    #[test]
    fn screen_fade_where_egui_does_not_draw_says_so_and_keeps_nothing() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let (vm, _) = fader("scene", &shared, || false);
        vm.load("a", "assert(screen.fade(1, 500) == false)").unwrap();
        assert!(shared.borrow().fades.is_empty());
        // A bad number still raises there, as everywhere.
        vm.load("b", "assert(not pcall(screen.fade, 5, 500))").unwrap();
    }

    #[test]
    fn a_script_may_ask_every_frame_for_hours() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let (vm, clock) = fader("scene", &shared, || true);
        vm.load("loop", "function frame() screen.fade(1, 1000) screen.fade(1, 1000) end").unwrap();
        // Three hours of frames at 60 a second, by the clock the script is
        // given. A resource's fade is one entry that is replaced, never added
        // to, so there is nothing to grow; and the screen never stays black
        // past the hold on the strength of the calls alone.
        let mut longest_black = 0.0f64;
        let mut black_since = None;
        let mut covered_frames = 0;
        for frame in 0..(60 * 60 * 3) {
            let now = f64::from(frame) / 60.0;
            clock.set(now);
            vm.load("tick", "frame()").unwrap();
            let alpha = dark(&shared, now);
            if alpha > 0.0 {
                covered_frames += 1;
            }
            if alpha >= 1.0 {
                let since = *black_since.get_or_insert(now);
                longest_black = longest_black.max(now - since);
            } else {
                black_since = None;
            }
        }
        assert!(shared.borrow().fades.has("scene"));
        assert!(longest_black <= crate::ui::fade::HOLD + 0.1, "black for {longest_black} s on end");
        assert!(covered_frames <= 62 * 60, "cover returned without a clear request");
        // And a script that asks for clear each frame keeps nothing.
        let clear = Rc::new(RefCell::new(Shared::default()));
        let (vm, _) = fader("scene", &clear, || true);
        vm.load("loop", "for _ = 1, 10000 do screen.fade(0, 1000) end").unwrap();
        assert!(clear.borrow().fades.is_empty());
    }

    /// What the overlay is given by `show_fades` at `now`.
    fn shown(shared: &Rc<RefCell<Shared>>, now: f64) -> f32 {
        let mut got = None;
        super::show_fades(shared, now, |a| got = Some(a));
        got.expect("the overlay is always told")
    }

    #[test]
    fn the_overlay_is_told_to_clear_after_a_release_and_after_the_hold_lifts() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let (vm, _) = fader("scene", &shared, || true);
        assert_eq!(shown(&shared, 0.0), 0.0, "nothing asked");
        vm.load("a", "screen.fade(1, 0)").unwrap();
        assert_eq!(shown(&shared, 1.0), 1.0, "black while held");
        // A release: the next tick must hand the overlay 0.0, not leave 1.0.
        super::drop_claims(&shared, "scene");
        assert_eq!(shown(&shared, 2.0), 0.0, "after a release");
        // The hold: black never faded back lifts by itself.
        vm.load("b", "screen.fade(1, 0)").unwrap();
        assert_eq!(shown(&shared, 3.0), 1.0);
        let after = 3.0 + crate::ui::fade::HOLD + 2.0;
        assert_eq!(shown(&shared, after), 0.0, "after the 60 s lift");
        assert!(shared.borrow().fades.has("scene"), "one entry remembers the automatic lift");
    }

    #[test]
    fn a_failed_start_takes_its_fade_off_and_leaves_the_others() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let (scene, _) = fader("scene", &shared, || true);
        let (other, _) = fader("other", &shared, || true);
        other.load("o", "screen.fade(0.3, 0)").unwrap();
        scene.load("first", "screen.fade(1, 0)").unwrap();
        assert!(scene.load("second", "error('bad')").is_err());
        assert!(shared.borrow().fades.has("scene"));
        super::drop_claims(&shared, "scene");
        assert!(!shared.borrow().fades.has("scene"));
        assert!(shared.borrow().fades.has("other"));
        assert!((dark(&shared, 0.0) - 0.3).abs() < 1e-4);
    }

    #[test]
    fn a_start_handler_that_fails_takes_back_its_fade() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let (vm, _) = fader("scene", &shared, || true);
        vm.load("handlers", r#"
            on("resource_started", function() screen.fade(1, 0) error("bad") end)
        "#).unwrap();
        assert_eq!(run_started(&shared, &vm).len(), 1);
        assert!(shared.borrow().fades.is_empty(), "a black screen from a handler that failed");
        // A handler that went well keeps its fade, and a later one that fails
        // without touching it takes nothing of it.
        let kept = Rc::new(RefCell::new(Shared::default()));
        let (vm, _) = fader("scene", &kept, || true);
        vm.load("handlers", r#"
            on("resource_started", function() screen.fade(1, 0) end)
            on("resource_started", function() error("bad") end)
        "#).unwrap();
        assert_eq!(run_started(&kept, &vm).len(), 1);
        assert!(kept.borrow().fades.has("scene"));
    }

    #[test]
    fn stopping_a_resource_clears_its_fade_even_one_asked_while_stopping() {
        let m = larp_mod_api::Mod::new(&bare_host::API, "stop-fade-test").unwrap();
        use super::{Running, Runtime};
        let mut rt = Runtime::default();
        for name in ["fade-scene", "fade-other"] {
            let (vm, _) = fader(name, &rt.shared, || true);
            vm.load("on", r#"on("resource_stopping", function() screen.fade(1, 0) end)"#).unwrap();
            if name == "fade-other" {
                vm.load("held", "screen.fade(0.4, 0)").unwrap();
            }
            rt.running.insert(name.into(), Running { vm: vm.into(), hash: "same".into() });
        }
        rt.shared.borrow_mut().fades.ask("fade-scene", 1.0, 0.0, 0.0, 0);
        assert_eq!(dark(&rt.shared, 0.0), 1.0);
        rt.stop(&m, "fade-scene");
        assert!(!rt.shared.borrow().fades.has("fade-scene"), "after its own stopping handler asked again");
        assert!((dark(&rt.shared, 0.0) - 0.4).abs() < 1e-4, "another resource's stays");
        // Every resource gone, as when the player leaves the server: clear.
        rt.stop(&m, "fade-other");
        assert_eq!(dark(&rt.shared, 0.0), 0.0);
        assert!(rt.shared.borrow().fades.is_empty());
    }

    /// A resource's VM with `screen.effect` and `screen.filter`.
    fn effects_vm(name: &str, shared: &Rc<RefCell<Shared>>, supported: bool) -> Vm {
        let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
        super::screen_effects(&vm, shared, supported).unwrap();
        vm
    }

    /// Two effects the game was seen to change the screen with, as a script writes them.
    const FX_A: &str = "0x9FCA3277";
    const FX_B: &str = "0xBE516F85";

    #[test]
    fn screen_effects_take_only_names_seen_working_and_say_why_not() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = effects_vm("scene", &shared, true);
        vm.load("ok", &format!(
            r#"
            assert(screen.effect({FX_A}) == true)
            assert(screen.effect({FX_A}) == true)
            local ok, why = screen.effect(0xC3BA4E4A)
            assert(ok == false and why == "unknown")
            local ok, why = screen.effect("no such effect")
            assert(ok == false and why == "unknown")
            assert(screen.filter("MKU_drugtrip_intro", {{strength = 0.5, ms = 500}}) == true)
            local ok, why = screen.filter("POSTFX_ScubaMask")
            assert(ok == false and why == "unknown")
            local ok, why = screen.filter("TonemappingCurve_Night_01")
            assert(ok == false and why == "unknown")
            "#
        )).unwrap();
        assert_eq!(shared.borrow().fx.held_by("scene"), 1);
        assert!(shared.borrow().fx.wanted_filter().is_some_and(|f| f.ms == 500 && f.strength == 0.5));
    }

    #[test]
    fn screen_effects_refuse_what_is_not_an_effect_or_a_number_in_range() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = effects_vm("scene", &shared, true);
        for call in [
            "screen.effect()", "screen.effect(nil)", "screen.effect({})", "screen.effect(true)", "screen.effect(-1)",
            "screen.effect(1.5)", "screen.effect(2^40)", "screen.effect_stop({})",
            "screen.filter('MKU_drugtrip_intro', {strength = 2})", "screen.filter('MKU_drugtrip_intro', {strength = -0.1})",
            "screen.filter('MKU_drugtrip_intro', {strength = 0/0})", "screen.filter('MKU_drugtrip_intro', {ms = -1})",
            "screen.filter('MKU_drugtrip_intro', {ms = 10001})", "screen.filter('MKU_drugtrip_intro', {ms = 1/0})",
            "screen.filter({})",
        ] {
            vm.load("bad", &format!("assert(not pcall(function() return {call} end), [[{call}]])")).unwrap();
        }
        assert_eq!(shared.borrow().fx.held_by("scene"), 0);
        assert_eq!(shared.borrow().fx.wanted_filter(), None);
    }

    #[test]
    fn screen_effects_where_the_game_has_no_such_calls_say_so_and_keep_nothing() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = effects_vm("scene", &shared, false);
        vm.load("a", &format!(
            r#"
            local ok, why = screen.effect({FX_A})
            assert(ok == false and why == "no native")
            local ok, why = screen.filter("MKU_drugtrip_intro")
            assert(ok == false and why == "no native")
            assert(screen.filter(nil) == true)
            assert(not pcall(screen.effect, {{}}))
            "#
        )).unwrap();
        assert!(shared.borrow().fx.is_idle());
    }

    #[test]
    fn a_resource_holds_eight_effects_and_stop_all_stops_only_its_own() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let (a, b) = (effects_vm("a", &shared, true), effects_vm("b", &shared, true));
        a.load("many", r#"
            local all = { 0x9FCA3277, 0xBE516F85, 0x83B67A50, 0x712C553C, 0x1B9F0455, 0x6BE3A4F1, 0x0A3A61A0, 0x06705A0C }
            for _, h in ipairs(all) do assert(screen.effect(h) == true) end
            local ok, why = screen.effect(0x8DAA5A90)
            assert(ok == false and why == "too many")
            screen.effect_stop(0x9FCA3277)
            assert(screen.effect(0x8DAA5A90) == true)
        "#).unwrap();
        b.load("one", &format!("assert(screen.effect({FX_A}))")).unwrap();
        assert_eq!(shared.borrow().fx.held_by("a"), 8);
        a.load("stop", "screen.effect_stop()").unwrap();
        assert_eq!(shared.borrow().fx.held_by("a"), 0);
        assert_eq!(shared.borrow().fx.held_by("b"), 1, "b's own is not touched");
    }

    #[test]
    fn the_newest_screen_filter_shows_and_the_older_one_comes_back() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let (a, b) = (effects_vm("a", &shared, true), effects_vm("b", &shared, true));
        a.load("a", "screen.filter('MKU_drugtrip_intro', {strength = 0.4})").unwrap();
        b.load("b", "screen.filter('Drug_Mandy_Spangled')").unwrap();
        let hash = |name| crate::screen_fx::filter_hash(name).unwrap();
        assert_eq!(shared.borrow().fx.wanted_filter().unwrap().hash, hash("Drug_Mandy_Spangled"));
        b.load("b", "assert(screen.filter(nil) == true)").unwrap();
        let back = shared.borrow().fx.wanted_filter().unwrap();
        assert_eq!((back.hash, back.strength), (hash("MKU_drugtrip_intro"), 0.4));
        a.load("a", "screen.filter(nil) screen.filter(nil)").unwrap();
        assert_eq!(shared.borrow().fx.wanted_filter(), None);
    }

    #[test]
    fn a_script_may_ask_for_screen_effects_every_frame_for_hours() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = effects_vm("scene", &shared, true);
        vm.load("loop", &format!(
            "function frame() screen.effect({FX_A}) screen.effect({FX_B}) screen.filter('MKU_drugtrip_intro', {{strength = 0.5}}) end"
        )).unwrap();
        let mut asked = 0;
        for _ in 0..(60 * 60 * 3) {
            vm.load("tick", "frame()").unwrap();
            let mut s = shared.borrow_mut();
            let ops = s.fx.plan();
            asked += ops.len();
            for op in ops {
                s.fx.done(op);
            }
        }
        // Two plays and one filter, once; nothing grew.
        assert_eq!(asked, 3);
        assert_eq!(shared.borrow().fx.held_by("scene"), 2);
    }

    #[test]
    fn stopping_a_resource_ends_its_effects_and_filter_even_one_asked_while_stopping() {
        let m = larp_mod_api::Mod::new(&bare_host::API, "stop-fx-test").unwrap();
        use super::{Running, Runtime};
        let mut rt = Runtime::default();
        for name in ["fx-scene", "fx-other"] {
            let vm = effects_vm(name, &rt.shared, true);
            vm.load("on", &format!(r#"on("resource_stopping", function() screen.effect({FX_B}) screen.filter("MKU_drugtrip_intro") end)"#)).unwrap();
            if name == "fx-other" {
                vm.load("held", &format!("screen.effect({FX_A})")).unwrap();
            }
            rt.running.insert(name.into(), Running { vm: vm.into(), hash: "same".into() });
        }
        rt.shared.borrow_mut().fx.effect("fx-scene", crate::screen_fx::EFFECTS[0], 0).unwrap();
        rt.stop(&m, "fx-scene");
        {
            let s = rt.shared.borrow();
            assert_eq!(s.fx.held_by("fx-scene"), 0);
            assert_eq!(s.fx.wanted_filter(), None, "a filter asked while stopping goes too");
            assert_eq!(s.fx.held_by("fx-other"), 1, "another resource's stays");
        }
        rt.stop(&m, "fx-other");
        assert!(rt.shared.borrow().fx.wanted_effects().is_empty());
    }

    #[test]
    fn a_failed_start_and_a_leaving_player_end_screen_effects() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let (scene, other) = (effects_vm("scene", &shared, true), effects_vm("other", &shared, true));
        other.load("o", &format!("screen.effect({FX_B})")).unwrap();
        scene.load("first", &format!("screen.effect({FX_A}) screen.filter('MKU_drugtrip_intro')")).unwrap();
        assert!(scene.load("second", "error('bad')").is_err());
        super::drop_claims(&shared, "scene");
        assert_eq!(shared.borrow().fx.held_by("scene"), 0);
        assert_eq!(shared.borrow().fx.wanted_filter(), None);
        assert_eq!(shared.borrow().fx.held_by("other"), 1);
        // A start handler that fails takes back what it asked.
        let vm = effects_vm("late", &shared, true);
        vm.load("handlers", &format!(r#"on("resource_started", function() screen.effect({FX_A}) error("bad") end)"#)).unwrap();
        assert_eq!(run_started(&shared, &vm).len(), 1);
        assert_eq!(shared.borrow().fx.held_by("late"), 0);
        // The player leaves: everything goes.
        shared.borrow_mut().fx.clear();
        assert!(shared.borrow().fx.wanted_effects().is_empty());
    }

    #[test]
    fn a_car_held_while_stopping_or_before_a_failed_start_goes() {
        let _serial = crate::car_lights::serial_for_test();
        // The holds are one list for the whole client: these names are this test's own.
        let vm = Vm::new("car-test-stopping", Limits::CLIENT, |_| {}).unwrap();
        // Different parts, so the second cannot displace the first: only the
        // release in `end_scripts` can take the pattern away.
        crate::car_lights::hold_for_test("car-test-stopping");
        crate::car_lights::hold_engine_for_test("car-test-other");
        assert!(crate::car_lights::holding("car-test-stopping"));
        assert!(crate::car_lights::holding("car-test-other"));
        assert!(super::end_scripts(&vm, "car-test-stopping").is_empty());
        assert!(!crate::car_lights::holding("car-test-stopping"));
        // Another resource's hold stays.
        assert!(crate::car_lights::holding("car-test-other"));
        let shared = Rc::new(RefCell::new(Shared::default()));
        crate::car_lights::hold_for_test("car-test-failing");
        assert!(crate::car_lights::holding("car-test-failing"));
        super::drop_claims(&shared, "car-test-failing");
        assert!(!crate::car_lights::holding("car-test-failing"));
        assert!(crate::car_lights::holding("car-test-other"));
        crate::car_lights::release("car-test-other");
    }

    #[test]
    fn a_race_refuses_the_car_calls_while_a_car_is_driven() {
        use crate::car_lights::{ask_engine, ask_lights, drive_for_test, holding, Lights};
        let _serial = crate::car_lights::serial_for_test();
        // Put the race lock and the cached seat back, even if an assert fails.
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                crate::race::set_lock(None);
                drive_for_test(false);
                crate::car_lights::release("car-race-test");
            }
        }
        let _reset = Reset;
        let m = larp_mod_api::Mod::new(&bare_host::API, "car-race-test").unwrap();
        let pattern = Lights { siren: Some(2), ..Lights::default() };
        // Outside a race the same calls are held, so the refusal below is the race's.
        drive_for_test(true);
        assert!(ask_lights(&m, "car-race-test", pattern));
        assert!(ask_engine(&m, "car-race-test", Some(false)));
        assert!(holding("car-race-test"));
        assert!(ask_engine(&m, "car-race-test", None));
        assert!(holding("car-race-test"), "the separate siren hold stays");
        crate::car_lights::release("car-race-test");
        assert!(!holding("car-race-test"));
        crate::race::set_lock(Some(crate::race::Lock { hour: 12, minute: 0, weather: 0, traffic: true }));
        drive_for_test(true);
        assert!(!ask_lights(&m, "car-race-test", pattern));
        assert!(!ask_engine(&m, "car-race-test", Some(false)));
        assert!(!holding("car-race-test"));
    }

    #[test]
    fn car_horn_is_exposed_and_false_without_driving() {
        let _serial = crate::car_lights::serial_for_test();
        crate::car_lights::drive_for_test(false);
        let m = larp_mod_api::Mod::new(&bare_host::API, "car-horn-test").unwrap();
        let vm = Vm::new("car-horn-test", Limits::CLIENT, |_| {}).unwrap();
        super::car_api(&vm, &m).unwrap();
        vm.load(
            "horn",
            r#"
            assert(type(car.horn) == "function")
            assert(car.horn() == false)
            "#,
        )
        .unwrap();
    }

    #[test]
    fn car_seats_is_exposed_and_nil_out_of_a_car() {
        // The bare host reads no player, so we are in no car.
        let m = larp_mod_api::Mod::new(&bare_host::API, "car-seats-test").unwrap();
        let vm = Vm::new("car-seats-test", Limits::CLIENT, |_| {}).unwrap();
        super::car_seats(&vm, &Rc::new(RefCell::new(super::Shared::default())), &m).unwrap();
        vm.load(
            "seats",
            r#"
            assert(type(car.seats) == "function")
            assert(car.seats() == nil)
            "#,
        )
        .unwrap();
    }

    /// `sound.*` checks what a script asks for, and plays only what the
    /// resource's own downloads hold.
    #[test]
    fn a_script_plays_only_its_own_downloaded_sounds() {
        let vm = Vm::new("sound-check", Limits::CLIENT, |_| {}).unwrap();
        let m = larp_mod_api::Mod::new(&bare_host::API, "sound-check").unwrap();
        super::sound_api(&vm, &m).unwrap();
        vm.load("sound", r#"
            local ok, why = sound.play("none.opus")
            assert(ok == false and type(why) == "string", "nothing has downloaded")
            assert(not pcall(sound.play, "a.opus", { range = 0 }), "range is 1 to 200")
            assert(not pcall(sound.play, "a.opus", { volume = 2 }), "volume is 0 to 1")
            assert(not pcall(sound.play, "a.opus", { at = { x = 1 } }), "at needs x, y and z")
            assert(not pcall(sound.play, "a.opus", { at = { x = 0, y = 0, z = 0 }, walls = 1 }), "walls is a boolean")
            assert(not pcall(sound.play, "a.opus", { at = { x = 0, y = 0, z = 0 }, walls = "yes" }), "walls is a boolean")
            assert(not pcall(sound.play, "a.opus", { walls = true }), "walls needs at")
            assert(sound.play("none.opus", { at = { x = 0, y = 0, z = 0 }, walls = true }) == false, "a good walls passes the check")
            assert(sound.play("none.opus", { at = { x = 0, y = 0, z = 0 }, walls = false }) == false)
            assert(sound.stop(5) == false and sound.playing(5) == false)
            assert(sound.move(5, { x = 0, y = 0, z = 0 }) == false)
        "#).unwrap();
    }

    /// `voice.volume` sets and reads one talker's level for this player, and
    /// raises on a level outside 0 to 2 before anything else.
    #[test]
    fn a_talker_volume_is_checked_set_and_read() {
        let _serial = crate::voice::SESSION_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let vm = Vm::new("roster", Limits::CLIENT, |_| {}).unwrap();
        super::volume_api(&vm, |id| id == 4100, || true).unwrap();
        vm.load("volume", r#"
            assert(voice.volume(4100) == 1, "as sent until turned")
            assert(voice.volume(4100, 0.3) == true)
            assert(voice.volume(4100) == 0.3)
            assert(voice.volume(4100, 2) == true and voice.volume(4100) == 2)
            assert(voice.volume(4100, 1) == true and voice.volume(4100) == 1)
            assert(voice.volume(4101, 0.5) == false, "nobody by that ID here")
            assert(voice.volume(4101) == nil)
            for _, bad in {-0.1, 2.5, 0/0, math.huge, "1", true} do
                assert(not pcall(voice.volume, 4100, bad), tostring(bad))
            end
            assert(not pcall(voice.volume, 1.5, 1), "an ID is a whole number")
            assert(not pcall(voice.volume), "an ID is needed")
        "#).unwrap();
        let off = Vm::new("roster", Limits::CLIENT, |_| {}).unwrap();
        super::volume_api(&off, |_| true, || false).unwrap();
        off.load("off", r#"
            assert(voice.volume(4100) == nil, "no voice: nothing to read")
            assert(voice.volume(4100, 0.5) == false)
            assert(not pcall(voice.volume, 4100, 3), "still checked")
        "#).unwrap();
    }

    /// `voice.radio_held` is a client function for any resource, not only
    /// `voice`, and reads false while nothing is on the radio.
    #[test]
    fn the_radio_read_exists_for_any_resource_and_is_false_without_voice() {
        let vm = Vm::new("radio-read", Limits::CLIENT, |_| {}).unwrap();
        super::radio_api(&vm).unwrap();
        vm.load("radio", r#"
            assert(type(voice.radio_held) == "function")
            assert(voice.radio_held() == false)
            assert(voice.radio_held(true) == false, "extra arguments are ignored")
            local held, key = voice.radio_held()
            assert(held == false and key == nil, "no key is named while nothing is on the radio")
        "#).unwrap();
    }

    /// `voice.radio_held()` is `true` for either Radio key, as it was for the one, and its second
    /// value says which: a script that reads only the first value (#433's) works as it did.
    #[test]
    fn the_radio_read_is_true_for_either_key_and_names_it() {
        assert_eq!(
            super::radio_read(true, Some("radio")),
            (true, Some("radio"))
        );
        assert_eq!(
            super::radio_read(true, Some("radio2")),
            (true, Some("radio2"))
        );
        assert_eq!(super::radio_read(true, None), (false, None));
        assert_eq!(
            super::radio_read(false, Some("radio")),
            (false, None),
            "no voice resource: no radio"
        );
        assert_eq!(super::radio_read(false, Some("radio2")), (false, None));
        assert_eq!(super::radio_read(false, None), (false, None));
    }

    #[test]
    fn car_calls_refuse_off_the_driver_seat_and_raise_on_bad_options() {
        let _serial = crate::car_lights::serial_for_test();
        crate::car_lights::drive_for_test(false);
        // The bare host reads nothing, so no car is driven: every hold is refused.
        let m = larp_mod_api::Mod::new(&bare_host::API, "car-api-test").unwrap();
        let vm = Vm::new("car-test-calls", Limits::CLIENT, |_| {}).unwrap();
        super::car_api(&vm, &m).unwrap();
        vm.load("refused", r#"
            assert(car.lights({siren = 2}) == false)
            assert(car.lights({headlights = true, indicators = "hazard", siren = 5}) == false)
            assert(car.lights({siren = 0}) == false)
            assert(car.engine(false) == false)
            assert(car.engine(true) == false)
            assert(car.lights() == nil)
            -- letting go is never refused
            assert(car.lights({}) == true)
            assert(car.engine() == true)
        "#).unwrap();
        assert!(!crate::car_lights::holding("car-test-calls"));
        for bad in [
            "car.lights({siren = 6})",
            "car.lights({siren = -1})",
            "car.lights({siren = 1.5})",
            "car.lights({siren = 0/0})",
            "car.lights({siren = '2'})",
            "car.lights({siren = true})",
            "car.lights({headlights = 1})",
            "car.lights({headlights = 'on'})",
            "car.lights({indicators = 'up'})",
            "car.lights({indicators = true})",
            "car.lights({sound = true})",
            "car.lights({siren_sound = 1})",
            "car.lights({'left'})",
            "car.lights('left')",
            "car.engine('off')",
            "car.lights({high_beams = 1})",
        ] {
            assert!(vm.load("bad", bad).is_err(), "{bad} should raise");
        }
    }

    #[test]
    fn car_lights_options_read_as_written() {
        use crate::car_lights::Lights;
        use crate::vehicle_lights::IndicatorMode;
        let vm = Vm::new("car-test-parse", Limits::CLIENT, |_| {}).unwrap();
        let parse = |lua: &str| {
            let t: mlua::Table = vm.lua().load(lua).eval().unwrap();
            super::car_lights_from(&t)
        };
        assert_eq!(parse("return {}"), Ok(Lights::default()));
        assert_eq!(
            parse("return {headlights = false, indicators = 'left', siren = 3}"),
            Ok(Lights {
                headlights: Some(false),
                high_beams: None,
                indicators: Some(IndicatorMode::Left),
                siren: Some(3)
            })
        );
        assert_eq!(parse("return {siren = 5.0}").unwrap().siren, Some(5));
        assert_eq!(parse("return {siren = 0}").unwrap().siren, Some(0));
        for (name, mode) in [("off", IndicatorMode::Off), ("right", IndicatorMode::Right), ("hazard", IndicatorMode::Hazard)] {
            assert_eq!(parse(&format!("return {{indicators = '{name}'}}")).unwrap().indicators, Some(mode));
        }
    }

    #[test]
    fn stopping_a_resource_lets_go_of_its_ground_markers() {
        use super::{Running, Runtime};
        use crate::world_markers::{Colour, IdRef, Shape, Spec};
        let m = larp_mod_api::Mod::new(&bare_host::API, "stop-markers-test").unwrap();
        let mut rt = Runtime::default();
        let spec = Spec::new([1.0, 2.0, 3.0], Shape::Cylinder, Colour::Red, 1.0).unwrap();
        for name in ["marker-stop-shop", "marker-stop-garage"] {
            let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
            rt.running.insert(name.into(), Running { vm: vm.into(), hash: "same".into() });
            rt.shared.borrow_mut().markers.set(name, IdRef::Name("door"), spec).unwrap();
        }
        rt.stop(&m, "marker-stop-shop");
        let s = rt.shared.borrow();
        assert_eq!(s.markers.count("marker-stop-shop"), 0);
        // Another resource's markers stay.
        assert_eq!(s.markers.count("marker-stop-garage"), 1);
        assert_eq!(s.markers.len(), 1);
    }

    #[test]
    fn stopping_a_resource_or_a_failed_start_lets_go_of_its_lights() {
        use super::{Running, Runtime};
        use crate::labels::IdRef;
        use crate::script_lights::{Anchor, Spot};
        let m = larp_mod_api::Mod::new(&bare_host::API, "stop-lights-test").unwrap();
        let mut rt = Runtime::default();
        let spot = Spot::new(Anchor::Place([1.0, 2.0, 3.0]), [0, 0, 255], 10.0, 5.0).unwrap();
        for name in ["light-stop-bar", "light-stop-lamp", "light-stop-failed"] {
            let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
            rt.running.insert(
                name.into(),
                Running {
                    vm: vm.into(),
                    hash: "same".into(),
                },
            );
            rt.shared
                .borrow_mut()
                .lights
                .set(name, IdRef::Text("a"), spot)
                .unwrap();
        }
        rt.stop(&m, "light-stop-bar");
        assert_eq!(rt.shared.borrow().lights.count("light-stop-bar"), 0);
        // A start that failed leaves nothing either.
        rt.shared
            .borrow_mut()
            .release_failed_start("light-stop-failed");
        let s = rt.shared.borrow();
        assert_eq!(s.lights.count("light-stop-failed"), 0);
        // Another resource's light stays.
        assert_eq!((s.lights.count("light-stop-lamp"), s.lights.len()), (1, 1));
    }

    fn light_vm(name: &str, shared: &Rc<RefCell<Shared>>, supported: bool) -> Vm {
        let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
        super::light_calls(&vm, shared, supported).unwrap();
        vm
    }

    #[test]
    fn car_emergency_holds_a_shared_car_and_lets_go() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = Vm::new("siren", Limits::CLIENT, |_| {}).unwrap();
        super::emergency_calls(&vm, &shared, true).unwrap();
        vm.load(
            "hold",
            r#"
            assert(car.emergency(7, true) == true)
            assert(car.emergency(7, true) == true)
            assert(car.emergency(7.0, true) == true)
            assert(car.emergency(8, true) == true)
            "#,
        )
        .unwrap();
        // 7 and 7.0 are one car.
        assert_eq!(shared.borrow().emergency.count("siren"), 2);
        vm.load(
            "let go",
            r#"
            assert(car.emergency(7, false) == true)
            assert(car.emergency(7, false) == true)
            assert(car.emergency(99, false) == true)
            "#,
        )
        .unwrap();
        assert_eq!(shared.borrow().emergency.count("siren"), 1);
    }

    #[test]
    fn car_emergency_names_what_is_wrong_and_keeps_nothing() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = Vm::new("siren", Limits::CLIENT, |_| {}).unwrap();
        super::emergency_calls(&vm, &shared, true).unwrap();
        for (code, why) in [
            ("car.emergency(nil, true)", "car is a shared car's id, and on is true or false"),
            ("car.emergency(7)", "and on is true or false"),
            ("car.emergency(7, 1)", "and on is true or false"),
            ("car.emergency(7, 'on')", "and on is true or false"),
            ("car.emergency('7', true)", "car is a shared car's id"),
            ("car.emergency(1.5, true)", "car is a shared car's id"),
            ("car.emergency(-1, true)", "car is a shared car's id"),
            ("car.emergency(true, true)", "car is a shared car's id"),
        ] {
            let e = vm.load("t", code).unwrap_err().to_string();
            assert!(e.contains(why), "{code}: {e}");
            assert!(e.contains("car.emergency"), "{code}: {e}");
        }
        assert_eq!(shared.borrow().emergency.count("siren"), 0);
    }

    #[test]
    fn car_emergency_stops_at_64_for_a_resource_and_128_in_all() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = Vm::new("siren", Limits::CLIENT, |_| {}).unwrap();
        super::emergency_calls(&vm, &shared, true).unwrap();
        let other = Vm::new("escort", Limits::CLIENT, |_| {}).unwrap();
        super::emergency_calls(&other, &shared, true).unwrap();
        vm.load("fill", "for i = 1, 64 do assert(car.emergency(i, true)) end").unwrap();
        let e = vm.load("t", "car.emergency(65, true)").unwrap_err().to_string();
        assert!(e.contains("at most 64 cars per resource"), "{e}");
        // A held car again is no new car, and room opens when one goes.
        vm.load("t", "assert(car.emergency(1, true)); assert(car.emergency(1, false)); assert(car.emergency(65, true))").unwrap();
        other.load("fill", "for i = 1, 64 do assert(car.emergency(i, true)) end").unwrap();
        let e = vm.load("t", "car.emergency(66, true)").unwrap_err().to_string();
        assert!(e.contains("at most 64 cars per resource"), "{e}");
        vm.load("t", "assert(car.emergency(2, false)); assert(car.emergency(66, true))").unwrap();
        let third = Vm::new("third", Limits::CLIENT, |_| {}).unwrap();
        super::emergency_calls(&third, &shared, true).unwrap();
        let e = third.load("t", "car.emergency(100, true)").unwrap_err().to_string();
        assert!(e.contains("at most 128 cars in all"), "{e}");
        assert_eq!(shared.borrow().emergency.count("third"), 0);
        assert_eq!(shared.borrow().emergency.count("escort"), 64);
    }

    /// `ped.clean`, `ped.can_ragdoll`, `ped.bike_fall` and `camera.shake` and its kin make the
    /// calls seen in the game, read their arguments, and say why they did nothing.
    #[test]
    fn own_looks_falls_and_camera_shakes() {
        use crate::vehicle_lights::tests::fake_host;
        use larp_mod_api::natives as n;
        let m = fake_host::test_mod();
        let vm = Vm::new("care", Limits::CLIENT, |_| {}).unwrap();
        super::care_calls(&vm, &m).unwrap();
        // No character yet.
        vm.load(
            "none",
            r#"
            local ok, why = ped.clean()
            assert(ok == false and why == "no character", tostring(why))
            "#,
        )
        .unwrap();
        fake_host::answer(n::PLAYER_PED_ID, 41);
        fake_host::take_calls();
        vm.load(
            "calls",
            r#"
            assert(ped.clean() == true)
            assert(ped.clean("blood") == true)
            assert(ped.clean("wet") == true)
            assert(ped.can_ragdoll(false) == true)
            assert(ped.bike_fall("never") == true)
            assert(ped.bike_fall("hard") == true)
            assert(camera.shake("drunk_shake") == true)
            assert(camera.shake_amplitude(3) == true)
            assert(camera.stop_shake() == true)
            assert(camera.stop_shake(false) == true)
            assert(camera.shaking() == false)
            "#,
        )
        .unwrap();
        let seen: Vec<_> = fake_host::take_calls().into_iter().filter(|(h, _)| *h != n::PLAYER_PED_ID && *h != n::IS_PED_RAGDOLL).collect();
        assert_eq!(
            seen,
            [
                (n::CLEAR_PED_BLOOD_DAMAGE, vec![41, 0]),
                (n::CLEAR_PED_WETNESS, vec![41, 0]),
                (n::CLEAR_PED_BLOOD_DAMAGE, vec![41, 0]),
                (n::CLEAR_PED_WETNESS, vec![41, 0]),
                (n::SET_PED_CAN_RAGDOLL, vec![41, 0, 0]),
                (n::SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE, vec![41, 0, 1]),
                (n::SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE, vec![41, 0, 3]),
                (n::SHAKE_GAMEPLAY_CAM, vec![0x3820_8C89, 1.0f32.to_bits() as u64]),
                (n::SET_GAMEPLAY_CAM_SHAKE_AMPLITUDE, vec![3.0f32.to_bits() as u64]),
                (n::STOP_GAMEPLAY_CAM_SHAKING, vec![1]),
                (n::STOP_GAMEPLAY_CAM_SHAKING, vec![0]),
                (n::IS_GAMEPLAY_CAM_SHAKING, vec![]),
            ]
        );
        // Lying limp: ragdoll off waits, on goes.
        fake_host::answer(n::IS_PED_RAGDOLL, 1);
        vm.load(
            "limp",
            r#"
            local ok, why = ped.can_ragdoll(false)
            assert(ok == false and why == "lying limp now: ask again in a moment", tostring(why))
            assert(ped.can_ragdoll(true) == true)
            "#,
        )
        .unwrap();
        for (call, says) in [
            ("ped.clean('dirt')", "ped.clean: \"blood\", \"wet\" or nothing for both"),
            ("ped.bike_fall('Never')", "ped.bike_fall: \"normal\", \"never\", \"easy\" or \"hard\""),
            ("camera.shake('ROAD_VIBRATION_SHAKE')", "camera.shake: a shake seen in this game: HAND_SHAKE,"),
            ("camera.shake('JOLT_SHAKE', 11)", "camera.shake: amplitude is 0 to 10"),
            ("camera.shake_amplitude(0/0)", "camera.shake_amplitude: amplitude is 0 to 10"),
        ] {
            let e = vm.load("bad", call).unwrap_err().to_string();
            assert!(e.contains(says), "{call}: {e}");
        }
    }

    /// `ped.sweat`, `ped.action_mode`, `ped.in_action_mode`, `ped.water_time` and
    /// `ped.look_around` make the calls seen in the game and read their arguments.
    #[test]
    fn own_sweat_walk_water_and_head() {
        use crate::vehicle_lights::tests::fake_host;
        use larp_mod_api::natives as n;
        let m = fake_host::test_mod();
        let vm = Vm::new("body", Limits::CLIENT, |_| {}).unwrap();
        super::care_calls(&vm, &m).unwrap();
        vm.load(
            "none",
            r#"
            local ok, why = ped.sweat(50)
            assert(ok == false and why == "no character", tostring(why))
            assert(ped.in_action_mode() == false)
            "#,
        )
        .unwrap();
        fake_host::answer(n::PLAYER_PED_ID, 41);
        fake_host::take_calls();
        vm.load(
            "calls",
            r#"
            assert(ped.sweat(100) == true)
            assert(ped.action_mode(true) == true)
            assert(ped.water_time({surface = 600, under = 5}) == true)
            assert(ped.water_time({under = 60.5}) == true)
            assert(ped.look_around(false) == true)
            "#,
        )
        .unwrap();
        let f = |x: f32| x.to_bits() as u64;
        let seen: Vec<_> = fake_host::take_calls().into_iter().filter(|(h, _)| *h != n::PLAYER_PED_ID).collect();
        assert_eq!(
            seen,
            [
                (n::SET_PED_SWEAT, vec![41, 0, f(100.0)]),
                (n::SET_PED_USING_ACTION_MODE, vec![41, 0, 1, 0xFFFF_FFFF]),
                (n::SET_PED_MAX_TIME_IN_WATER, vec![41, 0, f(600.0)]),
                (n::SET_PED_MAX_TIME_UNDERWATER, vec![41, 0, f(5.0)]),
                (n::SET_PED_MAX_TIME_UNDERWATER, vec![41, 0, f(60.5)]),
                (n::SET_PED_CAN_HEAD_IK, vec![41, 0, 0]),
            ]
        );
        fake_host::answer(n::IS_PED_USING_ACTION_MODE, 1);
        assert_eq!(vm.eval("return { ped.in_action_mode() }").unwrap(), serde_json::json!([true]));
        for (call, says) in [
            ("ped.sweat(101)", "ped.sweat: level is 0 to 100"),
            ("ped.sweat(0/0)", "ped.sweat: level is 0 to 100"),
            ("ped.water_time({})", "ped.water_time:"),
            ("ped.water_time({under = -1})", "ped.water_time:"),
            ("ped.water_time({under = 3601})", "ped.water_time:"),
            ("ped.water_time({breath = 5})", "ped.water_time:"),
        ] {
            let e = vm.load("bad", call).unwrap_err().to_string();
            assert!(e.contains(says), "{call}: {e}");
        }
    }

    #[test]
    fn car_fireproof_reads_its_arguments_and_names_why_it_refuses() {
        let m = crate::vehicle_lights::tests::fake_host::test_mod();
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = Vm::new("safe", Limits::CLIENT, |_| {}).unwrap();
        super::car_fireproof_function(&vm, &shared, &m).unwrap();
        // Not connected: the car's state is not sent, so it is not ours to set.
        vm.load(
            "refused",
            r#"
            local ok, why = car.fireproof(true)
            assert(ok == false and why == "not yours", tostring(why))
            ok, why = car.fireproof(nil, false)
            assert(ok == false and why == "not yours", tostring(why))
            ok, why = car.fireproof(7, true)
            assert(ok == false and why == "not yours", tostring(why))
            "#,
        )
        .unwrap();
        // Connected, with no such shared car here.
        shared.borrow_mut().view = Some(Default::default());
        vm.load(
            "no car",
            r#"
            local ok, why = car.fireproof(7, true)
            assert(ok == false and why == "no car", tostring(why))
            "#,
        )
        .unwrap();
        for code in [
            "car.fireproof()",
            "car.fireproof(7)",
            "car.fireproof(7, 1)",
            "car.fireproof('7', true)",
            "car.fireproof(1.5, true)",
            "car.fireproof(-1, false)",
        ] {
            let e = vm.load("t", code).unwrap_err().to_string();
            assert!(e.contains("car.fireproof: car is a shared car's id, or nil for the car you drive, and on is true or false"), "{code}: {e}");
        }
        assert_eq!(
            shared.borrow().fireproof.count("safe"),
            0,
            "a refusal keeps nothing"
        );
    }

    #[test]
    fn car_fireproof_ends_with_a_resource_that_fails_to_start() {
        use larp_mod_api::Guid;
        let shared = Rc::new(RefCell::new(Shared::default()));
        let guid = |low| Guid {
            low,
            high: 0xf1_0002,
        };
        let now = std::time::Instant::now();
        {
            let held = &mut shared.borrow_mut().fireproof;
            held.hold("broken", guid(3), now).unwrap();
            held.hold("fine", guid(4), now).unwrap();
        }
        shared.borrow_mut().release_failed_start("broken");
        let s = shared.borrow();
        assert_eq!(
            (s.fireproof.count("broken"), s.fireproof.count("fine")),
            (0, 1)
        );
        assert_eq!(
            s.fireproof.pending(),
            1,
            "the next tick takes its switches off the car"
        );
    }

    #[test]
    fn car_emergency_without_the_game_call_keeps_nothing() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = Vm::new("siren", Limits::CLIENT, |_| {}).unwrap();
        super::emergency_calls(&vm, &shared, false).unwrap();
        vm.load("t", "assert(car.emergency(7, true) == false); assert(car.emergency(7, false) == false)").unwrap();
        assert_eq!(shared.borrow().emergency.count("siren"), 0);
        // A bad call is still refused.
        assert!(vm.load("t", "car.emergency(7)").is_err());
    }

    #[test]
    fn stopping_a_resource_or_a_failed_start_lets_go_of_its_emergency_cars() {
        use super::{Running, Runtime};
        let m = larp_mod_api::Mod::new(&bare_host::API, "stop-emergency-test").unwrap();
        let mut rt = Runtime::default();
        for name in ["emergency-stop-a", "emergency-stop-b", "emergency-stop-failed"] {
            let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
            rt.running.insert(name.into(), Running { vm: vm.into(), hash: "same".into() });
            rt.shared.borrow_mut().emergency.set(name, 7, true).unwrap();
        }
        rt.stop(&m, "emergency-stop-a");
        assert_eq!(rt.shared.borrow().emergency.count("emergency-stop-a"), 0);
        rt.shared.borrow_mut().release_failed_start("emergency-stop-failed");
        let s = rt.shared.borrow();
        assert_eq!(s.emergency.count("emergency-stop-failed"), 0);
        // Another resource's hold stays.
        assert_eq!((s.emergency.count("emergency-stop-b"), s.emergency.len()), (1, 1));
    }

    #[test]
    fn stopping_a_resource_lets_go_of_its_fireproof_cars() {
        use super::{Running, Runtime};
        use larp_mod_api::Guid;
        let m = larp_mod_api::Mod::new(&bare_host::API, "stop-fireproof-test").unwrap();
        let mut rt = Runtime::default();
        let car = Guid {
            low: 9,
            high: 0xf1_0003,
        };
        let now = std::time::Instant::now();
        for name in ["fireproof-stop-a", "fireproof-stop-b"] {
            let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
            rt.running.insert(
                name.into(),
                Running {
                    vm: vm.into(),
                    hash: "same".into(),
                },
            );
            rt.shared.borrow_mut().fireproof.hold(name, car, now).unwrap();
        }
        rt.stop(&m, "fireproof-stop-a");
        let s = rt.shared.borrow();
        assert_eq!(s.fireproof.count("fireproof-stop-a"), 0);
        // The other resource still holds the car: its switches stay on.
        assert_eq!(s.fireproof.count("fireproof-stop-b"), 1);
        assert_eq!(s.fireproof.pending(), 0);
    }

    #[test]
    fn light_set_takes_a_place_a_point_on_a_car_or_a_bone() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = light_vm("bar", &shared, true);
        vm.load(
            "kinds",
            r#"
            assert(light.set("place", {x=1, y=2, z=3, colour={255, 0, 0}}) == true)
            assert(light.set("front-left", {car=7, offset={x=-0.8, y=2, z=0.5}, colour={0, 0, 255}, range=12, intensity=8}))
            assert(light.set("bar", {car=7, bone="chassis", color={0, 0, 255.0}}))
            assert(light.set(1, {car=7.0, offset={x=0, y=0, z=1}, colour={1, 2, 3}}))
            assert(light.set(1.0, {car=7, offset={x=0, y=0, z=1}, colour={1, 2, 3}}))
            "#,
        )
        .unwrap();
        // 1 and 1.0 are one id.
        assert_eq!(shared.borrow().lights.count("bar"), 4);
        vm.load(
            "clear",
            r#"
            assert(light.clear("place") == true)
            assert(light.clear("place") == false)
            assert(light.clear(1) == true)
            assert(light.clear("nothing") == false)
            "#,
        )
        .unwrap();
        assert_eq!(shared.borrow().lights.count("bar"), 2);
    }

    #[test]
    fn light_set_names_what_is_wrong_and_keeps_nothing() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = light_vm("bar", &shared, true);
        let red = "colour={255, 0, 0}";
        for (code, why) in [
            (
                "light.set(true, {x=1, y=2, z=3, COLOUR})",
                "an id is a string of 1 to 64 bytes or a whole number",
            ),
            ("light.set(1.5, {x=1, y=2, z=3, COLOUR})", "an id is"),
            ("light.set('', {x=1, y=2, z=3, COLOUR})", "an id is"),
            (
                "light.set(string.rep('x', 65), {x=1, y=2, z=3, COLOUR})",
                "an id is",
            ),
            ("light.set(1, {y=2, z=3, COLOUR})", "x is missing"),
            ("light.set(1, {x=1, y=2, z='a', COLOUR})", "z is a number"),
            (
                "light.set(1, {x=1/0, y=2, z=3, COLOUR})",
                "x, y and z are finite numbers below 100000",
            ),
            (
                "light.set(1, {x=1, y=2, z=100000, COLOUR})",
                "x, y and z are finite numbers below 100000",
            ),
            ("light.set(1, {x=1, y=2, z=3})", "colour is missing"),
            (
                "light.set(1, {x=1, y=2, z=3, colour={255, 0}})",
                "colour is {r, g, b}, each 0 to 255",
            ),
            (
                "light.set(1, {x=1, y=2, z=3, colour={256, 0, 0}})",
                "each 0 to 255",
            ),
            (
                "light.set(1, {x=1, y=2, z=3, colour={-1, 0, 0}})",
                "each 0 to 255",
            ),
            (
                "light.set(1, {x=1, y=2, z=3, colour={1.5, 0, 0}})",
                "each 0 to 255",
            ),
            (
                "light.set(1, {x=1, y=2, z=3, colour='red'})",
                "colour is {r, g, b}",
            ),
            (
                "light.set(1, {x=1, y=2, z=3, COLOUR, range=0})",
                "range is a number of metres above 0 and at most 50",
            ),
            (
                "light.set(1, {x=1, y=2, z=3, COLOUR, range=50.5})",
                "at most 50",
            ),
            (
                "light.set(1, {x=1, y=2, z=3, COLOUR, range='far'})",
                "range is a number",
            ),
            (
                "light.set(1, {x=1, y=2, z=3, COLOUR, intensity=0})",
                "intensity is a number above 0 and at most 20",
            ),
            (
                "light.set(1, {x=1, y=2, z=3, COLOUR, intensity=21})",
                "at most 20",
            ),
            ("light.set(1, {car=7, COLOUR})", "needs an offset or a bone"),
            (
                "light.set(1, {car='a', offset={x=0, y=0, z=0}, COLOUR})",
                "car is a shared car's id",
            ),
            (
                "light.set(1, {car=-1, offset={x=0, y=0, z=0}, COLOUR})",
                "car is a shared car's id",
            ),
            (
                "light.set(1, {car=7, offset={x=0, y=0}, COLOUR})",
                "offset z is missing",
            ),
            (
                "light.set(1, {car=7, offset={x=100, y=0, z=0}, COLOUR})",
                "the offset's x, y and z are finite numbers below 100",
            ),
            (
                "light.set(1, {car=7, offset=1, COLOUR})",
                "offset is {x, y, z}",
            ),
            ("light.set(1, {car=7, bone=5, COLOUR})", "bone is a name"),
            (
                "light.set(1, {car=7, offset={x=0, y=0, z=0}, bone='door', COLOUR})",
                "not both",
            ),
            (
                "light.set(1, {car=7, x=1, y=2, z=3, bone='door', COLOUR})",
                "at a place (x, y, z) or on a car",
            ),
            (
                "light.set(1, {x=1, y=2, z=3, bone='door', COLOUR})",
                "offset and bone need a car",
            ),
            (
                "light.set(1, {x=1, y=2, z=3, offset={x=0, y=0, z=0}, COLOUR})",
                "offset and bone need a car",
            ),
            ("light.clear({})", "an id is"),
        ] {
            let code = code.replace("COLOUR", red);
            let e = fails(&vm, &code);
            assert!(e.contains(why), "{code}: {e}");
            assert!(e.contains("light"), "{code}: {e}");
        }
        assert!(vm.load("t", "light.set(1)").is_err());
        assert_eq!(shared.borrow().lights.len(), 0);
    }

    #[test]
    fn light_set_with_the_same_values_costs_nothing_and_a_new_value_replaces() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = light_vm("bar", &shared, true);
        vm.load(
            "ask",
            r#"
            function ask(i)
                return light.set("front", {car=7, offset={x=-0.8, y=2, z=0.5}, colour={0, 0, 255}, range=12})
            end
            assert(ask(0))
            "#,
        )
        .unwrap();
        let before = shared.borrow().lights.len();
        // The Lua call itself allocates a little (reading a table); what sixm keeps does not grow.
        for _ in 0..2000 {
            vm.load("again", "assert(ask())").unwrap();
        }
        assert_eq!(
            (
                before,
                shared.borrow().lights.len(),
                shared.borrow().lights.count("bar")
            ),
            (1, 1, 1)
        );
        vm.load("change", r#"assert(light.set("front", {car=7, offset={x=0.8, y=2, z=0.5}, colour={0, 0, 255}, range=12}))"#)
            .unwrap();
        assert_eq!(shared.borrow().lights.len(), 1);
    }

    #[test]
    fn light_set_stops_at_128_for_a_resource_and_256_in_all() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let (bar, lamp, third) = (
            light_vm("bar", &shared, true),
            light_vm("lamp", &shared, true),
            light_vm("third", &shared, true),
        );
        let fill = "for i = 1, 128 do assert(light.set(i, {x=i, y=0, z=0, colour={1, 2, 3}})) end";
        bar.load("fill", fill).unwrap();
        let e = fails(&bar, "light.set(129, {x=0, y=0, z=0, colour={1, 2, 3}})");
        assert!(e.contains("at most 128 lights per resource"), "{e}");
        // A kept id still changes.
        bar.load(
            "again",
            "assert(light.set(1, {x=9, y=0, z=0, colour={1, 2, 3}}))",
        )
        .unwrap();
        lamp.load("fill", fill).unwrap();
        let e = fails(&third, "light.set(1, {x=0, y=0, z=0, colour={1, 2, 3}})");
        assert!(e.contains("at most 256 lights in all"), "{e}");
        assert_eq!(shared.borrow().lights.len(), 256);
        // Room opens when one goes.
        bar.load(
            "room",
            "assert(light.clear(5)); assert(light.set('new', {x=0, y=0, z=0, colour={1, 2, 3}}))",
        )
        .unwrap();
        assert_eq!(shared.borrow().lights.count("bar"), 128);
    }

    #[test]
    fn light_set_without_the_game_call_keeps_nothing() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = light_vm("bar", &shared, false);
        vm.load(
            "t",
            r#"assert(light.set("a", {x=1, y=2, z=3, colour={1, 2, 3}}) == false)"#,
        )
        .unwrap();
        assert_eq!(shared.borrow().lights.len(), 0);
        // A bad call is still refused.
        assert!(vm.load("t", "light.set('a', {x=1})").is_err());
    }

    fn prop_placer_turn() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn prop_vm(name: &str, supported: bool, hide_supported: bool) -> Vm {
        let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
        super::prop_calls(&vm, supported, hide_supported).unwrap();
        vm
    }

    #[test]
    fn prop_set_clear_hide_unhide_validate_and_clean_up() {
        let _turn = prop_placer_turn();
        let owner = "prop-test-basic";
        let vm = prop_vm(owner, true, true);
        vm.load(
            "ok",
            r#"
            assert(prop.set("gate", {model = "0x29d36e3922988b3d", x = 10, y = 20, z = 30}))
            assert(prop.set("gate", {model = "29d36e3922988b3d", x = 10, y = 20, z = 30, rz = 90, solid = false, frozen = true, distance = 200}))
            assert(prop.set("gate_h", {model = "0x29d36e3922988b3d", x = 12, y = 20, z = 30, heading = 45}))
            assert(prop.set(1, {model = "0x29d36e3922988b3d", x = 1, y = 2, z = 3}))
            assert(prop.set("1", {model = "0x29d36e3922988b3d", x = 4, y = 5, z = 6}))
            assert(prop.hide("lamp", {model = "2222222222222222", x = 10, y = 20, z = 30, radius = 2.5}))
            "#,
        )
        .unwrap();
        assert_eq!(crate::map_objects::script_counts(owner), (4, 1));

        // Clear one by id (1 and "1" are distinct), then clear all with nil.
        vm.load(
            "clear",
            r#"
            assert(prop.clear(1) == true)
            assert(prop.clear(1) == false)
            assert(prop.clear("1") == true)
            assert(prop.clear() == true)
            assert(prop.clear() == false)
            assert(prop.unhide("lamp") == true)
            assert(prop.unhide("lamp") == false)
            assert(prop.unhide() == false)
            "#,
        )
        .unwrap();
        assert_eq!(crate::map_objects::script_counts(owner), (0, 0));

        // Invalid arguments raise cleanly (including NaN, inf, non-UTF-8, 65-byte id, heading+rz conflict, f64 edge).
        for (bad, prefix) in [
            (r#"prop.set("", {model="0x29d36e3922988b3d", x=0, y=0, z=0})"#, "prop:"),
            (r#"prop.set(string.rep("a", 65), {model="0x29d36e3922988b3d", x=0, y=0, z=0})"#, "prop:"),
            (r#"prop.set("\255\254", {model="0x29d36e3922988b3d", x=0, y=0, z=0})"#, "prop:"),
            (r#"prop.set(1.5, {model="0x29d36e3922988b3d", x=0, y=0, z=0})"#, "prop:"),
            (r#"prop.set("a", {model="0x0000000000000000", x=0, y=0, z=0})"#, "prop.set:"),
            (r#"prop.set("a", {model="\255\255\255\255\255\255\255\255\255\255\255\255\255\255\255\255", x=0, y=0, z=0})"#, "prop.set:"),
            (r#"prop.set("a", {model=12345, x=0, y=0, z=0})"#, "prop.set:"),
            (r#"prop.set("a", {model="0x29d36e3922988b3d", x=200000, y=0, z=0})"#, "prop.set:"),
            (r#"prop.set("a", {model="0x29d36e3922988b3d", x=100000.003, y=0, z=0})"#, "prop.set:"),
            (r#"prop.set("a", {model="0x29d36e3922988b3d", x=0/0, y=0, z=0})"#, "prop.set:"),
            (r#"prop.set("a", {model="0x29d36e3922988b3d", x=1/0, y=0, z=0})"#, "prop.set:"),
            (r#"prop.set("a", {model="0x29d36e3922988b3d", x=0, y=0, z=0, rz=400})"#, "prop.set:"),
            (r#"prop.set("a", {model="0x29d36e3922988b3d", x=0, y=0, z=0, rz=360.00001})"#, "prop.set:"),
            (r#"prop.set("a", {model="0x29d36e3922988b3d", x=0, y=0, z=0, heading=400})"#, "prop.set:"),
            (r#"prop.set("a", {model="0x29d36e3922988b3d", x=0, y=0, z=0, heading="north"})"#, "prop.set:"),
            (r#"prop.set("a", {model="0x29d36e3922988b3d", x=0, y=0, z=0, rz=10, heading=20})"#, "prop.set:"),
            (r#"prop.set("a", {model="0x29d36e3922988b3d", x=0, y=0, z=0, distance=0.5})"#, "prop.set:"),
            (r#"prop.set("a", {model="0x29d36e3922988b3d", x=0, y=0, z=0, distance=0.99999998})"#, "prop.set:"),
            (r#"prop.set("a", {model="0x29d36e3922988b3d", x=0, y=0, z=0, solid=1})"#, "prop.set:"),
            (r#"prop.hide("h", {model="0x2222222222222222", x=0, y=0, z=0, radius=30})"#, "prop.hide:"),
            (r#"prop.hide("h", {model="0x2222222222222222", x=0, y=0, z=0, radius=25.0000009})"#, "prop.hide:"),
            (r#"prop.hide("h", {model="0x2222222222222222", x=0, y=0, z=0})"#, "prop.hide:"),
            (r#"prop.clear(true)"#, "prop:"),
            (r#"prop.clear("\255")"#, "prop:"),
            (r#"prop.unhide({})"#, "prop:"),
        ] {
            let err = vm.load("bad", bad).expect_err(bad);
            assert!(err.contains(prefix), "{bad} -> {err}");
        }
        assert_eq!(crate::map_objects::script_counts(owner), (0, 0));
        crate::map_objects::release_script(owner);
    }

    #[test]
    fn prop_set_without_support_keeps_nothing_and_still_checks_args() {
        let _turn = prop_placer_turn();
        let owner = "prop-test-unsup";
        let vm = prop_vm(owner, false, false);
        vm.load(
            "t",
            r#"
            assert(prop.set("a", {model="0x29d36e3922988b3d", x=1, y=2, z=3}) == false)
            assert(prop.hide("h", {model="0x2222222222222222", x=1, y=2, z=3, radius=1}) == false)
            "#,
        )
        .unwrap();
        assert_eq!(crate::map_objects::script_counts(owner), (0, 0));
        assert!(vm.load("bad", r#"prop.set("a", {x=1})"#).is_err());
        assert!(vm.load("bad", r#"prop.hide("h", {x=1})"#).is_err());
    }

    #[test]
    fn stopping_a_resource_releases_only_its_own_script_props() {
        let _turn = prop_placer_turn();
        let m = larp_mod_api::Mod::new(&bare_host::API, "stop-prop-test").unwrap();
        use super::{Running, Runtime};
        let mut rt = Runtime::default();
        for name in ["prop-stop-a", "prop-stop-b"] {
            let vm = prop_vm(name, true, true);
            vm.load(
                "init",
                r#"
                assert(prop.set("box", {model="0x29d36e3922988b3d", x=1, y=2, z=3}))
                assert(prop.hide("h", {model="0x2222222222222222", x=1, y=2, z=3, radius=1}))
                on("resource_stopping", function()
                    prop.set("late_prop", {model="0x29d36e3922988b3d", x=4, y=5, z=6})
                    prop.hide("late_hide", {model="0x2222222222222222", x=4, y=5, z=6, radius=1})
                end)
                "#,
            )
            .unwrap();
            rt.running.insert(name.into(), Running { vm: vm.into(), hash: "same".into() });
        }
        // Stopping releases props created before AND during `resource_stopping`, leaving others intact.
        rt.stop(&m, "prop-stop-a");
        assert_eq!(crate::map_objects::script_counts("prop-stop-a"), (0, 0));
        assert_eq!(crate::map_objects::script_counts("prop-stop-b"), (1, 1));

        // A failed start releases partial claims via `drop_claims`, leaving running resources intact.
        let failing = prop_vm("prop-failed", true, true);
        failing
            .load(
                "part1",
                r#"
                assert(prop.set("p", {model="0x29d36e3922988b3d", x=7, y=8, z=9}))
                assert(prop.hide("h", {model="0x2222222222222222", x=7, y=8, z=9, radius=1}))
                "#,
            )
            .unwrap();
        assert_eq!(crate::map_objects::script_counts("prop-failed"), (1, 1));
        super::drop_claims(&rt.shared, "prop-failed");
        assert_eq!(crate::map_objects::script_counts("prop-failed"), (0, 0));
        assert_eq!(crate::map_objects::script_counts("prop-stop-b"), (1, 1));

        // Disconnecting clears everything.
        rt.event(&m, None, larp_net::Event::Disconnected("left".into()));
        assert_eq!(crate::map_objects::script_counts("prop-stop-b"), (0, 0));
    }

    #[test]
    fn prop_table_keeps_offset_and_client_prop_calls_together() {
        let _turn = prop_placer_turn();
        let m = larp_mod_api::Mod::new(&bare_host::API, "prop-table-test").unwrap();
        let owner = "prop-table-coexist";
        let vm = Vm::new(owner, Limits::CLIENT, |_| {}).unwrap();
        super::prop_offset_calls(&vm, &m).unwrap();
        super::prop_calls(&vm, true, true).unwrap();
        vm.load(
            "both",
            r#"
            assert(type(prop.offset) == "function")
            assert(type(prop.clear_offsets) == "function")
            assert(type(prop.set) == "function")
            assert(type(prop.clear) == "function")
            assert(type(prop.hide) == "function")
            assert(type(prop.unhide) == "function")
            assert(prop.set("p", {model = "0x29d36e3922988b3d", x = 1, y = 2, z = 3, heading = 90}))
            assert(prop.clear("p") == true)
            "#,
        )
        .unwrap();
        assert_eq!(crate::map_objects::script_counts(owner), (0, 0));
    }
    #[test]
    fn stopping_a_resource_lets_go_of_its_car_tune() {
        // The tune list is one for the whole client: the names are this
        // test's own.
        let m = larp_mod_api::Mod::new(&bare_host::API, "stop-tune-test").unwrap();
        use super::{Running, Runtime};
        let mut rt = Runtime::default();
        for name in ["tune-stop-taxi", "tune-stop-bus"] {
            let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
            rt.running.insert(name.into(), Running { vm: vm.into(), hash: "same".into() });
            crate::car_tune::set(name, crate::car_tune::Tune { power: Some(2.0), top: None, grip: None });
        }
        rt.stop(&m, "tune-stop-taxi");
        assert_eq!(crate::car_tune::wanted().power, Some(2.0), "the other one's stays");
        rt.stop(&m, "tune-stop-bus");
        assert!(crate::car_tune::wanted().is_empty());
    }

    #[test]
    fn wanted_set_and_set_max_check_bounds_and_release_cap() {
        assert_eq!(wanted_level_arg("wanted.set", 0), Ok(0));
        assert_eq!(wanted_level_arg("wanted.set", 6), Ok(6));
        assert!(wanted_level_arg("wanted.set", -1).is_err());
        assert!(wanted_level_arg("wanted.set", 7).is_err());

        let owner = "wanted-bounds-test";
        let m = larp_mod_api::Mod::new(&bare_host::API, owner).unwrap();
        let vm = Vm::new(owner, Limits::CLIENT, |_| {}).unwrap();
        let shared = Rc::new(RefCell::new(Shared::default()));
        wanted_calls(&vm, &shared, &m).unwrap();

        vm.load(
            "valid",
            r#"
            assert(wanted.get() == 0)
            assert(wanted.set(0) == false)
            assert(wanted.set(6) == false)
            assert(wanted.clear() == false)
            "#,
        )
        .unwrap();
        assert!(vm.load("set_low", "wanted.set(-1)").is_err());
        assert!(vm.load("set_high", "wanted.set(7)").is_err());
        assert!(vm.load("max_low", "wanted.set_max(-1)").is_err());
        assert!(vm.load("max_high", "wanted.set_max(7)").is_err());

        vm.load("cap_six", "wanted.set_max(6)").unwrap();
        assert_eq!(crate::combat::wanted_cap_of(owner), Some(6));
        vm.load("cap_on", "wanted.set_max(3)").unwrap();
        assert_eq!(crate::combat::wanted_cap_of(owner), Some(3));
        vm.load("cap_zero", "wanted.set_max(0)").unwrap();
        assert_eq!(crate::combat::wanted_cap_of(owner), Some(0));
        vm.load("cap_clear", "wanted.set_max(nil)").unwrap();
        assert_eq!(crate::combat::wanted_cap_of(owner), None);
    }

    #[test]
    fn a_failed_start_lets_go_of_its_wanted_cap() {
        let mut shared = Shared::default();
        crate::combat::set_wanted_cap("wanted-fail-taxi", Some(2));
        crate::combat::set_wanted_cap("wanted-fail-bus", Some(4));
        assert_eq!(crate::combat::wanted_cap_of("wanted-fail-taxi"), Some(2));
        shared.release_failed_start("wanted-fail-taxi");
        assert_eq!(crate::combat::wanted_cap_of("wanted-fail-taxi"), None);
        // Another resource's cap stays.
        assert_eq!(crate::combat::wanted_cap_of("wanted-fail-bus"), Some(4));
        crate::combat::release_wanted_cap("wanted-fail-bus");
        assert_eq!(crate::combat::wanted_cap_of("wanted-fail-bus"), None);
    }

    #[test]
    fn stopping_a_resource_lets_go_of_its_wanted_cap() {
        let m = larp_mod_api::Mod::new(&bare_host::API, "stop-wanted-test").unwrap();
        use super::{Running, Runtime};
        let mut rt = Runtime::default();
        for (name, cap) in [("wanted-stop-taxi", 1), ("wanted-stop-bus", 3)] {
            let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
            rt.running.insert(
                name.into(),
                Running {
                    vm: Rc::new(vm),
                    hash: "same".into(),
                },
            );
            crate::combat::set_wanted_cap(name, Some(cap));
        }
        assert_eq!(crate::combat::wanted_cap_of("wanted-stop-taxi"), Some(1));
        rt.stop(&m, "wanted-stop-taxi");
        assert!(!rt.running.contains_key("wanted-stop-taxi"));
        assert_eq!(crate::combat::wanted_cap_of("wanted-stop-taxi"), None);
        // Another resource's cap stays.
        assert_eq!(crate::combat::wanted_cap_of("wanted-stop-bus"), Some(3));
        rt.stop(&m, "wanted-stop-bus");
        assert_eq!(crate::combat::wanted_cap_of("wanted-stop-bus"), None);
    }

    /// The player's own death and respawn reach every client resource, with
    /// the killer only when the game named one and the place when it was read.
    #[test]
    fn own_death_and_respawn_reach_client_scripts() {
        let m = larp_mod_api::Mod::new(&bare_host::API, "own-death-test").unwrap();
        use super::{Running, Runtime};
        let mut rt = Runtime::default();
        let vm = Vm::new("hud", Limits::CLIENT, |_| {}).unwrap();
        vm.load("h", r#"
            seen = {}
            on("own_died", function(d) table.insert(seen, d) end)
            on("own_respawned", function(...) table.insert(seen, select('#', ...)) end)
        "#).unwrap();
        rt.running.insert("hud".into(), Running { vm: Rc::new(vm), hash: "same".into() });
        rt.fire_local_wanted(&m, LocalWantedEvent::Died { killer: Some(7), weapon: 0x1b06d571, pos: Some([1.5, -2.0, 30.0]) });
        rt.fire_local_wanted(&m, LocalWantedEvent::Respawned);
        rt.fire_local_wanted(&m, LocalWantedEvent::Died { killer: None, weapon: 0, pos: None });
        assert_eq!(
            rt.running["hud"].vm.eval("seen").unwrap(),
            serde_json::json!([
                {"killer": 7, "weapon": 0x1b06d571, "x": 1.5, "y": -2, "z": 30},
                0,
                {"weapon": 0},
            ])
        );
    }

    #[test]
    fn local_wanted_events_deliver_expected_payloads_to_client_scripts() {
        let m = larp_mod_api::Mod::new(&bare_host::API, "wanted-events-test").unwrap();
        use super::{Running, Runtime};
        let mut rt = Runtime::default();
        let vm = Vm::new("police-ui", Limits::CLIENT, |_| {}).unwrap();
        vm.load(
            "handlers",
            r#"
            seen_changed = nil
            seen_busted = nil
            on("wanted_changed", function(ev)
                seen_changed = tostring(ev.previous) .. "->" .. tostring(ev.level)
            end)
            on("player_busted", function(ev)
                seen_busted = string.format("%.1f,%.1f,%.1f:%d", ev.x, ev.y, ev.z, ev.wanted)
            end)
            "#,
        )
        .unwrap();
        rt.running.insert(
            "police-ui".into(),
            Running {
                vm: Rc::new(vm),
                hash: "same".into(),
            },
        );
        rt.fire_local_wanted(
            &m,
            LocalWantedEvent::Changed {
                level: 3,
                previous: 1,
            },
        );
        rt.fire_local_wanted(
            &m,
            LocalWantedEvent::Busted {
                pos: [10.0, -20.5, 4.0],
                wanted: 3,
            },
        );
        let vm = &rt.running["police-ui"].vm;
        assert_eq!(vm.eval("seen_changed").unwrap(), serde_json::json!("1->3"));
        assert_eq!(
            vm.eval("seen_busted").unwrap(),
            serde_json::json!("10.0,-20.5,4.0:3")
        );
    }

    #[test]
    fn map_numbers_belong_to_their_resource() {
        let vm = Vm::new("postal", Limits::CLIENT, |_| {}).unwrap();
        let shared = Rc::new(RefCell::new(Shared::default()));
        map_numbers(&vm, &shared, true).unwrap();
        let on = |owner: &str| shared.borrow().map_numbers.count(owner);
        // A failed start takes off what it put up.
        vm.load(
            "first",
            r#"assert(map.numbers({{x=1, y=2, number=3012}, {x=9, y=2, number=3013}}, {label="Postal"}))"#,
        )
        .unwrap();
        assert!(vm.load("second", "error('bad')").is_err());
        assert_eq!(on("postal"), 2);
        shared.borrow_mut().release_failed_start("postal");
        assert_eq!(on("postal"), 0);
        // A wrong list changes nothing; nil takes them off.
        vm.load("third", r#"assert(map.numbers({{x=1, y=2, number="0042"}}))"#).unwrap();
        assert!(vm.load("fourth", r#"map.numbers({{x=1, y=2, number="B12"}})"#).is_err());
        assert_eq!(on("postal"), 1);
        vm.load("fifth", "assert(map.numbers(nil))").unwrap();
        assert_eq!(on("postal"), 0);
        // A build that can't draw them says so.
        let old = Vm::new("old", Limits::CLIENT, |_| {}).unwrap();
        map_numbers(&old, &shared, false).unwrap();
        old.load("first", "assert(map.numbers({{x=1, y=2, number=1}}) == false)").unwrap();
        assert_eq!(on("old"), 0);
    }

    #[test]
    fn map_marks_without_the_natives_keep_nothing() {
        let vm = Vm::new("taxi", Limits::CLIENT, |_| {}).unwrap();
        let shared = Rc::new(RefCell::new(Shared::default()));
        map_marks(&vm, &shared, false).unwrap();
        vm.load(
            "first",
            r#"assert(map.marks({{x=1, y=2, z=3, kind="next"}}) == false)"#,
        )
        .unwrap();
        assert!(shared.borrow().map_marks.is_empty());
    }

    /// One resource gets its share of the map's 500 marks, 100 unless the
    /// server raised it; more raises, keeps the last list and is logged once.
    #[test]
    fn map_marks_keep_to_the_resources_share() {
        let vm = Vm::new("cams", Limits::CLIENT, |_| {}).unwrap();
        let shared = Rc::new(RefCell::new(Shared::default()));
        map_marks(&vm, &shared, true).unwrap();
        vm.load("lib", r#"function cams(n)
            local list = {}
            for i = 1, n do list[i] = {x=i, y=2, z=3, kind="place", label="Cam"} end
            return pcall(map.marks, list)
        end"#).unwrap();
        let count = |sh: &Rc<RefCell<Shared>>| sh.borrow().map_marks.get("cams").map_or(0, Vec::len);
        vm.load("a", "assert(cams(100))").unwrap();
        assert_eq!(count(&shared), 100);
        vm.load("b", r#"local ok, e = cams(101); assert(not ok and tostring(e):find("at most 100 map marks"), e)"#).unwrap();
        vm.load("c", "assert(not cams(150))").unwrap();
        assert_eq!(count(&shared), 100, "the last list stays");
        assert_eq!(shared.borrow_mut().marks_refused.take().len(), 1, "logged once");
        // A server with map_marks_per_resource = 450.
        let world = larp_net::proto::World { map_marks_each: Some(450), ..Default::default() };
        shared.borrow_mut().view = Some(std::sync::Arc::new(larp_net::View { world: Some((world, std::time::Instant::now())), ..Default::default() }));
        vm.load("d", "assert(cams(450))").unwrap();
        assert_eq!(count(&shared), 450);
        // 50 are left for every other resource.
        let other = Vm::new("shops", Limits::CLIENT, |_| {}).unwrap();
        map_marks(&other, &shared, true).unwrap();
        other.load("a", r#"local ok, e = pcall(map.marks, {{x=1,y=2,z=3,kind="place"}}); assert(ok, e)"#).unwrap();
        assert!(shared.borrow_mut().marks_refused.take().is_empty());
        assert_eq!(crate::race::merged(&shared.borrow().map_marks).len(), 451);
    }

    fn marker_vm(name: &str, shared: &Rc<RefCell<Shared>>, supported: bool) -> Vm {
        let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
        super::ground_markers(&vm, shared, supported).unwrap();
        vm
    }

    fn fails(vm: &Vm, code: &str) -> String {
        vm.load("t", code).expect_err(code)
    }

    #[test]
    fn markers_take_a_text_or_a_whole_number_as_an_id_per_resource() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let (shop, job) = (
            marker_vm("shop", &shared, true),
            marker_vm("job", &shared, true),
        );
        for vm in [&shop, &job] {
            vm.load(
                "a",
                r#"assert(marker.set("shop", {x=1, y=2, z=3}) == true)"#,
            )
            .unwrap();
            vm.load("b", "assert(marker.set(7, {x=1, y=2, z=3}))")
                .unwrap();
            vm.load("c", "assert(marker.set(7.0, {x=1, y=2, z=3}))")
                .unwrap();
        }
        // Two resources use "shop" and 7 without meeting: 2 ids each.
        let s = shared.borrow();
        assert_eq!(
            (
                s.markers.len(),
                s.markers.count("shop"),
                s.markers.count("job")
            ),
            (4, 2, 2)
        );
        drop(s);
        shop.load(
            "d",
            r#"assert(marker.clear("shop") == true and marker.clear("shop") == false)"#,
        )
        .unwrap();
        assert_eq!(
            (
                shared.borrow().markers.count("shop"),
                shared.borrow().markers.count("job")
            ),
            (1, 2)
        );
    }

    #[test]
    fn a_bad_marker_id_or_value_raises_and_keeps_nothing() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = marker_vm("shop", &shared, true);
        let long = "x".repeat(33);
        for id in [
            "\"\"",
            &format!("\"{long}\""),
            "1.5",
            "0/0",
            "true",
            "{}",
            "nil",
            "1e300",
        ] {
            let e = fails(&vm, &format!("marker.set({id}, {{x=1, y=2, z=3}})"));
            assert!(
                e.contains("marker.set: id is a text of 1 to 32 bytes or a whole number"),
                "{id}: {e}"
            );
            let e = fails(&vm, &format!("marker.clear({id})"));
            assert!(e.contains("marker.clear: id is a text"), "{id}: {e}");
        }
        for (t, want) in [
            ("{y=2, z=3}", "x, y and z are numbers"),
            ("{x=1, y=2, z='a'}", "expected number"),
            ("{x=0/0, y=2, z=3}", "within"),
            ("{x=1e9, y=2, z=3}", "within"),
            ("{x=1, y=2, z=3, kind='ring'}", "kind is"),
            ("{x=1, y=2, z=3, kind=1}", "kind is"),
            ("{x=1, y=2, z=3, colour='bad colour!'}", "colour is"),
            ("{x=1, y=2, z=3, colour=true}", "colour is"),
            ("{x=1, y=2, z=3, scale=0}", "scale is a number"),
            ("{x=1, y=2, z=3, scale=11}", "scale is a number"),
            ("{x=1, y=2, z=3, scale='big'}", "expected number"),
        ] {
            let e = fails(&vm, &format!("marker.set('a', {t})"));
            assert!(e.contains(want), "{t}: {e}");
        }
        assert!(
            vm.load("t", "marker.set('a')").is_err(),
            "a table is needed"
        );
        assert_eq!(shared.borrow().markers.len(), 0);
    }

    #[test]
    fn marker_kinds_and_colours_are_the_checked_words() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = marker_vm("shop", &shared, true);
        vm.load(
            "t",
            r#"
            for _, k in {"cylinder", "chevron"} do
                for _, c in {"red", "blue", "green", "yellow", "white"} do
                    assert(marker.set(k .. c, {x=1, y=2, z=3, kind=k, colour=c, scale=2}))
                end
            end
            assert(marker.set("plain", {x=1, y=2, z=3}))
            "#,
        )
        .unwrap();
        assert_eq!(shared.borrow().markers.len(), 11);
    }

    #[test]
    fn marker_limits_raise_at_the_33rd_for_a_resource_and_the_129th_in_all() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = marker_vm("shop", &shared, true);
        vm.load(
            "t",
            "for i = 1, 32 do assert(marker.set(i, {x=i, y=0, z=0})) end",
        )
        .unwrap();
        let e = fails(&vm, "marker.set(33, {x=1, y=0, z=0})");
        assert!(e.contains("at most 32 markers per resource"), "{e}");
        vm.load("t", "assert(marker.set(1, {x=9, y=0, z=0}))")
            .expect("a set one still changes");
        for r in ["a", "b", "c"] {
            marker_vm(r, &shared, true)
                .load(
                    "t",
                    "for i = 1, 32 do assert(marker.set(i, {x=i, y=0, z=0})) end",
                )
                .unwrap();
        }
        assert_eq!(shared.borrow().markers.len(), 128);
        let e = fails(
            &marker_vm("d", &shared, true),
            "marker.set('x', {x=1, y=0, z=0})",
        );
        assert!(e.contains("at most 128 markers in all"), "{e}");
    }

    #[test]
    fn without_the_natives_markers_return_false_and_keep_nothing() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = marker_vm("shop", &shared, false);
        vm.load("t", "assert(marker.set('a', {x=1, y=2, z=3}) == false)")
            .unwrap();
        assert!(
            vm.load("t", "marker.set('a', {x=1, y=2, z='no'})").is_err(),
            "still checked"
        );
        assert_eq!(shared.borrow().markers.len(), 0);
    }

    #[test]
    fn a_failed_start_takes_its_ground_markers_off_and_leaves_the_others() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let (taxi, bus) = (
            marker_vm("taxi", &shared, true),
            marker_vm("bus", &shared, true),
        );
        bus.load("t", "assert(marker.set('stop', {x=1, y=2, z=3}))")
            .unwrap();
        taxi.load("first", "assert(marker.set('fare', {x=1, y=2, z=3}))")
            .unwrap();
        assert!(taxi.load("second", "error('bad')").is_err());
        assert_eq!(shared.borrow().markers.count("taxi"), 1);
        shared.borrow_mut().release_failed_start("taxi");
        let s = shared.borrow();
        assert_eq!((s.markers.count("taxi"), s.markers.count("bus")), (0, 1));
    }

    #[test]
    fn a_changed_word_or_a_new_id_is_read_again_however_many_strings_went_before() {
        use crate::world_markers::{Colour, IdRef, Shape};
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = marker_vm("shop", &shared, true);
        vm.load(
            "t",
            r#"
            marker.set("a", {x=1, y=2, z=3, kind="chevron", colour="blue"})
            -- Far more ids and words than the memory of strings holds.
            for i = 1, 200 do
                local id = "n" .. i
                marker.set(id, {x=i, y=0, z=0, kind="chevron", colour="yellow"})
                marker.clear(id)
            end
            marker.set("a", {x=1, y=2, z=3, kind="cylinder", colour="white"})
            marker.set("b", {x=1, y=2, z=3, kind="chevron", colour="green"})
            "#,
        )
        .unwrap();
        let s = shared.borrow();
        let (a, b) = (
            s.markers.spec("shop", IdRef::Name("a")),
            s.markers.spec("shop", IdRef::Name("b")),
        );
        assert_eq!(
            a.map(|a| (a.shape, a.colour)),
            Some((Shape::Cylinder, Colour::White))
        );
        assert_eq!(
            b.map(|b| (b.shape, b.colour)),
            Some((Shape::Chevron, Colour::Green))
        );
        assert_eq!(s.markers.len(), 2);
    }

    #[test]
    fn a_table_that_calls_marker_set_while_it_is_read_does_no_harm() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = marker_vm("shop", &shared, true);
        vm.load(
            "t",
            r#"
            local spot = setmetatable({x = 1, y = 2, z = 3}, {__index = function(_, key)
                if key == "kind" then marker.set("inner", {x = 4, y = 5, z = 6, kind = "chevron"}) end
                if key == "colour" then marker.clear("inner") marker.set(7, {x = 7, y = 7, z = 7}) end
            end})
            for _ = 1, 3 do
                assert(marker.set("outer", spot))
            end
            "#,
        )
        .unwrap();
        let s = shared.borrow();
        assert_eq!(s.markers.len(), 2, "outer and 7");
    }

    #[test]
    fn a_word_that_was_refused_is_refused_again() {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = marker_vm("shop", &shared, true);
        for _ in 0..3 {
            let e = fails(&vm, "marker.set('a', {x=1, y=2, z=3, colour='bad colour!'})");
            assert!(e.contains("colour is"), "{e}");
            let e = fails(&vm, "marker.set('', {x=1, y=2, z=3})");
            assert!(e.contains("id is a text"), "{e}");
        }
        assert_eq!(shared.borrow().markers.len(), 0);
    }

    #[test]
    fn a_script_calling_marker_set_every_frame_keeps_no_memory() {
        use mlua::Function;
        let shared = Rc::new(RefCell::new(Shared::default()));
        let vm = marker_vm("shop", &shared, true);
        // As a script calls it: from Lua, the same table and ids every time.
        vm.load(
            "t",
            r#"
            local spot = {x = 1.5, y = 2.5, z = 3.5, kind = "chevron", colour = "blue", scale = 2}
            function marker.every_frame(n)
                for _ = 1, n do
                    marker.set("door", spot)
                    marker.set(7, spot)
                end
            end
            "#,
        )
        .unwrap();
        let run: Function = vm.api("marker").get("every_frame").unwrap();
        let lua = vm.lua();
        run.call::<()>(2).unwrap();
        lua.gc_collect().unwrap();
        lua.gc_collect().unwrap();
        let before = lua.used_memory();
        run.call::<()>(50_000).unwrap();
        lua.gc_collect().unwrap();
        lua.gc_collect().unwrap();
        let grown = lua.used_memory().saturating_sub(before);
        assert!(grown < 4096, "100000 calls left {grown} bytes behind");
        assert_eq!(shared.borrow().markers.len(), 2);
    }

    #[test]
    fn failed_start_respects_releases_and_later_success() {
        let (vm, shared) = editor();
        vm.load("handlers", r#"
            input.capture(true)
            on("resource_started", function()
                input.capture(false); input.text(true); error("bad")
            end)
            on("resource_started", function() input.text(true) end)
        "#).unwrap();
        assert_eq!(run_started(&shared, &vm).len(), 1);
        let s = shared.borrow();
        assert!(s.text.contains_key("editor"));
        assert!(s.capture.is_empty());
    }

    #[test]
    fn a_release_then_reacquire_is_a_new_claim() {
        let (vm, shared) = editor();
        vm.load("handlers", r#"
            input.capture(true)
            input.text(true)
            on("resource_started", function()
                input.capture(false); input.capture(true)
                input.text(true); error("bad")
            end)
        "#).unwrap();
        assert_eq!(run_started(&shared, &vm).len(), 1);
        let s = shared.borrow();
        assert!(s.text.contains_key("editor"), "a repeated claim is not new");
        assert!(s.capture.is_empty());
    }

    #[test]
    fn a_dead_page_loses_its_claims_but_not_a_native_editor() {
        let (vm, shared) = editor();
        vm.enable_nui_callbacks().unwrap();
        vm.load("page", r#"
            input.capture(true)
            RegisterNUICallback("edit", function(_, cb)
                input.capture(true); input.text(true); cb({})
            end)
        "#).unwrap();
        from_page(&shared, vm.name(), Some(7), || {
            vm.dispatch_nui("edit", &Json::Null, |_| {}).unwrap();
        });
        let mut s = shared.borrow_mut();
        assert!(s.callback.is_none());
        s.expire_pages(|_| Some(7));
        assert_eq!(s.text["editor"].page, Some(7));
        s.typed.push('a');
        s.expire_pages(|_| None);
        assert!(s.text.is_empty() && s.typed.is_empty());
        assert_eq!(s.capture["editor"].page, None);
    }

    #[test]
    fn forced_release_needs_no_close_callback_or_unmount() {
        let (vm, shared) = editor();
        from_page(&shared, vm.name(), Some(1), || {
            vm.load("open", "input.text(true); input.capture(true)").unwrap();
        });
        let mut s = shared.borrow_mut();
        s.typed.push('a');
        s.capture.insert("native".into(), Default::default());
        s.text.insert("other".into(), super::Claim { page: Some(2), epoch: 0 });
        let mounted = |owner: &str| Some(if owner == "editor" { 3 } else { 2 });
        s.expire_pages(mounted);
        assert!(!s.capture.contains_key("editor") && !s.text.contains_key("editor"));
        assert!(s.capture.contains_key("native") && s.text.contains_key("other"));
        s.release_input("native");
        s.release_input("other");
        s.expire_pages(mounted);
        assert!(!s.holds_input());
        drop(s);
        from_page(&shared, vm.name(), Some(3), || {
            vm.load("reopen", "input.text(true)").unwrap();
        });
        assert_eq!(shared.borrow().text["editor"].page, Some(3));
    }

    #[test]
    fn a_new_page_claim_can_arrive_before_the_release_sweep() {
        let (vm, shared) = editor();
        for generation in [1, 3] {
            from_page(&shared, vm.name(), Some(generation), || {
                vm.load("edit", "input.text(true)").unwrap();
            });
        }
        let mut s = shared.borrow_mut();
        s.expire_pages(|_| Some(3));
        assert_eq!(s.text["editor"].page, Some(3));
    }

    #[test]
    fn a_replacement_page_does_not_inherit_either_claim() {
        let (vm, shared) = editor();
        from_page(&shared, vm.name(), Some(7), || {
            vm.load("open", "input.text(true); input.capture(true)").unwrap();
        });
        let mut s = shared.borrow_mut();
        assert!(s.holds_input());
        s.expire_pages(|_| Some(8));
        assert!(!s.holds_input());
    }

    #[test]
    fn text_alone_holds_the_keys_until_typing_ends() {
        let mut s = Shared::default();
        assert!(!s.holds_input());
        s.text.insert("editor".into(), Default::default());
        assert!(s.holds_input());
        s.capture.insert("editor".into(), Default::default());
        s.capture.remove("editor");
        assert!(s.holds_input(), "ending explicit capture does not end text");
        s.text.remove("editor");
        assert!(!s.holds_input());
    }

    #[test]
    fn failed_or_stopped_owner_releases_only_its_own_claims() {
        let mut s = Shared::default();
        s.capture.insert("menu".into(), Default::default());
        s.capture.insert("editor".into(), Default::default());
        s.text.insert("editor".into(), Default::default());
        s.release_input("editor");
        assert!(s.text.is_empty());
        assert!(s.holds_input(), "the other menu still holds the keys");
        s.release_input("menu");
        assert!(!s.holds_input());
    }

    #[test]
    fn focus_is_disabled_until_every_resource_releases_it() {
        let (vm, shared) = editor();
        let other = Vm::new("round", Limits::CLIENT, |_| {}).unwrap();
        input_claims(&other, &shared).unwrap();
        assert!(shared.borrow().focus_disabled.is_empty());
        vm.load(
            "hold",
            "input.disable_focus(true); input.disable_focus(true)",
        )
        .unwrap();
        other.load("hold", "input.disable_focus(true)").unwrap();
        assert_eq!(shared.borrow().focus_disabled.len(), 2);
        vm.load("release", "input.disable_focus(false)").unwrap();
        assert!(shared.borrow().focus_disabled.contains("round"));
        shared.borrow_mut().release_input("round");
        assert!(shared.borrow().focus_disabled.is_empty());
    }

    /// `input.hide_pad` keeps buttons per resource until given back or the
    /// resource stops; an unknown name raises.
    #[test]
    fn hidden_pad_buttons_are_the_resources_until_it_stops() {
        let (vm, shared) = editor();
        vm.load("hide", "input.hide_pad('up', true); input.hide_pad('A', true)").unwrap();
        assert_eq!(shared.borrow().pad_hidden.get("editor"), Some(&(0x0040 | 0x0004)));
        vm.load("give", "input.hide_pad('a', false)").unwrap();
        assert_eq!(shared.borrow().pad_hidden.get("editor"), Some(&0x0040));
        vm.load("menu", "input.hide_pad('menu', true)").unwrap();
        assert_eq!(shared.borrow().pad_hidden.get("editor"), Some(&(0x0040 | 0x0001)));
        assert!(vm.load("bad", "input.hide_pad('guide', true)").is_err());
        shared.borrow_mut().release_input("editor");
        assert!(shared.borrow().pad_hidden.is_empty());
    }

    /// The press waits for the page that asked to be gone, lasts a moment and
    /// doesn't wait for ever.
    #[test]
    fn the_pause_press_waits_then_ends() {
        let t = std::time::Instant::now();
        let at = |ms| t + std::time::Duration::from_millis(ms);
        let held = super::PausePress::HELD;
        let mut p = super::PausePress { button: 1, held, asked: t, began: None };
        assert_eq!(p.step(at(10), true), Some(false), "a page still holds the input");
        assert_eq!(p.step(at(400), false), Some(true));
        assert_eq!(p.step(at(500), true), Some(true));
        assert_eq!(p.step(at(560), false), None);
        assert_eq!(super::PausePress { button: 1, held, asked: t, began: None }.step(at(3000), true), None);
        let (vm, shared) = editor();
        vm.load("open", "assert(input.open_pause_menu()); assert(QuitGame() == false)").unwrap();
        assert_eq!(shared.borrow().pause_press.unwrap().button, 0x0001);
        vm.load("map", "assert(input.tap_pad('view', 9000)); assert(input.overlay() == nil)").unwrap();
        let p = shared.borrow().pause_press.unwrap();
        assert_eq!((p.button, p.held.as_millis()), (0x0002, 1500));
        assert!(vm.load("bad", "input.tap_pad('a')").is_err(), "only what opens and leaves the game's menus");
    }

    /// `NetworkConcealPlayer` keeps one wish per player id for the resource that
    /// asked, and refuses past its limit or a bad id.
    #[test]
    fn concealing_a_player_is_the_resources_until_it_stops() {
        let _turn = crate::player_hide::OWN_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let (vm, _) = editor();
        super::conceal_api(&vm).unwrap();
        vm.load("hide", "for _ = 1, 1000 do NetworkConcealPlayer(4_000_000_005, true) end").unwrap();
        assert!(crate::player_hide::wanted(4_000_000_005));
        assert!(vm.load("bad", "NetworkConcealPlayer(-1, true)").is_err());
        assert!(vm.load("bad2", "NetworkConcealPlayer('x', true)").is_err());
        vm.load("show", "NetworkConcealPlayer(4_000_000_005, false)").unwrap();
        assert!(!crate::player_hide::wanted(4_000_000_005));
        vm.load("again", "NetworkConcealPlayer(4_000_000_005, true)").unwrap();
        crate::player_hide::release("editor");
        assert!(!crate::player_hide::wanted(4_000_000_005));
    }

    #[test]
    fn the_gameplay_switch_filter_keeps_resource_masks_on_release() {
        use super::{PAD_RIGHT, hidden_pad_mask};
        let mut shared = Shared::default();
        shared.pad_hidden.insert("editor".into(), 0x0040);
        assert_eq!(hidden_pad_mask(&shared, true), 0x0040 | PAD_RIGHT);
        assert_eq!(hidden_pad_mask(&shared, false), 0x0040);
        shared.release_input("editor");
        assert_eq!(hidden_pad_mask(&shared, false), 0);
    }

    /// With the Windows title hook nothing changes: it keeps the buttons and
    /// no control action is disabled.
    #[test]
    fn the_title_hook_keeps_the_pad_and_no_action_is_disabled() {
        use super::pad_buttons_by_actions;
        assert_eq!(pad_buttons_by_actions(true, 0x0040 | 0x0200, 0x0040, true), 0);
        assert!(crate::control_actions::pad_actions(pad_buttons_by_actions(true, !0, !0, true)).is_empty());
    }

    /// Without it (Linux), the D-pad's game actions, the phone among them, are
    /// disabled while a menu holds the pad, for a shortcut's button and for
    /// hidden buttons; nothing is while none of that is so.
    #[test]
    fn without_the_title_hook_the_dpad_actions_are_disabled_while_held() {
        use super::pad_buttons_by_actions;
        use crate::control_actions::{DPAD_BUTTONS, action, pad_actions};
        let phone = action("INPUT_PHONE").unwrap();
        assert_eq!(pad_buttons_by_actions(false, 0, 0, true), DPAD_BUTTONS);
        assert!(pad_actions(pad_buttons_by_actions(false, 0, 0, true)).contains(&phone));
        let rb_up = pad_buttons_by_actions(false, 0, 0x0040, false);
        assert_eq!(rb_up, 0x0040, "RB + Up: only Up's actions");
        assert!(pad_actions(rb_up).contains(&phone));
        assert_eq!(pad_buttons_by_actions(false, 0x0200 | 0x0004, 0, false), 0x0200, "A is not a D-pad button");
        assert_eq!(pad_buttons_by_actions(false, 0, 0, false), 0);
        assert!(pad_actions(pad_buttons_by_actions(false, 0, 0, false)).is_empty());
    }

    /// `input.block` keeps actions per resource until given back or the
    /// resource stops (or fails to start); an unknown name raises and
    /// changes nothing.
    #[test]
    fn blocked_controls_are_the_resources_until_it_stops() {
        let (vm, shared) = editor();
        let attack = crate::control_actions::action("attack").unwrap();
        vm.load("block", "input.block('attack', true); input.block('Aim', true); input.block('aim', true)").unwrap();
        assert_eq!(shared.borrow().blocked.get("editor").map(|b| b.len()), Some(2));
        vm.load("give", "input.block('aim', false)").unwrap();
        assert_eq!(shared.borrow().blocked.get("editor").unwrap().iter().copied().collect::<Vec<_>>(), vec![attack]);
        assert!(vm.load("bad", "input.block('menu', true)").is_err());
        assert!(shared.borrow().blocked.get("editor").unwrap().contains(&attack), "a refused name changes nothing");
        shared.borrow_mut().release_input("editor");
        assert!(shared.borrow().blocked.is_empty());
        // Giving back what was never taken leaves nothing behind.
        vm.load("none", "input.block('jump', false)").unwrap();
        assert!(shared.borrow().blocked.is_empty());
    }

    /// `controls_only` is a hold of its own: it never hides the keys
    /// (`holds_input` stays false, so the chat, push to talk and Esc keep
    /// them), and the full capture and it never end each other.
    #[test]
    fn controls_only_is_its_own_hold_that_hides_no_key() {
        let (vm, shared) = editor();
        let look = crate::control_actions::action("INPUT_LOOK_LR").unwrap();
        let jump = crate::control_actions::action("jump").unwrap();
        vm.load("hold", "input.capture(true, { controls_only = true, allow = { 'INPUT_LOOK_LR', 'Jump', 'jump' } })").unwrap();
        assert!(!shared.borrow().holds_input(), "no key is hidden");
        assert_eq!(shared.borrow().controls_let_through(), Some(std::collections::BTreeSet::from([look, jump])));
        vm.load("full", "input.capture(true); input.capture(false)").unwrap();
        assert!(!shared.borrow().holds_input());
        assert!(shared.borrow().controls_let_through().is_some(), "plain capture(false) leaves it");
        vm.load("again", "input.capture(true, { controls_only = true })").unwrap();
        assert_eq!(shared.borrow().controls_let_through(), Some(std::collections::BTreeSet::new()), "asking again replaces allow");
        vm.load("full", "input.capture(true); input.capture(false, { controls_only = true })").unwrap();
        assert!(shared.borrow().controls_let_through().is_none());
        assert!(shared.borrow().holds_input(), "giving controls_only back leaves the full capture");
        vm.load("off", "input.capture(false)").unwrap();
        vm.load("hold", "input.capture(true, { controls_only = true, allow = { 1234 } })").unwrap();
        shared.borrow_mut().release_input("editor");
        assert!(shared.borrow().controls_let_through().is_none(), "stopping the resource ends it");
    }

    #[test]
    fn controls_only_refuses_bad_allows_and_changes_nothing() {
        use crate::control_actions::PER_RESOURCE as PER;
        let (vm, shared) = editor();
        assert!(vm.load("name", "input.capture(true, { controls_only = true, allow = { 'menu' } })").is_err());
        assert!(vm.load("zero", "input.capture(true, { controls_only = true, allow = { 0 } })").is_err());
        assert!(vm.load("many", &format!("local t = {{}} for i = 1, {} do t[i] = i end input.capture(true, {{ controls_only = true, allow = t }})", PER + 1)).is_err());
        assert!(vm.load("lone", "input.capture(true, { allow = { 'jump' } })").is_err(), "allow needs controls_only");
        assert!(shared.borrow().controls_let_through().is_none());
        assert!(!shared.borrow().holds_input());
        vm.load("most", &format!("local t = {{}} for i = 1, {PER} do t[i] = i end input.capture(true, {{ controls_only = true, allow = t }})")).unwrap();
        assert_eq!(shared.borrow().controls_let_through().map(|a| a.len()), Some(PER));
    }

    /// Only what every holder allows gets through: one resource never
    /// frees a control another keeps off.
    #[test]
    fn controls_only_lets_through_what_every_holder_allows() {
        let (vm, shared) = editor();
        let other = Vm::new("other", Limits::CLIENT, |_| {}).unwrap();
        input_claims(&other, &shared).unwrap();
        let id = |n: &str| crate::control_actions::action(n).unwrap();
        vm.load("a", "input.capture(true, { controls_only = true, allow = { 'INPUT_LOOK_LR', 'INPUT_LOOK_UD' } })").unwrap();
        other.load("b", "input.capture(true, { controls_only = true, allow = { 'INPUT_LOOK_LR', 'jump' } })").unwrap();
        assert_eq!(shared.borrow().controls_let_through(), Some(std::collections::BTreeSet::from([id("INPUT_LOOK_LR")])));
        other.load("b", "input.capture(false, { controls_only = true })").unwrap();
        assert_eq!(shared.borrow().controls_let_through(), Some(std::collections::BTreeSet::from([id("INPUT_LOOK_LR"), id("INPUT_LOOK_UD")])));
    }

    /// A block of the camera's look, by any of its names or FiveM's 1 and 2,
    /// holds the mouse's movement too; other blocks don't.
    #[test]
    fn a_look_block_is_known_by_any_of_its_names() {
        let (vm, shared) = editor();
        vm.load(
            "block",
            "input.block('jump', true); input.block('attack', true)",
        )
        .unwrap();
        assert!(!super::holds_look(&super::blocked_actions(
            &shared.borrow()
        )));
        vm.load("look", "input.block('input_scaled_look_lr', true)")
            .unwrap();
        assert!(super::holds_look(&super::blocked_actions(&shared.borrow())));
        shared.borrow_mut().release_input("editor");
        assert!(!super::holds_look(&super::blocked_actions(
            &shared.borrow()
        )));
        vm.function("", "me", |lua, ()| {
            sixm_script::to_lua(lua, &serde_json::json!({"id": 3}))
        })
        .unwrap();
        for f in ["has_key", "pressed", "down"] {
            vm.function("input", f, |_, _: mlua::Value| Ok(false))
                .unwrap();
        }
        vm.function("input", "overlay_busy", |_, ()| Ok(false))
            .unwrap();
        vm.set("CLIENT", true).unwrap();
        vm.enable_fivem(&sixm_script::fivem::Info::default())
            .unwrap();
        vm.load_fivem("frame", "DisableControlAction(0, 1, true)")
            .unwrap();
        assert!(
            super::holds_look(&super::blocked_actions(&shared.borrow())),
            "FiveM's look left-right"
        );
    }

    #[test]
    fn input_block_accepts_open_names_and_hashes_without_growing_past_its_budget() {
        use crate::control_actions::{ALL, PER_RESOURCE as PER};
        let (vm, shared) = editor();
        vm.load("block", &format!(r#"
            for i = 1, {PER} do input.block(i, true) end
            input.block(1, true)
            assert(not pcall(input.block, {PER} + 1, true))
            input.block(1, false)
            input.block("INPUT_DUCK", true)
        "#)).unwrap();
        let actions = super::blocked_actions(&shared.borrow());
        assert_eq!(actions.len(), PER);
        assert!(actions.contains(&crate::control_actions::action("INPUT_DUCK").unwrap()));
        // Other resources fill the rest of the shared room.
        let mut i = 0;
        while super::blocked_actions(&shared.borrow()).len() + PER <= ALL {
            let other = Vm::new(&format!("other{i}"), Limits::CLIENT, |_| {}).unwrap();
            input_claims(&other, &shared).unwrap();
            other.load("block", &format!("for i = 1, {PER} do input.block({} + i, true) end", (i + 1) * 1000)).unwrap();
            i += 1;
        }
        let left = ALL - super::blocked_actions(&shared.borrow()).len();
        let other = Vm::new("last", Limits::CLIENT, |_| {}).unwrap();
        input_claims(&other, &shared).unwrap();
        other.load("limit", &format!("for i = 1, {left} do input.block(900000 + i, true) end; input.block(2, true); assert(not pcall(input.block, 999, true))")).unwrap();
        assert_eq!(super::blocked_actions(&shared.borrow()).len(), ALL);
    }

    /// FiveM's `SetPlayerControl` against the real block limit: all its
    /// blocks or none. Refused partway, it gives back what it took, keeps
    /// the resource's other blocks, says control is on, and a later call
    /// tries again.
    #[test]
    fn fivem_player_control_takes_all_its_blocks_or_none() {
        let (vm, shared) = editor();
        vm.function("", "me", |lua, ()| sixm_script::to_lua(lua, &serde_json::json!({"id": 3}))).unwrap();
        for f in ["has_key", "pressed", "down"] {
            vm.function("input", f, |_, _: mlua::Value| Ok(false)).unwrap();
        }
        vm.function("input", "overlay_busy", |_, ()| Ok(false)).unwrap();
        vm.set("CLIENT", true).unwrap();
        vm.enable_fivem(&sixm_script::fivem::Info::default()).unwrap();
        let held = |vm: &Vm| shared.borrow().blocked.get(vm.name()).map_or(0, |b| b.len());
        let jump = crate::control_actions::action("jump").unwrap();
        let has_jump = || shared.borrow().blocked.get("editor").is_some_and(|b| b.contains(&jump));
        let off = |vm: &Vm| vm.load_fivem("off", "SetPlayerControl(PlayerId(), false)").unwrap();
        let on = |vm: &Vm| vm.load_fivem("on", "SetPlayerControl(PlayerId(), true)").unwrap();
        let control_on = |vm: &Vm| vm.eval("return IsPlayerControlOn(PlayerId())").unwrap();
        // All but six of the resource's room taken, one of them a control
        // SetPlayerControl locks too: its other seven don't fit, and it
        // takes none.
        use crate::control_actions::PER_RESOURCE as PER;
        vm.load("fill", &format!("input.block('jump', true) for i = 1, {} do input.block(i, true) end", PER - 7)).unwrap();
        off(&vm);
        assert_eq!(held(&vm), PER - 6, "nothing of the refused set is left");
        assert!(has_jump(), "the resource's own jump block stays");
        assert_eq!(control_on(&vm), Json::Bool(true));
        // Room made: the same call takes all eight claims.
        vm.load("free", "for i = 1, 3 do input.block(i, false) end").unwrap();
        off(&vm);
        assert_eq!(held(&vm), PER - 2);
        assert_eq!(control_on(&vm), Json::Bool(false));
        // The script's own jump block ends while control is off (a menu
        // closing): the lock still holds jump.
        vm.load("menu", "input.block('jump', false)").unwrap();
        assert!(has_jump(), "the lock's own claim on jump");
        // A per-frame block of jump that stops doesn't end the lock's.
        vm.load_fivem("frame", "DisableControlAction(0, 22, true)").unwrap();
        assert!(vm.fire("tick", &[]).is_empty());
        assert!(vm.fire("tick", &[]).is_empty());
        assert!(has_jump());
        on(&vm);
        assert!(!has_jump(), "no claim on jump is left");
        assert_eq!(held(&vm), PER - 10, "the resource's other blocks stay");
        // The other order: locked first, then the script blocks jump its own
        // way; control coming back leaves that block, and ending it frees jump.
        off(&vm);
        vm.load("menu", "input.block('jump', true)").unwrap();
        on(&vm);
        assert!(has_jump(), "the script's own claim on jump");
        assert_eq!(held(&vm), PER - 9);
        vm.load("menu", "input.block('jump', false)").unwrap();
        assert!(!has_jump());
    }

    /// A per-frame block refused for room is asked again once there is
    /// room; and two resources blocking the same action each keep theirs.
    #[test]
    fn a_refused_frame_block_is_asked_again_and_resources_keep_their_own() {
        let (vm, shared) = editor();
        vm.function("", "me", |lua, ()| sixm_script::to_lua(lua, &serde_json::json!({"id": 3}))).unwrap();
        for f in ["has_key", "pressed", "down"] {
            vm.function("input", f, |_, _: mlua::Value| Ok(false)).unwrap();
        }
        vm.function("input", "overlay_busy", |_, ()| Ok(false)).unwrap();
        vm.set("CLIENT", true).unwrap();
        vm.enable_fivem(&sixm_script::fivem::Info::default()).unwrap();
        let jump = crate::control_actions::action("jump").unwrap();
        let holds_jump = |who: &str| shared.borrow().blocked.get(who).is_some_and(|b| b.contains(&jump));
        let per = crate::control_actions::PER_RESOURCE;
        vm.load("fill", &format!("for i = 1, {per} do input.block(i, true) end")).unwrap();
        // FiveM's call never raises: the block is refused for room, said
        // once, and asked again on the next call.
        vm.load_fivem("frame", "ok = pcall(DisableControlAction, 0, 22, true)").unwrap();
        assert_eq!(vm.eval("return ok").unwrap(), Json::Bool(true));
        assert!(!holds_jump("editor"));
        vm.load("free", "input.block(1, false)").unwrap();
        vm.load_fivem("frame", "DisableControlAction(0, 22, true)").unwrap();
        assert!(holds_jump("editor"), "taken once there is room");
        // Another resource's own block of jump outlives this one's frame block.
        shared.borrow_mut().blocked.entry("other".into()).or_default().insert(jump);
        assert!(vm.fire("tick", &[]).is_empty());
        assert!(vm.fire("tick", &[]).is_empty());
        assert!(!holds_jump("editor") && holds_jump("other"));
        assert!(super::blocked_actions(&shared.borrow()).contains(&jump));
    }

    /// Claim names are bounded: a resource holds at most
    /// `CLAIMS_PER_RESOURCE` claims, one more on an action it already
    /// blocks is refused before anything is kept, and giving claims back
    /// makes room again without touching the others.
    #[test]
    fn a_resource_holds_a_bounded_number_of_block_claims() {
        let most = crate::control_actions::CLAIMS_PER_RESOURCE;
        let (vm, shared) = editor();
        let claims = |vm: &Vm| shared.borrow().block_claims.get(vm.name()).map_or(0, |a| a.values().map(|c| c.len()).sum::<usize>());
        let jump = crate::control_actions::action("jump").unwrap();
        vm.load("many", &format!("for i = 1, {most} do input.block('jump', true, 'c' .. i) end")).unwrap();
        assert_eq!(claims(&vm), most);
        let next = format!("input.block('jump', true, 'c{}')", most + 1);
        let err = vm.load("one more", &next).unwrap_err().to_string();
        assert!(err.contains("too many block claims"), "{err}");
        assert_eq!(claims(&vm), most, "nothing kept of the refused claim");
        // Giving back is never refused, and frees room for one more.
        assert_eq!(vm.eval("return input.block('jump', false, 'c1')").unwrap(), Json::Bool(true));
        vm.load("again", &next).unwrap();
        assert_eq!(claims(&vm), most);
        // Over and over: taking and giving back the same claim keeps one record.
        let n = most + 1;
        vm.load("churn", &format!("for _ = 1, 100 do input.block('jump', false, 'c{n}') input.block('jump', true, 'c{n}') end")).unwrap();
        assert_eq!(claims(&vm), most);
        // Every claim given back: the action is free and nothing is kept.
        vm.load("all", &format!("for i = 2, {n} do input.block('jump', false, 'c' .. i) end")).unwrap();
        assert_eq!(claims(&vm), 0);
        assert!(shared.borrow().block_claims.get(vm.name()).is_none());
        assert!(!shared.borrow().blocked.get(vm.name()).is_some_and(|b| b.contains(&jump)));
    }

    /// Two resources block apart: one stopping keeps the other's.
    #[test]
    fn one_resource_stopping_keeps_anothers_blocks() {
        let (vm, shared) = editor();
        let other = Vm::new("other", Limits::CLIENT, |_| {}).unwrap();
        input_claims(&other, &shared).unwrap();
        vm.load("a", "input.block('jump', true)").unwrap();
        other.load("b", "input.block('jump', true); input.block('wheel', true)").unwrap();
        shared.borrow_mut().release_failed_start("editor");
        let s = shared.borrow();
        assert!(s.blocked.get("editor").is_none());
        assert_eq!(s.blocked.get("other").map(|b| b.len()), Some(2));
    }

    /// The union of every resource's blocks: an action stays blocked while
    /// any resource still holds it.
    #[test]
    fn the_blocked_actions_are_the_union_of_every_resource() {
        let (vm, shared) = editor();
        let other = Vm::new("other", Limits::CLIENT, |_| {}).unwrap();
        input_claims(&other, &shared).unwrap();
        let id = |n: &str| crate::control_actions::action(n).unwrap();
        assert!(super::blocked_actions(&shared.borrow()).is_empty());
        vm.load("a", "input.block('jump', true); input.block('aim', true)").unwrap();
        other.load("b", "input.block('jump', true); input.block('wheel', true)").unwrap();
        let both: std::collections::BTreeSet<u32> = [id("jump"), id("aim"), id("wheel")].into();
        assert_eq!(super::blocked_actions(&shared.borrow()), both);
        // One lets go of `jump`: the other still has it.
        vm.load("give", "input.block('jump', false)").unwrap();
        assert!(super::blocked_actions(&shared.borrow()).contains(&id("jump")));
        // The one that stops takes only its own.
        shared.borrow_mut().release_input("other");
        assert_eq!(super::blocked_actions(&shared.borrow()), [id("aim")].into());
        shared.borrow_mut().release_input("editor");
        assert!(super::blocked_actions(&shared.borrow()).is_empty());
    }

    /// A host that writes down every native it is asked for and every log
    /// line, per thread (each test runs on its own), and answers as told.
    mod recording_host {
        use larp_mod_api::{Api, CommandFn, RawPad, RawRow, ScriptStartFn, TickFn, VERSION};
        use std::cell::{Cell, RefCell};
        use std::ffi::{c_char, c_void, CStr};

        thread_local! {
            /// `(native hash, argument slots)` in call order.
            pub static CALLS: RefCell<Vec<(u64, Vec<u64>)>> = const { RefCell::new(Vec::new()) };
            pub static LOGS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
            /// Whether the game knows the native.
            pub static KNOWN: Cell<bool> = const { Cell::new(true) };
        }

        pub fn calls() -> Vec<(u64, Vec<u64>)> {
            CALLS.with(|c| std::mem::take(&mut *c.borrow_mut()))
        }
        pub fn logs() -> Vec<String> {
            LOGS.with(|l| std::mem::take(&mut *l.borrow_mut()))
        }

        extern "C" fn invoke(hash: u64, args: *const u64, n: u32, _: *mut u64) -> bool {
            // SAFETY: `Mod::call` passes a slice of `n` slots.
            let slots = if n == 0 { Vec::new() } else { unsafe { std::slice::from_raw_parts(args, n as usize) }.to_vec() };
            CALLS.with(|c| c.borrow_mut().push((hash, slots)));
            KNOWN.with(Cell::get)
        }
        extern "C" fn log(_: *const c_char, text: *const c_char) {
            // SAFETY: `Mod::log` passes a NUL-ended string.
            let text = unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned();
            LOGS.with(|l| l.borrow_mut().push(text));
        }
        extern "C" fn register(_: TickFn, _: *mut c_void) {}
        extern "C" fn key(_: u32) -> bool {
            false
        }
        extern "C" fn exists(_: u64) -> bool {
            false
        }
        extern "C" fn ticks() -> u64 {
            0
        }
        extern "C" fn command(_: *const c_char, _: CommandFn, _: *mut c_void) {}
        extern "C" fn reply(_: *const c_char) {}
        extern "C" fn panel(_: u32, _: u16, _: *const RawRow, _: u32) -> bool {
            false
        }
        extern "C" fn hide(_: u32) {}
        extern "C" fn notify(_: *const c_char, _: u32) {}
        extern "C" fn toggle(_: bool) {}
        extern "C" fn pad(_: *mut RawPad) -> bool {
            false
        }
        extern "C" fn data() -> *const c_char {
            c"".as_ptr()
        }
        extern "C" fn seconds() -> f64 {
            0.0
        }
        extern "C" fn script(_: ScriptStartFn, _: *mut c_void) {}
        extern "C" fn typed(_: *mut u32, _: u32) -> u32 {
            0
        }
        pub static API: Api = Api {
            size: std::mem::size_of::<Api>() as u32,
            version: VERSION,
            log,
            on_tick: register,
            invoke,
            key_pressed: key,
            key_down: key,
            native_exists: exists,
            tick_count: ticks,
            on_command: command,
            reply,
            show_panel: panel,
            hide_panel: hide,
            notify,
            capture_input: toggle,
            pad,
            pad_pressed: key,
            data_dir: data,
            on_unload: register,
            seconds,
            on_script_start: script,
            bare_content: toggle,
            want_text: toggle,
            typed,
        };
    }

    /// What the tick asks the game: `DISABLE_CONTROL_ACTION(0, id, false)`
    /// once per blocked action, nothing when none is blocked, and the log
    /// line once per change.
    #[test]
    fn each_tick_disables_every_blocked_action_once_in_control_group_0() {
        use super::Runtime;
        let m = larp_mod_api::Mod::new(&recording_host::API, "block-tick-test").unwrap();
        let mut rt = Runtime::default();
        let id = |n: &str| crate::control_actions::action(n).unwrap();
        let native = larp_mod_api::natives::DISABLE_CONTROL_ACTION;
        // Nothing blocked: the game is not asked.
        rt.block_controls(&m);
        assert!(recording_host::calls().is_empty());
        assert!(recording_host::logs().is_empty());

        // Two resources, `jump` in both: one call each, control 0, not "related".
        rt.shared.borrow_mut().blocked.insert("a".into(), [id("jump"), id("aim")].into());
        rt.shared.borrow_mut().blocked.insert("b".into(), [id("jump")].into());
        rt.block_controls(&m);
        let mut want = vec![(native, vec![0, u64::from(id("aim")), 0]), (native, vec![0, u64::from(id("jump")), 0])];
        want.sort();
        let mut got = recording_host::calls();
        got.sort();
        assert_eq!(got, want);
        assert_eq!(recording_host::logs(), ["input: game controls kept from the game"]);
        // The next tick asks again (the game forgets at the frame's end) but
        // does not log again.
        rt.block_controls(&m);
        assert_eq!(recording_host::calls().len(), 2);
        assert!(recording_host::logs().is_empty());

        // All given back: no call, and a later block logs again.
        rt.shared.borrow_mut().blocked.clear();
        rt.block_controls(&m);
        assert!(recording_host::calls().is_empty());
        rt.shared.borrow_mut().blocked.insert("a".into(), [id("attack")].into());
        recording_host::KNOWN.with(|k| k.set(false));
        rt.block_controls(&m);
        assert_eq!(recording_host::calls(), [(native, vec![0, u64::from(id("attack")), 0])]);
        assert_eq!(recording_host::logs(), ["input: cannot keep game controls from the game"]);
        rt.block_controls(&m);
        assert!(recording_host::logs().is_empty(), "once per change");
    }

    /// `Runtime::start` reads the game's mode (`story::active`), which is kept
    /// in statics the car tests share: hold their lock, and make the mode be
    /// read again on the way in and out.
    struct ModeTurn(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);
    impl ModeTurn {
        fn take() -> ModeTurn {
            let turn = crate::story::MODE_TEST.lock().unwrap_or_else(|e| e.into_inner());
            crate::story::read_again();
            ModeTurn(turn)
        }
    }
    impl Drop for ModeTurn {
        fn drop(&mut self) {
            crate::story::read_again();
        }
    }

    /// Observe a request after another resource fails, after its own stop,
    /// then after its own start fails. The game never takes a tick here.
    pub(crate) fn claims_at_start<T>(name: &str, script: &str, read: impl Fn() -> T) -> (T, T, T) {
        let _mode = ModeTurn::take();
        let m = larp_mod_api::Mod::new(&recording_host::API, "claims-test").unwrap();
        let mut rt = super::Runtime::default();
        rt.start(&m, ipl_bundle(name, &[("claim.luau", script)]));
        assert!(rt.running.contains_key(name));
        rt.start(
            &m,
            block_bundle("other-claim", "error('unrelated failure')"),
        );
        assert!(!rt.running.contains_key("other-claim"));
        let kept = read();
        rt.stop(&m, name);
        let stopped = read();
        let scripts = [
            ("claim.luau", script),
            ("later.luau", "error('failed after claim')"),
        ];
        rt.start(&m, ipl_bundle(name, &scripts));
        let failed = read();
        assert!(!rt.running.contains_key(name));
        let logs = recording_host::logs();
        assert!(
            logs.iter().any(|l| l.contains("failed after claim")),
            "{logs:?}"
        );
        (kept, stopped, failed)
    }

    fn block_bundle(name: &str, script: &str) -> larp_net::Bundle {
        let files = [("main.luau".to_owned(), script.to_owned())].into();
        larp_net::Bundle::new(name, vec!["main.luau".into()], files)
    }

    /// The wiring, not the sets: a resource started the real way, then
    /// stopped through `Runtime::stop`, leaves nothing blocked, and the next
    /// tick does not ask the game.
    #[test]
    fn stopping_a_resource_ends_its_blocks_and_the_next_tick_asks_nothing() {
        use super::Runtime;
        let _mode = ModeTurn::take();
        let m = larp_mod_api::Mod::new(&recording_host::API, "block-stop-test").unwrap();
        let mut rt = Runtime::default();
        rt.start(&m, block_bundle("block-stop", "input.block('attack', true); input.block('jump', true)"));
        assert!(rt.running.contains_key("block-stop"));
        assert_eq!(rt.shared.borrow().blocked.get("block-stop").map(|b| b.len()), Some(2));
        rt.block_controls(&m);
        assert_eq!(recording_host::calls().len(), 2);
        recording_host::logs();
        rt.stop(&m, "block-stop");
        assert!(rt.shared.borrow().blocked.is_empty());
        rt.block_controls(&m);
        assert!(recording_host::calls().is_empty(), "after the stop the game is not asked");
    }

    /// A script that blocks and then fails to load never runs, so `stop`
    /// never sees it: `start`'s failure path has to give the blocks back.
    #[test]
    fn a_failed_start_ends_its_blocks() {
        use super::Runtime;
        let _mode = ModeTurn::take();
        let m = larp_mod_api::Mod::new(&recording_host::API, "block-fail-test").unwrap();
        let mut rt = Runtime::default();
        // Another resource's block stays through the failure.
        rt.start(&m, block_bundle("block-keeps", "input.block('wheel', true)"));
        rt.start(&m, block_bundle("block-fails", "input.block('attack', true); error('does not load')"));
        assert!(!rt.running.contains_key("block-fails"));
        let s = rt.shared.borrow();
        assert!(s.blocked.get("block-fails").is_none());
        assert_eq!(s.blocked.get("block-keeps").map(|b| b.len()), Some(1));
        drop(s);
        rt.block_controls(&m);
        assert_eq!(recording_host::calls().len(), 1);
        rt.stop(&m, "block-keeps");
        assert!(rt.shared.borrow().blocked.is_empty());
    }

    /// A panel of `text`, as the chat (its lines or box) or the spawn menu
    /// draws on the left.
    fn panel_of(text: &str) -> Panel {
        let mut p = Panel::new(44);
        p.text(text, Tone::Text);
        p
    }

    const LEFT: u32 = Surface::Menu as u32;

    /// The chat and the spawn menu ("peds"), sharing the keys as in the game.
    fn chat_and_menu() -> (Vm, Vm, Rc<RefCell<Shared>>) {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let chat = Vm::new("chat", Limits::CLIENT, |_| {}).unwrap();
        let peds = Vm::new("peds", Limits::CLIENT, |_| {}).unwrap();
        input_claims(&chat, &shared).unwrap();
        input_claims(&peds, &shared).unwrap();
        (chat, peds, shared)
    }

    #[test]
    fn the_spawn_menu_opens_over_the_chats_lines() {
        let (_chat, peds, shared) = chat_and_menu();
        // The chat's lines are up (a message came in): no keys held.
        shared.borrow_mut().put(LEFT, "chat", panel_of("Ann: hi"));
        let mut s = shared.borrow_mut();
        assert_eq!(
            s.settle(LEFT, true),
            Some(Change::Show(panel_of("Ann: hi")))
        );
        drop(s);
        // F3: the spawn menu takes the keys and shows.
        peds.load("open", "input.capture(true)").unwrap();
        let mut s = shared.borrow_mut();
        s.put(LEFT, "peds", panel_of("Spawn"));
        assert_eq!(s.settle(LEFT, true), Some(Change::Show(panel_of("Spawn"))));
        // The next frame the chat draws its lines again. They used to cover
        // the menu, which stayed open unseen and holding the keys (F3 then
        // closed it) until the lines faded: now they wait under it.
        s.put(LEFT, "chat", panel_of("Ann: hi"));
        assert_eq!(s.top(LEFT).map(|(o, _)| o.as_str()), Some("peds"));
        assert_eq!(s.settle(LEFT, false), None);
        assert_eq!(s.settle_all(), vec![]);
        assert!(!s.covered("peds") && s.typist().is_none());
        // The lines fade; then the menu closes and the left empties.
        assert!(s.take(LEFT, "chat"));
        assert_eq!(s.settle(LEFT, false), None);
        drop(s);
        peds.load("close", "input.capture(false)").unwrap();
        let mut s = shared.borrow_mut();
        assert!(s.take(LEFT, "peds"));
        assert_eq!(s.settle(LEFT, false), Some(Change::Hide));
        assert!(!s.take(LEFT, "roster"), "hiding what it never showed");
    }

    #[test]
    fn the_spawn_menu_over_the_chat_box_has_the_keys_until_it_closes() {
        let (chat, peds, shared) = chat_and_menu();
        // The chat box is open: it holds the keys and takes the typing.
        chat.load("open", "input.capture(true); input.text(true)")
            .unwrap();
        shared.borrow_mut().finish_input();
        assert_eq!(shared.borrow().typist(), Some("chat"));
        // F3 (it types nothing, so it reaches the spawn menu): the menu takes
        // the keys over the box, which gets none, and types nothing, meanwhile.
        peds.load("open", "input.capture(true)").unwrap();
        {
            let s = shared.borrow();
            assert!(s.covered("chat") && !s.covered("peds"));
            assert_eq!(s.typist(), None);
            assert!(s.text_switched, "the key that opened it is nobody's text");
        }
        shared.borrow_mut().finish_input();
        // Holding the keys again is no new turn on top.
        peds.load("again", "input.capture(true)").unwrap();
        assert!(shared.borrow().covered("chat"));
        // The menu closes: the box has its keys and its typing back.
        peds.load("close", "input.capture(false)").unwrap();
        let s = shared.borrow();
        assert!(!s.covered("chat"));
        assert_eq!(s.typist(), Some("chat"));
    }

    #[test]
    fn the_chat_box_opened_over_the_spawn_menu_gives_it_back() {
        let (chat, peds, shared) = chat_and_menu();
        peds.load("open", "input.capture(true)").unwrap();
        shared.borrow_mut().put(LEFT, "peds", panel_of("Spawn"));
        // T opens the chat box over it.
        chat.load("open", "input.capture(true); input.text(true)")
            .unwrap();
        let mut s = shared.borrow_mut();
        s.put(LEFT, "chat", panel_of("> "));
        assert_eq!(s.settle(LEFT, true), Some(Change::Show(panel_of("> "))));
        assert!(s.covered("peds") && s.typing("chat"));
        drop(s);
        // Enter sends and closes the box; its lines stay up a while, under
        // the menu, which shows again with its keys.
        chat.load("close", "input.text(false); input.capture(false)")
            .unwrap();
        let mut s = shared.borrow_mut();
        s.put(LEFT, "chat", panel_of("Me: hello"));
        assert_eq!(s.settle(LEFT, false), Some(Change::Show(panel_of("Spawn"))));
        assert!(!s.covered("peds") && s.typist().is_none());
    }
}

/// A preset key as `skin.preset` gives it: up to 8 hex digits, `0x` allowed, not zero.
fn parse_preset(text: &str) -> Option<u32> {
    let digits = text.trim_start_matches("0x");
    if digits.is_empty() || digits.len() > 8 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    u32::from_str_radix(digits, 16).ok().filter(|&k| k != 0)
}

#[cfg(test)]
mod preset_key_tests {
    use super::parse_preset;

    #[test]
    fn takes_what_skin_preset_gives_and_nothing_else() {
        assert_eq!(parse_preset("c3cf4581"), Some(0xc3cf_4581));
        assert_eq!(parse_preset("0xbfbdbc96"), Some(0xbfbd_bc96));
        assert_eq!(parse_preset("7"), Some(7));
        for bad in ["", "0x", "0", "00000000", "123456789", "+1", "c3cf458g", " c3cf4581"] {
            assert_eq!(parse_preset(bad), None, "{bad:?}");
        }
    }
}

fn read_marker(active: Option<i32>, read: impl FnOnce() -> Option<larp_mod_api::Vector3>) -> Option<larp_mod_api::Vector3> {
    if active != Some(1) { return None; }
    read().filter(|p| [p.x, p.y, p.z].iter().all(|v| v.abs() < 100_000.)
        && (p.x != 0. || p.y != 0. || p.z != 0.))
}

#[test]
fn only_read_an_active_marker() {
    use larp_mod_api::Vector3;
    for flag in [None, Some(0), Some(257)] {
        assert!(read_marker(flag, || panic!()).is_none());
    }
    let point = Vector3::new(-1731., -3975.8, 0.38);
    assert_eq!(read_marker(Some(1), || Some(point)), Some(point));
    assert!(read_marker(Some(1), || Some(Vector3::default())).is_none());
    assert!(read_marker(Some(1), || Some(Vector3::new(1., f32::NAN, 0.))).is_none());
}

#[test]
fn waypoint_event_preserves_native_precision() {
    for coordinate in [123.45_f32, -3975.8, 0.38, 0., 99999.99] {
        let original = f64::from(coordinate);
        let mut echo = original;
        for _ in 0..2 {
            let bytes = serde_json::to_vec(&[echo]).unwrap();
            echo = serde_json::from_slice::<Vec<f64>>(&bytes).unwrap()[0];
        }
        assert!((echo - original).abs() <= original.abs() * 1e-12);
        assert_eq!(echo as f32, coordinate);
    }
}

#[cfg(test)]
#[test]
fn each_server_keeps_its_own_resource_values() {
    let data = std::path::Path::new("data");
    let (a, b) = ("A".repeat(64), "b".repeat(64));
    let at_a = kept_file(data, Some(&a), "qb-phone").unwrap();
    let at_b = kept_file(data, Some(&b), "qb-phone").unwrap();
    assert_ne!(at_a, at_b, "a resource of the same name on another server has its own file");
    assert_eq!(at_a, data.join("resources").join("kept").join("a".repeat(64)).join("qb-phone.json"));
    assert_eq!(kept_file(data, Some(&a), "QB-Phone").unwrap(), at_a);
    // Only a plain server and a plain name make a file.
    for server in [None, Some("../x"), Some(&*"a".repeat(63)), Some(&*format!("{}:", "a".repeat(63)))] {
        assert!(kept_file(data, server, "radar").is_err(), "{server:?}");
    }
    for name in ["", "../radar", "a/b", "a.b", "radar:x", &"r".repeat(65)] {
        assert!(kept_file(data, Some(&a), name).is_err(), "{name:?}");
    }
}

#[cfg(test)]
#[test]
fn only_the_oldest_bundles_go_when_they_take_too_much() {
    let dir = std::env::temp_dir().join(format!("sixm-prune-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("kept")).unwrap();
    let start = std::time::SystemTime::now() - std::time::Duration::from_secs(1000);
    let put = |name: String, age: u64| {
        let path = dir.join(name);
        std::fs::write(&path, [0; 100]).unwrap();
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(start - std::time::Duration::from_secs(age)).unwrap();
        path
    };
    let bundle = |c: &str, age| put(format!("{}.json", c.repeat(64)), age);
    // The one just written counts as the newest, whatever the clock says.
    let (written, new, mid, old) = (bundle("d", 900), bundle("a", 1), bundle("b", 2), bundle("c", 3));
    let others = [put("notes.json".into(), 999), put(format!("{}.txt", "e".repeat(64)), 999), put("kept/radar.json".into(), 999)];
    let none = std::collections::HashSet::new();
    prune(&dir, &written, 400, &none);
    assert!([&written, &new, &mid, &old].iter().all(|p| p.exists()), "all of it fits");
    // The oldest is a chosen area's: it stays, and the next oldest goes in its place.
    let chosen: std::collections::HashSet<String> = ["c".repeat(64)].into();
    prune(&dir, &written, 300, &chosen);
    assert!(written.exists() && new.exists() && !mid.exists() && old.exists());
    // Over repeated trips: once it is no longer chosen it may go like any other.
    for _trip in 0..3 {
        prune(&dir, &written, 0, &chosen);
        assert!(old.exists(), "never while chosen");
    }
    assert!(written.exists() && !new.exists() && !mid.exists());
    prune(&dir, &written, 0, &none);
    assert!(written.exists() && !old.exists());
    assert!(others.iter().all(|p| p.exists()), "nothing else is touched");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_group_spot_is_a_slot_and_a_centre() {
    assert_eq!(group_spot("5 1.5 -20 3.25"), Some((5, [1.5, -20.0, 3.25])));
    assert_eq!(group_spot("249 0 0 0"), Some((249, [0.; 3])));
    for bad in ["", "5", "250 1 2 3", "-1 1 2 3", "5 1 2", "5 1 2 3 4", "5 1 NaN 3", "5 1 inf 3"] {
        assert_eq!(group_spot(bad), None, "{bad}");
    }
}

#[test]
fn a_death_tells_the_player_and_the_killer_only_when_named() {
    let rt = Runtime::default();
    let (p, death) = rt.death_args(4, Some(9), 7);
    assert_eq!((p, death), (serde_json::json!({"id": 4, "name": null}), serde_json::json!({"weapon": 7, "killer": 9})));
    let (_, death) = rt.death_args(4, None, 0);
    assert_eq!(death, serde_json::json!({"weapon": 0}));
    assert!(matches!(&death, Json::Object(o) if !o.contains_key("killer")));
}

#[cfg(test)]
mod map_icon_api_tests {
    use super::{map_icon, Limits, Vm};
    use base64::Engine as _;
    use std::collections::BTreeMap;

    #[test]
    fn resource_files_are_required_and_bad_images_fail() {
        let files = BTreeMap::from([
            ("bad.png".into(), "bm90IGEgcG5n".into()),
            ("large.png".into(), "A".repeat(409_601)),
        ]);
        let vm = Vm::new("map-api-validation-test", Limits::CLIENT, |_| {}).unwrap();
        map_icon(&vm, files, true).unwrap();
        vm.load("test", r#"
            local function rejected(path)
                local sprite, why = map.icon("test", path)
                assert(sprite == nil and type(why) == "string")
            end
            rejected("https://example.invalid/icon.png")
            rejected("../icon.png")
            rejected("missing.png")
            rejected("bad.png")
            rejected("large.png")
        "#).unwrap();
    }

    #[test]
    fn declared_png_registers_and_can_be_removed() {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, 2, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.write_header().unwrap().write_image_data(&[255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255]).unwrap();
        }
        let files = BTreeMap::from([("icons/test.png".into(), base64::engine::general_purpose::STANDARD.encode(bytes))]);
        let _turn = crate::map_icons::TEST_TURN.lock().unwrap_or_else(|e| e.into_inner());
        let vm = Vm::new("map-api-register-test", Limits::CLIENT, |_| {}).unwrap();
        map_icon(&vm, files, true).unwrap();
        vm.load("test", r#"
            local icon, why = map.icon("test", "icons/test.png")
            assert(type(icon) == "string" and why == nil)
            assert(map.icon("test", "icons/test.png") == icon)
            assert(map.icon("test", nil) == nil)
        "#).unwrap();
        crate::map_icons::wait_made("map-api-register-test");
        crate::map_icons::release("map-api-register-test");
    }

    #[test]
    fn guarded_example_uses_native_sprite_on_old_clients() {
        let vm = Vm::new("map-api-legacy-test", Limits::CLIENT, |_| {}).unwrap();
        vm.load("old client", r#"
            map = {}
            local icon = map.icon and map.icon("meet", "icons/meet.png")
            assert((icon or "blip_race") == "blip_race")
        "#).unwrap();
    }

    #[test]
    fn unavailable_api_returns_a_reason() {
        let vm = Vm::new("map-api-old-test", Limits::CLIENT, |_| {}).unwrap();
        map_icon(&vm, BTreeMap::new(), false).unwrap();
        vm.load("test", r#"local icon, why = map.icon("test", "test.png"); assert(icon == nil and why)"#).unwrap();
    }
}

/// A resource's own target actions go when it stops, even one whose start
/// failed; another's stay.
#[test]
fn a_resources_target_actions_go_with_it() {
    let mut s = Shared::default();
    let use_car = || crate::target::Action { label: "Lock".into(), distance: 2.0, kind: crate::target::Kind::Car(None) };
    s.targets.borrow_mut().add("shop", use_car()).unwrap();
    let kept = s.targets.borrow_mut().add("crew", use_car()).unwrap();
    s.release_failed_start("shop");
    assert!(!s.targets.borrow().is_empty());
    assert!(s.targets.borrow_mut().remove("crew", kept));
    assert!(s.targets.borrow().is_empty(), "the shop's went");
}

/// NextM: the game's half of the scripts `nextm_trial_scripts_start` kept, started with no game behind them.
#[cfg(all(test, windows))]
mod nextm_trial_tests {
    use larp_mod_api::{Api, Mod};
    use std::ffi::{CStr, c_char};
    extern "C" fn log(_: *const c_char, text: *const c_char) {
        // SAFETY: the text of one line, as the host is given it.
        println!("{}", unsafe { CStr::from_ptr(text) }.to_string_lossy());
    }
    static API: Api = Api { log, ..super::input_tests::bare_host::BARE };

    #[test]
    fn nextm_trial_scripts_start_in_the_game() {
        let Some(dir) = std::env::var_os("NEXTM_TRIAL_OUT").map(std::path::PathBuf::from) else { return };
        let m = Mod::new(&API, "nextm-trial").unwrap();
        let mut rt = super::Runtime::default();
        rt.server = Some("ab".repeat(32));
        let order = std::fs::read_to_string(dir.join("order.txt")).unwrap();
        for name in order.lines() {
            let Ok(text) = std::fs::read(dir.join(format!("{name}.json"))) else { println!("{name}: nothing sent"); continue };
            let v: serde_json::Value = serde_json::from_slice(&text).unwrap();
            let b = larp_net::proto::Bundle::new(name, serde_json::from_value(v["scripts"].clone()).unwrap(), serde_json::from_value(v["files"].clone()).unwrap());
            rt.start(&m, b);
        }
        println!("running {} of {}", rt.running.len(), order.lines().count());
    }
}
