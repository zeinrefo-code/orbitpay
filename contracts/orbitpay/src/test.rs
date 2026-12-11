#![cfg(test)]
use super::*;
use soroban_sdk::{
    testutils::{Address as _, Ledger as _},
    token, Address, BytesN, Env,
};

struct Setup {
    env: Env,
    client: OrbitPayClient<'static>,
    token: Address,
    seller: Address,
    buyer: Address,
}

fn setup() -> Setup {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_700_000_000);
    let contract_id = env.register(OrbitPay, ());
    let client = OrbitPayClient::new(&env, &contract_id);
    let admin = Address::generate(&env);
    let token = env
        .register_stellar_asset_contract_v2(admin.clone())
        .address();
    let seller = Address::generate(&env);
    let buyer = Address::generate(&env);
    token::StellarAssetClient::new(&env, &token).mint(&buyer, &10_000);
    Setup { env, client, token, seller, buyer }
}

fn invoice(s: &Setup, amount: i128, deadline: u64) -> u64 {
    s.client.create_invoice(
        &s.seller,
        &s.buyer,
        &s.token,
        &amount,
        &deadline,
        &BytesN::from_array(&s.env, &[7u8; 32]),
    )
}

fn balance(s: &Setup, who: &Address) -> i128 {
    token::Client::new(&s.env, &s.token).balance(who)
}

#[test]
fn installments_then_release_pays_seller() {
    let s = setup();
    let id = invoice(&s, 1_000, 1_700_100_000);
    assert_eq!(s.client.pay(&id, &s.buyer, &400), 600);
    assert_eq!(s.client.pay(&id, &s.buyer, &600), 0);
    assert_eq!(s.client.get_invoice(&id).status, Status::Funded);
    s.client.confirm_release(&id, &s.buyer);
    assert_eq!(balance(&s, &s.seller), 1_000);
    assert_eq!(balance(&s, &s.buyer), 9_000);
    assert_eq!(s.client.get_invoice(&id).status, Status::Released);
}

#[test]
fn multiple_payers_tracked_and_refunded_exactly_on_expiry() {
    let s = setup();
    let helper = Address::generate(&s.env);
    token::StellarAssetClient::new(&s.env, &s.token).mint(&helper, &500);
    let id = invoice(&s, 1_000, 1_700_100_000);
    s.client.pay(&id, &s.buyer, &300);
    s.client.pay(&id, &helper, &200);
    assert_eq!(s.client.contribution_of(&id, &helper), 200);
    s.env.ledger().set_timestamp(1_700_100_001);
    s.client.refund_expired(&id);
    assert_eq!(balance(&s, &s.buyer), 10_000);
    assert_eq!(balance(&s, &helper), 500);
    assert_eq!(balance(&s, &s.seller), 0);
    assert_eq!(s.client.get_invoice(&id).status, Status::Refunded);
}

#[test]
fn overpayment_rejected() {
    let s = setup();
    let id = invoice(&s, 1_000, 1_700_100_000);
    assert_eq!(
        s.client.try_pay(&id, &s.buyer, &1_001),
        Err(Ok(Error::Overpayment))
    );
}

#[test]
fn silent_buyer_seller_claims_after_grace() {
    let s = setup();
    let id = invoice(&s, 1_000, 1_700_100_000);
    s.client.pay(&id, &s.buyer, &1_000);
    assert_eq!(
        s.client.try_claim_timeout(&id, &s.seller),
        Err(Ok(Error::GraceNotOver))
    );
    s.env
        .ledger()
        .set_timestamp(1_700_000_000 + CLAIM_GRACE_SECONDS + 1);
    s.client.claim_timeout(&id, &s.seller);
    assert_eq!(balance(&s, &s.seller), 1_000);
}

#[test]
fn funded_invoice_cannot_be_refunded() {
    let s = setup();
    let id = invoice(&s, 1_000, 1_700_100_000);
    s.client.pay(&id, &s.buyer, &1_000);
    s.env.ledger().set_timestamp(1_700_200_000);
    assert_eq!(
        s.client.try_refund_expired(&id),
        Err(Ok(Error::AlreadyFunded))
    );
}

#[test]
fn only_buyer_can_release_and_only_seller_can_claim() {
    let s = setup();
    let stranger = Address::generate(&s.env);
    let id = invoice(&s, 1_000, 1_700_100_000);
    s.client.pay(&id, &s.buyer, &1_000);
    assert_eq!(
        s.client.try_confirm_release(&id, &stranger),
        Err(Ok(Error::NotBuyer))
    );
    s.env
        .ledger()
        .set_timestamp(1_700_000_000 + CLAIM_GRACE_SECONDS + 1);
    assert_eq!(
        s.client.try_claim_timeout(&id, &stranger),
        Err(Ok(Error::NotSeller))
    );
}

#[test]
fn cancel_only_before_any_payment() {
    let s = setup();
    let id = invoice(&s, 1_000, 1_700_100_000);
    s.client.pay(&id, &s.buyer, &10);
    assert_eq!(
        s.client.try_cancel(&id, &s.seller),
        Err(Ok(Error::HasPayments))
    );
    let id2 = invoice(&s, 500, 1_700_100_000);
    s.client.cancel(&id2, &s.seller);
    assert_eq!(s.client.get_invoice(&id2).status, Status::Cancelled);
}

#[test]
fn expired_invoice_rejects_payment_and_bad_inputs_rejected() {
    let s = setup();
    let id = invoice(&s, 1_000, 1_700_100_000);
    s.env.ledger().set_timestamp(1_700_100_001);
    assert_eq!(
        s.client.try_pay(&id, &s.buyer, &10),
        Err(Ok(Error::Expired))
    );
    assert_eq!(
        s.client.try_create_invoice(
            &s.seller,
            &s.buyer,
            &s.token,
            &0,
            &1_700_200_000,
            &BytesN::from_array(&s.env, &[1u8; 32]),
        ),
        Err(Ok(Error::InvalidAmount))
    );
}
