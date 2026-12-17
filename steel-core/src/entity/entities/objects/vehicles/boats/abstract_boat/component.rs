//! Boat state that is not part of synchronized entity data.

use simdnbt::borrow::NbtCompound as BorrowedNbtCompoundView;
use simdnbt::owned::NbtCompound;

use steel_utils::locks::SyncMutex;
use steel_utils::{DowncastType, DowncastTypeKey};

use super::physics::BoatState;
use crate::entity::component::Component;
use crate::entity::leash::{LeashSlot, Leashable};
use crate::entity::{Entity, EntityCast};

/// Boat component with persistent leash data.
#[derive(Default)]
pub struct AbstractBoatBase {
    pub(super) state: SyncMutex<BoatState>,
    leash: LeashSlot,
}

impl AbstractBoatBase {
    /// A boat without a leash.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub(in super::super) const fn leash_data(&self) -> &LeashSlot {
        &self.leash
    }
}

// SAFETY: This key is owned by Steel and uniquely identifies `AbstractBoatBase`.
unsafe impl DowncastType for AbstractBoatBase {
    const TYPE_KEY: DowncastTypeKey = DowncastTypeKey::new("steel:entity_component/abstract_boat");
}

impl Component for AbstractBoatBase {
    fn save(&self, _owner: &dyn Entity, nbt: &mut NbtCompound) {
        if let Some(leash) = self.leash.lock().as_ref() {
            leash.save(nbt);
        }
    }

    fn load(&self, owner: &dyn Entity, nbt: BorrowedNbtCompoundView<'_, '_>) {
        if let Some(leashable) = owner.cast::<dyn Leashable>() {
            leashable.read_leash_data(nbt);
        }
    }
}
