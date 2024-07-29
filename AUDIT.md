# Project overview

Metrom is a tool that dexes (especially those based on concentrated liquidity
AMMs) can use to incentivize liquidity providers to provide the maximum amount
of liquidity possible in the way that is the most efficient through the creation
of dedicated incentivization campaigns.

Campaign creators must specify a targeted pool, a running period and a list of
up to 5 rewards that will be distributed to active LPs proportional to their
liquidity contribution in the pool. Additional campaign modifier could then be
added such as allowlists and blocklists to restrict the pool of eligible LPs and
KPIs so that rewards can be given out proportional to some state of the pool
(the KPI feature is coming soon and won't be included in the v1).

Once a campaign is created and activated, Metrom monitors the targeted pool,
processing all the meaningful on-chain event that happen on it and computing a
rewards distribution list off-chain depending on the specific contribution of
the various LPs. A Merkle tree is constructed from the list and its root is then
pushed on-chain. Eligible LPs can then claim their rewards (if any) by simply
providing a tree inclusion proof to the Metrom smart contract.

This makes it possible to reward LPs "passively" and with no need to lock
liquidity anywhere, achieving a smooth experience for both campaign creators and
LPs.

# Audit competition scope

The repo under audit is a Rust workspace containing 4 packages:

- `api`: as the name implies, this is a binary package that implements the main
  Metrom API server.
- `commons`: this package is a library containing common items used across all
  the other packages.
- `metronome`: this is the heart of Metrom. The metronome service performs
  campaign indexings, updates and snapshots and listens to on-chain events
  through the use of subgraphs in order to come up with the reward distributions
  for all the LPs in all campaigns. At regular intervals it then takes these
  distributions, converts them to Merkle trees and pushes their roots on-chain,
  effectively distributing the rewards of the affected campaigns to LPs. This
  service is chain-bound, meaning that one instance is meant to be ran (with a
  separate and dedicated database) for each Metrom-supported chain.
- `kpi-tracker`: this is a heavily under development service meant to track
  metrics around Metrom entities. It will start by tracking Metrom-supported AMM
  pools TVL in order to allow a first implementation of the KPI feature on the
  `metronome` service.

Of these services only `commons` and `metronome` must be audited. The `api` and
`kpi-tracker` packages are thus left out.

# Out of scope

As stated above, the `api` and `kpi-tracker` packages in the workspaces repo are
out of scope. It's also worth mentioning that the subgraphs are assumed to
behave in the "right" way here, returning the expected data as per the GQL
queries made. Pretty much all the rest is in scope.

# Environment setup instruction

The `README.md` and `CONTRIBUTING.md` files contain instructions around how to
get the services up and running.
