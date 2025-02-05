fn main() {
    cynic_codegen::register_schema("concentrated-liquidity-amm-subgraph")
        .from_sdl_file("../commons/subgraphs/amms/concentrated-liquidity.graphql")
        .unwrap();

    cynic_codegen::register_schema("stableswap-amm-subgraph")
        .from_sdl_file("../commons/subgraphs/amms/stableswap.graphql")
        .unwrap();

    cynic_codegen::register_schema("liquity-v2-subgraph")
        .from_sdl_file("../commons/subgraphs/liquity-v2.graphql")
        .unwrap();

    cynic_codegen::register_schema("blocks-subgraph")
        .from_sdl_file("../commons/subgraphs/blocks.graphql")
        .unwrap();

    cynic_codegen::register_schema("metrom-subgraph")
        .from_sdl_file("../commons/subgraphs/metrom.graphql")
        .unwrap();
}
