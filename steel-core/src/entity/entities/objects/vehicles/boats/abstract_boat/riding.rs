//! Boat seat offsets, dismounts and collisions.

use std::f32::consts::SQRT_2;

use glam::DVec3;

use steel_math::{DEG_TO_RAD, DEGREE_90, DEGREE_270, trig, vector::y_rot, wrap_degrees};
use steel_registry::fluid::FluidStateExt as _;
use steel_registry::vanilla_entity_type_tags::EntityTypeTag;
use steel_registry::{REGISTRY, TaggedRegistryExt as _};
use steel_utils::{BlockPos, WorldAabb};

use super::{AbstractBoat, AbstractBoatMethods, Parts};
use crate::entity::animal::Animal;
use crate::entity::dismount_helper;
use crate::entity::prelude::*;
use crate::entity::{Living, Mob, RiderMove, entity};
use crate::fluid::get_fluid_state;
use crate::world::World;

const FRONT_SEAT_OFFSET: f32 = 0.2;
const REAR_SEAT_OFFSET: f32 = -0.6;
const ANIMAL_SEAT_OFFSET: f32 = 0.2;
const MAX_PASSENGER_YAW: f32 = 105.0;
const DISMOUNT_CLEARANCE: f64 = 1.0e-5_f32 as f64;
const PICKUP_HORIZONTAL_MARGIN: f64 = 0.2_f32 as f64;
const PICKUP_VERTICAL_MARGIN: f64 = -0.01_f32 as f64;

pub(super) fn passenger_attachment_point<E: Parts>(boat: &E, passenger: &dyn Entity) -> DVec3 {
    let passengers = boat.passengers();
    let offset = if passengers.len() > 1 {
        let seat = if passengers
            .first()
            .is_some_and(|first| first.id() == passenger.id())
        {
            FRONT_SEAT_OFFSET
        } else {
            REAR_SEAT_OFFSET
        };
        if passenger.is_type::<Animal<'_>>() {
            seat + ANIMAL_SEAT_OFFSET
        } else {
            seat
        }
    } else {
        boat.single_passenger_x_offset()
    };
    y_rot(
        DVec3::new(0.0, boat.ride_height(), f64::from(offset)),
        -boat.rotation().0 * DEG_TO_RAD,
    )
}

pub(super) fn position_rider<E: Parts>(boat: &E, passenger: &dyn Entity, movement: RiderMove) {
    entity::position_rider(boat, passenger, movement);
    if REGISTRY
        .entity_types
        .is_in_tag(passenger.entity_type(), EntityTypeTag::CAN_TURN_IN_BOATS)
    {
        return;
    }

    if passenger.is_server_driven_movement() {
        let delta = boat.layer_component().state.lock().delta_rotation;
        passenger.base().set_y_rot(passenger.rotation().0 + delta);
        passenger.set_y_head_rot(passenger.y_head_rot() + delta);
    }

    let mut body_yaw = boat.rotation().0;
    if passenger.is_type::<Animal<'_>>() && boat.passengers().len() == boat.max_passengers() {
        body_yaw += if passenger.id() % 2 == 0 {
            DEGREE_90
        } else {
            DEGREE_270
        };
    }
    passenger.set_y_body_rot(body_yaw);

    if let Some(mob) = passenger.cast::<Mob<'_>>() {
        passenger.base().set_y_rot(body_yaw);
        let head_yaw = passenger.y_head_rot();
        let delta = wrap_degrees(body_yaw - head_yaw);
        let limit = mob.max_head_y_rot();
        passenger.set_y_head_rot(head_yaw + delta - delta.clamp(-limit, limit));
    } else {
        let yaw = passenger.rotation().0;
        let delta = wrap_degrees(yaw - body_yaw);
        passenger
            .base()
            .set_y_rot(yaw + delta.clamp(-MAX_PASSENGER_YAW, MAX_PASSENGER_YAW) - delta);
    }
}

pub(super) fn dismount_location_for_passenger<E: Parts>(boat: &E, passenger: &Living<'_>) -> DVec3 {
    let Some(world) = boat.level() else {
        return entity::dismount_location_for_passenger(boat, passenger);
    };
    let yaw = passenger.rotation().0 * DEG_TO_RAD;
    let width = f64::from(boat.base().dimensions().width * SQRT_2);
    let passenger_width = f64::from(passenger.base().dimensions().width);
    let distance = (width + passenger_width + DISMOUNT_CLEARANCE) / 2.0;
    let direction_x = -trig::sin(yaw);
    let direction_z = trig::cos(yaw);
    let scale = f64::from(direction_x.abs().max(direction_z.abs()));
    let x = boat.position().x + f64::from(direction_x) * distance / scale;
    let z = boat.position().z + f64::from(direction_z) * distance / scale;
    let target = BlockPos::containing(x, boat.bounding_box().max_y(), z);
    let below = target.below();

    if !get_fluid_state(&world, below).is_water() {
        let candidates = [target, below].map(|pos| {
            let floor = dismount_helper::block_floor_height_at(&world, pos);
            dismount_helper::is_block_floor_valid(floor).then_some(DVec3::new(
                x,
                f64::from(pos.y()) + floor,
                z,
            ))
        });
        for &pose in passenger.dismount_poses() {
            for position in candidates.into_iter().flatten() {
                if dismount_helper::can_dismount_to_pose(&world, position, passenger.entity(), pose)
                {
                    passenger.set_pose(pose);
                    return position;
                }
            }
        }
    }
    entity::dismount_location_for_passenger(boat, passenger)
}

