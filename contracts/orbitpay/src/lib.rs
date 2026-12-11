#![no_std]
//! OrbitPay — installment-safe invoice escrow for small merchants (UMKM) on Stellar.
//!
//! A seller issues an invoice. The buyer pays in partial installments (cicilan)
//! into this contract instead of sending money straight to the seller. When the
//! invoice is fully funded the buyer confirms delivery and the seller is paid in
//! full. If the buyer goes silent after full funding, the seller can claim after
//! a grace window. If the deadline passes while the invoice is underfunded, every
//! payer is refunded exactly what they put in.

use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, symbol_short, token, Address, BytesN,
    Env, Vec,
};

/// Seconds after full funding during which only the buyer can release;
/// afterwards the seller may claim (silent-buyer protection for sellers).
pub const CLAIM_GRACE_SECONDS: u64 = 3 * 24 * 60 * 60;

#[derive(Clone, PartialEq, Debug)]
#[contracttype]
pub enum Status {
    Open = 0,     // accepting installments
    Funded = 1,   // fully paid, waiting for delivery confirmation
    Released = 2, // seller paid
    Refunded = 3, // expired underfunded, payers refunded
    Cancelled = 4,
}

#[derive(Clone, Debug)]
#[contracttype]
pub struct Invoice {
    pub seller: Address,
    pub buyer: Address,
    pub token: Address,
    pub amount: i128,
    pub paid: i128,
    pub deadline: u64,
    pub funded_at: u64,
    pub status: Status,
    pub memo_hash: BytesN<32>,
}

#[derive(Clone)]
#[contracttype]
pub enum DataKey {
    NextId,
    Invoice(u64),
    /// Amount a given payer has contributed to an invoice (for exact refunds).
    Contribution(u64, Address),
    /// All payers of an invoice, in first-payment order.
    Payers(u64),
}

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    InvoiceNotFound = 1,
    InvalidAmount = 2,
    InvalidDeadline = 3,
    NotOpen = 4,
    Expired = 5,
    Overpayment = 6,
    NotBuyer = 7,
    NotSeller = 8,
    NotFunded = 9,
    GraceNotOver = 10,
    NotExpired = 11,
    AlreadyFunded = 12,
    HasPayments = 13,
}

const TTL_THRESHOLD: u32 = 100_000;
const TTL_EXTEND: u32 = 500_000;

fn load(env: &Env, id: u64) -> Result<Invoice, Error> {
    env.storage()
        .persistent()
        .get(&DataKey::Invoice(id))
        .ok_or(Error::InvoiceNotFound)
}

fn save(env: &Env, id: u64, inv: &Invoice) {
    let key = DataKey::Invoice(id);
    env.storage().persistent().set(&key, inv);
    env.storage()
        .persistent()
        .extend_ttl(&key, TTL_THRESHOLD, TTL_EXTEND);
}

#[contract]
pub struct OrbitPay;

#[contractimpl]
impl OrbitPay {
    /// Seller creates an invoice. Returns the invoice id.
    pub fn create_invoice(
        env: Env,
        seller: Address,
        buyer: Address,
        token: Address,
        amount: i128,
        deadline: u64,
        memo_hash: BytesN<32>,
    ) -> Result<u64, Error> {
        seller.require_auth();
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        if deadline <= env.ledger().timestamp() {
            return Err(Error::InvalidDeadline);
        }
        let id: u64 = env
            .storage()
            .instance()
            .get(&DataKey::NextId)
            .unwrap_or(0);
        env.storage().instance().set(&DataKey::NextId, &(id + 1));
        save(
            &env,
            id,
            &Invoice {
                seller,
                buyer,
                token,
                amount,
                paid: 0,
                deadline,
                funded_at: 0,
                status: Status::Open,
                memo_hash,
            },
        );
        env.events()
            .publish((symbol_short!("created"), id), amount);
        Ok(id)
    }

