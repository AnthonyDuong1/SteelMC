//! Shared behavior of vanilla's `AbstractBoat` layer.

mod component;
mod physics;
mod riding;

use std::ops::Deref;

use glam::DVec3;

use steel_registry::item_stack::ItemStack;
use steel_registry::vanilla_entity_data::AbstractBoatEntityData;
use steel_utils::axis::Axis;
use steel_utils::block_util::FoundRectangle;
use steel_utils::types::InteractionHand;
use steel_utils::{BlockPos, DowncastType};

use crate::behavior::InteractionResult;
use crate::entity::component::{Components as _, Has};
use crate::entity::entities::objects::vehicles::vehicle_entity::{self, Vehicle, VehicleEntity};
use crate::entity::entity;
use crate::entity::layer::props::layer_props;
use crate::entity::leash::Leashable;
use crate::entity::prelude::*;
use crate::entity::{
    EntityMovementEmission, EntityProps, EntityTable, RemovalReason, SharedEntity,
    reset_forward_direction_of_relative_portal_position,
};
use crate::player::Player;
pub use component::AbstractBoatBase;
use physics::{BoatStatus, TIME_TO_EJECT};

const GRAVITY: f64 = 0.04;

layer_props! {
    /// Per-type properties of a vanilla `AbstractBoat`.
    pub struct AbstractBoatProps<E>: AbstractBoatMethods for AbstractBoat
    where E: Parts,
    layer AbstractBoatLayer,
    table AbstractBoatTable::BOAT,
    component AbstractBoatBase {
        /// Height of the passenger attachment point above the boat's base.
        fn ride_height() -> f64;
        /// Maximum number of direct passengers.
        fn max_passengers() -> usize;
        /// Longitudinal offset when there is one passenger.
        fn single_passenger_x_offset() -> f32;
    }
}

/// The behavior and runtime state of an entity that extends `AbstractBoat`.
#[derive(Clone, Copy)]
pub struct AbstractBoat<'a> {
    entity: &'a dyn Entity,
    base: &'a AbstractBoatBase,
    methods: &'a dyn AbstractBoatMethods,
}

impl<'a> AbstractBoat<'a> {
    /// Pairs a concrete boat with its state.
    #[must_use]
    pub fn new<E: AbstractBoatTable>(entity: &'a E) -> Self {
        Self {
            entity,
            base: entity.get::<AbstractBoatBase>(),
            methods: entity,
        }
    }

    /// Returns 'entity' as a boat, if it is one.
    #[must_use]
    pub fn of(entity: &'a dyn Entity) -> Option<Self> {
        let methods = entity.cast::<dyn AbstractBoatMethods>()?;
        Some(Self {
            entity,
            base: methods.layer_component(),
            methods,
        })
    }

    /// Returns this boat as a vehicle.
    #[must_use]
    pub fn vehicle_entity(&self) -> Vehicle<'a> {
        Vehicle::new(self.entity)
    }
}

impl AbstractBoat<'_> {
    fn with_synced<R>(&self, f: impl FnOnce(&mut AbstractBoatEntityData) -> R) -> Option<R> {
        let synced = self.entity.synced_data()?;
        let mut data = synced.lock_data();
        data.abstract_boat_layer_mut().map(f)
    }

    /// Records the controlling client's left and right paddle flags.
    pub fn set_paddle_state(&self, left: bool, right: bool) {
        self.with_synced(|data| {
            data.id_paddle_left.set(left);
            data.id_paddle_right.set(right);
        });
    }

    fn paddle_state(&self, side: usize) -> bool {
        self.with_synced(|data| {
            if side == 0 {
                *data.id_paddle_left.get()
            } else {
                *data.id_paddle_right.get()
            }
        })
        .unwrap_or_default()
            && self.controlling_passenger().is_some()
    }

    fn bubble_time(&self) -> i32 {
        self.with_synced(|data| *data.id_bubble_time.get())
            .unwrap_or_default()
    }

    fn set_bubble_time(&self, time: i32) {
        self.with_synced(|data| data.id_bubble_time.set(time));
    }

    fn tick(&self) {
        let Some(world) = self.level() else {
            return;
        };
        let status = self.status(&world);
        let submerged_ticks = {
            let mut state = self.base.state.lock();
            state.old_status = state.status;
            state.status = Some(status);
            if matches!(
                status,
                BoatStatus::UnderWater | BoatStatus::UnderFlowingWater
            ) {
                state.out_of_control_ticks += 1.0;
            } else {
                state.out_of_control_ticks = 0.0;
            }
            state.out_of_control_ticks
        };
        if submerged_ticks >= TIME_TO_EJECT {
            self.eject_passengers();
        }

        let vehicle = self.vehicle_entity();
        let hurt_time = vehicle.hurt_time();
        if hurt_time > 0 {
            vehicle.set_hurt_time(hurt_time - 1);
        }
        let damage = vehicle.damage();
        if damage > 0.0 {
            vehicle.set_damage(damage - 1.0);
        }
        entity::tick(self.entity);
        if self.tick_movement(&world) {
            self.tick_bubble_column();
            self.tick_paddles(&world);
            self.push_and_pick_up_entities(&world);
        }
    }
}

