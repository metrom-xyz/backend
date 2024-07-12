<br />

<p align="center">
    <img src="../.github/static/logo.svg" alt="Metrom logo" width="60%" />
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

# Metronome

The `metronome` service is the heart of Metrom. This service directly deals with
campaigns and assigns rewards to LPs based on the campaign's specification and
the LPs specific contribution to the targeted pool.

The service is chain-bound, meaning there's one instance of this service that
runs for every chain Metrom supports, with a dedicated database per instance to
store the data the service needs to perform its duties.

All user-specifiable parameters that the service uses at runtime are specified
through a `yaml` config file.

## How it Works

The `metronome` service is called like this because it uses cron expressions to
run its subtasks at regular time intervals, similar to how a real-life metronome
divides time into regular intervals.

These subtasks are 4 and are explained in the following sections.

### Indexing

It all starts by indexing the campaigns that get created on the targeted chain
in real-time.

To do this, the service starts by querying the current chain block (with an
offset to account for reorgs) and then uses this block to fetch all the new
campaigns that were created from the last time it queried new campaigns up until
now (where "now" means up until the block number we fetched earlier). This
requires storing a checkpointing block in the database so that the service knows
the latest block at which it had indexed new campaigns.

Once the new campaigns are fetched, they are validated (in particular, checking
that the off-chain specification optionally linked to them is valid), and based
on the outcome of the validation, they are marked as valid or invalid.

In both cases the campaigns are stored in the database, but for invalid
campaigns the full amount of rewards is immediately given back to the campaign
creator, and the campaign is marked as finalized right away, while valid
campaigns just sit in the database until their activation time comes.

The reimbursement mechanism is a safety precaution to avoid user-provided
rewards being lost.

### Processing

The next task to analyze is processing. This task assigns campaign rewards to
LPs in steps and runs concurrently with the indexing task (already indexed
campaigns are processed while new ones are stored in the database and will be
processed, if eligible, in the next processing run).

The processing task starts by getting from the database all those campaigns that
are in a processable state (i.e., the ones where the "from" timestamp is in the
past and that have not been finalized yet) and then optionally activating them
if it's the first time they're being processed.

Activating a campaign involves fetching (through a subgraph specific to the
targeted AMM) all the initial non-zero liquidity positions at the block number
when the campaign became active. The initial positions for a campaign are stored
in the database and linked to the campaign they reference at activation time.

Once a campaign is activated, we fetch all meaningful on-chain events that
happened from the last time we processed the campaign up until now and apply
them to the related campaign entity in the order they happened on-chain to
"replay" history and thus determine the precise state of the campaign targeted
pool at each new update. With this information, we can assign the campaign
rewards in the current processing interval.

This task is performed concurrently on all eligible campaigns stored in the
database.

### Snapshotting

This task is crucial as it truly assigns rewards on-chain by taking the reward
assignments performed by the `processing` task and snapshots them at a precise
moment in time, building a Merkle tree out of the snapshot, and pushing the
leaves' data to IPFS (and on our own S3 service) and the Merkle root on-chain.

The format of the leaves of the Merkle tree is the following:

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

At this point, it becomes easy for an LP to claim their assigned reward by
presenting an inclusion proof to the Metrom smart contract, which will release
the proper amount of rewards to them right away.

### Whitelisted Reward Token USD Rate Updating

To avoid DDoS attacks and other unpleasant situations, tokens that can be
rewarded from Metrom campaigns are whitelisted, and a minimum hourly rate must
be provided when creating a campaign.

The last task for the `metronome` service is determining how much of each reward
token must be provided at a minimum over a hour to successfully create a
campaign.

To do this, the service's configuration must specify a list of whitelisted
tokens on the targeted chain and a related DefiLlama ID that can be used to
fetch the current USD token price from the DefiLlama API, a minimum USD hourly
rate that the service must target, and a minimum deviation from the already
on-chain value that must be verified in order to actually issue a new on-chain
update transaction.

At this point, the task has all the information to periodically calculate the
new reward hourly rate for each whitelisted token, and based on the specified
deviation, it can optionally push the newly calculated value on-chain.

