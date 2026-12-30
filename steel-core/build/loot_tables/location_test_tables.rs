//! Location predicate fixtures and isolated camp-map eligibility checks.
use std::path::Path;

use serde_json::{Value, json};

use super::Compiler;
use crate::DATAPACK_ROOT;

pub(super) fn inputs() -> impl IntoIterator<Item = (&'static str, Value)> {
    let source: Value = Compiler::read_input(
        &Path::new(DATAPACK_ROOT).join("loot_table/chests/abandoned_camp_common_chest.json"),
    );
    let pools = source["pools"]
        .as_array()
        .expect("camp pools")
        .iter()
        .flat_map(|pool| pool["entries"].as_array().expect("camp entries"))
        .filter(|entry| entry["name"] == "minecraft:abandoned_camp_map")
        .enumerate()
        .map(|(index, entry)| {
            json!({"rolls":1,"entries":[{
                "type":"minecraft:item", "name":"minecraft:map",
                "condition":entry["condition"],
                "modifier":{"type":"minecraft:set_count","count":index + 1}
            }]})
        })
        .collect::<Vec<_>>();
    assert!(!pools.is_empty(), "camp map conditions must be exercised");
    [
        ("LOCATION_CAMP_BIOMES", json!({"pools":pools})),
        (
            "LOCATION_BIOME",
            table(json!({"predicate":{"biomes":"minecraft:bamboo_jungle"}})),
        ),
        (
            "LOCATION_BIOME_TAG",
            table(json!({"predicate":{"biomes":"#minecraft:is_jungle"}})),
        ),
        (
            "LOCATION_BIOME_LIST",
            table(
                json!({"predicate":{"biomes":["minecraft:bamboo_jungle","minecraft:cherry_grove"]}}),
            ),
        ),
        (
            "LOCATION_BIOME_EMPTY_LIST",
            table(json!({"predicate":{"biomes":[]}})),
        ),
        (
            "LOCATION_OFFSET",
            table(
                json!({"offsetX":-16,"offsetY":1,"offsetZ":16,"predicate":{"biomes":"minecraft:bamboo_jungle"}}),
            ),
        ),
        ("LOCATION_NO_PREDICATE", table(json!({}))),
        ("LOCATION_EMPTY_PREDICATE", table(json!({"predicate":{}}))),
        ("LOCATION_BLOCK_BARE", block_table("stone")),
        ("LOCATION_BLOCK_EMPTY_NAMESPACE", block_table(":stone")),
        ("LOCATION_BLOCK_FOREIGN", block_table("steel:stone")),
        ("LOCATION_BLOCK_INVALID", block_table("minecraft:STONE")),
        (
            "BLOCK_TAG",
            both_block_checks(json!({"blocks":"#minecraft:oak_logs","state":{"axis":"y"}})),
        ),
        (
            "BLOCK_LIST",
            both_block_checks(json!({
                "blocks":["minecraft:spruce_log","minecraft:oak_log"], "state":{"axis":"y"}
            })),
        ),
        ("BLOCK_EMPTY_LIST", both_block_checks(json!({"blocks":[]}))),
        (
            "BLOCK_STATE_ONLY",
            both_block_checks(json!({"state":{"axis":"y"}})),
        ),
        (
            "LOCATION_UNSUPPORTED",
            table(json!({"predicate":{"biomes":"minecraft:bamboo_jungle","can_see_sky":true}})),
        ),
    ]
}

fn block_table(key: &str) -> Value {
    table(json!({"predicate":{"block":{"blocks":key}}}))
}

fn both_block_checks(mut predicate: Value) -> Value {
    let location = json!({"type":"minecraft:location_check","predicate":{"block":predicate}});
    predicate["type"] = json!("minecraft:match_block");
    json!({"pools":[{"rolls":1,"entries":[{
        "type":"minecraft:item","name":"minecraft:map",
        "condition":{"type":"minecraft:all_of","terms":[predicate,location]}
    }]}]})
}

fn table(mut condition: Value) -> Value {
    condition["type"] = json!("minecraft:location_check");
    json!({"pools":[{"rolls":1,"entries":[{
        "type":"minecraft:item","name":"minecraft:map","condition":condition
    }]}]})
}
