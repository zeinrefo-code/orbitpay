# OrbitPay — installment-safe invoice escrow for small merchants

Built for **Stellar Hacks: Full Orbit** (DoraHacks).

## The problem

Indonesia has 60M+ micro/small businesses (UMKM). A warung owner buying stock
from a supplier, or a small shop ordering from a distributor, very often pays
in **installments (cicilan)** — and today that money goes straight to the
seller's account with zero protection. If the goods never arrive, the
installments are gone. Sellers have the mirror problem: ship on trust, get
ghosted before the last installment.

## The solution

OrbitPay is a Soroban escrow contract built around how UMKM actually pay:

1. **Seller issues an invoice** (token, amount, deadline) and shares a payment
   link / SEP-7 QR code — phone-first, no app install.
2. **Buyer pays in installments** into escrow. Partial payments from multiple
   payers (buyer, family, business partner) are tracked individually.
3. **Fully funded → buyer confirms delivery → seller is paid in full.**
4. **Silent buyer?** After full funding plus a 3-day grace window, the seller
   can claim — sellers aren't held hostage.
5. **Deadline passes underfunded?** Every payer is refunded exactly what they
   put in, automatically. Nobody's cicilan disappears.

## Contract

`contracts/orbitpay` — Soroban (Rust, soroban-sdk 23).

| Function | Who | What |
| --- | --- | --- |
| `create_invoice` | seller | issue invoice, returns id |
| `pay` | anyone | pay an installment (partial OK, overpayment rejected) |
| `confirm_release` | buyer | delivery confirmed, seller paid |
| `claim_timeout` | seller | claim after funded + grace window |
| `refund_expired` | anyone | refund all payers after underfunded expiry |
| `cancel` | seller | cancel before any payment |
| `get_invoice` / `contribution_of` | anyone | read state |

Works with any Stellar Asset Contract token (testnet USDC / XLM SAC).

## Run tests

```bash
cargo test
```

## Status

- [x] Contract + unit tests
- [ ] Testnet deployment + end-to-end demo transactions
- [ ] Static frontend (payment link + SEP-7 QR) on GitHub Pages
- [ ] Demo video

Testnet only. No mainnet funds are used anywhere in this project.
