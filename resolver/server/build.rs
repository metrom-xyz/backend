fn main() {
    cynic_codegen::register_schema("pools-amm-subgraph")
        .from_sdl_file("../../subgraphs/amms/pools.graphql")
        .unwrap();
    
    cynic_codegen::register_schema("liquity-v2-subgraph")
        .from_sdl_file("../../subgraphs/liquity-v2.graphql")
        .unwrap();
}
