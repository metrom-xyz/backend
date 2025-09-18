use alloy::primitives::{Bytes, I256, U256};

use crate::{
    constants::I256_1_000_000,
    types::{
        address::Address,
        positions::{Positions, TokenizedVaultPosition, TokenizedVaultPositionExt},
    },
};

#[derive(Debug, Clone)]
pub struct BridgedWeightedPosition {
    pub id: Bytes,
    pub owner: Address,
    // net bridged funds accounting
    pub net_bridged: I256,
    // weight directly coming from bridged funds
    pub bridged_weight: I256,
    // weight not coming from bridged funds
    pub base_weight: I256,
}

impl BridgedWeightedPosition {
    pub fn new(
        id: Bytes,
        owner: Address,
        net_bridged: I256,
        bridged_weight: I256,
        base_weight: I256,
    ) -> Self {
        Self {
            id,
            owner,
            net_bridged,
            bridged_weight,
            base_weight,
        }
    }

    pub fn weight(&self, ppm_factor: U256) -> U256 {
        let ppm_factor: I256 = ppm_factor.try_into().unwrap(); // reasonably safe to do this here
        let base = self.base_weight;
        let boosted = self.bridged_weight * ppm_factor / I256_1_000_000;
        (base + boosted).try_into().unwrap() // and here too 
    }

    pub fn apply_bridge_delta(&mut self, delta: I256) {
        self.net_bridged += delta;

        if self.bridged_weight > self.net_bridged {
            self.bridged_weight = self.net_bridged.max(I256::ZERO);
        }
    }

    pub fn apply_supply_delta(&mut self, delta: I256) {
        // here, we tend to always operate first on the supplied from bridged branch,
        // if there's capacity there

        if delta.is_negative() {
            let abs_delta = -delta;
            let from_bridged = abs_delta.min(self.bridged_weight);
            self.bridged_weight -= from_bridged;
            self.base_weight -= abs_delta - from_bridged;
        } else {
            let bridged_capacity = (self.net_bridged - self.bridged_weight).max(I256::ZERO);
            let from_bridged = delta.min(bridged_capacity);
            self.bridged_weight += from_bridged;
            self.base_weight += delta - from_bridged;
        }
    }
}

impl TokenizedVaultPositionExt for BridgedWeightedPosition {
    fn id(&self) -> &Bytes {
        &self.id
    }

    fn vault_id(&self) -> Option<&Bytes> {
        None
    }

    fn resolved(&self, _: &TokenizedVaultPosition, _: U256) -> Self {
        self.clone()
    }
}

pub type BridgedWeightedPositions = Positions<BridgedWeightedPosition>;

#[cfg(test)]
mod test {
    use crate::constants::{I256_1_000_000, U256_1_000_000};

    use super::*;

    #[test]
    fn test_supply_delta() {
        let mut position = BridgedWeightedPosition::new(
            Bytes::new(),
            Address::random(),
            I256::ZERO,
            I256::ZERO,
            I256::ZERO,
        );

        let u256_2_000_000 = U256_1_000_000 * U256::from(2);
        let u256_3_000_000 = U256_1_000_000 * U256::from(2);
        let u256_4_000_000 = U256_1_000_000 * U256::from(4);
        let i256_2_000_000 = I256_1_000_000 * I256::from_dec_str("2").unwrap();

        position.apply_supply_delta(I256_1_000_000);
        assert_eq!(position.weight(u256_2_000_000), U256_1_000_000);

        position.apply_supply_delta(I256_1_000_000);
        assert_eq!(position.weight(u256_2_000_000), u256_2_000_000);

        position.apply_supply_delta(-I256_1_000_000);
        assert_eq!(position.weight(u256_2_000_000), U256_1_000_000);

        position.apply_bridge_delta(-I256_1_000_000);
        assert_eq!(position.weight(u256_2_000_000), U256_1_000_000);

        position.apply_supply_delta(I256_1_000_000);
        assert_eq!(position.weight(u256_2_000_000), u256_2_000_000);

        position.apply_bridge_delta(i256_2_000_000);
        assert_eq!(position.weight(u256_2_000_000), u256_2_000_000);

        // bridge delta is now 1 million, so everything should be boosted here

        position.apply_supply_delta(I256_1_000_000);
        assert_eq!(position.weight(u256_2_000_000), u256_4_000_000);

        position.apply_bridge_delta(-I256_1_000_000);
        assert_eq!(position.weight(u256_2_000_000), u256_3_000_000);

        // net bridged goes negative here
        position.apply_bridge_delta(-I256_1_000_000);
        assert_eq!(position.weight(u256_2_000_000), u256_3_000_000);
    }
}
