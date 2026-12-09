//! Agent Leash — a safety harness for autonomous AI agents on Concordium.
//!
//! The contract holds CCD that an AI agent may spend, but only within
//! hard on-chain guardrails set by the human owner:
//!
//! * **Budget cap** — total spend can never exceed `budget_limit`.
//! * **Per-transaction cap** — a single spend can never exceed `per_tx_limit`.
//! * **Recipient whitelist** — the agent can only pay whitelisted accounts.
//! * **Kill switch** — the owner can pause the agent instantly; while paused
//!   every spend is rejected.
//!
//! Only the designated `agent` account may call `spend`. Only the `owner`
//! may change guardrails, pause/unpause, or withdraw the remaining balance.
//! Every spend emits an event so the agent's actions are fully auditable
//! on-chain. Concordium's identity layer ties the owner and agent accounts
//! to verified identities, which is what makes this a *trusted* agent
//! setup rather than an anonymous hot wallet.

#![no_std]

use concordium_std::*;

/// Contract state.
#[derive(Serial, DeserialWithState)]
#[concordium(state_parameter = "S")]
struct State<S = StateApi> {
    /// Human owner who controls the guardrails.
    owner: AccountAddress,
    /// The AI agent account allowed to spend.
    agent: AccountAddress,
    /// Total spend cap (microCCD).
    budget_limit: Amount,
    /// Maximum size of a single spend (microCCD).
    per_tx_limit: Amount,
    /// Total amount spent so far.
    spent: Amount,
    /// Kill switch: when true, all spends are rejected.
    paused: bool,
    /// Number of successful spends.
    tx_count: u64,
    /// Accounts the agent is allowed to pay.
    whitelist: StateMap<AccountAddress, bool, S>,
}

/// Parameters for initialising the contract.
#[derive(Serialize, SchemaType)]
struct InitParams {
    /// The AI agent account allowed to spend.
    agent: AccountAddress,
    /// Total spend cap in microCCD.
    budget_limit: Amount,
    /// Maximum size of a single spend in microCCD.
    per_tx_limit: Amount,
    /// Initial whitelist of allowed recipients.
    whitelist: Vec<AccountAddress>,
}

/// Parameters for the `spend` entrypoint.
#[derive(Serialize, SchemaType)]
struct SpendParams {
    /// Recipient of the payment (must be whitelisted).
    recipient: AccountAddress,
    /// Amount to pay in microCCD.
    amount: Amount,
    /// Short human-readable reason for the payment (audit trail).
    memo: String,
}

/// Parameters for `set_limits`.
#[derive(Serialize, SchemaType)]
struct SetLimitsParams {
    budget_limit: Amount,
    per_tx_limit: Amount,
}

/// Parameters for whitelist updates.
#[derive(Serialize, SchemaType)]
struct WhitelistParams {
    account: AccountAddress,
}

/// Parameters for `withdraw`.
#[derive(Serialize, SchemaType)]
struct WithdrawParams {
    amount: Amount,
}

/// Parameters for the `is_whitelisted` view.
#[derive(Serialize, SchemaType)]
struct IsWhitelistedParams {
    account: AccountAddress,
}

/// View returned by the `view` entrypoint.
#[derive(Serialize, SchemaType)]
struct StateView {
    owner: AccountAddress,
    agent: AccountAddress,
    budget_limit: Amount,
    per_tx_limit: Amount,
    spent: Amount,
    remaining_budget: Amount,
    paused: bool,
    tx_count: u64,
    balance: Amount,
}

/// Events emitted by the contract.
#[derive(Serialize, SchemaType)]
enum Event {
    /// The agent made a payment.
    Spend {
        recipient: AccountAddress,
        amount: Amount,
        memo: String,
        tx_count: u64,
    },
    /// The owner changed the budget / per-tx limits.
    LimitsUpdated {
        budget_limit: Amount,
        per_tx_limit: Amount,
    },
    /// An account was added to or removed from the whitelist.
    WhitelistUpdated { account: AccountAddress, allowed: bool },
    /// The kill switch was flipped.
    PauseChanged { paused: bool },
    /// The owner withdrew funds.
    Withdraw { amount: Amount },
    /// Funds were deposited into the leash.
    Funded { amount: Amount },
}

/// Errors returned by the contract.
#[derive(Serialize, Debug, PartialEq, Eq, Reject, SchemaType)]
enum Error {
    /// Parameter parsing failed.
    #[from(ParseError)]
    ParseParams,
    /// Caller is not the owner.
    NotOwner,
    /// Caller is not the designated agent.
    NotAgent,
    /// The kill switch is on.
    Paused,
    /// Recipient is not on the whitelist.
    NotWhitelisted,
    /// Spend exceeds the per-transaction limit.
    ExceedsPerTxLimit,
    /// Spend would exceed the total budget.
    ExceedsBudget,
    /// Contract balance is too low for this spend.
    InsufficientBalance,
    /// Invalid parameter (e.g. zero amount).
    InvalidParams,
    /// Logging an event failed.
    LogFull,
    /// A transfer failed.
    TransferFailed,
}

