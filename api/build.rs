fn main() {
    cynic_codegen::register_schema("metrom-subgraph")
        .from_sdl_file("../subgraphs/metrom.graphql")
        .unwrap();
}
