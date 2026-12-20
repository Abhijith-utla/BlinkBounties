# dev.to post draft: build log

Front matter for dev.to (adjust before publishing):

```
title: [FILL IN: final title, e.g. "From a faked raffle to an escrowed one: building BlinkBounties on Solana"]
published: false
tags: solana, rust, webdev, blockchain
cover_image: [FILL IN: cover image URL]
```

<!-- VERIFY after #1-#8 merge: this draft describes the target design for escrow, VRF and settlement. Every claim in sections 3 to 6 must be checked against the merged code and the devnet deployment before publishing. Replace every [FILL IN] slot with a real result or delete the sentence. Do not publish with placeholders. -->

---

## Draft

Disclosure up front: this runs on Solana devnet with test SOL. It is a technical project, not a gambling product, and it should not be used with real money (raffles can be regulated or illegal depending on where you live).

Links: repo [FILL IN: repo URL] | live app [FILL IN: live URL] | demo video [FILL IN: video URL]

### 1. What we built

BlinkBounties is an NFT raffle on Solana. A seller lists an NFT, buyers buy tickets from the web app or from a Blink (a Solana Action link) on X, and when the raffle sells out a winner is drawn and the NFT is settled to them. [FILL IN: one sentence on the hackathon this started at and what changed since]

### 2. What the hackathon version faked

The first version looked like a raffle, but several parts were not real. This is what the code did on `main` before the rewrite:

- **No escrow.** A listing was an account with a title, a description and an image URL. The NFT was never locked anywhere, so nothing guaranteed the prize existed or could be delivered.
- **A fake winner.** The "Winner Announced" popup picked an address from a hard-coded list (`MOCK_WINNERS`) using `Math.random()` in the browser. No on-chain draw happened and nothing was recorded.
- **Seller could take the money at any time.** `claim_proceeds` let the seller withdraw all lamports above the rent floor with no check on how many tickets were sold or whether a winner existed.
- **Buyers could not get a refund.** There was no deadline and no refund path.
- **Buyers were a running total.** `BuyerPosition` stored only a ticket count and amount per buyer, so a random ticket number could not be mapped to an owner on-chain.

[FILL IN: any other shortcuts you remember, honestly stated]

### 3. Escrow

[FILL IN after #3 merges: how the NFT is locked at `create_raffle`, which token program(s) are supported (classic SPL and Token-2022 are in scope per #5), and anything that surprised you.]

The design: the NFT moves into a vault owned by the program when the raffle is created. It only leaves through `settle_raffle` (to the winner) or `reclaim_prize` (back to the seller after the deadline, if the raffle did not fill).

### 4. Ticket ranges and the draw

The key data-model change was making each purchase its own `TicketRange` account covering `[start, end)` ticket numbers. A per-buyer total is not enough: if buyer A buys 2, buyer B buys 3, then A buys 1 more, A's tickets are not one block. With ranges, the winner passes in the one range that contains the winning number and the program checks it, with no loop over buyers (a loop that Solana programs cannot afford on-chain).

For randomness we used Switchboard On-Demand randomness with commit-reveal:

1. `request_draw` stores the randomness account and the current slot while the value is still unrevealed.
2. `reveal_winner` checks it is the same account and that the reveal came after the request, then computes `winning_ticket = u64::from_le_bytes(value[..8]) % sold_tickets`.

The commit-before-reveal order matters: it stops someone from waiting to see the random value and then choosing whether to call. We also added a stuck-draw path so a missing reveal cannot lock the NFT and the SOL forever.

[FILL IN after #2 merges: crate version used, whether it worked with Anchor 0.32.1 without workarounds, what the localnet testing setup looked like, observed draw latency on devnet]

### 5. Settlement and refunds

`settle_raffle` is one instruction anyone can call once the raffle is drawn: NFT to the winner (their token account is created by the caller so the winner does not have to be online), the royalty to the NFT's creators from the Metaplex metadata, and the rest to the seller, then the vault and raffle accounts are closed. It replaced `claim_proceeds`, so there is a single way for money to leave the raffle.

If the raffle does not sell out before its deadline, buyers get exactly what they spent back with `refund_ticket` (callable by anyone, so a crank can refund everyone) and the seller gets the NFT back with `reclaim_prize`.

[FILL IN after #3 and #4 merge: how royalty rounding is handled, what happens for NFTs with no metadata, and one concrete bug or edge case you hit]

### 6. Blinks

The Blink endpoint builds an unsigned `buy_tickets` transaction and the buyer signs it in their wallet. [FILL IN after #7: how the action behaves when the raffle is sold out or ended, and what you saw testing in the dial.to inspector and on X]

### 7. Testing and CI

[FILL IN after #5 merges: what the lifecycle and security tests cover, how time was moved forward for the deadline tests (short `end_time` or bankrun/litesvm), and what CI runs on each PR. Report real numbers only, for example test count and CI duration.]

### 8. What we learned

[FILL IN: 3 to 5 real lessons. Candidate topics to confirm or replace with your own experience:]

- Designing the account layout once, up front, instead of changing it per feature (a layout change means a new program ID).
- Why a per-purchase range account beat a per-buyer total.
- What "anyone can call" instructions buy you in terms of liveness.
- [FILL IN: what was harder than expected]
- [FILL IN: what you would do differently]

### 9. Trust assumptions and limits

Being plain about this: the program upgrade authority can change the program [FILL IN: who holds it on devnet], draw fairness relies on the Switchboard oracle network, the app depends on an RPC provider, and the program has not been audited. It is devnet only.

### 10. Try it

- Repo: [FILL IN: repo URL]
- Live app: [FILL IN: live URL]
- Demo video: [FILL IN: video URL]
- Devnet program: [FILL IN: program ID and Explorer link]

Thanks to MLH and Solana for the grant program. [FILL IN: confirm program wording]
