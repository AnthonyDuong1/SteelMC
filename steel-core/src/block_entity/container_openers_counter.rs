use std::sync::Arc;

use glam::DVec3;
use steel_registry::{blocks::block_state_ext::BlockStateExt as _, vanilla_game_events};
use steel_utils::{BlockPos, BlockStateId, WorldAabb, locks::SyncMutex};

use crate::{
    block_entity::{BlockEntity, BlockEntityLifecycleExt as _},
    entity::{ContainerUser, Entity},
    world::{World, game_event::GameEventContext},
};

const OPENERS_SCAN_MARGIN: f64 = 4.0;
const CHECK_TICK_DELAY: i32 = 5;

#[derive(Default)]
struct OpenersState {
    count: i32,
    max_interaction_range: f64,
}

/// Container-specific effects and viewer matching.
pub(crate) trait ContainerOpenersHooks: BlockEntity {
    fn on_open(&self, world: &Arc<World>, state: BlockStateId);

    fn on_close(&self, world: &Arc<World>, state: BlockStateId);

    fn opener_count_changed(
        &self,
        _world: &Arc<World>,
        _state: BlockStateId,
        _previous: i32,
        _current: i32,
    ) {
    }

    fn is_own_container(&self, user: &dyn ContainerUser) -> bool;
}

/// Runs the opener lifecycle with the counter lock released during world callbacks.
#[derive(Default)]
pub(crate) struct ContainerOpenersCounter {
    state: SyncMutex<OpenersState>,
}

impl ContainerOpenersCounter {
    pub(crate) fn increment_openers(
        &self,
        owner: &impl ContainerOpenersHooks,
        user: &dyn ContainerUser,
    ) {
        if owner.is_removed() || user.is_spectator() {
            return;
        }
        let Some(world) = owner.get_level() else {
            return;
        };
        let pos = owner.get_block_pos();
        let block_state = owner.get_block_state();
        let interaction_range = user.container_interaction_range();
        let previous = {
            let mut state = self.state.lock();
            let previous = state.count;
            state.count = state.count.wrapping_add(1);
            previous
        };

        if previous == 0 {
            Self::emit_transition(owner, &world, block_state, true, Some(user));
            Self::schedule_recheck(&world, pos, block_state);
        }
        let current = self.state.lock().count;
        owner.opener_count_changed(&world, block_state, previous, current);

        let mut state = self.state.lock();
        state.max_interaction_range = state.max_interaction_range.max(interaction_range);
    }

    pub(crate) fn decrement_openers(
        &self,
        owner: &impl ContainerOpenersHooks,
        user: &dyn ContainerUser,
    ) {
        if owner.is_removed() || user.is_spectator() {
            return;
        }
        let Some(world) = owner.get_level() else {
            return;
        };
        let block_state = owner.get_block_state();
        let (previous, current) = {
            let mut state = self.state.lock();
            let previous = state.count;
            state.count = state.count.wrapping_sub(1);
            (previous, state.count)
        };

        if current == 0 {
            Self::emit_transition(owner, &world, block_state, false, Some(user));
            self.state.lock().max_interaction_range = 0.0;
        }
        let current = self.state.lock().count;
        owner.opener_count_changed(&world, block_state, previous, current);
    }

    pub(crate) fn recheck_openers(&self, owner: &impl ContainerOpenersHooks) {
        if owner.is_removed() {
            return;
        }
        let Some(world) = owner.get_level() else {
            return;
        };
        let pos = owner.get_block_pos();
        let block_state = owner.get_block_state();
        let live = self.scan_openers(&world, pos, owner);
        let previous = {
            let mut state = self.state.lock();
            state.max_interaction_range = live.max_interaction_range;
            state.count
        };

        let was_open = previous != 0;
        let is_open = live.count != 0;
        if was_open != is_open {
            Self::emit_transition(owner, &world, block_state, is_open, None);
        }
        if previous != live.count {
            self.state.lock().count = live.count;
        }
        owner.opener_count_changed(&world, block_state, previous, live.count);
        if live.count > 0 {
            Self::schedule_recheck(&world, pos, block_state);
        }
    }

    fn scan_openers(
        &self,
        world: &World,
        pos: BlockPos,
        owner: &impl ContainerOpenersHooks,
    ) -> OpenersState {
        let range = self.state.lock().max_interaction_range + OPENERS_SCAN_MARGIN;
        let min = DVec3::new(f64::from(pos.x()), f64::from(pos.y()), f64::from(pos.z()));
        let bounds = WorldAabb::new(min.x, min.y, min.z, min.x + 1.0, min.y + 1.0, min.z + 1.0)
            .inflate(range);
        let mut live = OpenersState::default();
        for entity in world.get_entities_in_aabb(&bounds) {
            let Some(user) = entity.as_container_user() else {
                continue;
            };
            if !user.is_spectator() && owner.is_own_container(user) {
                live.count += 1;
                live.max_interaction_range = live
                    .max_interaction_range
                    .max(user.container_interaction_range());
            }
        }
        live
    }

    fn emit_transition(
        owner: &impl ContainerOpenersHooks,
        world: &Arc<World>,
        block_state: BlockStateId,
        open: bool,
        source: Option<&dyn Entity>,
    ) {
        let event = if open {
            owner.on_open(world, block_state);
            &vanilla_game_events::CONTAINER_OPEN
        } else {
            owner.on_close(world, block_state);
            &vanilla_game_events::CONTAINER_CLOSE
        };
        world.game_event(
            event,
            owner.get_block_pos(),
            &GameEventContext::new(source, None),
        );
    }

    fn schedule_recheck(world: &World, pos: BlockPos, block_state: BlockStateId) {
        world.schedule_block_tick_default(pos, block_state.get_block(), CHECK_TICK_DELAY);
    }
}

#[cfg(test)]
mod tests;
