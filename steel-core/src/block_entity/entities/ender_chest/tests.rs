use std::{io::Cursor, mem, sync::Arc};

use glam::{DVec3, IVec3};
use steel_protocol::{
    packet_traits::{CompressionInfo, EncodedPacket},
    packets::game::SoundSource,
};
use steel_registry::{
    RegistryEntry as _,
    game_events::GameEventRef,
    packets::play::{C_BLOCK_EVENT, C_SOUND},
    sound_events, vanilla_blocks, vanilla_game_events,
};
use steel_utils::{
    BlockPos, ChunkPos, SectionPos, codec::VarInt, locks::SyncMutex, serial::ReadFrom as _,
    types::UpdateFlags,
};
use text_components::TextComponent;

use crate::{
    bootstrap::init_globals,
    entity::{Entity as _, next_entity_id},
    player::{Player, PlayerConnection, ResetReason, connection::NetworkConnection},
    test_support::{
        TestPlayerBuilder, TestWorld, fresh_test_world, insert_ready_full_chunk, tick_test_world,
        use_block,
    },
    world::{
        World,
        game_event::{GameEventContext, GameEventListener},
    },
};

const LID_ACTION: u8 = 1;
const OPENER_RECHECK_TICKS: u64 = 5;
const SOUND_POSITION_SCALE: f64 = 8.0;
const LISTENER_RADIUS: i32 = 16;
const CHEST_POS: BlockPos = BlockPos::new(5, 64, 5);

#[derive(Debug, PartialEq)]
enum ChestObservation {
    Lid(BlockPos, u8, u8),
    Sound(usize, IVec3),
    GameEvent(usize, Option<i32>),
}

type Observations = Arc<SyncMutex<Vec<ChestObservation>>>;

struct RecordingConnection(Observations);

impl RecordingConnection {
    fn chest_packet(packet: &EncodedPacket) -> Option<ChestObservation> {
        let mut cursor = Cursor::new(packet.encoded_data.as_slice());
        VarInt::read(&mut cursor).ok()?;
        match VarInt::read(&mut cursor).ok()?.0 {
            C_BLOCK_EVENT => {
                let pos = BlockPos::read(&mut cursor).ok()?;
                let action = u8::read(&mut cursor).ok()?;
                let count = u8::read(&mut cursor).ok()?;
                let block_id = usize::try_from(VarInt::read(&mut cursor).ok()?.0).ok()?;
                (block_id == vanilla_blocks::ENDER_CHEST.id())
                    .then_some(ChestObservation::Lid(pos, action, count))
            }
            C_SOUND => {
                let holder_id = usize::try_from(VarInt::read(&mut cursor).ok()?.0).ok()?;
                let sound_id = holder_id.checked_sub(1)?;
                if sound_id != sound_events::BLOCK_ENDER_CHEST_OPEN.id()
                    && sound_id != sound_events::BLOCK_ENDER_CHEST_CLOSE.id()
                {
                    return None;
                }
                assert_eq!(
                    VarInt::read(&mut cursor).ok()?.0,
                    SoundSource::Blocks.as_varint()
                );
                let pos = IVec3::read(&mut cursor).ok()?;
                assert_eq!(f32::read(&mut cursor).ok()?.to_bits(), 0.5_f32.to_bits());
                assert!((0.9..=1.0).contains(&f32::read(&mut cursor).ok()?));
                Some(ChestObservation::Sound(sound_id, pos))
            }
            _ => None,
        }
    }
}

impl NetworkConnection for RecordingConnection {
    fn compression(&self) -> Option<CompressionInfo> {
        None
    }

    fn send_encoded(&self, packet: EncodedPacket) {
        self.0.lock().extend(Self::chest_packet(&packet));
    }

    fn send_encoded_bundle(&self, packets: Vec<EncodedPacket>) {
        self.0
            .lock()
            .extend(packets.iter().filter_map(Self::chest_packet));
    }

    fn disconnect_with_reason(&self, _reason: TextComponent) {}
    fn tick(&self) {}
    fn latency(&self) -> i32 {
        0
    }
    fn close(&self) {}
    fn closed(&self) -> bool {
        false
    }
}

struct RecordingListener(Observations);

impl GameEventListener for RecordingListener {
    fn listener_pos(&self) -> Option<DVec3> {
        Some(CHEST_POS.get_center())
    }

    fn listener_radius(&self) -> i32 {
        LISTENER_RADIUS
    }

    fn handle_game_event(
        &self,
        _world: &Arc<World>,
        event: GameEventRef,
        context: &GameEventContext<'_>,
        _source_pos: DVec3,
    ) -> bool {
        if event == &vanilla_game_events::CONTAINER_OPEN
            || event == &vanilla_game_events::CONTAINER_CLOSE
        {
            self.0.lock().push(ChestObservation::GameEvent(
                event.id(),
                context.source_entity().map(|entity| entity.id()),
            ));
            return true;
        }
        false
    }
}

