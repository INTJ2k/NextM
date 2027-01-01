//! Mouths that move with voice: while a player talks, their face plays the
//! game's own talking clips, one after the other, on their copy in every
//! game and on our own ped. Each game already knows who talks (the voice it
//! hears), so nothing new goes over the network.
//!
//! A face clip (`PLAY_FACIAL_ANIM`) lays over the moods the game plays on a
//! face by itself, and ends by itself: when the talking stops, no new clip
//! starts and the face goes back to those moods. Checked in the game on our
//! own ped (story and other characters, female and male) and on a bot's copy.
//! `anim.face` plays a clip on our own ped for scripts.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, natives};

/// `face@face_human@gen_male@moods@layering`: it plays on any human face.
const DICT: u32 = 0x90A9_C8C9;

/// `gm_talking_01_m` to `_03_m`, and how long each runs, as the game's clip
/// records said in the game (3.75, 3.00 and 1.33 s).
const CLIPS: [(u32, Duration); 3] = [
    (0xF8D1_B4EA, Duration::from_millis(3750)),
    (0xB473_84FC, Duration::from_millis(3000)),
    (0x8284_B88E, Duration::from_millis(1330)),
];

/// The next clip starts this long before the one before ends, so the mouth
/// doesn't rest between them.
const EARLY: Duration = Duration::from_millis(100);

/// The most face clips a script plays a second.
const SCRIPT_PER_SECOND: u32 = 10;

const OFF_FILE: &str = "talking-faces-off.txt";

static ON: AtomicBool = AtomicBool::new(true);

/// When each talking face's clip ends, and which one it was.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Playing {
    until: Instant,
    clip: usize,
}

/// The faces playing, by who: a player's id, or `None` for us.
#[derive(Default)]
struct Faces {
    speakers: Vec<Option<u32>>,
    playing: HashMap<Option<u32>, Playing>,
    /// A clip a script asked for on our ped: dictionary and clip.
    asked: Option<(u32, u32, Instant)>,
    /// Script clips this second, and when the second began.
    script: (u32, Option<Instant>),
}

static FACES: Mutex<Option<Faces>> = Mutex::new(None);

impl Faces {
    fn pending(&mut self, now: Instant) -> Option<(u32, u32)> {
        let (dict, clip, asked) = self.asked?;
        if now.saturating_duration_since(asked).as_millis() > crate::anim::LOAD_WITHIN_MS {
            self.asked = None;
            return None;
        }
        Some((dict, clip))
    }
}

/// Which faces start a clip now: each talker whose clip ends within
/// [`EARLY`] (or has none) gets the clip after its last one. Faces that
/// stopped talking are let go.
fn due<K: Copy + Eq + std::hash::Hash>(
    playing: &mut HashMap<K, Playing>,
    talkers: &[K],
    now: Instant,
) -> Vec<(K, usize)> {
    playing.retain(|k, _| talkers.contains(k));
    let mut out = Vec::new();
    for &k in talkers {
        let next = match playing.get(&k) {
            Some(p) if p.until > now + EARLY => continue,
            Some(p) => (p.clip + 1) % CLIPS.len(),
            None => 0,
        };
        playing.insert(
            k,
            Playing {
                until: now + CLIPS[next].1,
                clip: next,
            },
        );
        out.push((k, next));
    }
    out
}

/// Plays a face clip on `ped` once its dictionary is in. False while it loads.
fn play(m: &Mod, ped: Guid, dict: u32, clip: u32) -> bool {
    crate::anim::load(m, dict);
    if !crate::anim::loaded(m, dict) {
        return false;
    }
    m.call(
        natives::PLAY_FACIAL_ANIM,
        &Args::new().guid(ped).hash(clip).hash(dict),
    )
    .is_some()
}