pub(super) fn modify_passenger_fluid_interaction_box<E: Parts>(
    boat: &E,
    passenger_box: WorldAabb,
) -> Option<WorldAabb> {
    let boat = boat.abstract_boat();
    if boat.is_under_water() {
        return Some(passenger_box);
    }
    let hull_top = boat.bounding_box().max_y();
    if hull_top >= passenger_box.max_y() {
        return None;
    }
    Some(WorldAabb::new(
        passenger_box.min_x(),
        passenger_box.min_y().max(hull_top),
        passenger_box.min_z(),
        passenger_box.max_x(),
        passenger_box.max_y(),
        passenger_box.max_z(),
    ))
}

impl AbstractBoat<'_> {
    pub(super) fn push_entity(&self, other: &dyn Entity) {
        let other_bottom = other.bounding_box().min_y();
        let hull = self.bounding_box();
        let collides = if other.is_type::<AbstractBoat<'_>>() {
            other_bottom < hull.max_y()
        } else {
            other_bottom <= hull.min_y()
        };
        if collides {
            entity::push_entity(self.entity, other);
        }
    }

    pub(super) fn push_and_pick_up_entities(&self, world: &World) {
        let area = self.bounding_box().inflate_xyz(
            PICKUP_HORIZONTAL_MARGIN,
            PICKUP_VERTICAL_MARGIN,
            PICKUP_HORIZONTAL_MARGIN,
        );
        let entities = world.get_pushable_entities(self.entity, &area);
        if entities.is_empty() {
            return;
        }
        let boat = if self.controlling_passenger().is_none() {
            world.get_entity_by_id(self.id())
        } else {
            None
        };
        for entity in entities {
            if entity.has_passenger(self.entity) {
                continue;
            }
            if let Some(boat) = &boat
                && self.passengers().len() < self.max_passengers()
                && !entity.is_passenger()
                && entity.base().dimensions().width < self.base().dimensions().width
                && entity.is_type::<Living<'_>>()
                && !REGISTRY.entity_types.is_in_tag(
                    entity.entity_type(),
                    EntityTypeTag::CANNOT_BE_PUSHED_ONTO_BOATS,
                )
            {
                entity.start_riding(boat, false);
            } else {
                self.push_entity(entity.as_ref());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use steel_registry::{vanilla_blocks, vanilla_entities};
    use steel_utils::ChunkPos;
    use steel_utils::types::UpdateFlags;

    use super::*;
    use crate::entity::entities::PigEntity;
    use crate::entity::entities::objects::vehicles::test_support::test_world;
    use crate::entity::{create_entity_instance, next_entity_id};

    #[test]
    fn dismounts_on_dry_ground_in_the_riders_look_direction() {
        let fixture = test_world("boat_dismount_dry_floor", ChunkPos::new(0, 0));
        let world = &fixture.world;
        let position = DVec3::new(8.5, 64.0, 8.5);
        let boat = create_entity_instance(world, &vanilla_entities::OAK_BOAT, position)
            .expect("the oak boat factory should be registered");
        let pig = PigEntity::new(
            &vanilla_entities::PIG,
            next_entity_id(),
            position,
            Arc::downgrade(world),
        );
        let rider = pig.cast::<Living<'_>>().expect("pigs are living entities");
        let floor = BlockPos::new(8, 63, 9);
        let flags = UpdateFlags::UPDATE_NONE | UpdateFlags::UPDATE_SKIP_ON_PLACE;
        assert!(world.set_block(floor, vanilla_blocks::STONE.default_state(), flags));
        let dismount = boat.dismount_location_for_passenger(&rider);
        assert_eq!(
            BlockPos::containing(dismount.x, dismount.y, dismount.z),
            floor.above()
        );

        assert!(world.set_block(floor, vanilla_blocks::WATER.default_state(), flags));
        assert_eq!(
            boat.dismount_location_for_passenger(&rider),
            DVec3::new(position.x, boat.bounding_box().max_y(), position.z),
        );
    }
}
