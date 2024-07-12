CREATE FUNCTION validate_addresses_array(addresses_array BYTEA[])
RETURNS BOOLEAN AS $$
BEGIN
    FOR i IN array_lower(addresses_array, 1)..array_upper(addresses_array, 1) LOOP
        IF LENGTH(addresses_array[i]) != 20 THEN
            RETURN FALSE;
        END IF;
    END LOOP;
    RETURN TRUE;
END;
$$ LANGUAGE plpgsql;

CREATE TABLE whitelists (
    campaign_id BYTEA NOT NULL PRIMARY KEY,
    list BYTEA[] NOT NULL,

    CONSTRAINT fk_campaign FOREIGN KEY (campaign_id)
        REFERENCES campaigns(id) ON DELETE CASCADE,
    CONSTRAINT list_length CHECK (array_length(list, 1) <= 20),
    CONSTRAINT valid_list CHECK (validate_addresses_array(list))
);