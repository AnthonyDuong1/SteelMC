//! Boat buoyancy, land friction and block contact.

use std::f32::consts::{FRAC_PI_4, FRAC_PI_8, TAU};
use std::sync::Arc;

use glam::DVec3;

use steel_registry::blocks::block_state_ext::BlockStateExt as _;
use steel_registry::fluid::FluidStateExt as _;
use steel_registry::sound_event::SoundEventRef;
use steel_registry::{sound_events, vanilla_blocks, vanilla_game_events};
use steel_utils::entity_events::EntityStatus;
use steel_utils::{BlockPos, BlockStateId, WorldAabb};

use super::{AbstractBoat, Parts};
use crate::behavior::{BLOCK_BEHAVIORS, BlockCollisionContext};
use crate::entity::EntityMoveError;
use crate::entity::prelude::*;
use crate::fluid::{get_fluid_state, get_height};
use crate::physics::{CollisionWorld as _, MoverType, WorldCollisionProvider, join_is_not_empty};
use crate::player::Player;
use crate::world::World;

const PADDLE_SPEED: f32 = FRAC_PI_8;
const PADDLE_SOUND_TIME: f32 = FRAC_PI_4;
const PADDLE_PERIOD: f32 = TAU;
const MIN_PADDLE_PITCH: f32 = 0.8;
const PADDLE_PITCH_VARIANCE: f32 = 0.4;
pub(super) const TIME_TO_EJECT: f32 = 60.0;
const BUBBLE_TIME: i32 = 60;
const BUBBLE_SPLASH_CHANCE: i32 = 100;
const BUBBLE_SINK_ACCELERATION: f64 = -0.7;
const BUBBLE_LAUNCH_SPEED: f64 = 0.6;
const CONTACT_EPSILON: f64 = 0.001;
const WATER_ENTRY_OFFSET: f64 = 0.101;
const INITIAL_INVERSE_FRICTION: f32 = 0.05;
const WATER_AND_AIR_INVERSE_FRICTION: f32 = 0.9;
const FLOWING_WATER_GRAVITY: f64 = -7.0e-4;
const SOURCE_WATER_BUOYANCY: f64 = 0.01_f32 as f64;
const SOURCE_WATER_INVERSE_FRICTION: f32 = 0.45;
const BUOYANCY_GRAVITY_DIVISOR: f64 = 0.65;
const BUOYANCY_VERTICAL_DRAG: f64 = 0.75;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BoatStatus {
    InWater,
    UnderWater,
    UnderFlowingWater,
    OnLand,
    InAir,
}

#[derive(Debug, Default)]
pub(super) struct BoatState {
    paddle_positions: [f32; 2],
    pub(super) out_of_control_ticks: f32,
    pub(super) delta_rotation: f32,
    water_level: f64,
    land_friction: f32,
    pub(super) status: Option<BoatStatus>,
    pub(super) old_status: Option<BoatStatus>,
    last_yd: f64,
    is_above_bubble_column: bool,
    bubble_column_direction_is_down: bool,
}

/// Tracks previous vertical velocity and the boat's fall-distance state.
pub(super) fn check_fall_damage<E: Parts>(
    boat: &E,
    vertical: f64,
    on_ground: bool,
    _state: BlockStateId,
    _pos: BlockPos,
    world: &Arc<World>,
) {
    let boat = boat.abstract_boat();
    boat.base.state.lock().last_yd = boat.velocity().y;
    if boat.is_passenger() {
        return;
    }
    if on_ground {
        boat.reset_fall_distance();
    } else if !get_fluid_state(world, boat.block_position().below()).is_water() && vertical < 0.0 {
        boat.set_fall_distance(f64::from(boat.fall_distance() as f32 - vertical as f32));
    }
}

