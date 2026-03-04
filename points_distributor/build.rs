fn main() {
    cynic_codegen::register_schema("curve-amm-subgraph")
        .from_sdl_file("gql-schemas/curve.graphql")
        .unwrap();

    cynic_codegen::register_schema("chateau-subgraph")
        .from_sdl_file("gql-schemas/chateau.graphql")
        .unwrap();
}
