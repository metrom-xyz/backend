UPDATE specifications
SET body = jsonb_set(
        body - 'kpi',
        '{distribution}',
        jsonb_build_object('type', 'kpi') || (body->'kpi')
    )
WHERE body ? 'kpi'
    AND NOT body ? 'distribution';