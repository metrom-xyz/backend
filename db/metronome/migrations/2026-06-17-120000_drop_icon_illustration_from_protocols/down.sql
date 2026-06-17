ALTER TABLE protocols
    ADD COLUMN icon_url TEXT NOT NULL DEFAULT '',
    ADD COLUMN illustration_url TEXT NOT NULL DEFAULT '';

ALTER TABLE protocols
    ALTER COLUMN icon_url DROP DEFAULT,
    ALTER COLUMN illustration_url DROP DEFAULT;
