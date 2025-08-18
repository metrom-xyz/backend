cd metronome
diesel migration run --database-url=postgresql://user:password@127.0.0.1:55433/metronome
cd ../resolver
diesel migration run --database-url=postgresql://user:password@127.0.0.1:55434/resolver
cd ../chain-adapters
diesel migration run --database-url=postgresql://user:password@127.0.0.1:55435/chain-adapters
cd ../aptos-metrom-indexer
diesel migration run --database-url=postgresql://user:password@127.0.0.1:55436/aptos-metrom-indexer
