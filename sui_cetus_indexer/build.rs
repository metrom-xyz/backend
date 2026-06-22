fn main() {
    cynic_codegen::register_schema("sui")
        .from_sdl_file("gql-schemas/sui.graphql")
        .unwrap();
}
