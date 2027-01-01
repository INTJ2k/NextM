//! Whether a named model's objects collide: its `solid`.
//!
//! A named model is solid by default: a game gives it collision from its collision mesh, else
//! boxes grown from its shape. `"solid": false` gives it none at all, wherever a map places it:
//! the city converter (tools/ivmap) writes it on the visible models of a sector whose world
//! collision comes in as collision-only tiles, so a model's own collision never doubles or
//! contradicts the tiles (boxes guessed around trees, wires and railings were invisible walls).
//!
//! The server sends it as an inert extra bundle file per such model ([`sidecar_for`]), as it sends
//! materials, so a game from before it never looks at it: there, the model's map rows (the
//! converter places it `"solid": false` too) still keep its objects walk-through. A game that
//! knows it reads it ([`read`]), builds no collision for the model's key and makes its objects
//! walk-through, whatever a map row says.

use serde::{Deserialize, Serialize};

/// Inert extra bundle files, one per named model that isn't solid.
pub const SIDECAR_PREFIX: &str = ".sixm-model-solid/";
/// The largest solid sidecar a game takes.
pub const MAX_SIDECAR_BYTES: usize = 128;

/// The bundle file holding whether the model file at `model_path` is solid.
pub fn sidecar_for(model_path: &str) -> String {
    format!("{SIDECAR_PREFIX}{model_path}.json")
}

/// One model's solidity, for its own key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sidecar {
    pub key: u64,
    pub solid: bool,
}

/// The sidecar the server writes for model `key` (`None` for a solid model: it has none).
pub fn write(key: u64, solid: bool) -> Option<String> {
    (!solid).then(|| serde_json::to_string(&Sidecar { key, solid }).expect("plain JSON"))
}

/// A sidecar as a game reads it: checked, and for model `key` only.
pub fn read(text: &str, key: u64) -> Result<bool, String> {
    if text.len() > MAX_SIDECAR_BYTES {
        return Err("solid sidecar exceeds its limit".into());
    }
    let s: Sidecar = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if s.key != key {
        return Err("solid sidecar isn't for this model".into());
    }
    Ok(s.solid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solid_models_have_no_sidecar_and_walk_through_ones_round_trip_for_their_key_only() {
        assert_eq!(write(7, true), None);
        let key = 0x5a5a_0000_0000_0001u64;
        let text = write(key, false).unwrap();
        assert_eq!(text, format!(r#"{{"key":{key},"solid":false}}"#));
        assert!(text.len() <= MAX_SIDECAR_BYTES);
        assert_eq!(read(&text, key), Ok(false));
        assert!(read(&text, 2).is_err(), "another model's");
        assert_eq!(read(r#"{"key":3,"solid":true}"#, 3), Ok(true));
        assert!(read(r#"{"key":3,"solid":"no"}"#, 3).is_err());
        assert!(read(r#"{"key":3,"solid":false,"extra":1}"#, 3).is_err());
        assert!(read(&" ".repeat(MAX_SIDECAR_BYTES + 1), 3).is_err());
        assert_eq!(sidecar_for("models/a.model.json"), ".sixm-model-solid/models/a.model.json.json");
    }
}
