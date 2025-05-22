fn main() {
    cynic_codegen::register_schema("uniswap-v3-amm-subgraph")
        .from_sdl_file("subgraphs/amms/uniswap-v3.graphql")
        .unwrap();

    cynic_codegen::register_schema("algebra-integral-amm-subgraph")
        .from_sdl_file("subgraphs/amms/algebra-integral.graphql")
        .unwrap();

    cynic_codegen::register_schema("croc-amm-subgraph")
        .from_sdl_file("subgraphs/amms/croc.graphql")
        .unwrap();

    cynic_codegen::register_schema("curve-amm-subgraph")
        .from_sdl_file("subgraphs/amms/curve.graphql")
        .unwrap();

    cynic_codegen::register_schema("carbon-amm-subgraph")
        .from_sdl_file("subgraphs/amms/carbon.graphql")
        .unwrap();

    cynic_codegen::register_schema("nuri-amm-subgraph")
        .from_sdl_file("subgraphs/amms/nuri.graphql")
        .unwrap();

    cynic_codegen::register_schema("velodrome-amm-subgraph")
        .from_sdl_file("subgraphs/amms/velodrome.graphql")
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
    
    cynic_codegen::register_schema("amped-subgraph")
        .from_sdl_file("subgraphs/amped.graphql")
        .unwrap();
}