impl From<LogError> for Error {
    fn from(_: LogError) -> Self {
        Error::LogFull
    }
}

impl From<TransferError> for Error {
    fn from(_: TransferError) -> Self {
        Error::TransferFailed
    }
}

type ContractResult<A> = Result<A, Error>;

/// Helper: the sender must be the owner account.
fn ensure_owner<S>(state: &State<S>, ctx: &ReceiveContext) -> ContractResult<()> {
    match ctx.sender() {
        Address::Account(addr) if addr == state.owner => Ok(()),
        _ => Err(Error::NotOwner),
    }
}

/// Initialise the leash. The sender becomes the owner.
#[init(contract = "agent_leash", parameter = "InitParams", event = "Event", payable)]
fn init(ctx: &InitContext, state_builder: &mut StateBuilder, _amount: Amount) -> InitResult<State> {
    let params: InitParams = ctx.parameter_cursor().get()?;
    let owner = ctx.init_origin();
    let mut whitelist = state_builder.new_map();
    for account in params.whitelist.iter() {
        whitelist.insert(*account, true);
    }
    Ok(State {
        owner,
        agent: params.agent,
        budget_limit: params.budget_limit,
        per_tx_limit: params.per_tx_limit,
        spent: Amount::zero(),
        paused: false,
        tx_count: 0,
        whitelist,
    })
}

/// Deposit CCD into the leash (payable). Anyone may fund; typically the owner.
#[receive(
    contract = "agent_leash",
    name = "fund",
    payable,
    error = "Error",
    enable_logger
)]
fn fund(
    _ctx: &ReceiveContext,
    _host: &Host<State>,
    amount: Amount,
    logger: &mut impl HasLogger,
) -> ContractResult<()> {
    if amount.micro_ccd == 0 {
        return Err(Error::InvalidParams);
    }
    logger.log(&Event::Funded { amount })?;
    Ok(())
}

/// The agent spends CCD to a whitelisted recipient, within the guardrails.
#[receive(
    contract = "agent_leash",
    name = "spend",
    parameter = "SpendParams",
    mutable,
    error = "Error",
    enable_logger
)]
fn spend(
    ctx: &ReceiveContext,
    host: &mut Host<State>,
    logger: &mut impl HasLogger,
) -> ContractResult<()> {
    let params: SpendParams = ctx.parameter_cursor().get()?;

    // Only the designated agent may spend.
    match ctx.sender() {
        Address::Account(addr) if addr == host.state().agent => {}
        _ => return Err(Error::NotAgent),
    }

    let state = host.state();
    if state.paused {
        return Err(Error::Paused);
    }
    if params.amount.micro_ccd == 0 {
        return Err(Error::InvalidParams);
    }
    if params.amount > state.per_tx_limit {
        return Err(Error::ExceedsPerTxLimit);
    }
    let new_spent = state
        .spent
        .micro_ccd
        .checked_add(params.amount.micro_ccd)
        .ok_or(Error::ExceedsBudget)?;
    if new_spent > state.budget_limit.micro_ccd {
        return Err(Error::ExceedsBudget);
    }
    let whitelisted = state
        .whitelist
        .get(&params.recipient)
        .map(|v| *v)
        .unwrap_or(false);
    if !whitelisted {
        return Err(Error::NotWhitelisted);
    }
    if host.self_balance() < params.amount {
        return Err(Error::InsufficientBalance);
    }

    // Effects before interaction: update accounting, then transfer.
    let state = host.state_mut();
    state.spent = Amount::from_micro_ccd(new_spent);
    state.tx_count += 1;
    let tx_count = state.tx_count;

    host.invoke_transfer(&params.recipient, params.amount)?;
    logger.log(&Event::Spend {
        recipient: params.recipient,
        amount: params.amount,
        memo: params.memo,
        tx_count,
    })?;
    Ok(())
}

/// Owner updates the budget and per-transaction limits.
#[receive(
    contract = "agent_leash",
    name = "set_limits",
    parameter = "SetLimitsParams",
    mutable,
    error = "Error",
    enable_logger
)]
fn set_limits(
    ctx: &ReceiveContext,
    host: &mut Host<State>,
    logger: &mut impl HasLogger,
) -> ContractResult<()> {
    ensure_owner(host.state(), ctx)?;
    let params: SetLimitsParams = ctx.parameter_cursor().get()?;
    let state = host.state_mut();
    state.budget_limit = params.budget_limit;
    state.per_tx_limit = params.per_tx_limit;
    logger.log(&Event::LimitsUpdated {
        budget_limit: params.budget_limit,
        per_tx_limit: params.per_tx_limit,
    })?;
    Ok(())
}

