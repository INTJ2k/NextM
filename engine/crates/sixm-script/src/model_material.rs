//! What a named model's picture alpha does: its `material`.
//!
//! A named model wears one picture on one shader. `opaque` (the default) ignores the picture's
//! alpha. `cutout` keeps a texel only where its alpha passes a test at half (tree and bush cards,
//! fences, railings, wires). `blend` mixes the picture over what is behind it by its alpha
//! (decals, glass). Only a pictured model has a material other than `opaque`.
//!
//! The server sends it as an inert extra bundle file per non-opaque model ([`sidecar_for`]), so a
//! game from before materials never looks at it and draws the model opaque, as it always did.
//! A game that knows it reads it ([`read`]) and gives the model's shader the draw bucket of its
//! material (mods/sixm own_models::materials), when that is switched on.

use serde::{Deserialize, Serialize};

/// Inert extra bundle files, one per named model whose material isn't opaque.
pub const SIDECAR_PREFIX: &str = ".sixm-model-materials/";
/// The largest material sidecar a game takes.
pub const MAX_SIDECAR_BYTES: usize = 256;

/// The bundle file holding the material of the model file at `model_path`.
pub fn sidecar_for(model_path: &str) -> String {
    format!("{SIDECAR_PREFIX}{model_path}.json")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Material {
    #[default]
    Opaque,
    /// Alpha test: a texel shows or doesn't.
    Cutout,
    /// Alpha blend: drawn over what is behind it.
    Blend,
}

impl Material {
    pub fn name(self) -> &'static str {
        match self {
            Material::Opaque => "opaque",
            Material::Cutout => "cutout",
            Material::Blend => "blend",
        }
    }
}

/// One model's material, for its own key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sidecar {
    pub key: u64,
    pub material: Material,
}

/// The sidecar the server writes for model `key` (`None` for an opaque model: it has none).
pub fn write(key: u64, material: Material) -> Option<String> {
    (material != Material::Opaque).then(|| serde_json::to_string(&Sidecar { key, material }).expect("plain JSON"))
}

/// A sidecar as a game reads it: checked, and for model `key` only.
pub fn read(text: &str, key: u64) -> Result<Material, String> {
    if text.len() > MAX_SIDECAR_BYTES {
        return Err("material sidecar exceeds its limit".into());
    }
    let s: Sidecar = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if s.key != key {
        return Err("material sidecar isn't for this model".into());
    }
    Ok(s.material)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_models_have_no_sidecar_and_others_round_trip_for_their_key_only() {
        assert_eq!(write(7, Material::Opaque), None);
        let text = write(0x5a5a_0000_0000_0001, Material::Cutout).unwrap();
        assert_eq!(text, format!(r#"{{"key":{},"material":"cutout"}}"#, 0x5a5a_0000_0000_0001u64));
        assert!(text.len() <= MAX_SIDECAR_BYTES);
        assert_eq!(read(&text, 0x5a5a_0000_0000_0001), Ok(Material::Cutout));
        assert!(read(&text, 2).is_err(), "another model's");
        assert_eq!(read(&write(3, Material::Blend).unwrap(), 3), Ok(Material::Blend));
        assert!(read(r#"{"key":3,"material":"glow"}"#, 3).is_err());
        assert!(read(r#"{"key":3,"material":"blend","extra":1}"#, 3).is_err());
        assert!(read(&" ".repeat(MAX_SIDECAR_BYTES + 1), 3).is_err());
        assert_eq!(sidecar_for("models/a.model.json"), ".sixm-model-materials/models/a.model.json.json");
    }

    #[test]
    fn a_named_model_says_its_material_by_name() {
        let m: Material = serde_json::from_str("\"blend\"").unwrap();
        assert_eq!((m, m.name(), Material::default()), (Material::Blend, "blend", Material::Opaque));
    }
}
