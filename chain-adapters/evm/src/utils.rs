use std::{collections::HashSet, hash::Hash, str::FromStr};

pub fn decode_vector_query<O: FromStr + Eq + Hash>(query: String) -> Result<HashSet<O>, O::Err> {
    let mut out: HashSet<O> = HashSet::new();
    for string in query.split(",") {
        out.insert(string.parse()?);
    }
    Ok(out)
}
