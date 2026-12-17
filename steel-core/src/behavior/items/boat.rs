//! Wooden boat item placement.

use glam::DVec3;

use steel_macros::item_behavior;
use steel_registry::entity_type::EntityTypeRef;
use steel_registry::stat::vanilla_stat_types;
use steel_registry::vanilla_game_events;

use crate::behavior::item_utils::get_player_pov_hit_result;
use crate::behavior::{InteractionResult, ItemBehavior, UseItemContext};
use crate::entity::prelude::*;
use crate::entity::{add_spawned_entity, apply_item_stack_components, create_entity_instance};
use crate::physics::{CollisionWorld as _, WorldCollisionProvider};
use crate::player::Player;
use crate::world::game_event::GameEventContext;
use crate::world::{ClipFluid, World};

const ENTITY_SEARCH_DISTANCE: f64 = 5.0;
const ENTITY_SEARCH_INFLATION: f64 = 1.0;

/// Places the wooden boat supplied by the vanilla item constructor.
#[item_behavior(class = "BoatItem")]
pub struct BoatItem {
    #[json_arg(vanilla_entities, json = "entity_type")]
    entity_type: EntityTypeRef,
}

impl BoatItem {
    /// Creates a boat item behavior for `entity_type`.
    #[must_use]
    pub const fn new(entity_type: EntityTypeRef) -> Self {
        Self { entity_type }
    }

    fn has_entity_at_player_eye(world: &World, player: &Player) -> bool {
        let position = player.position();
        let eye = DVec3::new(position.x, player.eye_y(), position.z);
        let search = player
            .bounding_box()
            .expand_towards(player.look_angle() * ENTITY_SEARCH_DISTANCE)
            .inflate(ENTITY_SEARCH_INFLATION);
        world
            .get_entities_in_aabb_matching(&search, |entity| {
                entity.id() != player.id() && entity.is_pickable()
            })
            .iter()
            .any(|entity| {
                entity
                    .bounding_box()
                    .inflate(f64::from(entity.pick_radius()))
                    .contains(eye)
            })
    }
}

impl ItemBehavior for BoatItem {
    fn use_item(&self, context: &mut UseItemContext<'_>) -> InteractionResult {
        let player = context.player;
        let world = context.world;
        let hit = get_player_pov_hit_result(world, player, ClipFluid::Any);
        if hit.miss || Self::has_entity_at_player_eye(world, player) {
            return InteractionResult::Pass;
        }

        let boat = match create_entity_instance(world, self.entity_type, hit.location) {
            Ok(boat) => boat,
            Err(error) => {
                log::warn!("Failed to create boat {}: {error:?}", self.entity_type.key);
                return InteractionResult::Fail;
            }
        };
        boat.set_old_position_to_current();

        let stack = context.inv.with_item(|stack| stack.clone());
        if let Err(error) = apply_item_stack_components(&boat, &stack, player.is_operator()) {
            log::warn!(
                "Failed to configure boat {}: {error:?}",
                self.entity_type.key
            );
            return InteractionResult::Fail;
        }
        boat.base().set_y_rot(player.rotation().0);

        let collisions = WorldCollisionProvider::for_entity(world, boat.as_ref());
        if collisions
            .has_collision_with_context(&boat.bounding_box(), collisions.source_collision_context())
        {
            return InteractionResult::Fail;
        }

        if let Err(error) = add_spawned_entity(world, boat) {
            log::warn!("Failed to add boat {}: {error}", self.entity_type.key);
            return InteractionResult::Fail;
        }
        world.game_event_at(
            &vanilla_game_events::ENTITY_PLACE,
            hit.location,
            &GameEventContext::new(Some(player.as_ref()), None),
        );
        context
            .inv
            .with_item(|item| item.consume_one(player.has_infinite_materials()));
        player.award_stat(&vanilla_stat_types::ITEM_USED, stack.item());
        InteractionResult::Success
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use text_components::TextComponent;

    use steel_registry::data_components::vanilla_components::CUSTOM_NAME;
    use steel_registry::item_stack::ItemStack;
    use steel_registry::{vanilla_blocks, vanilla_entities, vanilla_items};
    use steel_utils::types::{GameType, InteractionHand, UpdateFlags};
    use steel_utils::{BlockPos, ChunkPos, WorldAabb};

    use super::*;
    use crate::bootstrap::init_globals;
    use crate::entity::next_entity_id;
    use crate::player::game_mode::use_item;
    use crate::test_support::{
        TestPlayerBuilder, fresh_loaded_test_world, fresh_test_world, insert_ready_full_chunk,
    };

    #[test]
    fn wind_charge_blocks_boat_placement_within_its_pick_radius() {
        init_globals();
        let fixture = fresh_loaded_test_world("boat_placement_pick_radius");
        let world = &fixture.world;
        let player =
            TestPlayerBuilder::new(Arc::clone(world), "BoatTester", next_entity_id()).build();
        player
            .try_set_position(DVec3::new(8.5, 66.0, 8.5))
            .expect("test player should move into the loaded chunk");
        let eye = player.position().with_y(player.eye_y());
        let wind_charge =
            create_entity_instance(world, &vanilla_entities::WIND_CHARGE, eye + DVec3::X * 0.75)
                .expect("wind charge should have an entity factory");
        add_spawned_entity(world, Arc::clone(&wind_charge)).expect("wind charge should spawn");

        assert!(!wind_charge.bounding_box().contains(eye));
        assert!(BoatItem::has_entity_at_player_eye(world, &player));

        wind_charge
            .try_set_position(eye + DVec3::X * 1.25)
            .expect("wind charge should remain in the loaded chunk");
        assert!(!BoatItem::has_entity_at_player_eye(world, &player));
    }

    #[test]
    fn wooden_boat_placement_preserves_variant_and_custom_name() {
        init_globals();

        let fixture = fresh_test_world("wooden_boat_placement");
        let world = &fixture.world;
        let water = BlockPos::new(8, 64, 8);
        insert_ready_full_chunk(world, ChunkPos::from_block_pos(water));
        assert!(world.set_block(
            water,
            vanilla_blocks::WATER.default_state(),
            UpdateFlags::UPDATE_NONE | UpdateFlags::UPDATE_SKIP_ON_PLACE,
        ));

        let player =
            TestPlayerBuilder::new(Arc::clone(world), "BoatTester", next_entity_id()).build();
        player
            .try_set_position(DVec3::new(8.5, 66.0, 8.5))
            .expect("test player should move into the loaded chunk");
        player.set_rotation((0.0, 90.0));
        player.restore_game_modes(GameType::Survival, None);
        player
            .abilities
            .lock()
            .update_for_game_mode(GameType::Survival);

        let boat_name = TextComponent::plain("Named boat");
        let mut stack = ItemStack::new(&vanilla_items::OAK_BOAT);
        stack.set(CUSTOM_NAME, boat_name.clone());
        player.inventory.lock().set_selected_item(stack);

        assert_eq!(
            use_item(&player, world, InteractionHand::MainHand),
            InteractionResult::Success,
        );
        assert!(player.inventory.lock().get_selected_item().is_empty());
        let boats = world.get_entities_in_aabb_matching(
            &WorldAabb::new(7.0, 64.0, 7.0, 10.0, 67.0, 10.0),
            |entity| entity.entity_type() == &vanilla_entities::OAK_BOAT,
        );
        let [boat] = boats.as_slice() else {
            panic!("expected one oak boat, got {}", boats.len());
        };
        assert_eq!(boat.custom_name(), Some(boat_name));
    }
}