    /// Pay an installment toward an invoice. Partial payments are the point:
    /// any amount up to the remaining balance, from any payer (buyer, family,
    /// business partner), each tracked separately for exact refunds.
    pub fn pay(env: Env, id: u64, payer: Address, amount: i128) -> Result<i128, Error> {
        payer.require_auth();
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        let mut inv = load(&env, id)?;
        if inv.status != Status::Open {
            return Err(Error::NotOpen);
        }
        if env.ledger().timestamp() > inv.deadline {
            return Err(Error::Expired);
        }
        if inv.paid + amount > inv.amount {
            return Err(Error::Overpayment);
        }
        token::Client::new(&env, &inv.token).transfer(
            &payer,
            &env.current_contract_address(),
            &amount,
        );

        let ckey = DataKey::Contribution(id, payer.clone());
        let prev: i128 = env.storage().persistent().get(&ckey).unwrap_or(0);
        if prev == 0 {
            let pkey = DataKey::Payers(id);
            let mut payers: Vec<Address> =
                env.storage().persistent().get(&pkey).unwrap_or(Vec::new(&env));
            payers.push_back(payer.clone());
            env.storage().persistent().set(&pkey, &payers);
            env.storage()
                .persistent()
                .extend_ttl(&pkey, TTL_THRESHOLD, TTL_EXTEND);
        }
        env.storage().persistent().set(&ckey, &(prev + amount));
        env.storage()
            .persistent()
            .extend_ttl(&ckey, TTL_THRESHOLD, TTL_EXTEND);

        inv.paid += amount;
        if inv.paid == inv.amount {
            inv.status = Status::Funded;
            inv.funded_at = env.ledger().timestamp();
            env.events().publish((symbol_short!("funded"), id), inv.amount);
        }
        let remaining = inv.amount - inv.paid;
        save(&env, id, &inv);
        env.events()
            .publish((symbol_short!("paid"), id, payer), amount);
        Ok(remaining)
    }

    /// Buyer confirms delivery: seller receives the full amount.
    pub fn confirm_release(env: Env, id: u64, buyer: Address) -> Result<(), Error> {
        buyer.require_auth();
        let mut inv = load(&env, id)?;
        if buyer != inv.buyer {
            return Err(Error::NotBuyer);
        }
        if inv.status != Status::Funded {
            return Err(Error::NotFunded);
        }
        inv.status = Status::Released;
        save(&env, id, &inv);
        token::Client::new(&env, &inv.token).transfer(
            &env.current_contract_address(),
            &inv.seller,
            &inv.amount,
        );
        env.events()
            .publish((symbol_short!("released"), id), inv.amount);
        Ok(())
    }

    /// Silent-buyer protection: once fully funded and the grace window has
    /// passed without the buyer confirming, the seller claims the funds.
    pub fn claim_timeout(env: Env, id: u64, seller: Address) -> Result<(), Error> {
        seller.require_auth();
        let mut inv = load(&env, id)?;
        if seller != inv.seller {
            return Err(Error::NotSeller);
        }
        if inv.status != Status::Funded {
            return Err(Error::NotFunded);
        }
        if env.ledger().timestamp() < inv.funded_at + CLAIM_GRACE_SECONDS {
            return Err(Error::GraceNotOver);
        }
        inv.status = Status::Released;
        save(&env, id, &inv);
        token::Client::new(&env, &inv.token).transfer(
            &env.current_contract_address(),
            &inv.seller,
            &inv.amount,
        );
        env.events()
            .publish((symbol_short!("claimed"), id), inv.amount);
        Ok(())
    }

    /// Deadline passed while underfunded: refund every payer exactly their
    /// contribution. Callable by anyone — refunds go to the original payers.
    pub fn refund_expired(env: Env, id: u64) -> Result<(), Error> {
        let mut inv = load(&env, id)?;
        if inv.status == Status::Funded {
            return Err(Error::AlreadyFunded);
        }
        if inv.status != Status::Open {
            return Err(Error::NotOpen);
        }
        if env.ledger().timestamp() <= inv.deadline {
            return Err(Error::NotExpired);
        }
        inv.status = Status::Refunded;
        save(&env, id, &inv);
        let payers: Vec<Address> = env
            .storage()
            .persistent()
            .get(&DataKey::Payers(id))
            .unwrap_or(Vec::new(&env));
        let client = token::Client::new(&env, &inv.token);
        for payer in payers.iter() {
            let owed: i128 = env
                .storage()
                .persistent()
                .get(&DataKey::Contribution(id, payer.clone()))
                .unwrap_or(0);
            if owed > 0 {
                client.transfer(&env.current_contract_address(), &payer, &owed);
            }
        }
        env.events()
            .publish((symbol_short!("refunded"), id), inv.paid);
        Ok(())
    }

    /// Seller cancels an invoice that has received no payments yet.
    pub fn cancel(env: Env, id: u64, seller: Address) -> Result<(), Error> {
        seller.require_auth();
        let mut inv = load(&env, id)?;
        if seller != inv.seller {
            return Err(Error::NotSeller);
        }
        if inv.status != Status::Open {
            return Err(Error::NotOpen);
        }
        if inv.paid > 0 {
            return Err(Error::HasPayments);
        }
        inv.status = Status::Cancelled;
        save(&env, id, &inv);
        env.events().publish((symbol_short!("cancelled"), id), 0i128);
        Ok(())
    }

    pub fn get_invoice(env: Env, id: u64) -> Result<Invoice, Error> {
        load(&env, id)
    }

    pub fn contribution_of(env: Env, id: u64, payer: Address) -> i128 {
        env.storage()
            .persistent()
            .get(&DataKey::Contribution(id, payer))
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod test;
