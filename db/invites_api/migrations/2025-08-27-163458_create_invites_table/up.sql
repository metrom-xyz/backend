CREATE TABLE invite_codes (
    code BYTEA NOT NULL PRIMARY KEY,
    creator_address BYTEA NOT NULL,
    created_at TIMESTAMP(0) NOT NULL DEFAULT now(),
    used_by_address BYTEA,
    used_at TIMESTAMP(0)
);