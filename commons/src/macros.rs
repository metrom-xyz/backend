#[macro_export]
macro_rules! impl_from_to_sql_serde {
    ($ty:ty) => {
        impl<'a> postgres_types::FromSql<'a> for $ty {
            fn from_sql(
                ty: &postgres_types::Type,
                raw: &'a [u8],
            ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
                Ok(serde_json::from_value::<Self>(
                    <serde_json::Value as postgres_types::FromSql>::from_sql(ty, raw)?,
                )?)
            }

            postgres_types::accepts!(JSONB);
        }

        impl postgres_types::ToSql for $ty {
            fn to_sql(
                &self,
                ty: &postgres_types::Type,
                out: &mut alloy::primitives::bytes::BytesMut,
            ) -> Result<postgres_types::IsNull, Box<dyn std::error::Error + Sync + Send>>
            where
                Self: Sized,
            {
                serde_json::to_value(self)?.to_sql(ty, out)
            }

            postgres_types::accepts!(JSONB);

            postgres_types::to_sql_checked!();
        }
    };
}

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

#[macro_export]
macro_rules! remove_nested {
    ($map:expr, $a:expr, $($b:expr),+) => {
        $map.remove(&$a)$(.and_then(|mut item| item.remove(&$b)))*
    };
}