### Wrapping Up

As previously mentioned, some of these tasks run in parallel, and all of them
run at regular intervals through the use of cron expressions. Below is a Gantt
chart that roughly visualizes what tasks run at any given time and the
relationships between them:

```mermaid
gantt
    dateFormat mm-ss
    axisFormat %M:%S
    section Update
        Update                             :update, 00-00, 12-30
        Fetch current block with offset    :block, 00-00, 01-00
    section Index
        Index                                    :idx, after block, 07-00
        Fetch from subgraph                      :fetch-idx-cpgs, after block, 01-20
        Validate campaign 1                      :after fetch-idx-cpgs, 05-37
        Validate campaign 2                      :after fetch-idx-cpgs, 03-24
        Validate campaign 3                      :val-3, after fetch-idx-cpgs, 06-40
        Store campaigns and update checkpoint    :store-cpgs, after val-3, 07-00
    section Process
        Process                                    :proc, after block, 07-40
        Fetch from DB   :fetch-proc-cpgs, after block, 01-20
        Activate campaign 1   :act-cpg-1, after fetch-proc-cpgs, 03-20
        Update campaign 1   :up-cpg-1, after act-cpg-1, 05-10
        Activate campaign 2   :act-cpg-2, after fetch-proc-cpgs, 04-10
        Update campaign 2   :up-cpg-2, after act-cpg-2, 06-45
        Update campaign 3   :after fetch-proc-cpgs, 03-51
        Store   :store-up-cpgs, after up-cpg-2, 07-40
    section Snapshot
        Snapshot   :snap, after store-up-cpgs, 12-30
        Fetch from DB   :snap-db, after store-up-cpgs, 08-40
        Snapshot campaign 1   :snap-1, after snap-db, 10-40
        Snapshot campaign 2   :snap-2, after snap-db, 09-40
        Snapshot campaign 3   :snap-3, after snap-db, 11-40
        Push data on IPFS and on-chain   :snap-store, after snap-3, 12-30
    section Update rewards
        Update whitelist   :up-wh, 00-00, 04-00
        Fetch current prices   :fetch-pr, 00-00, 00-30
        Calculate new rates rates   :calc-ra, after fetch-pr, 01-20
        Fetch on-chain rates   :fetch-ra, after calc-ra, 02-20
        Calculate deviation   :calc-dev, after fetch-ra, 03-20
        Update if allowed   :up, after calc-dev, 04-00
```

The above chart shows the operations performed at any given time by the
`metronome` service. We can notice a couple of things, plus some more
information provided here:

- The indexing and processing operations are performed as part of an "umbrella"
  update task. Both the indexing and processing operations need the current
  block number with the reorg offset applied, so all the update task does is
  fetch this block and then invoke the indexing and update tasks with it,
  allowing those to run concurrently.
- Both the validation, processing, and snapshot tasks are run concurrently for
  each eligible campaign in the respective task. In the processing task,
  however, the activation and updates application sub-tasks are applied
  sequentially.
- The snapshotting task always runs after the current indexing/processing task
  is done, regardless of the cron expression that governs its invocation. As a
  practical example, if the indexing/update tasks run every 5 minutes while the
  snapshotting task runs every 30, every 30th minute both the
  indexing/processing tasks and the snapshotting task should run concurrently,
  but that's not what happens. The indexing/processing task always runs first,
  and only when they are done the snapshotting task is run, ensuring the task
  always has access to the freshest data.
- The update whitelisted reward rate task runs concurrently with the
  update/snapshotting tasks.

### Transactions Management

As we can see from the chart above, there might be situations where multiple
transactions are sent to the blockchain at once (such as multiple campaign
update transactions or a campaign update transaction alongside a whitelisted
reward token rate update transaction). To handle these situations, we have a
`tx_manager` module in the codebase that implements a transactions manager that
can handle multiple transactions being sent at once (by managing nonces locally)
and implement a gas bumping mechanism to avoid a stuck transaction resulting in
the subsequent ones being blocked indefinitely.
