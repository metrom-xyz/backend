#[macro_export]
macro_rules! nested_entry_or_default {
    ($map:expr, $($a:expr),+) => {
        $map$(.entry($a).or_default())*
    };
}

#[macro_export]
macro_rules! get_nested {
    ($map:expr, $a:expr, $($b:expr),+) => {
        $map.get(&$a)$(.and_then(|item| item.get(&$b)))*
    };
}
