fn main() {
    cynic_codegen::register_schema("uniswap-v3-amm-metrom-subgraph")
        .from_sdl_file("gql-schemas/amms/uniswap-v3/metrom.graphql")
        .unwrap();

    cynic_codegen::register_schema("uniswap-v3-amm-official-subgraph")
        .from_sdl_file("gql-schemas/amms/uniswap-v3/official.graphql")
        .unwrap();

    cynic_codegen::register_schema("algebra-integral-amm-official-subgraph")
        .from_sdl_file("gql-schemas/amms/algebra-integral-official.graphql")
        .unwrap();

    cynic_codegen::register_schema("croc-amm-subgraph")
        .from_sdl_file("gql-schemas/amms/croc.graphql")
        .unwrap();

    cynic_codegen::register_schema("curve-amm-subgraph")
        .from_sdl_file("gql-schemas/amms/curve.graphql")
        .unwrap();

    cynic_codegen::register_schema("carbon-amm-subgraph")
        .from_sdl_file("gql-schemas/amms/carbon.graphql")
        .unwrap();

    cynic_codegen::register_schema("nuri-amm-subgraph")
        .from_sdl_file("gql-schemas/amms/nuri.graphql")
        .unwrap();

    cynic_codegen::register_schema("velodrome-amm-subgraph")
        .from_sdl_file("gql-schemas/amms/velodrome.graphql")
        .unwrap();

    cynic_codegen::register_schema("liquity-v2-subgraph")
        .from_sdl_file("gql-schemas/liquity-v2.graphql")
        .unwrap();

    cynic_codegen::register_schema("gmx-v1-subgraph")
        .from_sdl_file("gql-schemas/gmx-v1.graphql")
        .unwrap();

    cynic_codegen::register_schema("metrom-subgraph")
        .from_sdl_file("gql-schemas/metrom.graphql")
        .unwrap();

    cynic_codegen::register_schema("steer-alm-subgraph")
        .from_sdl_file("gql-schemas/alms/steer.graphql")
        .unwrap();

    cynic_codegen::register_schema("swaps-subgraph")
        .from_sdl_file("gql-schemas/amms/swaps.graphql")
        .unwrap();

    cynic_codegen::register_schema("ichi-alm-subgraph")
        .from_sdl_file("gql-schemas/alms/ichi.graphql")
        .unwrap();

    cynic_codegen::register_schema("balancer-v3-pools-amm-subgraph")
        .from_sdl_file("gql-schemas/amms/balancer-v3/pools.graphql")
        .unwrap();

    cynic_codegen::register_schema("balancer-v3-gauges-amm-subgraph")
        .from_sdl_file("gql-schemas/amms/balancer-v3/gauges.graphql")
        .unwrap();

    cynic_codegen::register_schema("lithos-amm-subgraph")
        .from_sdl_file("gql-schemas/amms/lithos.graphql")
        .unwrap();

    cynic_codegen::register_schema("odyssey-subgraph")
        .from_sdl_file("gql-schemas/odyssey.graphql")
        .unwrap();

    cynic_codegen::register_schema("stabull-amm-subgraph")
        .from_sdl_file("gql-schemas/amms/stabull.graphql")
        .unwrap();

    cynic_codegen::register_schema("aave-v3-subgraph")
        .from_sdl_file("gql-schemas/aave-v3.graphql")
        .unwrap();

    cynic_codegen::register_schema("yearn-kong")
        .from_sdl_file("gql-schemas/yearn-kong.graphql")
        .unwrap();

    cynic_codegen::register_schema("sui")
        .from_sdl_file("gql-schemas/sui.graphql")
        .unwrap();
}
