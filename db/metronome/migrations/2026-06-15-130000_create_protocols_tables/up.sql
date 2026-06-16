CREATE TABLE protocols (
    slug TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    types TEXT[] NOT NULL,
    description TEXT NOT NULL,
    url TEXT NOT NULL,
    icon_url TEXT NOT NULL,
    illustration_url TEXT NOT NULL,
    branding_main TEXT NOT NULL,
    branding_light TEXT NOT NULL,
    branding_contrast_light TEXT NOT NULL,
    branding_contrast_dark TEXT NOT NULL,
    branding_icon_background TEXT NOT NULL,
    leaderboard BOOLEAN,
    campaign_id TEXT,
    chain_type TEXT,
    chain_id INTEGER
);

CREATE TABLE protocol_articles (
    protocol_slug TEXT NOT NULL REFERENCES protocols(slug) ON DELETE CASCADE,
    title TEXT NOT NULL,
    href TEXT NOT NULL,
    position INTEGER NOT NULL,
    PRIMARY KEY (protocol_slug, position)
);
