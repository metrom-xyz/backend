use alloy::primitives::B256;
use anyhow::Context;

pub fn encode_points_distributor_campaign_id(chain_id: i32, campaign_id: i32) -> B256 {
    let mut buffer = [0u8; 32];

    buffer[0..4].copy_from_slice(&chain_id.to_be_bytes());
    buffer[4..8].copy_from_slice(&campaign_id.to_be_bytes());

    buffer.into()
}

pub fn decode_points_distributor_campaign_id(id: B256) -> anyhow::Result<i32> {
    let bytes = id.as_slice();
    let bytes: [u8; 4] = bytes
        .try_into()
        .with_context(|| format!("Could not decode bytes to a points distributor campaign id"))?;
    Ok(i32::from_be_bytes(bytes))
}
