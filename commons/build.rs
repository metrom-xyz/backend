fn main() {
    cynic_codegen::register_schema("concentrated-liquidity-amm-subgraph")
        .from_sdl_file("../subgraphs/amms/concentrated-liquidity.graphql")
        .unwrap();

    cynic_codegen::register_schema("full-range-liquidity-amm-subgraph")
        .from_sdl_file("../subgraphs/amms/full-range-liquidity.graphql")
        .unwrap();

    cynic_codegen::register_schema("pools-amm-subgraph")
        .from_sdl_file("../subgraphs/amms/pools.graphql")
        .unwrap();

    cynic_codegen::register_schema("liquity-v2-stablecoin-subgraph")
        .from_sdl_file("../subgraphs/stablecoins/liquity-v2.graphql")
        .unwrap();

    cynic_codegen::register_schema("blocks-subgraph")
        .from_sdl_file("../subgraphs/blocks.graphql")
        .unwrap();

    cynic_codegen::register_schema("metrom-subgraph")
        .from_sdl_file("../subgraphs/metrom.graphql")
        .unwrap();
}
