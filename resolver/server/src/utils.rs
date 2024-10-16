use std::{collections::HashMap, num::ParseIntError};

pub fn convert_map_keys_to_i32<T>(
    map: HashMap<String, T>,
) -> Result<HashMap<i32, T>, ParseIntError> {
    let mut out = HashMap::new();
    for (key, value) in map.into_iter() {
        out.insert(key.parse::<i32>()?, value);
    }
    Ok(out)
}