impl AbstractBoat<'_> {
    /// Moves server-controlled hulls and applies block effects for either movement authority.
    pub(super) fn tick_movement(&self, world: &Arc<World>) -> bool {
        if self.is_server_driven_movement() {
            if self
                .first_passenger()
                .is_none_or(|passenger| !passenger.is_type::<Player>())
            {
                self.set_paddle_state(false, false);
            }
            if let Err(error) = self.float_boat(world) {
                log::debug!("Rejected boat {} water-entry movement: {error}", self.id());
                return false;
            }
            if self
                .move_entity(MoverType::SelfMovement, self.velocity())
                .is_none()
            {
                return false;
            }
        } else {
            self.set_velocity(DVec3::ZERO);
            self.base.state.lock().delta_rotation = 0.0;
        }
        self.apply_effects_from_blocks();
        self.apply_effects_from_blocks();
        true
    }

    /// Updates fluid and ground-contact caches and returns the contact status.
    pub(super) fn status(&self, world: &Arc<World>) -> BoatStatus {
        if let Some(status) = self.underwater_status(world) {
            self.base.state.lock().water_level = self.bounding_box().max_y();
            return status;
        }
        if self.check_in_water(world) {
            return BoatStatus::InWater;
        }
        let friction = self.ground_friction(world);
        if friction > 0.0 {
            self.base.state.lock().land_friction = friction;
            BoatStatus::OnLand
        } else {
            BoatStatus::InAir
        }
    }

    /// Classifies full submersion, distinguishing source and flowing water.
    fn underwater_status(&self, world: &Arc<World>) -> Option<BoatStatus> {
        let aabb = self.bounding_box();
        let max_y = aabb.max_y() + CONTACT_EPSILON;
        let mut under_water = false;
        for x in aabb.min_x().floor() as i32..aabb.max_x().ceil() as i32 {
            for y in aabb.max_y().floor() as i32..max_y.ceil() as i32 {
                for z in aabb.min_z().floor() as i32..aabb.max_z().ceil() as i32 {
                    let pos = BlockPos::new(x, y, z);
                    let fluid = get_fluid_state(world, pos);
                    if fluid.is_water()
                        && max_y < f64::from(y as f32 + get_height(world, pos, fluid))
                    {
                        if !fluid.is_source() {
                            return Some(BoatStatus::UnderFlowingWater);
                        }
                        under_water = true;
                    }
                }
            }
        }
        under_water.then_some(BoatStatus::UnderWater)
    }

    /// Refreshes the maximum water surface intersecting the bottom of the boat.
    fn check_in_water(&self, world: &Arc<World>) -> bool {
        let aabb = self.bounding_box();
        let mut in_water = false;
        let mut water_level = -f64::MAX;
        for x in aabb.min_x().floor() as i32..aabb.max_x().ceil() as i32 {
            for y in aabb.min_y().floor() as i32..(aabb.min_y() + CONTACT_EPSILON).ceil() as i32 {
                for z in aabb.min_z().floor() as i32..aabb.max_z().ceil() as i32 {
                    let pos = BlockPos::new(x, y, z);
                    let fluid = get_fluid_state(world, pos);
                    if fluid.is_water() {
                        let height = y as f32 + get_height(world, pos, fluid);
                        water_level = f64::from(height).max(water_level);
                        in_water |= aabb.min_y() < f64::from(height);
                    }
                }
            }
        }
        self.base.state.lock().water_level = water_level;
        in_water
    }

    /// Finds the water surface crossed by the previous downward movement.
    fn water_level_above(&self, world: &Arc<World>) -> f32 {
        let aabb = self.bounding_box();
        let last_yd = self.base.state.lock().last_yd;
        let max_y = (aabb.max_y() - last_yd).ceil() as i32;
        'layers: for y in aabb.max_y().floor() as i32..max_y {
            let mut block_height = 0.0_f32;
            for x in aabb.min_x().floor() as i32..aabb.max_x().ceil() as i32 {
                for z in aabb.min_z().floor() as i32..aabb.max_z().ceil() as i32 {
                    let pos = BlockPos::new(x, y, z);
                    let fluid = get_fluid_state(world, pos);
                    if fluid.is_water() {
                        block_height = block_height.max(get_height(world, pos, fluid));
                    }
                    if block_height >= 1.0 {
                        continue 'layers;
                    }
                }
            }
            return y as f32 + block_height;
        }
        max_y.wrapping_add(1) as f32
    }

    /// Averages friction over supporting collision shapes, excluding lily pads.
    fn ground_friction(&self, world: &Arc<World>) -> f32 {
        let aabb = self.bounding_box();
        let footprint = WorldAabb::new(
            aabb.min_x(),
            aabb.min_y() - CONTACT_EPSILON,
            aabb.min_z(),
            aabb.max_x(),
            aabb.min_y(),
            aabb.max_z(),
        );
        let x0 = footprint.min_x().floor() as i32 - 1;
        let x1 = footprint.max_x().ceil() as i32 + 1;
        let y0 = footprint.min_y().floor() as i32 - 1;
        let y1 = footprint.max_y().ceil() as i32 + 1;
        let z0 = footprint.min_z().floor() as i32 - 1;
        let z1 = footprint.max_z().ceil() as i32 + 1;
        let mut friction = 0.0_f32;
        let mut count = 0_i32;
        for x in x0..x1 {
            for z in z0..z1 {
                let edges =
                    i32::from(x == x0 || x == (x1 - 1)) + i32::from(z == z0 || z == (z1 - 1));
                if edges == 2 {
                    continue;
                }
                for y in y0..y1 {
                    if edges > 0 && (y == y0 || y == (y1 - 1)) {
                        continue;
                    }
                    let pos = BlockPos::new(x, y, z);
                    let state = world.get_block_state(pos);
                    let block = state.get_block();
                    let behavior = BLOCK_BEHAVIORS.get_behavior(block);
                    if block == &vanilla_blocks::LILY_PAD {
                        continue;
                    }
                    if behavior
                        .get_collision_boxes(
                            state,
                            world.as_ref(),
                            pos,
                            BlockCollisionContext::empty(),
                        )
                        .iter()
                        .any(|shape| join_is_not_empty(&shape.at_block(pos), &footprint))
                    {
                        friction += block.config.friction;
                        count += 1;
                    }
                }
            }
        }
        friction / count as f32
    }

    /// Applies drag and buoyancy, including the air-to-water surface transition.
    fn float_boat(&self, world: &Arc<World>) -> Result<(), EntityMoveError> {
        let mut vertical_speed = -self.effective_gravity();
        let mut buoyancy = 0.0_f64;
        let mut inverse_friction = INITIAL_INVERSE_FRICTION;
        let (old_status, status, water_level, land_friction) = {
            let state = self.base.state.lock();
            (
                state.old_status,
                state.status,
                state.water_level,
                state.land_friction,
            )
        };
        if old_status == Some(BoatStatus::InAir)
            && status != Some(BoatStatus::InAir)
            && status != Some(BoatStatus::OnLand)
        {
            let position = self.position();
            let height = self.base().dimensions().height;
            self.base.state.lock().water_level = position.y + f64::from(height);
            let target_y = f64::from(self.water_level_above(world) - height) + WATER_ENTRY_OFFSET;
            let target_box =
                self.bounding_box()
                    .translate(DVec3::new(0.0, target_y - position.y, 0.0));
            let collisions = WorldCollisionProvider::for_entity(world, self.entity);
            if !collisions
                .has_collision_with_context(&target_box, collisions.source_collision_context())
            {
                self.try_set_position(DVec3::new(position.x, target_y, position.z))?;
                self.set_velocity(self.velocity() * DVec3::new(1.0, 0.0, 1.0));
                self.base.state.lock().last_yd = 0.0;
            }
            self.base.state.lock().status = Some(BoatStatus::InWater);
            return Ok(());
        }
        match status {
            Some(BoatStatus::InWater) => {
                buoyancy =
                    (water_level - self.position().y) / f64::from(self.base().dimensions().height);
                inverse_friction = WATER_AND_AIR_INVERSE_FRICTION;
            }
            Some(BoatStatus::UnderFlowingWater) => {
                vertical_speed = FLOWING_WATER_GRAVITY;
                inverse_friction = WATER_AND_AIR_INVERSE_FRICTION;
            }
            Some(BoatStatus::UnderWater) => {
                buoyancy = SOURCE_WATER_BUOYANCY;
                inverse_friction = SOURCE_WATER_INVERSE_FRICTION;
            }
            Some(BoatStatus::InAir) => inverse_friction = WATER_AND_AIR_INVERSE_FRICTION,
            Some(BoatStatus::OnLand) => {
                inverse_friction = land_friction;
                if self
                    .controlling_passenger()
                    .is_some_and(|passenger| passenger.is_type::<Player>())
                {
                    self.base.state.lock().land_friction /= 2.0_f32;
                }
            }
            None => {}
        }
        let movement = self.velocity();
        self.set_velocity(DVec3::new(
            movement.x * f64::from(inverse_friction),
            movement.y + vertical_speed,
            movement.z * f64::from(inverse_friction),
        ));
        self.base.state.lock().delta_rotation *= inverse_friction;
        if buoyancy > 0.0 {
            let movement = self.velocity();
            self.set_velocity(DVec3::new(
                movement.x,
                (movement.y + buoyancy * (self.default_gravity() / BUOYANCY_GRAVITY_DIVISOR))
                    * BUOYANCY_VERTICAL_DRAG,
                movement.z,
            ));
        }
        Ok(())
    }

    /// Records surface bubble contact and starts its countdown.
    pub(super) fn on_above_bubble_column(&self, drag_down: bool) {
        {
            let mut state = self.base.state.lock();
            state.is_above_bubble_column = true;
            state.bubble_column_direction_is_down = drag_down;
        }
        if self.bubble_time() == 0 {
            self.set_bubble_time(BUBBLE_TIME);
        }
        if !self.is_under_water() && rand::random_range(0..BUBBLE_SPLASH_CHANCE) == 0 {
            // The splash sound and particle are client-local; the game event is server-side.
            let controller = self.controlling_passenger();
            self.game_event_with_source_entity(&vanilla_game_events::SPLASH, controller.as_deref());
        }
    }

    /// Tracks continuous bubble contact and launches or ejects at expiry.
    pub(super) fn tick_bubble_column(&self) {
        if !self.base.state.lock().is_above_bubble_column {
            self.set_bubble_time(0);
        }
        let time = self.bubble_time();
        if time <= 0 {
            return;
        }
        let time = time - 1;
        self.set_bubble_time(time);
        if time == 0 {
            let drag_down = self.base.state.lock().bubble_column_direction_is_down;
            if drag_down {
                self.eject_passengers();
                self.broadcast_entity_event(EntityStatus::BoatSink);
            } else {
                self.broadcast_entity_event(EntityStatus::BoatLaunch);
            }

            self.handle_bubble_column_effect(drag_down);
        }
        self.base.state.lock().is_above_bubble_column = false;
    }

    /// Applies the boat's sinking or launching motion from a bubble column.
    fn handle_bubble_column_effect(&self, drag_down: bool) {
        if !self.can_simulate_movement() {
            return;
        }

        let movement = self.velocity();
        self.set_velocity(if drag_down {
            movement + DVec3::new(0.0, BUBBLE_SINK_ACCELERATION, 0.0)
        } else {
            DVec3::new(movement.x, BUBBLE_LAUNCH_SPEED, movement.z)
        });
    }

    /// Selects the paddle sound for the boat's current surroundings.
    fn get_paddle_sound(&self, world: &Arc<World>) -> Option<SoundEventRef> {
        match self.status(world) {
            BoatStatus::InWater | BoatStatus::UnderWater | BoatStatus::UnderFlowingWater => {
                Some(&sound_events::ENTITY_BOAT_PADDLE_WATER)
            }
            BoatStatus::OnLand => Some(&sound_events::ENTITY_BOAT_PADDLE_LAND),
            BoatStatus::InAir => None,
        }
    }

    /// Advances paddle phases and emits sounds when a stroke crosses its sound angle.
    pub(super) fn tick_paddles(&self, world: &Arc<World>) {
        for side in 0..=1 {
            if !self.paddle_state(side) {
                self.base.state.lock().paddle_positions[side] = 0.0;
                continue;
            }
            let phase = self.base.state.lock().paddle_positions[side];
            if !self.is_silent()
                && phase % PADDLE_PERIOD <= PADDLE_SOUND_TIME
                && (phase + PADDLE_SPEED) % PADDLE_PERIOD >= PADDLE_SOUND_TIME
                && let Some(sound) = self.get_paddle_sound(world)
            {
                let view = self.look_angle();
                let dx = if side == 1 { -view.z } else { view.z };
                let dz = if side == 1 { view.x } else { -view.x };
                world.play_sound_at(
                    sound,
                    self.sound_source(),
                    self.position() + DVec3::new(dx, 0.0, dz),
                    1.0,
                    MIN_PADDLE_PITCH + PADDLE_PITCH_VARIANCE * rand::random::<f32>(),
                    None,
                );
            }
            self.base.state.lock().paddle_positions[side] = phase + PADDLE_SPEED;
        }
    }

    /// Reports full submersion from the cached contact classification.
    pub(super) fn is_under_water(&self) -> bool {
        matches!(
            self.base.state.lock().status,
            Some(BoatStatus::UnderWater | BoatStatus::UnderFlowingWater)
        )
    }
}

