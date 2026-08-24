#!/bin/bash

set -euo pipefail

BASE="postgresql://user:password@localhost:55433"

DBS=(
  metronome
  resolver
  chain-adapters
  aptos-metrom-indexer
  aptos-aave-v3-indexer
  points-distributor
  aptos-layer-zero-indexer
  aptos-hyperion-indexer
  hypersync-uni-v3-indexer
  aptos-thala-indexer
  aptos-goblin-indexer
  solana-metrom-indexer
  solana-orca-indexer
  hypersync-fungible-assets-indexer
  sui-metrom-indexer
  sui-cetus-indexer
  hypersync-velodrome-indexer
)

cd "$(dirname "$0")/.."

for db in "${DBS[@]}"; do
  echo ">>> migrating $db"
  diesel migration run \
    --database-url "$BASE/$db" \
    --migration-dir "db/$db/migrations"
done

echo "All migrations applied."
