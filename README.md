# Metrom backend

graph LR
    subgraph metrom[Metrom]
        direction LR
        subgraph subgraphs[Subgraphs]
            blocksSubgraph([Blocks])
            metromSubgraph([Metrom])
            ammSubgraph([Amm])
        end
        
        subgraph backend[Backend]
            db[("Database")]
            
            subgraph chainWatcher[Chain watcher]
                indexer([Indexer])
                updater([Updater])
                snapshotter([Snapshotter])
            end
        end

        blockchain([Blockchain])
        cloudProvider([Cloud provider])
        frontend([Frontend])

        blocksSubgraph-. Index <br> blocks data .->blockchain
        metromSubgraph-. Index Metrom <br> related data .->blockchain
        ammSubgraph-. Index AMM <br> related data .->blockchain

        indexer-. Fetch <br> blocks data .->blocksSubgraph
        indexer-. Fetch new <br>  campaigns data .->metromSubgraph
        indexer-. Stores <br> new campaigns .->db
        
        updater-. Fetch  <br> blocks data .->blocksSubgraph
        updater-. Fetch AMM events <br>  on targeted pools .->ammSubgraph
        updater-. Updates <br> campaign states .->db

        snapshotter-. Fetch <br> updated campaigns .->db
        snapshotter-. Store <br> snapshots .->cloudProvider

        frontend-. Fetch snapshots <br>  and generate proofs .->cloudProvider
    end

