use metrom_commons::types::{
    amm::Amm, amm_pool_liquidity_type::AmmPoolLiquidityType,
    chain_scoped_address::ChainScopedAddress, chain_type::ChainType, serde::SerdeU256,
};
use metrom_resolver_client::{
    AmmPool, Erc4626Vault, LpTokenDetails, ProtocolTokenDetails, TokenDetails, TokenWithAddress,
};
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ApiTokenWithAddress {
    pub address: ChainScopedAddress,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<ApiTokenDetails>,
}

impl ApiTokenWithAddress {
    pub fn from_resolver(chain_type: ChainType, token: TokenWithAddress) -> Self {
        Self {
            address: ChainScopedAddress::new(chain_type, token.address),
            decimals: token.decimals,
            symbol: token.symbol,
            name: token.name,
            details: token
                .details
                .map(|details| ApiTokenDetails::from_resolver(chain_type, details)),
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ApiTokenDetails {
    Lp(Box<ApiLpTokenDetails>),
    Protocol(ApiProtocolTokenDetails),
}

impl ApiTokenDetails {
    pub fn from_resolver(chain_type: ChainType, details: TokenDetails) -> Self {
        match details {
            TokenDetails::Lp(lp) => {
                Self::Lp(Box::new(ApiLpTokenDetails::from_resolver(chain_type, *lp)))
            }
            TokenDetails::Protocol(p) => Self::Protocol(ApiProtocolTokenDetails::from_resolver(p)),
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ApiLpTokenDetails {
    pub dex: String,
    pub base_token_address: ChainScopedAddress,
    pub base_token_symbol: String,
    pub quote_token_address: ChainScopedAddress,
    pub quote_token_symbol: String,
}

impl ApiLpTokenDetails {
    pub fn from_resolver(chain_type: ChainType, details: LpTokenDetails) -> Self {
        Self {
            dex: details.dex,
            base_token_address: ChainScopedAddress::new(chain_type, details.base_token_address),
            base_token_symbol: details.base_token_symbol,
            quote_token_address: ChainScopedAddress::new(chain_type, details.quote_token_address),
            quote_token_symbol: details.quote_token_symbol,
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ApiProtocolTokenDetails {
    pub slug: String,
}

impl ApiProtocolTokenDetails {
    pub fn from_resolver(details: ProtocolTokenDetails) -> Self {
        Self { slug: details.slug }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ApiAmmPool {
    #[schema(example = "uniswap-v3")]
    /// The pool's dex
    pub dex: String,
    #[schema(example = "uniswap-v3")]
    /// The pool's AMM
    pub amm: Amm,
    #[schema(example = "concentrated")]
    /// The pool's liquidity type
    pub liquidity_type: AmmPoolLiquidityType,
    /// The pool's tokens
    pub tokens: Vec<ApiTokenWithAddress>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The pool's fee
    pub fee: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The pool's USD TVL
    pub usd_tvl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = String, example = "100288918")]
    /// The pool's liquidity
    pub liquidity: Option<SerdeU256>,
}

impl ApiAmmPool {
    pub fn from_resolver(chain_type: ChainType, pool: AmmPool) -> Self {
        Self {
            dex: pool.dex,
            amm: pool.amm,
            liquidity_type: pool.liquidity_type,
            tokens: pool
                .tokens
                .into_iter()
                .map(|token| ApiTokenWithAddress::from_resolver(chain_type, token))
                .collect(),
            fee: pool.fee,
            usd_tvl: pool.usd_tvl,
            liquidity: pool.liquidity.map(SerdeU256::from),
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AmmPoolWithId {
    #[serde(flatten)]
    pub base: ApiAmmPool,
    /// The pool's id
    pub id: ChainScopedAddress,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AmmPoolWithTvlAndLiquidityAndId {
    /// The pool's id
    pub id: ChainScopedAddress,
    #[schema(example = "uniswap-v3")]
    /// The pool's dex
    pub dex: String,
    #[schema(example = "uniswap-v3")]
    /// The pool's AMM
    pub amm: Amm,
    #[schema(example = "concentrated")]
    /// The pool's liquidity type
    pub liquidity_type: AmmPoolLiquidityType,
    /// The pool's token addresses
    pub tokens: Vec<ChainScopedAddress>,
    /// The pool's USD TVL
    pub usd_tvl: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The pool's fee
    pub fee: Option<f64>,
    #[schema(value_type = String, example = "10000000")]
    /// The pool's liquidity
    pub liquidity: SerdeU256,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LiquityV2Collateral {
    /// The collateral address
    pub address: ChainScopedAddress,
    /// The collateral deicmals
    pub decimals: i32,
    /// The collateral symbol
    pub symbol: String,
    /// The collateral name
    pub name: String,
    /// The collateral USD price
    pub usd_price: f64,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral TVL
    pub tvl: SerdeU256,
    /// The collateral USD TVL
    pub usd_tvl: f64,
    /// The minted debt
    pub minted_debt: f64,
    /// The stability pool debt
    pub stability_pool_debt: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GmxV1Collateral {
    /// The collateral address
    pub address: ChainScopedAddress,
    /// The collateral deicmals
    pub decimals: i32,
    /// The collateral symbol
    pub symbol: String,
    /// The collateral name
    pub name: String,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral TVL
    pub tvl: SerdeU256,
    /// The collateral USD TVL
    pub usd_tvl: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AaveV3Collateral {
    /// The collateral address
    pub address: ChainScopedAddress,
    /// The collateral deicmals
    pub decimals: i32,
    /// The collateral symbol
    pub symbol: String,
    /// The collateral name
    pub name: String,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral supply
    pub supply: SerdeU256,
    /// The collateral USD supply
    pub usd_supply: f64,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral debt
    pub debt: SerdeU256,
    /// The collateral USD debt
    pub usd_debt: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OdysseyStrategyAsset {
    /// The asset's address
    pub address: ChainScopedAddress,
    /// The asset's deicmals
    pub decimals: i32,
    /// The asset's symbol
    pub symbol: String,
    /// The asset's name
    pub name: String,
    #[schema(value_type = String, example = "10000000")]
    /// The asset's total deposited
    pub total_deposited: SerdeU256,
    /// The asset's USD total deposited
    pub usd_total_deposited: f64,
    #[schema(value_type = String, example = "10000000")]
    /// The asset's total deposited
    pub total_allocated: SerdeU256,
    /// The asset's USD total allocated
    pub usd_total_allocated: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ApiErc4626Vault {
    /// The vault's share token address.
    pub address: ChainScopedAddress,
    /// The vault's name.
    pub name: String,
    /// The vault's symbol.
    pub symbol: String,
    /// The underlying asset address.
    pub asset: ChainScopedAddress,
    /// Decimals of the underlying asset.
    pub asset_decimals: u8,
    #[schema(value_type = String, example = "100288918")]
    /// Total assets currently held by the vault, in underlying units.
    pub total_assets: SerdeU256,
    /// USD value of the vault's total assets.
    pub usd_tvl: f64,
    /// The vault share token's protocol classification, if any (overrides the
    /// brand for protocol purposes).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<ApiTokenDetails>,
}

impl ApiErc4626Vault {
    pub fn from_resolver(
        chain_type: ChainType,
        vault: Erc4626Vault,
        details: Option<TokenDetails>,
    ) -> Self {
        Self {
            address: ChainScopedAddress::new(chain_type, vault.address),
            name: vault.name,
            symbol: vault.symbol,
            asset: ChainScopedAddress::new(chain_type, vault.asset),
            asset_decimals: vault.asset_decimals,
            total_assets: vault.total_assets.into(),
            usd_tvl: vault.usd_tvl,
            details: details.map(|details| ApiTokenDetails::from_resolver(chain_type, details)),
        }
    }
}
