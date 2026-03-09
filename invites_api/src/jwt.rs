use anyhow::Context;
use chrono::Utc;
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, TokenData, Validation};
use metrom_commons::types::address::Address;
use serde::{Deserialize, Serialize};

const JWT_ISSUER: &str = "metrom-invites-api";

#[derive(Debug, Serialize, Deserialize)]
pub struct Claims {
    pub exp: usize,
    pub iss: String,
    pub sub: Address,
}

pub struct Jwt {
    encoding_key: EncodingKey,
    decoding_key: DecodingKey,
    validation: Validation,
    exp_deadline_seconds: i64,
}

impl Jwt {
    pub fn new(secret: String, exp_deadline_seconds: i64) -> anyhow::Result<Self> {
        if exp_deadline_seconds < 0 {
            anyhow::bail!("Invalid expiration deadling seconds {exp_deadline_seconds}");
        }

        let mut validation = Validation::new(Algorithm::HS256);
        validation.set_issuer(&[JWT_ISSUER.to_string()]);

        Ok(Self {
            encoding_key: EncodingKey::from_secret(secret.as_bytes()),
            decoding_key: DecodingKey::from_secret(secret.as_bytes()),
            validation,
            exp_deadline_seconds,
        })
    }

    pub fn generate(&self, address: Address) -> anyhow::Result<String> {
        let exp = Utc::now().timestamp() + self.exp_deadline_seconds;

        let claims = Claims {
            exp: exp as usize,
            iss: JWT_ISSUER.to_string(),
            sub: address,
        };

        jsonwebtoken::encode(&Header::default(), &claims, &self.encoding_key)
            .with_context(|| format!("Could not generate JWT for address {address}"))
    }

    pub fn validate_from_bearer(&self, bearer: String) -> anyhow::Result<TokenData<Claims>> {
        jsonwebtoken::decode(
            bearer.replace("Bearer ", ""),
            &self.decoding_key,
            &self.validation,
        )
        .with_context(|| format!("Could not decode JWT"))
    }
}
