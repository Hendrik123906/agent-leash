//! Integration tests for Agent Leash, run against the compiled module.

use concordium_smart_contract_testing::*;
use concordium_std::{AccountAddress, Amount, Serialize};

const OWNER: AccountAddress = AccountAddress([1u8; 32]);
const AGENT: AccountAddress = AccountAddress([2u8; 32]);
const VENDOR: AccountAddress = AccountAddress([3u8; 32]);
const STRANGER: AccountAddress = AccountAddress([4u8; 32]);

const SIGNER: Signer = Signer::with_one_key();
const ACC_INITIAL_BALANCE: Amount = Amount::from_ccd(10000);

// Mirror of the contract's parameter types for test encoding.
#[derive(Serialize)]
struct InitParams {
    agent: AccountAddress,
    budget_limit: Amount,
    per_tx_limit: Amount,
    whitelist: Vec<AccountAddress>,
}

#[derive(Serialize)]
struct SpendParams {
    recipient: AccountAddress,
    amount: Amount,
    memo: String,
}

fn deploy() -> (Chain, ContractAddress) {
    let mut chain = Chain::builder().build().expect("chain builds");
    for account in [OWNER, AGENT, VENDOR, STRANGER] {
        chain.create_account(Account::new(account, ACC_INITIAL_BALANCE));
    }
    let module = module_load_v1("concordium-out/module.wasm.v1").expect("module exists");
    let deployment = chain
        .module_deploy_v1(SIGNER, OWNER, module)
        .expect("module deploy");
    let init_params = InitParams {
        agent: AGENT,
        budget_limit: Amount::from_ccd(100),
        per_tx_limit: Amount::from_ccd(10),
        whitelist: vec![VENDOR],
    };
    let init = chain
        .contract_init(
            SIGNER,
            OWNER,
            Energy::from(10000),
            InitContractPayload {
                amount: Amount::from_ccd(50),
                mod_ref: deployment.module_reference,
                init_name: OwnedContractName::new_unchecked("init_agent_leash".to_string()),
                param: OwnedParameter::from_serial(&init_params).expect("serialize init params"),
            },
        )
        .expect("contract init");
    (chain, init.contract_address)
}

fn spend(
    chain: &mut Chain,
    contract: ContractAddress,
    sender: AccountAddress,
    recipient: AccountAddress,
    amount: Amount,
) -> Result<ContractInvokeSuccess, ContractInvokeError> {
    let param = OwnedParameter::from_serial(&SpendParams {
        recipient,
        amount,
        memo: "test spend".to_string(),
    })
    .expect("serialize spend params");
    chain.contract_update(
        SIGNER,
        sender,
        Address::Account(sender),
        Energy::from(10000),
        UpdateContractPayload {
            amount: Amount::zero(),
            address: contract,
            receive_name: OwnedReceiveName::new_unchecked("agent_leash.spend".to_string()),
            message: param,
        },
    )
}

fn simple_update(
    chain: &mut Chain,
    contract: ContractAddress,
    sender: AccountAddress,
    name: &str,
    amount: Amount,
) -> Result<ContractInvokeSuccess, ContractInvokeError> {
    chain.contract_update(
        SIGNER,
        sender,
        Address::Account(sender),
        Energy::from(10000),
        UpdateContractPayload {
            amount,
            address: contract,
            receive_name: OwnedReceiveName::new_unchecked(name.to_string()),
            message: OwnedParameter::empty(),
        },
    )
}

#[test]
fn agent_can_spend_within_guardrails() {
    let (mut chain, contract) = deploy();
    let res = spend(&mut chain, contract, AGENT, VENDOR, Amount::from_ccd(5));
    assert!(res.is_ok(), "spend within limits should succeed: {:?}", res.err());
    assert_eq!(
        chain.contract_balance(contract).expect("balance"),
        Amount::from_ccd(45)
    );
}

#[test]
fn non_agent_cannot_spend() {
    let (mut chain, contract) = deploy();
    let res = spend(&mut chain, contract, STRANGER, VENDOR, Amount::from_ccd(5));
    assert!(res.is_err(), "stranger must not spend");
}

#[test]
fn non_whitelisted_recipient_rejected() {
    let (mut chain, contract) = deploy();
    let res = spend(&mut chain, contract, AGENT, STRANGER, Amount::from_ccd(5));
    assert!(res.is_err(), "non-whitelisted recipient must be rejected");
}

#[test]
fn per_tx_limit_enforced() {
    let (mut chain, contract) = deploy();
    let res = spend(&mut chain, contract, AGENT, VENDOR, Amount::from_ccd(11));
    assert!(res.is_err(), "spend above per-tx limit must be rejected");
}

#[test]
fn budget_limit_enforced() {
    let (mut chain, contract) = deploy();
    // Top up so the budget guard (100 CCD) fires before the balance guard.
    simple_update(&mut chain, contract, OWNER, "agent_leash.fund", Amount::from_ccd(100))
        .expect("fund");
    for _ in 0..10 {
        let res = spend(&mut chain, contract, AGENT, VENDOR, Amount::from_ccd(10));
        assert!(res.is_ok(), "spend within budget should succeed");
    }
    let res = spend(&mut chain, contract, AGENT, VENDOR, Amount::from_ccd(1));
    assert!(res.is_err(), "spend beyond total budget must be rejected");
}

#[test]
fn kill_switch_blocks_spends() {
    let (mut chain, contract) = deploy();
    simple_update(&mut chain, contract, OWNER, "agent_leash.pause", Amount::zero())
        .expect("pause");
    let res = spend(&mut chain, contract, AGENT, VENDOR, Amount::from_ccd(5));
    assert!(res.is_err(), "paused leash must reject spends");
    // Owner unpauses; agent can spend again.
    simple_update(&mut chain, contract, OWNER, "agent_leash.unpause", Amount::zero())
        .expect("unpause");
    let res = spend(&mut chain, contract, AGENT, VENDOR, Amount::from_ccd(5));
    assert!(res.is_ok(), "unpaused leash must accept spends");
}