/// Owner adds an account to the whitelist.
#[receive(
    contract = "agent_leash",
    name = "add_whitelist",
    parameter = "WhitelistParams",
    mutable,
    error = "Error",
    enable_logger
)]
fn add_whitelist(
    ctx: &ReceiveContext,
    host: &mut Host<State>,
    logger: &mut impl HasLogger,
) -> ContractResult<()> {
    ensure_owner(host.state(), ctx)?;
    let params: WhitelistParams = ctx.parameter_cursor().get()?;
    host.state_mut().whitelist.insert(params.account, true);
    logger.log(&Event::WhitelistUpdated {
        account: params.account,
        allowed: true,
    })?;
    Ok(())
}

/// Owner removes an account from the whitelist.
#[receive(
    contract = "agent_leash",
    name = "remove_whitelist",
    parameter = "WhitelistParams",
    mutable,
    error = "Error",
    enable_logger
)]
fn remove_whitelist(
    ctx: &ReceiveContext,
    host: &mut Host<State>,
    logger: &mut impl HasLogger,
) -> ContractResult<()> {
    ensure_owner(host.state(), ctx)?;
    let params: WhitelistParams = ctx.parameter_cursor().get()?;
    host.state_mut().whitelist.insert(params.account, false);
    logger.log(&Event::WhitelistUpdated {
        account: params.account,
        allowed: false,
    })?;
    Ok(())
}

/// Owner flips the kill switch on: the agent can no longer spend.
#[receive(
    contract = "agent_leash",
    name = "pause",
    mutable,
    error = "Error",
    enable_logger
)]
fn pause(
    ctx: &ReceiveContext,
    host: &mut Host<State>,
    logger: &mut impl HasLogger,
) -> ContractResult<()> {
    ensure_owner(host.state(), ctx)?;
    host.state_mut().paused = true;
    logger.log(&Event::PauseChanged { paused: true })?;
    Ok(())
}

/// Owner flips the kill switch off: the agent may spend again.
#[receive(
    contract = "agent_leash",
    name = "unpause",
    mutable,
    error = "Error",
    enable_logger
)]
fn unpause(
    ctx: &ReceiveContext,
    host: &mut Host<State>,
    logger: &mut impl HasLogger,
) -> ContractResult<()> {
    ensure_owner(host.state(), ctx)?;
    host.state_mut().paused = false;
    logger.log(&Event::PauseChanged { paused: false })?;
    Ok(())
}

/// Owner withdraws CCD from the leash.
#[receive(
    contract = "agent_leash",
    name = "withdraw",
    parameter = "WithdrawParams",
    mutable,
    error = "Error",
    enable_logger
)]
fn withdraw(
    ctx: &ReceiveContext,
    host: &mut Host<State>,
    logger: &mut impl HasLogger,
) -> ContractResult<()> {
    ensure_owner(host.state(), ctx)?;
    let params: WithdrawParams = ctx.parameter_cursor().get()?;
    if params.amount.micro_ccd == 0 || host.self_balance() < params.amount {
        return Err(Error::InsufficientBalance);
    }
    let owner = host.state().owner;
    host.invoke_transfer(&owner, params.amount)?;
    logger.log(&Event::Withdraw {
        amount: params.amount,
    })?;
    Ok(())
}

/// View the full leash state.
#[receive(
    contract = "agent_leash",
    name = "view",
    return_value = "StateView",
    error = "Error"
)]
fn view(_ctx: &ReceiveContext, host: &Host<State>) -> ContractResult<StateView> {
    let state = host.state();
    let remaining_budget = Amount::from_micro_ccd(
        state
            .budget_limit
            .micro_ccd
            .saturating_sub(state.spent.micro_ccd),
    );
    Ok(StateView {
        owner: state.owner,
        agent: state.agent,
        budget_limit: state.budget_limit,
        per_tx_limit: state.per_tx_limit,
        spent: state.spent,
        remaining_budget,
        paused: state.paused,
        tx_count: state.tx_count,
        balance: host.self_balance(),
    })
}

/// Check whether an account is whitelisted.
#[receive(
    contract = "agent_leash",
    name = "is_whitelisted",
    parameter = "IsWhitelistedParams",
    return_value = "bool",
    error = "Error"
)]
fn is_whitelisted(ctx: &ReceiveContext, host: &Host<State>) -> ContractResult<bool> {
    let params: IsWhitelistedParams = ctx.parameter_cursor().get()?;
    Ok(host
        .state()
        .whitelist
        .get(&params.account)
        .map(|v| *v)
        .unwrap_or(false))
}

#[cfg(test)]
mod roundtrip_tests {
    use super::*;
    use concordium_std::{from_bytes, to_bytes};

    #[test]
    fn init_params_roundtrip() {
        let params = InitParams {
            agent: AccountAddress([2u8; 32]),
            budget_limit: Amount::from_ccd(100),
            per_tx_limit: Amount::from_ccd(10),
            whitelist: vec![AccountAddress([3u8; 32])],
        };
        let bytes = to_bytes(&params);
        assert_eq!(bytes.len(), 84, "serialized len: {:?}", bytes);
        let back: InitParams = from_bytes(&bytes).expect("deserialize");
        assert_eq!(back.agent, params.agent);
        assert_eq!(back.whitelist.len(), 1);
    }
}
