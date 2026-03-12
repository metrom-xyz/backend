UPDATE your_table
SET specification = jsonb_set(
        specification - 'distribution',
        '{kpi}',
        (specification->'distribution') - 'type'
    )
WHERE specification ? 'distribution'
    AND specification->'distribution'->>'type' = 'kpi'
    AND NOT specification ? 'kpi';