fn main() {
    cynic_codegen::register_schema("curve-amm-subgraph")
        .from_sdl_file("gql-schemas/curve.graphql")
        .unwrap();
}
