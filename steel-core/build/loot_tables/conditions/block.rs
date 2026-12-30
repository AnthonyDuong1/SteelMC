use serde::Deserialize;

use crate::loot_tables::{
    Compiler, TokenStream,
    model::{BlockStatePredicate, CompileCondition, ItemPredicate},
    quote,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurvivesExplosion {}

impl CompileCondition for SurvivesExplosion {
    fn compile(&self, _compiler: &mut Compiler) -> TokenStream {
        quote! { ctx.explosion_radius.is_none_or(|radius| ctx.rng.next_f32() <= 1.0 / radius) }
    }
}

#[derive(Deserialize)]
#[serde(transparent)]
pub struct MatchBlock(BlockStatePredicate);

impl CompileCondition for MatchBlock {
    fn compile(&self, _compiler: &mut Compiler) -> TokenStream {
        self.0.compile_state(quote! { ctx.block_state }).unwrap_or_else(|| {
            quote! { ctx.block_state.is_some() && ctx.unsupported::<bool>("minecraft:match_block blocks")? }
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchTool {
    // TODO: Accept an absent predicate while retaining the required tool check.
    pub predicate: ItemPredicate,
}

impl CompileCondition for MatchTool {
    fn compile(&self, _compiler: &mut Compiler) -> TokenStream {
        let Self { predicate, .. } = self;
        let predicate = Compiler::item_predicate(predicate);
        quote! { ctx.tool.is_some_and(|item| #predicate) }
    }
}
