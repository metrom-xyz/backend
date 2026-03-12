UPDATE your_table
SET specification = jsonb_set(
        specification - 'kpi',
        '{distribution}',
        jsonb_build_object('type', 'kpi') || (specification->'kpi')
    )
WHERE specification ? 'kpi'
    AND NOT specification ? 'distribution';