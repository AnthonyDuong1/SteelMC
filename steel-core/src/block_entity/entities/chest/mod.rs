use std::sync::{Arc, Weak};

use glam::DVec3;
use simdnbt::{borrow::BaseNbtCompound, owned::NbtCompound};
use steel_protocol::packets::game::SoundSource;
use steel_registry::{
    blocks::{
        block_state_ext::BlockStateExt as _,
        properties::{BlockStateProperties, ChestType},
    },
    data_components::vanilla_components::SeededContainerLoot,
    vanilla_block_entity_types,
};
use steel_utils::{BlockPos, BlockStateId, DowncastType, DowncastTypeKey, translations};
use text_components::TextComponent;

use crate::{
    behavior::{BLOCK_BEHAVIORS, blocks::ChestBlock},
    block_entity::{
        BlockEntity, BlockEntityBase, ImplicitComponentGetter, RandomizableContainer,
        container_openers_counter::{ContainerOpenersCounter, ContainerOpenersHooks},
        container_properties::ContainerProperties,
        randomizable_container::RandomizableContainerStorage,
    },
    entity::{ContainerUser, Entity as _},
    inventory::lock::ContainerRef,
    loot::LootResult,
    nameable::Nameable,
    player::Player,
    world::World,
};

/// Slots stored independently by each half of a chest.
pub const CHEST_SLOTS: usize = 27;

const EVENT_SET_OPEN_COUNT: i32 = 1;

/// Normal chest inventory, loot, name/lock, and open-count state.
pub struct ChestBlockEntity {
    storage: RandomizableContainerStorage,
    properties: ContainerProperties,
    openers: ContainerOpenersCounter,
}

// SAFETY: This Steel-owned key uniquely identifies `ChestBlockEntity`.
unsafe impl DowncastType for ChestBlockEntity {
    const TYPE_KEY: DowncastTypeKey = DowncastTypeKey::new("steel:block_entity/chest");
}

impl ChestBlockEntity {
    /// Creates one independently persisted chest half.
    #[must_use]
    pub fn new(level: Weak<World>, pos: BlockPos, state: BlockStateId) -> Self {
        Self {
            storage: RandomizableContainerStorage::new(
                &vanilla_block_entity_types::CHEST,
                CHEST_SLOTS,
                level,
                pos,
                state,
            ),
            properties: ContainerProperties::default(),
            openers: ContainerOpenersCounter::default(),
        }
    }

    /// Checks the lock and the spectator restriction on unopened loot.
    pub(crate) fn can_open(&self, player: &Player) -> bool {
        (!player.is_spectator() || self.loot_table().is_none()) && self.properties.can_open(player)
    }

    /// Reconciles the counter with live container users after a scheduled tick.
    pub fn recheck_open(&self) {
        self.openers.recheck_openers(self);
    }

    fn play_sound(&self, world: &World, state: BlockStateId, opening: bool) {
        let chest_type = state.get_value(&BlockStateProperties::CHEST_TYPE);
        if chest_type == ChestType::Left {
            return;
        }
        let Some((open_sound, close_sound)) = BLOCK_BEHAVIORS
            .get_behavior(state.get_block())
            .chest_sounds()
        else {
            return;
        };
        let mut center = self.get_block_pos().get_center();
        if chest_type == ChestType::Right {
            center += DVec3::from(ChestBlock::connected_direction(state).offset_vec()) * 0.5;
        }
        world.play_sound_at(
            if opening { open_sound } else { close_sound },
            SoundSource::Blocks,
            center,
            0.5,
            rand::random_range(0.9..1.0),
            None,
        );
    }
}

impl ContainerOpenersHooks for ChestBlockEntity {
    fn on_open(&self, world: &Arc<World>, state: BlockStateId) {
        self.play_sound(world, state, true);
    }

    fn on_close(&self, world: &Arc<World>, state: BlockStateId) {
        self.play_sound(world, state, false);
    }

    fn opener_count_changed(
        &self,
        world: &Arc<World>,
        state: BlockStateId,
        _previous: i32,
        current: i32,
    ) {
        world.block_event(
            self.get_block_pos(),
            state.get_block(),
            EVENT_SET_OPEN_COUNT,
            current,
        );
    }

    fn is_own_container(&self, user: &dyn ContainerUser) -> bool {
        user.has_container_open_for(self.storage.container_ref.container_id())
    }
}

impl BlockEntity for ChestBlockEntity {
    fn base(&self) -> &BlockEntityBase {
        &self.storage.base
    }
    fn load_additional(&self, nbt: &BaseNbtCompound<'_>) {
        self.properties.load(nbt);
        self.storage.load_additional(nbt);
    }
    fn save_additional(&self, nbt: &mut NbtCompound) {
        self.properties.save(nbt);
        self.storage.save_additional(nbt);
    }
    fn apply_implicit_components(&self, components: &mut ImplicitComponentGetter<'_>) {
        self.properties.apply_components(components);
        self.storage.apply_implicit_components(components);
    }
    fn pre_remove_side_effects(&self, pos: BlockPos, _state: BlockStateId) {
        self.storage.pre_remove_side_effects(pos);
    }
    fn container_ref(&self) -> Option<ContainerRef> {
        Some(self.storage.container_ref.clone())
    }
    fn as_nameable(&self) -> Option<&dyn Nameable> {
        Some(self)
    }
    fn as_randomizable_container(&self) -> Option<&dyn RandomizableContainer> {
        Some(self)
    }
    fn start_open(&self, user: &dyn ContainerUser) {
        self.openers.increment_openers(self, user);
    }
    fn stop_open(&self, user: &dyn ContainerUser) {
        self.openers.decrement_openers(self, user);
    }

    fn trigger_event(&self, param_a: i32, _param_b: i32) -> bool {
        // Lid interpolation is client-side; the server publishes the open-count event.
        param_a == EVENT_SET_OPEN_COUNT
    }
}

impl RandomizableContainer for ChestBlockEntity {
    fn loot_table(&self) -> Option<SeededContainerLoot> {
        self.storage.loot_table()
    }
    fn set_loot_table(&self, loot: Option<SeededContainerLoot>) {
        self.storage.set_loot_table(loot);
    }
    fn unpack_loot_table(&self, player: Option<&Player>) -> LootResult<()> {
        self.storage.unpack_loot_table(player)
    }
}

impl Nameable for ChestBlockEntity {
    fn custom_name(&self) -> Option<TextComponent> {
        self.properties.custom_name()
    }
    fn name(&self) -> TextComponent {
        self.properties
            .custom_name()
            .unwrap_or_else(|| translations::CONTAINER_CHEST.msg().component())
    }
}
