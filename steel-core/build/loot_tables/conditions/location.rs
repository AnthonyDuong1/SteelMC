use std::collections::BTreeMap;

use serde::{Deserialize, de::IgnoredAny};

use crate::loot_tables::{
    Compiler, TokenStream, identifier_tokens,
    model::{BlockStatePredicate, CompileCondition, HolderSet},
    quote, vanilla_ident,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct LocationCheck {
    #[serde(default)]
    offset_x: i32,
    #[serde(default)]
    offset_y: i32,
    #[serde(default)]
    offset_z: i32,
    predicate: Option<LocationPredicate>,
}

/// Supports biome and block holder sets with exact block state properties.
/// Other location predicates retain explicit errors.
#[derive(Deserialize)]
struct LocationPredicate {
    biomes: Option<HolderSet>,
    block: Option<LocationBlockPredicate>,
    #[expect(
        clippy::zero_sized_map_values,
        reason = "unsupported payloads are discarded while field names are retained for errors"
    )]
    #[serde(flatten)]
    unsupported: BTreeMap<String, IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum LocationBlockPredicate {
    State(BlockStatePredicate),
    Unsupported(IgnoredAny),
}

impl CompileCondition for LocationCheck {
    fn compile(&self, _compiler: &mut Compiler) -> TokenStream {
        let Some(predicate) = &self.predicate else {
            return quote! { ctx.origin.is_some() };
        };
        if let Some(field) = predicate.unsupported.keys().next() {
            return Self::unsupported_predicate(field);
        }

        let mut checks = Vec::new();
        if let Some(biomes) = &predicate.biomes {
            checks.push(Self::biome_check(biomes));
        }
        if let Some(block) = &predicate.block {
            let LocationBlockPredicate::State(block) = block else {
                return Self::unsupported_predicate("block");
            };
            let source = quote! { crate::loot::predicates::location_block_state(world, pos) };
            let Some(check) = block.compile_state(source) else {
                return Self::unsupported_predicate("block");
            };
            checks.push(check);
        }
        if checks.is_empty() {
            return quote! { ctx.origin.is_some() };
        }

        let matches = Compiler::all(&checks);
        let Self {
            offset_x,
            offset_y,
            offset_z,
            ..
        } = self;
        quote! {
            if let Some(origin) = ctx.origin {
                let Some(world) = ctx.world else {
                    return ctx.unsupported("minecraft:location_check requires a world");
                };
                let pos = steel_utils::BlockPos::containing(
                    origin.x + f64::from(#offset_x),
                    origin.y + f64::from(#offset_y),
                    origin.z + f64::from(#offset_z),
                );
                #matches
            } else { false }
        }
    }
}

impl LocationCheck {
    fn biome_check(biomes: &HolderSet) -> TokenStream {
        let matches = match biomes {
            HolderSet::Tag(key) => {
                let tag = identifier_tokens(key);
                quote! { REGISTRY.biomes.is_in_tag(biome, &#tag) }
            }
            HolderSet::Entries(keys) => {
                let biomes = keys.iter().map(vanilla_ident);
                quote! { [#(&*steel_registry::vanilla_biomes::#biomes),*].contains(&biome) }
            }
        };
        quote! { crate::loot::predicates::location_biome(world, pos).is_some_and(|biome| #matches) }
    }

    fn unsupported_predicate(field: &str) -> TokenStream {
        let operation = format!("minecraft:location_check predicate {field}");
        quote! { ctx.origin.is_some() && ctx.unsupported::<bool>(#operation)? }
    }
}
