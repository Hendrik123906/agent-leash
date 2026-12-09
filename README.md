# Agent Leash — Trusted AI Agents on Concordium

**Give your AI agent a wallet it cannot abuse.**

Agent Leash is an on-chain safety harness for autonomous AI agents. The
contract holds CCD that an AI agent may spend on its owner's behalf, but
only inside hard guardrails the owner sets on-chain:

| Guardrail | What it does |
|---|---|
| **Budget cap** | Total agent spend can never exceed `budget_limit` |
| **Per-transaction cap** | A single spend can never exceed `per_tx_limit` |
| **Recipient whitelist** | The agent can only pay owner-approved accounts |
| **Kill switch** | The owner pauses the agent instantly; while paused every spend is rejected |

Every spend emits an on-chain event with recipient, amount, memo and a
running counter, so the agent's behaviour is fully auditable after the fact.

## Why Concordium

An "agent wallet" on an anonymous chain is just a hot wallet with extra
steps. Concordium's identity layer changes the trust model:

- The **owner** and the **agent** are accounts backed by verified
  identities, so a business can prove *who* stands behind an agent.
- Guardrails are enforced by the contract, not by trusting the agent's
  software or its operator.
- The audit trail (events + transactions) is public and immutable, which
  is what regulators and enterprise risk teams actually ask for.

This is the missing piece for agentic commerce: agents that can pay, with
limits a CFO can sign off on.

## How it works

1. Owner deploys `agent_leash`, naming the agent account, a total budget,
   a per-transaction cap, and an initial recipient whitelist.
2. Owner funds the leash with CCD (`fund`).
3. The agent calls `spend(recipient, amount, memo)`. The contract checks,
   in order: caller is the agent → not paused → amount ≤ per-tx cap →
   cumulative spend ≤ budget → recipient whitelisted → balance sufficient.
   Only then does it transfer and log a `Spend` event.
4. Owner can `set_limits`, `add_whitelist` / `remove_whitelist`, hit
   `pause` (kill switch), `unpause`, or `withdraw` the remaining balance
   at any time.
5. Anyone can inspect the leash via the `view` and `is_whitelisted`
   entrypoints.

### Entrypoints

| Entrypoint | Caller | Description |
|---|---|---|
| `init` | owner | Create leash with agent, limits, whitelist |
| `fund` | anyone (payable) | Deposit CCD into the leash |
| `spend` | agent | Pay a whitelisted recipient within limits |
| `set_limits` | owner | Update budget / per-tx caps |
| `add_whitelist` | owner | Allow a recipient |
| `remove_whitelist` | owner | Block a recipient |
| `pause` / `unpause` | owner | Kill switch on/off |
| `withdraw` | owner | Withdraw CCD back to owner |
| `view` | anyone | Full state snapshot |
| `is_whitelisted` | anyone | Check a recipient |

## Concordium components used

- **Smart contracts** (Rust, `concordium-std` 11) with embedded module schema
- **Identity layer**: owner/agent accounts created from a Concordium
  identity (testnet Test IDP for this demo; mainnet uses a verified
  identity provider)
- **CCD** transfers via contract invocation
- **Concordium Client / gRPC API** (`grpc.testnet.concordium.com`) for
  deployment and interaction
- **CCDScan** for public verification of every transaction

## Testnet deployment

- Module reference: `2e362be3ace829c1e00300e16c131154ab2ccda18b68fde8a067fdfc9c4e3e66`
- Contract instance: `<13340,0>`
- CCDScan: https://testnet.ccdscan.io/contracts/13340
- Demo transactions:
  - Deploy module: https://testnet.ccdscan.io/transactions/aa86bf63e3d79e1b55a4899c0fa3a06bd95df4c81c3760bce5cdc3dded899c0c
  - Init (50 CCD funded, budget 100 CCD, per-tx cap 10 CCD): https://testnet.ccdscan.io/transactions/8447f613cc2306d6dd42d5f65833dc2cf9e36a36c7df982819a3db37a3d64bc1
  - Agent spends 5 CCD to whitelisted vendor (allowed): https://testnet.ccdscan.io/transactions/7e9f82b8239c0866dcc48a554a3cb3d2ca77920c39d57a848f8339abd2f5d37d
  - Agent tries 15 CCD (rejected, above per-tx cap): https://testnet.ccdscan.io/transactions/f51fd0bca915fd24113ad8b10966a754996a3e8505ac527072a42a9ada82b168
  - Owner hits kill switch (pause): https://testnet.ccdscan.io/transactions/e694dd25dba94e08ec58ad2f7fd8af04592aba40b3dc153b79517b982f7cc96b
  - Agent tries to spend while paused (rejected): https://testnet.ccdscan.io/transactions/b7ed1c359f34af5c31c8e5c163600c6b5d809458b03aa73cb11a534258004d12
  - Owner unpauses: https://testnet.ccdscan.io/transactions/e83ed6c73685451dceafd7fd619161cd7e974b1f7df9a418ee9c7844e2eba46f
  - Agent spends 2 CCD after unpause (allowed): https://testnet.ccdscan.io/transactions/38c2d0f44f600b3945a20bcbac0b8e67ef1240de1b47a39ead2b63a3dc41b1c9
  - Final state (via `view`): spent 7 CCD, remaining budget 93 CCD, contract balance 43 CCD, tx_count 2, paused false

## Build & test

```bash
cargo concordium build --out concordium-out/module.wasm.v1
cargo concordium test
```

## Mainnet plan

1. **Verified identities**: owner and agent accounts issued through a
   mainnet identity provider; optional Web3 ID credential for the agent
   operator (company identity) so counterparties can verify the operator.
2. **Time-window budgets**: rolling daily/weekly spend windows in addition
   to the total cap.
3. **Multi-agent policies**: one leash per agent with per-agent limits and
   a shared treasury, plus owner multisig for limit changes.
4. **CIS-2 token support**: allow the agent to spend approved tokens, not
   only CCD.
5. **Agent SDK**: a small TypeScript client so agent frameworks
   (LangChain, CrewAI, custom agents) can request payments through the
   leash with one call, and surface `Spend` events as receipts.

## License

MIT
