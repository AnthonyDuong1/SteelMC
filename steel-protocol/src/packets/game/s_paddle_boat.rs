use steel_macros::{ReadFrom, ServerPacket};

/// Updates the active paddles of the player's controlled boat.
#[derive(ReadFrom, ServerPacket, Clone, Debug)]
pub struct SPaddleBoat {
    pub left: bool,
    pub right: bool,
}
