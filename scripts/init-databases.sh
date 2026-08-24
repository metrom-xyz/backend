#!/bin/bash
# Creates one database per service on the shared local Postgres instance.
# Runs only on a fresh data directory (Postgres entrypoint convention).
set -e

for db in \
  metronome \
  resolver \
  chain-adapters \
  aptos-metrom-indexer \
  aptos-aave-v3-indexer \
  points-distributor \
  aptos-layer-zero-indexer \
  aptos-hyperion-indexer \
  hypersync-uni-v3-indexer \
  aptos-thala-indexer \
  aptos-goblin-indexer \
  solana-metrom-indexer \
  solana-orca-indexer \
  hypersync-fungible-assets-indexer \
  sui-metrom-indexer \
  sui-cetus-indexer \
  hypersync-velodrome-indexer; do
  psql -v ON_ERROR_STOP=1 --username "$POSTGRES_USER" --dbname postgres \
    -c "CREATE DATABASE \"$db\";"
done
