fn main() {
    cynic_codegen::register_schema("concentrated-liquidity-amm-subgraph")
        .from_sdl_file("../../subgraphs/amms/concentrated-liquidity.graphql")
        .unwrap();

    cynic_codegen::register_schema("stableswap-amm-subgraph")
        .from_sdl_file("../../subgraphs/amms/stableswap.graphql")
        .unwrap();

    cynic_codegen::register_schema("liquity-v2-subgraph")
        .from_sdl_file("../../subgraphs/liquity-v2.graphql")
        .unwrap();
}
