//! Bones as scripts name them, for both sides: the server's `props.attach`
//! and the client's `ped.bone` take the same names. A bone is one of the
//! short names in [`BONES`], any other skeleton bone name (the game's tag is
//! computed from it: [`tag_of`]), or the tag itself.

/// Short names for the bones scripts use most, and the skeleton bone each is.
pub const BONES: [(&str, &str); 8] = [
    ("right_hand", "SKEL_R_Hand"),
    ("left_hand", "SKEL_L_Hand"),
    ("head", "SKEL_Head"),
    ("neck", "SKEL_Neck0"),
    ("chest", "SKEL_Spine4"),
    ("pelvis", "SKEL_Pelvis"),
    ("right_foot", "SKEL_R_Foot"),
    ("left_foot", "SKEL_L_Foot"),
];

/// The game's tag for a skeleton bone name, as the title computes it
/// (title+0x28D4C90): the ELF hash of the name in capitals (title+0x5523250),
/// modulo 0xFE8F, plus 0x170.
pub fn tag_of(name: &str) -> u16 {
    let mut h: u32 = 0;
    for b in name.bytes() {
        h = (h << 4).wrapping_add(u32::from(b.to_ascii_uppercase()));
        let high = h & 0xF000_0000;
        h = (h ^ (high >> 24)) & 0x0FFF_FFFF;
    }
    // Below 0xFE8F + 0x170, so it fits.
    (h % 0xFE8F + 0x170) as u16
}

/// The tag for a bone as a script gives it: a short name, a skeleton bone
/// name, or a tag (0 to 65535).
pub fn bone(name: Option<&str>, number: Option<f64>) -> Result<u16, String> {
    match (name, number) {
        (Some(n), _) => {
            if let Some((_, skel)) = BONES.iter().find(|(short, _)| *short == n) {
                return Ok(tag_of(skel));
            }
            if n.is_empty()
                || n.len() > 64
                || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return Err(
                    "a bone is a name (letters, digits and _, up to 64) or a tag from 0 to 65535"
                        .into(),
                );
            }
            Ok(tag_of(n))
        }
        (None, Some(t)) if t.fract() == 0. && (0. ..=65535.).contains(&t) => Ok(t as u16),
        _ => Err(
            "a bone is a name (letters, digits and _, up to 64) or a tag from 0 to 65535".into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_the_games() {
        // Tags this title resolves (natives/ours.json: the head) or that its
        // code names (SKEL_R_HAND...), as RDR2 numbers them.
        assert_eq!(tag_of("SKEL_Head"), 21030);
        assert_eq!(tag_of("SKEL_R_Hand"), 22798);
        assert_eq!(tag_of("SKEL_R_HAND"), 22798, "names are taken in capitals");
        assert_eq!(tag_of("SKEL_L_Hand"), 34606);
        assert_eq!(tag_of("SKEL_Pelvis"), 56200);
        assert_eq!(bone(Some("right_hand"), None), Ok(22798));
        assert_eq!(bone(Some("head"), None), Ok(21030));
        // Seen in the game at the chest and at the neck.
        assert_eq!(bone(Some("chest"), None), Ok(14414));
        assert_eq!(bone(Some("neck"), None), Ok(14283));
        assert_eq!(bone(Some("SKEL_L_Hand"), None), Ok(34606));
        assert_eq!(bone(None, Some(57005.)), Ok(57005));
        for bad in [
            bone(Some(""), None),
            bone(Some("a b"), None),
            bone(None, Some(-1.)),
            bone(None, Some(65536.)),
            bone(None, Some(1.5)),
            bone(None, None),
        ] {
            assert!(bad.is_err());
        }
    }
}
