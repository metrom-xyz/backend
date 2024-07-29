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

# Metrom Backend

This is a Rust workspace containing all backend services for Metrom.

## What is Metrom

Metrom is a tool that DEXes (especially those based on concentrated liquidity
AMMs) can use to incentivize liquidity providers to provide the maximum amount
of liquidity efficiently through the creation of dedicated incentivization
campaigns.

Campaign creators can create an incentivization campaign by specifying a
targeted pool, a running period, a list of up to 5 rewards, and **how** exactly
they want their rewards to be distributed (e.g., by specifying an
allowlist/blocklist or by specifying some KPI proportional to which the rewards
must be distributed). Rewards are then distributed to active LPs proportional to
their liquidity contribution in the pool.

Once a campaign is created and activated, Metrom's backend monitors the targeted
pool, processes all meaningful on-chain events, and computes a rewards
distribution list off-chain depending on the specific contributions of various
LPs. A Merkle tree is constructed from the list, the leaves of which are pushed
to IPFS and the root of which is then pushed on-chain. Eligible LPs can then
claim their rewards (if any) by providing a tree inclusion proof to the Metrom
smart contract.

## Repo Structure

This section details at a high level how the services in this repo work and
interact. For more information about the individual services, each package
contains a `README.md` file that explains in more detail how the service works
and a `CONTRIBUTING.md` file that explains how to set up and run the service.

Metrom's backend is made up of 3 main service binaries (`metronome`, `api`,
`kpi-tracker`) and one `common` library containing code shared by these 3
services.

Following is a high-level explanation of what these services do and how they
work.

### Metronome

The `metronome` service is the heart of Metrom. This service indexes new
campaigns to a database and processes them at regular, configurable intervals (a
cron expression can be used to specify how often to index new campaigns and
process already indexed ones).

In this case, "processing" means assigning rewards to various LPs in the
referenced pools of indexed campaigns in steps, over time, by analyzing the
on-chain events that were emitted from the referenced pool since the last
processing took place. These events can be used to determine the LPs that are
currently in range and their liquidity, which is used to compute reward
assignments.

An additional crucial role of the service is snapshotting. Every configurable
interval (specifiable using a cron expression), processed campaigns are taken,
and the already computed reward assignments for them are converted to a Merkle
tree. The leaves are pushed to IPFS (and our own S3 service), and the root is
pushed on-chain. The tree has the following format and can be used by LPs to
compute inclusion proofs and claim their assigned rewards:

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

An additional duty of the service is to keep the minimum required whitelisted
reward token rate updated on-chain. A better explanation of this aspect is
provided in the service's `README.md`.

There are more details to the algorithm, such as allowlists, blocklists and
KPIs, which will be expanded on in the specific service's
`README.md`/`CONTRIBUTING.md`.

### API

As the name implies, this is the main API for Metrom, implemented using `warp`.
This is a simpler service that relies on subgraph-pulled data and data from the
same database where `metronome` stores entities to return useful information to
the caller about the protocol.

### Tracker

This service is used to take various measurements on the on-chain entities
Metrom deals with. Initially, this service will take pool TVL measurements for
all Metrom-supported pools (at least for those it can price), and these
measurements will be used in the KPI side of Metrom when that is implemented in
the `metronome` service.