impl Deref for AbstractBoat<'_> {
    type Target = dyn Entity;

    fn deref(&self) -> &Self::Target {
        self.entity
    }
}

/// A concrete type with the boat component and property table.
pub trait AbstractBoatTable:
    VehicleEntity
    + EntityTable<Layer: IsA<AbstractBoatLayer>>
    + Has<AbstractBoatBase>
    + DowncastType
    + Leashable
{
    /// The `AbstractBoat` properties this type runs.
    const BOAT: AbstractBoatProps<Self>;
}

/// Provides the boat view to concrete implementations.
pub trait Parts: AbstractBoatTable {
    /// Returns this entity as a boat.
    fn abstract_boat(&self) -> AbstractBoat<'_>;
}

impl<E: AbstractBoatTable> Parts for E {
    fn abstract_boat(&self) -> AbstractBoat<'_> {
        AbstractBoat::new(self)
    }
}

fn ride_height<E: Parts>(boat: &E) -> f64 {
    f64::from(boat.base().dimensions().height / 3.0)
}

const fn max_passengers<E: Parts>(_: &E) -> usize {
    2
}

const fn single_passenger_x_offset<E: Parts>(_: &E) -> f32 {
    0.0
}

/// `AbstractBoat`'s overrides of the entity properties.
#[must_use]
pub const fn entity_props<E: Parts>() -> EntityProps<E, AbstractBoatLayer> {
    EntityProps {
        tick: tick::<E>,
        default_gravity: |_| GRAVITY,
        air_drag: |_| 1.0,
        is_pickable: |boat| !boat.is_removed(),
        get_pick_result: |boat| Some(ItemStack::new(boat.drop_item())),
        is_pushable: |_| true,
        can_be_collided_with: |_, _| true,
        can_collide_with: vehicle_entity::can_vehicle_collide,
        blocks_building: |_| true,
        movement_emission: |_| EntityMovementEmission::Events,
        motion_direction: |boat| boat.direction_yaw().rotate_y_clockwise(),
        relative_portal_position: relative_portal_position::<E>,
        is_under_water: |boat| boat.abstract_boat().is_under_water(),
        controlling_passenger,
        can_add_passenger,
        passenger_attachment_point: riding::passenger_attachment_point::<E>,
        position_rider: riding::position_rider::<E>,
        dismount_location_for_passenger: riding::dismount_location_for_passenger::<E>,
        push_entity: push_entity::<E>,
        modify_passenger_fluid_interaction_box: riding::modify_passenger_fluid_interaction_box::<E>,
        on_above_bubble_column: on_above_bubble_column::<E>,
        check_fall_damage: physics::check_fall_damage::<E>,
        interact: interact::<E>,
        on_removal: on_removal::<E>,
        ..vehicle_entity::entity_props().inherited()
    }
}

fn tick<E: Parts>(boat: &E) {
    boat.abstract_boat().tick();
}

fn relative_portal_position<E: Entity>(boat: &E, axis: Axis, portal_area: FoundRectangle) -> DVec3 {
    reset_forward_direction_of_relative_portal_position(entity::relative_portal_position(
        boat,
        axis,
        portal_area,
    ))
}

fn push_entity<E: Parts>(boat: &E, other: &dyn Entity) {
    boat.abstract_boat().push_entity(other);
}

fn on_above_bubble_column<E: Parts>(boat: &E, drag_down: bool, _pos: BlockPos) {
    boat.abstract_boat().on_above_bubble_column(drag_down);
}

fn controlling_passenger<E: Parts>(boat: &E) -> Option<SharedEntity> {
    boat.first_passenger()
        .filter(|passenger| passenger.is_type::<Player>())
}

fn can_add_passenger<E: Parts>(boat: &E, _passenger: &dyn Entity) -> bool {
    boat.passengers().len() < boat.abstract_boat().max_passengers() && !boat.is_eye_in_water()
}

pub(in crate::entity) fn on_removal<E: Parts>(boat: &E, reason: RemovalReason) {
    if reason.should_destroy() && boat.is_leashed() {
        boat.drop_leash();
    }
}

#[expect(
    clippy::neg_cmp_op_on_partial_ord,
    reason = "preserves vanilla's comparison with NaN"
)]
pub(super) fn interact<E: Parts>(
    boat: &E,
    player: &Player,
    hand: InteractionHand,
    location: DVec3,
) -> InteractionResult {
    let interaction = entity::interact(boat, player, hand, location);
    if interaction != InteractionResult::Pass {
        return interaction;
    }
    if player.is_secondary_use_active()
        || !(boat.abstract_boat().base.state.lock().out_of_control_ticks < TIME_TO_EJECT)
    {
        return InteractionResult::Pass;
    }
    let Some(world) = boat.level() else {
        return InteractionResult::Pass;
    };
    let Some(boat) = world.get_entity_by_id(boat.id()) else {
        return InteractionResult::Pass;
    };
    if player.start_riding(&boat, false) {
        InteractionResult::Success
    } else {
        InteractionResult::Pass
    }
}
