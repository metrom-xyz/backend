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

The `metronome` service is the heart of Metrom. This is the service that
directly deals with campaigns and assigns rewards to LPs based on the campaign's
specification and on the LP specific contribution to the targeted pool.

The service is chain-bound, which means that there's one instance of this
service that runs for every chain Metrom supports, and a related dedicated
database per instance to store data that the service needs in order to perform
its duties.

All the user-specifiable parameters that the service uses at runtime are
specifiable through a `yaml` file.

## How it works

The `metronome` service is called like this because it uses cron expressions to
run its subtasks at regular time intervals, in a fashion similar to how a
real-life metronome divides time in regular intervals.

These subtasks are 4 and are explained in the following sections.

### Indexing

It all starts by indexing the campaigns that get created on the targerted chain
in real-time.

In order to do this, the service starts by querying the current chain block
(with an offset to account for reorgs) and then uses this block to fetch all the
new campaigns that were created from the last time it queried new campaigns up
until now. This obviously requires storing a checkpointing block in the database
so that the service knows the latest block it has indexed campaigns to.

Once the new campaigns are fetched, they are validated (in particular checking
that the off-chain specification optionally linked to them is valid), and based
on the outcome of the validation one of 2 things happen.

In both cases the campaigns are stored in the database, but they are marked as
valid or invalid depending on the outcome of the validation process. For invalid
campaigns, the full amount of rewards is immediately assigned to the campaign
creator and the campaign is marked as finalized right away, while for valid
campaign they just sit in the datbase up until their activation time comes.

The reimboursement mechanism is a safety precaution taken to avoid rewards being
lost.

### Processing

The next task to analyze is processing. This is the actual task that assigns
campaign rewards to LPs in steps, and it is actually run in parallel with the
indexing task (already indexed campaigns are processed while new ones are stored
in the database and will be processed, if eligible, in the next processing run).

The processing task starts by getting from the database all those campaigns that
are in a processable state (i.e. the ones where the from timestamp is in the
past and that have not been finalized yet), and then optionally activating them
if it's the first time they're ever being processed.

Activating a campaign consists in fetching (through a subgraph specific to the
targeted AMM) all the initial non-zero liquidity positions that are/were there
at the block number in which the campaign became active (we generally work with
timestamp to determine the campaign running period, and these are converted to
block numbers as we activate/finalize a campaign through the blocks subgraph for
the targeted chain). The initial positions for a campaign are stored in the
database and linked to the campaign they reference at activation time.

Once a campaign is activated, we fetch all meaningful on-chain events that
happened from the last time we processed the campaign up until now and we apply
them to the related campaign entity in the order they happened on-chain to
"replay" history and thus determine the precise state of the campaign targeted
pool at each new update. With this information we can assign the campaign
rewards in the current processing interval.

This task is performed in parallel on all eligible campaigns that are stored in
the database.

### Snapshotting

This task is crucial as it is the one that truly assigns rewards on-chain by
taking the reward assignments performed by the `processing` task and
snapshotting them at a precise moment in time, building a Merkle tree out of the
snapshot and pushing the leaves data on IPFS (and on our own S3 service) and the
root on-chain.

The format of the built Merkle tree is the following:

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

At this point it becomes easy for an LP to claim their assigned reward by simply
presenting an inclusion proof to the Metrom smart contract, that will release
the proper amount of rewards to them right away.

### Whitelisted reward token USD rate updating

In order to avoid DDoS attacks and other unpleasant situations, tokens that can
be rewarded from Metrom campaigns are whitelisted, and a minimum hourly rate
must be provided when creating a campaign.

The last task for the `metronome` service is the one responsible of determining
how much of each reward tokens must be provided at a minimum in order to
successfully create a campaign.

In order to do so, it all starts with the service's configuration, that must
specify a list of whitelisted tokens on the targeted chain as well as a related
DefiLlama id that can be used to fetch the current USD token price from the
DefiLlama API, a minimum USD hourly rate that the service must target, and a
minimum deviation from the already on-chain value that must verify in order to
issue a new on-chain update transaction.

At this point the task has all the information to periodically calculate the new
reward hourly rate for each whitelisted token and based on the specified
deviation it can optionally push the newly calculated value on-chain.

### Wrapping up

As previously mentioned, some of these tasks run in parallel, and all of them
run at a regular intervals of time through the use of cron expressions. Below is
a Gantt chart that roughly visualizes what tasks run at any given time and the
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

The above chart shows the operations that are performed at any given time by the
`metronome` service. We can notice a couple things, plus some more information
provided here:

- The indexing and processing operations are performed as part of the outer
  `update` task. Both the indexing and processing operations need as the input
  the current block number with the reorg offset applied, so all the update task
  does is fetch this block and then invoke the indexing and update tasks with
  it, allowing those to run concurrently.
- Both the validation, processing and snapshot tasks are run concurrently for
  each eligible campaign in the respective task. In the processing task though,
  the activation and updates application sub-tasks are applied sequentially.
- The snapshotting task **always** runs after the current indexing/processing
  task is done, regardless of the cron expression that governs its invocation.
  As a practical example, if the indexing/update tasks are run every 5 minutes
  while the snapshotting task every 30, every 30th minute both the
  indexing/processing tasks should run concurrently, but that's not what
  happens. The indexing/processing task always run first and only **then** the
  snapshotting task is run, insuring the task always has access to the freshest
  of data.
- The update whitelisted reward rate task runs concurrently with the update
  task.

### Transactions management

As we can see from the chart above, there might be situations in which multiple
transactions are sent to the blockchain at once (such as multiple campaign
updates transactions or a campaign update transaction alongside a whitelisted
reward token rate update transactions). In order to handle these situations, we
have a `tx_manager` module in the codebase that implements a transactions
manager that can handle multiple transactions being sent at once (by managing
nonces locally) as well as implementing a gas bumping mechanism to avoid a stuck
transaction resulting in the subsequent ones being blocked.