pub(crate) fn new_session() {
    *FACES.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Once a frame: the faces of who talks now.
pub(crate) fn tick(m: &Mod) {
    let Ok(mut guard) = FACES.try_lock() else {
        return;
    };
    let faces = guard.get_or_insert_with(Faces::default);
    let now = Instant::now();
    if let Some((dict, clip)) = faces.pending(now)
        && let Some(me) = larp_mod_api::game::player_ped(m)
        && play(m, me, dict, clip)
    {
        faces.asked = None;
    }
    if !ON.load(Ordering::Relaxed) {
        faces.playing.clear();
        return;
    }
    crate::voice::remote_speakers(&mut faces.speakers, now);
    if crate::voice::talking(None) {
        faces.speakers.push(None);
    }
    for (who, n) in due(&mut faces.playing, &faces.speakers, now) {
        let ped = match who {
            Some(id) => crate::puppets::talking_ped(id),
            None => larp_mod_api::game::player_ped(m),
        };
        // Still loading: asked again next frame.
        if !ped.is_some_and(|ped| play(m, ped, DICT, CLIPS[n].0)) {
            faces.playing.remove(&who);
        }
    }
}

/// `anim.face(dict, clip)`: a face clip on our own ped, by its names.
pub(crate) fn request(dict: &str, clip: &str) -> Result<(), String> {
    let dict = crate::anim::name_hash(dict)
        .ok_or("dictionary: a name of 1 to 200 printable characters")?;
    let clip =
        crate::anim::name_hash(clip).ok_or("clip: a name of 1 to 200 printable characters")?;
    let mut guard = FACES.lock().unwrap_or_else(|e| e.into_inner());
    let faces = guard.get_or_insert_with(Faces::default);
    let now = Instant::now();
    match faces.script {
        (n, Some(at)) if now.duration_since(at) < Duration::from_secs(1) => {
            if n >= SCRIPT_PER_SECOND {
                return Err(format!("at most {SCRIPT_PER_SECOND} face clips a second"));
            }
            faces.script.0 = n + 1;
        }
        _ => faces.script = (1, Some(now)),
    }
    faces.asked = Some((dict, clip, now));
    Ok(())
}

/// Reads the player's setting at load.
pub(crate) fn start(m: &Mod) {
    ON.store(!m.data_dir().join(OFF_FILE).exists(), Ordering::Relaxed);
}

/// `talkface [on|off|status]`.
pub(crate) fn command(m: &Mod, words: &[&str]) -> Result<String, String> {
    let off = m.data_dir().join(OFF_FILE);
    match words {
        [] | ["status"] => Ok(format!(
            "talking faces: {}",
            if ON.load(Ordering::Relaxed) {
                "on"
            } else {
                "off"
            }
        )),
        ["on"] => {
            let _ = std::fs::remove_file(&off);
            ON.store(true, Ordering::Relaxed);
            Ok("talking faces: on".into())
        }
        ["off"] => {
            std::fs::create_dir_all(m.data_dir())
                .and_then(|()| std::fs::write(&off, "off\n"))
                .map_err(|e| format!("could not keep them off: {e}"))?;
            ON.store(false, Ordering::Relaxed);
            Ok("talking faces: off, and kept off".into())
        }
        _ => Err("talkface [on|off|status]".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_talker_gets_the_clips_in_turn_just_before_each_ends() {
        let t = Instant::now();
        let mut p = HashMap::new();
        assert_eq!(due(&mut p, &[7], t), vec![(7, 0)]);
        // While the first runs, nothing new.
        assert!(due(&mut p, &[7], t + Duration::from_millis(3000)).is_empty());
        // Just before its end, the next.
        assert_eq!(
            due(&mut p, &[7], t + Duration::from_millis(3660)),
            vec![(7, 1)]
        );
        let at = t + Duration::from_millis(3660);
        assert_eq!(
            due(&mut p, &[7], at + Duration::from_millis(2950)),
            vec![(7, 2)]
        );
        let at = at + Duration::from_millis(2950);
        assert_eq!(
            due(&mut p, &[7], at + Duration::from_millis(1300)),
            vec![(7, 0)]
        );
    }

    #[test]
    fn who_stops_talking_gets_no_new_clip_and_starts_from_the_first_again() {
        let t = Instant::now();
        let mut p = HashMap::new();
        assert_eq!(due(&mut p, &[1, 2], t), vec![(1, 0), (2, 0)]);
        assert!(
            due(&mut p, &[2], t + Duration::from_millis(4000))
                .iter()
                .all(|(k, _)| *k == 2)
        );
        assert!(!p.contains_key(&1));
        assert_eq!(
            due(&mut p, &[1], t + Duration::from_millis(5000)),
            vec![(1, 0)]
        );
        assert!(!p.contains_key(&2));
    }

    #[test]
    fn an_unavailable_script_clip_does_not_retry_forever() {
        let t = Instant::now();
        let mut faces = Faces {
            asked: Some((1, 2, t)),
            ..Default::default()
        };
        assert_eq!(faces.pending(t), Some((1, 2)));
        let late = t + Duration::from_millis(crate::anim::LOAD_WITHIN_MS as u64 + 1);
        assert_eq!(faces.pending(late), None);
        assert!(faces.asked.is_none());
    }

    #[test]
    fn nobody_talking_plays_nothing() {
        let mut p: HashMap<u32, Playing> = HashMap::new();
        assert!(due(&mut p, &[], Instant::now()).is_empty());
    }
}