fn ender_chest_world(key: &'static str, chests: &[BlockPos]) -> TestWorld {
    init_globals();
    let fixture = fresh_test_world(key);
    let world = &fixture.world;
    let center = ChunkPos::from_block_pos(CHEST_POS);
    insert_ready_full_chunk(world, center);
    for neighbor in center.neighbors() {
        insert_ready_full_chunk(world, neighbor);
    }
    for &pos in chests {
        assert!(world.set_block(
            pos,
            vanilla_blocks::ENDER_CHEST.default_state(),
            UpdateFlags::UPDATE_NONE,
        ));
    }
    fixture
}

fn add_viewer(world: &Arc<World>, builder: TestPlayerBuilder) -> Arc<Player> {
    let player = builder.build();
    player.set_client_loaded(true);
    player
        .base()
        .set_position_local(CHEST_POS.north().get_bottom_center());
    assert!(world.add_player(Arc::clone(&player), ResetReason::InitialJoin));
    world.chunk_map.advance_scheduling();
    player
}

fn recording_viewer(world: &Arc<World>) -> (Arc<Player>, Observations) {
    let observations = Observations::default();
    let connection = Arc::new(PlayerConnection::Other(Box::new(RecordingConnection(
        Arc::clone(&observations),
    ))));
    let player = add_viewer(
        world,
        TestPlayerBuilder::new(Arc::clone(world), "First", next_entity_id()).connection(connection),
    );
    world.register_game_event_listener(
        SectionPos::from_block_pos(CHEST_POS),
        Arc::new(RecordingListener(Arc::clone(&observations))),
    );
    (player, observations)
}

fn lid(pos: BlockPos, count: u8) -> ChestObservation {
    ChestObservation::Lid(pos, LID_ACTION, count)
}

fn sound(sound: &steel_registry::sound_event::SoundEvent, pos: BlockPos) -> ChestObservation {
    ChestObservation::Sound(
        sound.id(),
        (pos.get_center() * SOUND_POSITION_SCALE).as_ivec3(),
    )
}

#[test]
fn ender_chest_opens_for_first_viewer_and_closes_for_last() {
    let fixture = ender_chest_world("ender_chest_viewers", &[CHEST_POS]);
    let world = &fixture.world;
    let (first, observations) = recording_viewer(world);
    let second = add_viewer(
        world,
        TestPlayerBuilder::new(Arc::clone(world), "Second", next_entity_id()),
    );

    use_block(world, CHEST_POS, &first);
    world.run_block_events();
    assert_eq!(
        mem::take(&mut *observations.lock()),
        [
            sound(&sound_events::BLOCK_ENDER_CHEST_OPEN, CHEST_POS),
            ChestObservation::GameEvent(vanilla_game_events::CONTAINER_OPEN.id(), Some(first.id())),
            lid(CHEST_POS, 1),
        ],
    );

    use_block(world, CHEST_POS, &second);
    world.run_block_events();
    first.do_close_container();
    world.run_block_events();
    assert_eq!(
        mem::take(&mut *observations.lock()),
        [lid(CHEST_POS, 2), lid(CHEST_POS, 1)],
    );

    for tick in 1..=OPENER_RECHECK_TICKS {
        tick_test_world(world, tick, true);
    }
    assert_eq!(mem::take(&mut *observations.lock()), [lid(CHEST_POS, 1)]);

    second.do_close_container();
    world.run_block_events();
    assert_eq!(
        mem::take(&mut *observations.lock()),
        [
            sound(&sound_events::BLOCK_ENDER_CHEST_CLOSE, CHEST_POS),
            ChestObservation::GameEvent(
                vanilla_game_events::CONTAINER_CLOSE.id(),
                Some(second.id())
            ),
            lid(CHEST_POS, 0),
        ],
    );

    world.remove_player_for_world_change(&first);
    world.remove_player_for_world_change(&second);
}

#[test]
fn ender_chest_menu_replacement_closes_the_new_active_chest_before_rechecking_the_old_one() {
    let next_pos = CHEST_POS.east();
    let fixture = ender_chest_world("ender_chest_replacement", &[CHEST_POS, next_pos]);
    let world = &fixture.world;
    let (player, observations) = recording_viewer(world);

    use_block(world, CHEST_POS, &player);
    world.run_block_events();
    assert!(player.has_container_open());
    observations.lock().clear();

    use_block(world, next_pos, &player);
    world.run_block_events();
    assert!(player.has_container_open());
    assert_eq!(
        mem::take(&mut *observations.lock()),
        [lid(next_pos, u8::MAX)],
        "vanilla sends the decremented count as an unsigned byte",
    );
    assert!(!world.has_scheduled_block_tick(next_pos, &vanilla_blocks::ENDER_CHEST));

    for tick in 1..OPENER_RECHECK_TICKS {
        tick_test_world(world, tick, true);
    }
    assert!(observations.lock().is_empty());
    tick_test_world(world, OPENER_RECHECK_TICKS, true);
    assert_eq!(
        mem::take(&mut *observations.lock()),
        [
            sound(&sound_events::BLOCK_ENDER_CHEST_CLOSE, CHEST_POS),
            ChestObservation::GameEvent(vanilla_game_events::CONTAINER_CLOSE.id(), None),
            lid(CHEST_POS, 0),
        ],
    );
    assert!(player.has_container_open());

    world.remove_player_for_world_change(&player);
}
