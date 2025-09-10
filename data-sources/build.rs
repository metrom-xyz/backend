fn main() {
    cynic_codegen::register_schema("uniswap-v3-amm-subgraph")
        .from_sdl_file("subgraph-schemas/amms/uniswap-v3.graphql")
        .unwrap();

    cynic_codegen::register_schema("algebra-integral-amm-subgraph")
        .from_sdl_file("subgraph-schemas/amms/algebra-integral.graphql")
        .unwrap();

    cynic_codegen::register_schema("croc-amm-subgraph")
        .from_sdl_file("subgraph-schemas/amms/croc.graphql")
        .unwrap();

    cynic_codegen::register_schema("curve-amm-subgraph")
        .from_sdl_file("subgraph-schemas/amms/curve.graphql")
        .unwrap();

    cynic_codegen::register_schema("carbon-amm-subgraph")
        .from_sdl_file("subgraph-schemas/amms/carbon.graphql")
        .unwrap();

    cynic_codegen::register_schema("nuri-amm-subgraph")
        .from_sdl_file("subgraph-schemas/amms/nuri.graphql")
        .unwrap();

    cynic_codegen::register_schema("velodrome-amm-subgraph")
        .from_sdl_file("subgraph-schemas/amms/velodrome.graphql")
        .unwrap();

    cynic_codegen::register_schema("liquity-v2-subgraph")
        .from_sdl_file("subgraph-schemas/liquity-v2.graphql")
        .unwrap();

    cynic_codegen::register_schema("gmx-v1-subgraph")
        .from_sdl_file("subgraph-schemas/gmx-v1.graphql")
        .unwrap();

    cynic_codegen::register_schema("metrom-subgraph")
        .from_sdl_file("subgraph-schemas/metrom.graphql")
        .unwrap();

    cynic_codegen::register_schema("steer-alm-subgraph")
        .from_sdl_file("subgraph-schemas/alms/steer.graphql")
        .unwrap();

    cynic_codegen::register_schema("swaps-subgraph")
        .from_sdl_file("subgraph-schemas/amms/swaps.graphql")
        .unwrap();
}
