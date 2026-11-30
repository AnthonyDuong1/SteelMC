use super::ContainerOpenersCounter;
use crate::{
    behavior::init_behaviors,
    block_entity::{entities::ChestBlockEntity, init_block_entities},
    entity::{Entity as _, LivingEntity as _},
    player::ResetReason,
    test_support::{TestPlayerBuilder, fresh_test_world, insert_ready_full_chunk, use_block},
};
use glam::DVec3;
use std::sync::Arc;
use steel_registry::{init_vanilla_registry, vanilla_attributes, vanilla_blocks};
use steel_utils::types::GameType;
use steel_utils::{BlockPos, ChunkPos, Downcast as _, types::UpdateFlags};

#[test]
fn recheck_tracks_live_menus_ranges_and_spectators() {
    init_vanilla_registry();
    init_behaviors();
    init_block_entities();
    let fixture = fresh_test_world("chest_openers_recheck");
    let world = &fixture.world;
    let pos = BlockPos::new(5, 64, 5);
    insert_ready_full_chunk(world, ChunkPos::new(0, 0));
    assert!(world.set_block(
        pos,
        vanilla_blocks::CHEST.default_state(),
        UpdateFlags::UPDATE_NONE
    ));
    let player = TestPlayerBuilder::new(Arc::clone(world), "Viewer", 42).build();
    player.set_client_loaded(true);
    player.base().set_position_local(DVec3::new(5.5, 64.0, 5.5));
    assert!(world.add_player(Arc::clone(&player), ResetReason::InitialJoin));
    let block_entity = world.get_block_entity(pos).expect("chest");
    let chest = block_entity
        .downcast_ref::<ChestBlockEntity>()
        .expect("chest type");
    use_block(world, pos, &player);
    assert!(player.has_container_open());
    let counter = ContainerOpenersCounter::default();
    counter.increment_openers(chest, player.as_ref());
    counter.increment_openers(chest, player.as_ref());
    assert_eq!(counter.state.lock().count, 2);
    counter.recheck_openers(chest);
    assert_eq!(
        counter.state.lock().count,
        1,
        "one live menu corrects stale increments"
    );
    player
        .attributes()
        .lock()
        .set_base_value(vanilla_attributes::BLOCK_INTERACTION_RANGE, 2.0);
    counter.recheck_openers(chest);
    assert_eq!(counter.state.lock().max_interaction_range, 2.0);
    player.restore_game_modes(GameType::Spectator, None);
    counter.recheck_openers(chest);
    assert_eq!(counter.state.lock().count, 0);
    assert_eq!(counter.state.lock().max_interaction_range, 0.0);
    player.restore_game_modes(GameType::Survival, None);
    counter.recheck_openers(chest);
    assert_eq!(counter.state.lock().count, 1);
    player.do_close_container();
    counter.recheck_openers(chest);
    assert_eq!(counter.state.lock().count, 0);
    world.remove_player_for_world_change(&player);
}
