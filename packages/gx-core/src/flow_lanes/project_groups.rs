//! Ghostex Classic's Groups, which are no lanes: every project is a lane, in a Group or not.
//!
//! CDXC:Islands 2026-12-24 DECISION:
//! User (Q97), after they saw their Groups as one lane each: "i dont like seeing project groups kind of? maybe all those projects turn into lane for each then i can merge multiple together ... that would be the best ever way to move from classic to ghostex flow. 1 folder (project) = 1 lane then u can drag the projects together to make a combined lanes". So Flow lists the projects of a Group as lanes in Classic's order, without the Group or a heading for it. This replaces "a Group is one lane" (Q55, the same day), which hid the projects without a chat and the names of the others.
//!
//! What is left is a Group's id among the lanes: Classic saves with it that a chat's own line stands
//! under a Group (`own_lanes.rs`). It has the form of a lane made by hand, because an older version
//! drops a fact about a lane whose id it can't read, and it takes the sync of every computer down
//! with it. Nothing is ever in such a lane; what a version of that day put in one is where it came
//! from.

const GROUP_LANE: &str = "l:group-";

/// What a Group is called among the lanes.
pub fn group_lane_id(group: &str) -> String {
    // FNV-1a: the same on every computer and in every version, which `DefaultHasher` is not.
    let hash = group.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{GROUP_LANE}{hash:016x}")
}

pub(super) fn is_group_lane_id(lane: &str) -> bool {
    lane.strip_prefix(GROUP_LANE)
        .is_some_and(|hash| hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
}
