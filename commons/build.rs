fn main() {
    cynic_codegen::register_schema("concentrated-liquidity-amm-subgraph")
        .from_sdl_file("subgraphs/amms/concentrated-liquidity.graphql")
        .unwrap();

    cynic_codegen::register_schema("stableswap-amm-subgraph")
        .from_sdl_file("subgraphs/amms/stableswap.graphql")
        .unwrap();
    
    cynic_codegen::register_schema("croc-amm-subgraph")
        .from_sdl_file("subgraphs/amms/croc.graphql")
        .unwrap();
    
    cynic_codegen::register_schema("curve-amm-subgraph")
        .from_sdl_file("subgraphs/amms/curve.graphql")
        .unwrap();

    cynic_codegen::register_schema("liquity-v2-subgraph")
        .from_sdl_file("subgraphs/liquity-v2.graphql")
        .unwrap();

    cynic_codegen::register_schema("blocks-subgraph")
        .from_sdl_file("subgraphs/blocks.graphql")
        .unwrap();

    cynic_codegen::register_schema("metrom-subgraph")
        .from_sdl_file("subgraphs/metrom.graphql")
        .unwrap();
}