#[cfg(test)]
mod tests {
    use steel_registry::blocks::properties::BlockStateProperties;
    use steel_registry::vanilla_entities;
    use steel_utils::ChunkPos;
    use steel_utils::types::UpdateFlags;

    use super::*;
    use crate::entity::entities::objects::vehicles::test_support::{assert_close, test_world};
    use crate::entity::{SharedEntity, create_entity_instance};

    fn spawn_boat(world: &Arc<World>, position: DVec3) -> SharedEntity {
        let boat = create_entity_instance(world, &vanilla_entities::OAK_BOAT, position)
            .expect("the oak boat factory should be registered");
        world
            .try_add_entity(Arc::clone(&boat))
            .expect("the boat should enter the loaded chunk");
        boat
    }

    #[test]
    fn a_flowing_cell_takes_precedence_over_source_water_at_the_top_of_the_hull() {
        let fixture = test_world("boat_submerged_water_status", ChunkPos::new(0, 0));
        let world = &fixture.world;
        let entity = spawn_boat(world, DVec3::new(8.5, 64.0, 8.5));
        let boat = entity
            .cast::<AbstractBoat<'_>>()
            .expect("oak boats have the boat layer");
        let flags = UpdateFlags::UPDATE_NONE | UpdateFlags::UPDATE_SKIP_ON_PLACE;
        let water = vanilla_blocks::WATER.default_state();
        assert!(world.set_block(BlockPos::new(8, 64, 8), water, flags));
        assert_eq!(boat.status(world), BoatStatus::UnderWater);

        let flowing = water.set_value(&BlockStateProperties::LEVEL, 1);
        assert!(world.set_block(BlockPos::new(9, 64, 8), flowing, flags));
        assert_eq!(boat.status(world), BoatStatus::UnderFlowingWater);
    }

    #[test]
    fn a_boat_launches_only_after_continuous_surface_bubble_contact() {
        let fixture = test_world("boat_surface_bubble_contact", ChunkPos::new(0, 0));
        let entity = spawn_boat(&fixture.world, DVec3::new(8.5, 64.0, 8.5));
        let boat = entity
            .cast::<AbstractBoat<'_>>()
            .expect("oak boats have the boat layer");
        for _ in 0..59 {
            boat.on_above_bubble_column(false);
            boat.tick_bubble_column();
        }
        assert_close(boat.velocity().y, 0.0);

        boat.tick_bubble_column(); // The boat has left the bubble column.
        for _ in 0..59 {
            boat.on_above_bubble_column(false);
            boat.tick_bubble_column();
        }
        assert_close(boat.velocity().y, 0.0);

        boat.on_above_bubble_column(false);
        boat.tick_bubble_column();
        assert_close(boat.velocity().y, 0.6);
    }
}
