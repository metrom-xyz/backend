use std::{collections::HashSet, hash::Hash, str::FromStr};

pub fn decode_vector_query<O: FromStr + Eq + Hash>(query: String) -> Result<HashSet<O>, O::Err> {
    if query.is_empty() {
        return Ok(HashSet::new());
    }

    let mut out: HashSet<O> = HashSet::new();
    for string in query.split(",").into_iter() {
        out.insert(string.parse()?);
    }
    Ok(out)
}

#[cfg(test)]
mod test {
    use metrom_commons::types::address::Address;

    use super::*;

    #[test]
    fn test_empty_string() {
        assert_eq!(
            decode_vector_query::<Address>("".into()).unwrap(),
            HashSet::new()
        );
    }

    #[test]
    fn test_decode_addresses() {
        let out: HashSet<Address> = decode_vector_query(
            "0x0000000000000000000000000000000000000001,0x0000000000000000000000000000000000000002"
                .into(),
        )
        .unwrap();

        let mut iter = out.into_iter();

        assert_eq!(
            iter.next().unwrap(),
            "0x0000000000000000000000000000000000000001"
                .parse()
                .unwrap()
        );
        assert_eq!(
            iter.next().unwrap(),
            "0x0000000000000000000000000000000000000002"
                .parse()
                .unwrap()
        );
    }
}
