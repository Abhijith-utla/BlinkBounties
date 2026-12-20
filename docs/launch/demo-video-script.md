# Demo video script (2 to 3 minutes)

Source: GitHub issue #9. Flow: create a raffle from an NFT, buy through the Blink on X, sell out, VRF draw, settle, show the winner holding the NFT on Explorer. Record on the live deployment, on devnet only.

Target length: about 2:30. Hard limits: 2:00 minimum, 3:00 maximum.

<!-- VERIFY after #1-#6 merge and the app is redeployed: this script describes the target flow. Several steps (NFT escrow, VRF draw, settle) are not implemented on main today. Do not record until each step works on the live deploy; re-time the script after a dry run. -->

## Prerequisites checklist

Do all of these before recording. Tick each one.

- [ ] Program issues #1 to #5 merged, and the launch deploy (#8) done: program on devnet, app on the production domain, real program ID filled into the README (replace `TODO_DEVNET_PROGRAM_ID`).
- [ ] Frontend issue #6 (connect app to the new program, NFT picker, draw and settle UI) and Blink issue #7 merged and deployed. <!-- VERIFY after #6 and #7 merge: confirm the UI actually exposes create-from-NFT, draw and settle, since this script depends on it. -->
- [ ] Live app URL reachable over HTTPS and `NEXT_PUBLIC_APP_URL` set to it, `NEXT_PUBLIC_PROGRAM_ID` set to the new program ID.
- [ ] Seller wallet with devnet SOL and one test NFT (record its mint address).
- [ ] At least two buyer wallets with devnet SOL (a Blink buys at most 3 tickets per transaction, so several purchases are needed to sell out).
- [ ] Raffle parameters decided so the sell-out is quick on camera, for example a small `max_tickets` and a low ticket price. [FILL IN: max_tickets, ticket price, end_time]
- [ ] A dry run completed end to end, including the draw and settle, with the real timings noted. [FILL IN: draw duration observed]
- [ ] Blink check: the raffle link posted on X unfurls into the buy button in the browser used for recording. Issue #7 also calls for checking the Blink in the dial.to inspector and in a real X unfurl (Phantom or Backpack); a Blink-capable wallet extension may be required. <!-- VERIFY after #7: confirm the exact browser and wallet setup that renders the Blink on X. -->
- [ ] X account and post ready (can be a private or throwaway post for the recording).
- [ ] Wallet extension set to devnet. Solana Explorer open with `?cluster=devnet`.
- [ ] Screen recorder set to 1080p, notifications off, browser zoom readable, unrelated tabs and secrets hidden (no seed phrases, no private RPC keys in view).
- [ ] Captions or on-screen text for the key facts (devnet, no real money).

## Shot list and script

Narration is a draft; adjust to what the UI actually shows. Keep the tone factual.

| Time | Screen | Narration |
| --- | --- | --- |
| 0:00 to 0:15 | Landing page of the live app, then title card with repo name | "BlinkBounties lets anyone raffle an NFT on Solana and sell tickets through a link on X. This runs on devnet with test SOL only. No real money." |
| 0:15 to 0:35 | Seller wallet connected. Create-raffle form: pick the NFT, set ticket price, max tickets, deadline. Submit and approve in wallet. | "The seller picks an NFT. Creating the raffle moves the NFT into an escrow vault owned by the program, so the prize is locked before anyone buys a ticket." |
| 0:35 to 0:45 | Raffle page showing the locked NFT and the share link. Briefly show the vault on Explorer. | "The raffle page and the Blink link are generated from the raffle account." |
| 0:45 to 1:15 | Post the raffle link on X. Show it unfurl into a Blink with buy buttons. Buy with a buyer wallet. Repeat with a second buyer. | "On X the link becomes a buy button. Each purchase is a Solana transaction the buyer signs in their own wallet. Every purchase records its own range of ticket numbers." |
| 1:15 to 1:30 | Raffle page: progress bar reaches sold out, status changes to drawing. | "When the last ticket sells, the raffle stops accepting purchases and moves to the drawing state." |
| 1:30 to 2:00 | Trigger the draw from the app (request, then reveal). Show status and the winning ticket and winner address. | "The winner is picked with Switchboard verifiable randomness, in two steps: commit, then reveal. Nobody can choose the winner or decide whether to proceed after seeing the random value." [FILL IN: what the UI shows while waiting for the reveal] |
| 2:00 to 2:20 | Settle transaction. Show the success state. | "Settlement is one transaction. The NFT goes to the winner, the creator royalty is paid, and the rest of the ticket money goes to the seller." |
| 2:20 to 2:45 | Solana Explorer (devnet) for the winner wallet: NFT shown under the winner. Also show the settle transaction. | "Here is the winner's wallet on Explorer, now holding the NFT. The raffle and vault accounts are closed." |
| 2:45 to 3:00 | End card: repo URL, live app URL, "Devnet only. No real money." | "Code and live app are linked below. Thanks to MLH and Solana." [FILL IN: repo URL, live URL] |

If the whole thing runs long, cut the NFT-creation wait and the second buyer, not the Explorer proof.

## Recording notes

- Record on the live deployment, not localhost.
- Use two or more different wallets so the winner is visibly a buyer, not the seller.
- If the draw takes longer than a few seconds, cut the wait in editing and say so with an on-screen note ("wait trimmed").
- Do not show or imply mainnet, real value, or returns. Keep the devnet / no real money caption visible at the start and end.
- Export and upload (for example to YouTube unlisted or X), then paste the URL into the placeholders in `social-posts.md` and `devto-post.md`.

## After recording

- [ ] Video length is between 2:00 and 3:00.
- [ ] Every claim in the narration matches what is on screen.
- [ ] Video link added to the README, dev.to post and social posts. [FILL IN: video URL]
