//! Ender chest menu.

use std::sync::Arc;

use steel_utils::{DowncastType, DowncastTypeKey};

use crate::inventory::ender_chest::{ENDER_CHEST_SLOTS, SyncPlayerEnderChest};
use crate::inventory::menu::GRID_WIDTH;
use crate::inventory::menu::kinds::generic_9x_menu::generic_9x_menu_with_kind;
use crate::inventory::prelude::*;
use crate::player::player_inventory::PlayerInventory;

/// Builds the menu over a player's ender chest container.
#[must_use]
pub fn ender_chest(
    inventory: Shared<PlayerInventory>,
    container_id: u8,
    container: SyncPlayerEnderChest,
) -> Menu {
    generic_9x_menu_with_kind(
        inventory,
        container_id,
        Arc::clone(&container),
        ENDER_CHEST_SLOTS / GRID_WIDTH,
        EnderChestKind {
            container,
            opened: false,
        },
    )
}

/// Per-menu ender chest state: the player's container, which knows which block
/// entity the menu was opened from.
pub struct EnderChestKind {
    container: SyncPlayerEnderChest,
    opened: bool,
}

// SAFETY: This Steel-owned key uniquely identifies the concrete menu kind
// within the process.
unsafe impl DowncastType for EnderChestKind {
    const TYPE_KEY: DowncastTypeKey = DowncastTypeKey::new("steel:menu/ender_chest");
}

impl MenuKind for EnderChestKind {
    fn still_valid(&self, _behavior: &MenuBehavior, player: &Player) -> bool {
        self.container.lock().still_valid(player)
    }

    fn start_open(&mut self, player: &Player) {
        self.opened = true;
        let chest = self.container.lock().active_chest();
        if let Some(chest) = chest {
            chest.start_open(player);
        }
    }

    fn removed(&mut self, _behavior: &mut MenuBehavior, player: &Player) {
        if std::mem::take(&mut self.opened) {
            let chest = self.container.lock().active_chest();
            if let Some(chest) = chest {
                chest.stop_open(player);
            }
        }
        self.container.lock().clear_active_chest();
    }
}
