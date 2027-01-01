//! A ped share tag belongs only to its creator; object identity survives transfer.
//! Server road drivers and scripted world peds keep their tags across ownership changes.
//! These identify the type of object, independent of which game runs it.
use crate::{proto::SCRIPT_PED_TAG, server::road_cars::TAG};
pub(super) fn observed_tag(
    ped: bool,
    previous: Option<(u32, u32)>,
    owner: u32,
    incoming: u32,
) -> u32 {
    if ped
        && !matches!(incoming, TAG | SCRIPT_PED_TAG)
        && previous.is_some_and(|(old, tag)| old != owner || tag == 0)
    {
        0
    } else {
        incoming
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn server_tags_survive_transfer_and_refresh() {
        for tag in [TAG, SCRIPT_PED_TAG] {
            assert_eq!(observed_tag(true, Some((1, tag)), 2, tag), tag);
            assert_eq!(observed_tag(true, Some((2, 0)), 2, tag), tag);
        }
    }

    #[test]
    fn new_share_keeps_tag_but_transferred_id_cannot_claim_a_pending_share() {
        assert_eq!(observed_tag(true, None, 1, 9), 9);
        assert_eq!(observed_tag(true, Some((1, 9)), 2, 9), 0);
        assert_eq!(observed_tag(true, Some((2, 0)), 2, 9), 0);
        assert_eq!(observed_tag(false, Some((1, 9)), 2, 9), 9);
        assert_eq!(observed_tag(true, Some((0, TAG)), 2, TAG), TAG);
    }
}
