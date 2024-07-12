<br />

<p align="center">
    <img src=".github/static/logo.svg" alt="Metrom logo" width="60%" />
</p>

<br />

<p align="center">
  Design your incentives to AMMplify liquidity.
</p>

<br />

<p align="center">
    <img src="https://img.shields.io/badge/License-GPLv3-blue.svg" alt="License: GPL v3">
    <img src="https://github.com/metrom-xyz/contracts/actions/workflows/ci.yml/badge.svg" alt="CI">
</p>

# Metrom backend

This is a Rust workspace containing all backend services for Metrom.

## What is Metrom

Metrom is a tool that dexes (especially those based on concentrated liquidity
AMMs) can use to incentivize liquidity providers to provide the maximum amount
of liquidity possible in the way that is the most efficient through the creation
of dedicated incentivization campaigns.

Campaign creators can come to Metrom and create an incentivization campaign by
specifying a targeted pool, a running period, a list of up to 5 rewards and **how** exactly they want their rewards to be distributed (by for example specifying an allowlist/blocklist ) that
will be distributed to active LPs proportional to their liquidity contribution
in the pool.

Once a campaign is created and activated, Metrom's backend monitors the targeted
pool, processing all the meaningful on-chain event that happen on it and
computing a rewards distribution list off-chain depending on the specific
contribution of the various LPs. A Merkle tree is constructed from the list and
its root is then pushed on-chain. Eligible LPs can then claim their rewards (if
any) by simply providing a tree inclusion proof to the Metrom smart contract.

## Repo structure

This section details at a high level how the services in this repo work and how
they interact together. For more information on how to contribute to the single
services, each package contains a `README.md` file that explains in more details
how the service works and a `CONTRIBUTING.md` file that explains how to get the
service set up and run it.

Metrom's backend is made up of 3 main service binaries (`metronome`, `api`,
`tracker`) and one `common` library containing code that is shared by these 3
services.

Following is a high level explanation of what these services do and how they
work.

### Metronome

The `metronome` service is the heart of Metrom. This service indexes new
campaigns to a database and processes them every regular, configurable amount of
time (a cron expression can be used to tell the service how often to index new
campaigns and process already indexed ones).

In this case "processing" means assigning rewards to the various LPs in the
referenced pools of indexed campaigns in steps, as the time passes, by analyzing
the on-chain events that were emitted from the referenced pool from the last
time the campaign was processed up until now. These events can be used to
determine the LPs that are currently in range and with how much liquidity, data
that is all used to compute reward assignments for them.

An additional extremely important role of the service is snapshotting. That is,
every time a configurable amount of time passes (this one too specifiable using
a cron expression) processed campaigns are taken, and the already computed
reward assignments for them are converted to a Merkle tree, the leaves of which
are pushed to IPFS (and to our S3 own service), and the root of which is pushed
on-chain. The tree has the following format and can be used by LPs to compute
inclusion proofs and consequently be able to claim rewards assigned to them:

```json
[
  {
    "account": "0xacf3b45850904a1d59128073e8706be1381934de",
    "token": "0xaf88d065e77c8cc2239327c5edb3a432268e5831",
    "amount": "10029178"
  },
  {
    "account": "0x0834f84a2e8fc6f778a055944b8e05f1b4837192",
    "token": "0xaf88d065e77c8cc2239327c5edb3a432268e5831",
    "amount": "0"
  },
  {
    "account": "0xc36442b4a4522e871399cd717abdd847ab11fe88",
    "token": "0xaf88d065e77c8cc2239327c5edb3a432268e5831",
    "amount": "1318844"
  }
]
```

There are more details to the algorithm such as allowlists and blocklists that
will be expanded on in the specific service's `README.md`/`CONTRIBUTING.md`.

### API

As the name implies, this is the main API for Metrom, implemented using `warp`.
This is a simpler service that relies on subgraph-pulled data as well as data
pulled from the same database where `metronome` stores entities in order to
return useful information to the caller about the protocol.

### Tracker

This service is used to take various kind of measurements on the on-chain
entities Metrom deals with. To start, this service will take pool TVL
measurements for all Metrom-supported pools (at least for those it can price),
and these measurements will get used in the KPI side of Metrom, when that is
implemented in the `metronome` service.
