//! Ender chest block entity implementation.

use std::sync::{Arc, Weak};

use simdnbt::borrow::BaseNbtCompound;
use simdnbt::owned::NbtCompound;
use steel_protocol::packets::game::SoundSource;
use steel_registry::{
    sound_event::SoundEventRef, sound_events, vanilla_block_entity_types, vanilla_blocks,
};
use steel_utils::{BlockPos, BlockStateId, DowncastType, DowncastTypeKey};

use crate::block_entity::{
    BlockEntity, BlockEntityBase,
    container_openers_counter::{ContainerOpenersCounter, ContainerOpenersHooks},
};
use crate::entity::ContainerUser;
use crate::world::World;

const EVENT_SET_OPEN_COUNT: i32 = 1;
const SOUND_VOLUME: f32 = 0.5;
const SOUND_MIN_PITCH: f32 = 0.9;
const SOUND_PITCH_VARIATION: f32 = 0.1;

/// Ender chest block entity.
pub struct EnderChestBlockEntity {
    base: Arc<BlockEntityBase>,
    openers: ContainerOpenersCounter,
}

// SAFETY: This key is owned by Steel and uniquely identifies `EnderChestBlockEntity`.
unsafe impl DowncastType for EnderChestBlockEntity {
    const TYPE_KEY: DowncastTypeKey = DowncastTypeKey::new("steel:block_entity/ender_chest");
}

impl EnderChestBlockEntity {
    /// Creates a new ender chest block entity.
    #[must_use]
    pub fn new(level: Weak<World>, pos: BlockPos, state: BlockStateId) -> Self {
        Self {
            base: Arc::new(BlockEntityBase::new(
                &vanilla_block_entity_types::ENDER_CHEST,
                level,
                pos,
                state,
            )),
            openers: ContainerOpenersCounter::default(),
        }
    }

    pub(crate) fn recheck_open(&self) {
        self.openers.recheck_openers(self);
    }

    fn play_sound(&self, world: &World, sound: SoundEventRef) {
        world.play_sound(
            sound,
            SoundSource::Blocks,
            self.get_block_pos(),
            SOUND_VOLUME,
            rand::random::<f32>() * SOUND_PITCH_VARIATION + SOUND_MIN_PITCH,
            None,
        );
    }
}

impl ContainerOpenersHooks for EnderChestBlockEntity {
    fn on_open(&self, world: &Arc<World>, _state: BlockStateId) {
        self.play_sound(world, &sound_events::BLOCK_ENDER_CHEST_OPEN);
    }

    fn on_close(&self, world: &Arc<World>, _state: BlockStateId) {
        self.play_sound(world, &sound_events::BLOCK_ENDER_CHEST_CLOSE);
    }

    fn opener_count_changed(
        &self,
        world: &Arc<World>,
        _state: BlockStateId,
        _previous: i32,
        current: i32,
    ) {
        world.block_event(
            self.get_block_pos(),
            &vanilla_blocks::ENDER_CHEST,
            EVENT_SET_OPEN_COUNT,
            current,
        );
    }

    fn is_own_container(&self, user: &dyn ContainerUser) -> bool {
        user.as_player().is_some_and(|player| {
            player
                .ender_chest_inventory
                .lock()
                .is_active_chest(self.base())
        })
    }
}

impl BlockEntity for EnderChestBlockEntity {
    fn base(&self) -> &BlockEntityBase {
        &self.base
    }

    fn load_additional(&self, _nbt: &BaseNbtCompound<'_>) {}

    fn save_additional(&self, _nbt: &mut NbtCompound) {}

    fn start_open(&self, user: &dyn ContainerUser) {
        self.openers.increment_openers(self, user);
    }

    fn stop_open(&self, user: &dyn ContainerUser) {
        self.openers.decrement_openers(self, user);
    }

    fn trigger_event(&self, param_a: i32, _param_b: i32) -> bool {
        // The client interpolates the lid from the opener count.
        param_a == EVENT_SET_OPEN_COUNT
    }
}

#[cfg(test)]
mod tests;
