//! A standard wooden boat.

use std::sync::{Arc, Weak};

use glam::DVec3;

use steel_macros::entity_behavior;
use steel_registry::entity_type::EntityTypeRef;
use steel_registry::items::ItemRef;
use steel_registry::vanilla_entity_data::AbstractBoatEntityData;
use steel_utils::locks::SyncMutex;

use super::abstract_boat::{self, AbstractBoatBase, AbstractBoatProps, AbstractBoatTable};
use crate::entity::entities::objects::vehicles::vehicle_entity::VehicleEntity;
use crate::entity::leash::{LeashSlot, Leashable};
use crate::entity::prelude::*;
use crate::entity::{EntityBase, EntityBaseLoad, EntityProps, EntityTable, WeakSelf};
use crate::world::World;

/// A rideable boat.
// TODO: implement getPickResult.
#[entity_behavior(class = "Boat")]
#[derive(Entity)]
pub struct BoatEntity {
    base: EntityBase,
    entity_type: EntityTypeRef,
    entity_data: SyncMutex<AbstractBoatEntityData>,
    #[entity(component)]
    boat: AbstractBoatBase,
    #[json_arg(vanilla_items)]
    drop_item: ItemRef,
}

impl BoatEntity {
    /// Creates the boat at the given position.
    #[must_use]
    pub fn new(
        entity_type: EntityTypeRef,
        id: i32,
        position: DVec3,
        world: Weak<World>,
        drop_item: ItemRef,
    ) -> Arc<Self> {
        WeakSelf::build(|this| {
            Self::from_base(
                EntityBase::new(id, position, entity_type.dimensions, world, this),
                entity_type,
                drop_item,
            )
        })
    }

    /// Reconstructs a boat from its saved entity data.
    #[must_use]
    pub fn from_saved(
        entity_type: EntityTypeRef,
        load: EntityBaseLoad,
        drop_item: ItemRef,
    ) -> Arc<Self> {
        WeakSelf::build(|this| {
            Self::from_base(
                EntityBase::from_load(load, entity_type.dimensions, this),
                entity_type,
                drop_item,
            )
        })
    }

    fn from_base(base: EntityBase, entity_type: EntityTypeRef, drop_item: ItemRef) -> Self {
        Self {
            base,
            entity_type,
            entity_data: SyncMutex::new(AbstractBoatEntityData::new()),
            boat: AbstractBoatBase::new(),
            drop_item,
        }
    }
}

impl Leashable for BoatEntity {
    fn leash_data(&self) -> &LeashSlot {
        self.boat.leash_data()
    }
}

impl VehicleEntity for BoatEntity {
    fn drop_item(&self) -> ItemRef {
        self.drop_item
    }
}

impl EntityTable for BoatEntity {
    type Layer = AbstractBoatLayer;
    const ENTITY: EntityProps<Self> = abstract_boat::entity_props();
}

impl AbstractBoatTable for BoatEntity {
    const BOAT: AbstractBoatProps<Self> = AbstractBoatProps::new();
}
