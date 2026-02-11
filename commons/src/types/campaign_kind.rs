use derive_more::Display;
use num_enum::TryFromPrimitive;
use postgres_types::{FromSql, ToSql};

#[derive(Debug, Display, Clone, Copy, Hash, PartialEq, Eq, TryFromPrimitive)]
#[repr(i32)]
pub enum CampaignKind {
    AmmPoolLiquidity = 1,
    LiquityV2Debt = 2,
    LiquityV2StabilityPool = 3,
    GmxV1Liquidity = 4,
    Test = 5,
    AaveV3Supply = 6,
    AaveV3Borrow = 7,
    AaveV3NetSupply = 8,
    AaveV3BridgeAndSupply = 9,
    JumperWhitelistedAmmPoolLiquidity = 10,
    HoldFungibleAsset = 11,
    Odyssey = 12,
}

impl<'a> FromSql<'a> for CampaignKind {
    fn from_sql(
        ty: &postgres_types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(<i32 as FromSql>::from_sql(ty, raw)?.try_into()?)
    }

    postgres_types::accepts!(INT4);
}

impl ToSql for CampaignKind {
    fn to_sql(
        &self,
        ty: &postgres_types::Type,
        out: &mut alloy::primitives::bytes::BytesMut,
    ) -> Result<postgres_types::IsNull, Box<dyn std::error::Error + Sync + Send>>
    where
        Self: Sized,
    {
        (*self as i32).to_sql(ty, out)
    }

    postgres_types::accepts!(INT4);

    postgres_types::to_sql_checked!();
}
