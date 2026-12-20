# Social post drafts (LinkedIn and X)

One post per author per platform. Replace every `[VIDEO LINK]`, `[REPO LINK]`, `[LIVE LINK]` and `[...]` placeholder before posting. Post only after the demo video is published and the live app works.

Tagging: tag MLH and Solana on both platforms. Confirm the exact handles and pages before posting. <!-- VERIFY: MLH and Solana handles on X and LinkedIn page names (candidates: @MLHacks and @solana on X; Major League Hacking and Solana Foundation on LinkedIn). -->

Authors:
- Abhijith Utla: X [FILL IN: X handle], LinkedIn [FILL IN: profile]
- Deeksha Bandi: X [FILL IN: X handle], LinkedIn [FILL IN: profile]

Keep the devnet and no-real-money note in every post. Do not claim anything the video does not show.

<!-- VERIFY after #1-#8 merge and the video is recorded: every post below describes the target flow. -->

---

## X: Abhijith

Option A (video first):

```
We built BlinkBounties: NFT raffles on Solana you can buy into from a link on X.

NFT locked in escrow, tickets sold through a Blink, winner drawn with Switchboard VRF, NFT settled on-chain.

Devnet only, no real money.

Demo: [VIDEO LINK]
Code: [REPO LINK]
Try it: [LIVE LINK]

@solana @MLHacks
```

Option B (build story):

```
The hackathon version of our raffle app picked its winner with Math.random() in the browser.

So we rebuilt it: escrow, verifiable randomness, on-chain settlement and refunds. Devnet only.

[VIDEO LINK]

@solana @MLHacks
```

## X: Deeksha

Option A:

```
BlinkBounties: sell raffle tickets for an NFT straight from a post on X using Solana Actions (Blinks).

Sold-out raffles draw a winner with Switchboard VRF and settle the NFT, royalty and proceeds in one transaction. Unsold raffles refund buyers.

Devnet only, no real money.

[VIDEO LINK]
[REPO LINK]

@solana @MLHacks
```

Option B:

```
Wrote up how we went from a mocked raffle to real escrow + VRF + settlement on Solana: [DEV.TO LINK]

Demo: [VIDEO LINK]
Repo: [REPO LINK]

Devnet only. Thanks @MLHacks and @solana.
```

---

## LinkedIn: Abhijith

```
I have been building BlinkBounties with Deeksha Bandi, and we are sharing it as part of the MLH x Solana grant: [FILL IN: confirm exact program name].

What it is: NFT raffles on Solana. A seller locks an NFT in escrow, buyers purchase tickets through the web app or a Blink on X, and when the raffle sells out the winner is picked with Switchboard verifiable randomness. A single settlement transaction sends the NFT to the winner and the proceeds to the seller, with creator royalties paid from NFT metadata. If a raffle does not sell out by its deadline, buyers are refunded and the seller gets the NFT back.

Where we started: the first version only looked like a raffle. There was no escrow and the winner was mock data. The rewrite fixed that, and the build log covers what we got wrong along the way: [DEV.TO LINK]

This is a devnet project using test SOL only, not a product for real money.

Demo video: [VIDEO LINK]
Code: [REPO LINK]
Live app: [LIVE LINK]

Thank you to Major League Hacking and Solana for the support. [FILL IN: personal note about what you learned]

@Major League Hacking @Solana Foundation
```

## LinkedIn: Deeksha

```
Sharing what Abhijith Utla and I built for the MLH x Solana grant: BlinkBounties. [FILL IN: confirm exact program name]

It is an NFT raffle on Solana where tickets can be bought straight from a link on X using Solana Actions (Blinks). The prize NFT sits in program-controlled escrow, the winner is drawn with Switchboard VRF, and settlement and refunds happen on-chain.

My part: [FILL IN: what you worked on, for example the program design, tests, or CI]. The part that taught me the most: [FILL IN: a real lesson].

Devnet only, test SOL, no real money.

Demo video: [VIDEO LINK]
Build log: [DEV.TO LINK]
Code: [REPO LINK]
Live app: [LIVE LINK]

Thanks to Major League Hacking and Solana.

@Major League Hacking @Solana Foundation
```

---

## Before posting

- [ ] `[VIDEO LINK]`, `[REPO LINK]`, `[LIVE LINK]`, `[DEV.TO LINK]` all replaced with working public URLs.
- [ ] MLH and Solana tagged on each post (LinkedIn needs the tag typed in the post editor so it resolves to the page).
- [ ] Both authors have posted on both platforms.
- [ ] Post URLs recorded in [grant-checklist.md](grant-checklist.md).
