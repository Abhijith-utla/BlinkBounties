# BlinkBounties

NFT raffles on Solana, sold through Solana Actions (Blinks). A seller lists an NFT, buyers purchase tickets (from the web app or from a Blink on X), and when the raffle sells out a winner is drawn from verifiable randomness and the NFT is settled to them.

**Devnet only. No real money.** This project runs on Solana devnet with test SOL and test NFTs. Raffles and lotteries can be regulated or prohibited in many jurisdictions, so this repository is a technical demo and must not be pointed at mainnet or used with assets of real value.

## Status: what exists today vs. what is being built

This README separates what is on `main` today from the target design tracked in the GitHub issues. Anything under "Target design" is a specification, not a claim that it works yet.

| Area | On `main` today | Target design |
| --- | --- | --- |
| Raffle listing + ticket purchase (SOL) | Yes (`create_raffle`, `buy_tickets`) | Adds ticket ranges and a deadline (#1) |
| NFT held in escrow | No. The listing stores a title, description and image URL only. | Prize NFT locked in a vault owned by the program (#3, #4) |
| Winner selection | No. The winner popup in the UI is mock data (`MOCK_WINNERS` in `src/components/winner-modal.tsx`). | Switchboard VRF draw on-chain (#2) |
| Settlement | No. `claim_proceeds` lets the seller withdraw lamports above the rent floor. | `settle_raffle`: NFT to winner, proceeds to seller, creator royalty (#3) |
| Refund if not sold out | No | `refund_ticket` + `reclaim_prize` after the deadline (#4) |
| Program tests + CI | No (the `Anchor.toml` test script is a placeholder) | Lifecycle and security tests, GitHub Actions (#5) |
| Blink to buy 1, 2 or 3 tickets | Yes | Unchanged |

Because the current program has no prize escrow and no real draw, it should be treated as a hackathon prototype until issues #1 to #5 are merged.

<!-- VERIFY after #1, #2, #3, #4, #5 merge: update the table above so every "Target design" cell becomes a "Yes" only once it is merged and demonstrated on devnet. -->

## What the app does

- **Marketplace** (`/`, shown once a wallet is connected; a landing page is shown before that): lists raffles read from the program, and lets a connected wallet create a raffle (title, description, image URL, ticket price, max tickets) and buy tickets.
- **Raffle page** (`/raffle/[id]`): detail view for one raffle, ticket purchase, and seller controls. `[id]` is the raffle account address.
- **Blinks**: each raffle can be bought from a Solana Action so a link on X can unfurl into a buy button.
- **Landing page** (`/landing`, also the logged-out view of `/`).

## Architecture

Target flow (escrow, draw, then settle or refund). Solid boxes exist today in some form; the VRF, vault and settlement steps are the target design from issues #1 to #5.

<!-- VERIFY after #2, #3, #4 merge: confirm instruction names and the account list in this diagram match the merged program. -->

```mermaid
flowchart TD
    Seller[Seller wallet] -->|create_raffle + lock NFT| Escrow[(Raffle account + prize vault)]
    Buyer[Buyer wallet or Blink on X] -->|buy_tickets: SOL| Escrow
    Escrow --> Check{Sold out before end_time?}
    Check -->|Yes| Draw[request_draw then reveal_winner]
    Draw --> VRF[Switchboard randomness account]
    VRF --> Draw
    Draw --> Settle[settle_raffle]
    Settle -->|NFT| Winner[Winner wallet]
    Settle -->|royalty share| Creators[NFT creators]
    Settle -->|remaining proceeds| SellerOut[Seller wallet]
    Check -->|No, deadline passed| Refund[refund_ticket per buyer]
    Refund -->|spent SOL| BuyerBack[Buyer wallet]
    Check -->|No, deadline passed| Reclaim[reclaim_prize]
    Reclaim -->|NFT| SellerBack[Seller wallet]
```

Components in this repo:

- `programs/blink_bounties/src/lib.rs`: Anchor program (Anchor 0.32.1).
- `src/lib/solana.ts`: RPC connection, PDA derivation, account decoding, instruction builders.
- `src/lib/idl/blink_bounties.ts`: program IDL used by the frontend.
- `src/app/api/actions/raffle/[id]/route.ts`: Blink (Solana Action) endpoint.
- `src/app/actions.json/route.ts`: maps web URLs to Action URLs.
- `src/components/`: marketplace, raffle detail, wallet, and winner UI.

## Raffle state machine

Status names for `Open`, `Drawing` and `Drawn` come from issues #2 and #3. Today's program only has `Open` and `Closed`. The `Refundable` node below is not a stored status: per #4, refunds are allowed when the raffle is still `Open` and `now >= end_time`.

<!-- VERIFY after #1, #2, #3, #4 merge: confirm the final status enum, whether a distinct refund status exists, and which instruction closes the raffle account. -->

```mermaid
stateDiagram-v2
    [*] --> Open: create_raffle (NFT locked, end_time set)
    Open --> Open: buy_tickets (before end_time)
    Open --> Drawing: last ticket sold (before end_time)
    Drawing --> Drawing: request_draw again if no reveal after N slots
    Drawing --> Drawn: reveal_winner (winning ticket and winner stored)
    Drawn --> Settled: settle_raffle (NFT to winner, SOL split, accounts closed)
    Open --> Refundable: now >= end_time and not sold out
    Refundable --> Refundable: refund_ticket (per buyer)
    Refundable --> Closed: reclaim_prize and all tickets refunded
    Settled --> [*]
    Closed --> [*]
```

Rules from the issues:

- Buying fails once `now >= end_time` (#1).
- If the raffle sells out before `end_time` it moves to `Drawing` and can no longer be refunded (#4).
- `request_draw`, `reveal_winner`, `settle_raffle` and `refund_ticket` can be called by anyone, so a client or crank can finish a raffle even if the seller or buyers never return. `reclaim_prize` is called by the seller (#2, #3, #4).

## How randomness works

Design from issue #2, using Switchboard On-Demand randomness (commit then reveal). Not implemented on `main` yet.

<!-- VERIFY after #2 merges: confirm the switchboard-on-demand crate version, the stuck-draw slot window N, and the exact winner formula against the merged code. -->

1. **`request_draw`**: once the raffle is `Drawing` (sold out), anyone calls it. The program stores the Switchboard randomness account and the current slot on the raffle. The random value must not be revealed yet, so nobody can wait to see the value and then decide whether to call.
2. **`reveal_winner`**: once Switchboard has revealed the value, anyone calls it. The program checks that the randomness account is the one stored in step 1 and that the reveal slot is after the stored request slot. Then `winning_ticket = u64::from_le_bytes(value[..8]) % sold_tickets`. The caller also passes the `TicketRange` account that contains the winning ticket; the program checks `start <= winning_ticket < end` and records that range's buyer as the winner.
3. **Why ticket ranges**: each purchase creates a `TicketRange` account covering `[start, end)` ticket numbers (#1). This lets the program find the owner of any ticket number without looping over all buyers on-chain.
4. **Stuck draw**: if no reveal happens within N slots, anyone can call `request_draw` again with a fresh randomness account so funds are never locked in `Drawing`.
5. **Modulo bias** from `% sold_tickets` on a u64 is negligible at expected ticket counts.

## Trust assumptions

- **Program upgrade authority.** Whoever holds the program's upgrade authority can change the program, including how escrowed assets are handled. The authority key and whether it is revoked or held by a multisig are not decided here. <!-- VERIFY before launch: state who holds the upgrade authority for the devnet deployment. -->
- **VRF oracle (Switchboard).** Draw fairness depends on the Switchboard oracle network revealing a value that was committed before the reveal. A censoring or offline oracle can delay a draw; the stuck-draw path in #2 is the mitigation. <!-- VERIFY after #2 merges. -->
- **RPC provider.** The app and Blink endpoint read raffle state and build transactions through the RPC set in `NEXT_PUBLIC_SOLANA_RPC_URL`. A faulty or rate-limited RPC can show stale or missing data (the client has simple retry on rate-limit errors) but cannot move funds; users sign transactions in their own wallet.
- **Blink host.** The Blink endpoint is served by this app. Users should check the transaction their wallet shows before signing.
- **Metadata.** Title, description and image URL are stored as free text on the raffle account and are not verified against the NFT. <!-- VERIFY after #3 merges: whether the app reads metadata from the Metaplex account instead. -->
- **Devnet only.** No audit has been performed. Do not use with real assets or real money.

## Devnet program ID

```
TODO_DEVNET_PROGRAM_ID
```

<!-- VERIFY after #1 merges and the program is redeployed: replace TODO_DEVNET_PROGRAM_ID with the new devnet program ID (the layout change in #1 requires a new ID). -->

The code on `main` currently declares `3MAR3HqMntaDfPE1Vmf1XGBeCEv2dykXUCjwsMB8gF1S` (the hackathon-version program). That is the old layout and is expected to be replaced.

## Run locally

Requirements: Node.js and npm, a Solana wallet browser extension set to devnet, and devnet SOL (use the Solana devnet faucet).

```bash
npm install
```

Environment variables (set them in `.env.local`; if the repo contains a `.env.example`, copy it to `.env.local` first):

| Variable | Purpose | Fallback if unset |
| --- | --- | --- |
| `NEXT_PUBLIC_SOLANA_RPC_URL` | Solana RPC endpoint | public devnet RPC |
| `NEXT_PUBLIC_PROGRAM_ID` | Deployed program ID | program ID hardcoded in `src/lib/solana.ts` (old layout) |
| `NEXT_PUBLIC_APP_URL` | Public base URL used in Blink links | `http://localhost:3000` |

```bash
npm run dev
```

Open [http://localhost:3000](http://localhost:3000). Other scripts in `package.json`:

```bash
npm run lint        # eslint
npm run typecheck   # tsc --noEmit
npm run build       # next build
npm run start       # serve the production build
```

Blinks use absolute URLs built from `NEXT_PUBLIC_APP_URL`, so testing a Blink from X requires a publicly reachable deployment, not `localhost`.

### Build and deploy the program

Requires the Solana CLI and Anchor CLI 0.32.1 (see `Anchor.toml`).

```bash
anchor build
anchor deploy --provider.cluster devnet
```

After deploying, set `NEXT_PUBLIC_PROGRAM_ID` to the new program ID and update `Anchor.toml` and the `declare_id!` in `programs/blink_bounties/src/lib.rs`.

## Run the tests

There is no test suite on `main` today; the `Anchor.toml` test script is a placeholder and `package.json` has no `test` script. The planned suite and CI come from issue #5.

<!-- VERIFY after #5 merges: confirm the commands below, the test location (issues mention tests/blink_bounties.ts), and the CI workflow name. -->

Planned (per #1 and #5):

```bash
anchor test         # program lifecycle and security tests
npm run lint
npm run typecheck
npm run build
```

CI target: a GitHub Actions workflow running `anchor build`, `anchor test`, `npm run lint`, `npm run typecheck` and `npm run build` on every pull request, with `main` protected on that workflow.

## Blink endpoints

Served by the Next.js app. Action responses use chain ID `devnet` and Actions version `2.1`.

| Method | Path | Behavior |
| --- | --- | --- |
| `GET` | `/actions.json` | Maps `/raffle/*` to `/api/actions/raffle/*` |
| `GET` | `/api/actions/raffle/[id]` | Returns the Action metadata (title, price per ticket, image, buy buttons). `[id]` is the raffle account address. `disabled` is set when the raffle is not open. |
| `POST` | `/api/actions/raffle/[id]?quantity=N` | Takes `{ "account": "<buyer pubkey>" }` and returns an unsigned `buy_tickets` transaction. `N` must be 1, 2 or 3. Returns 409 if the raffle is not open. |
| `OPTIONS` | both paths | CORS preflight |

The raffle page URL `/raffle/<address>` is the link to share; `actions.json` lets Blink-aware clients resolve it to the Action.

<!-- VERIFY after #1 merges: the buy instruction gains accounts (TicketRange) and an end_time check; confirm the Blink POST still builds a valid transaction and that it rejects purchases after the deadline. -->

## Repository layout

```
programs/blink_bounties/   Anchor program
src/app/                   Next.js routes (pages, actions.json, Blink API)
src/components/            UI components
src/lib/                   Solana helpers and IDL
docs/launch/               Demo script, build-log draft, social drafts, grant checklist
```

See [docs/launch/grant-checklist.md](docs/launch/grant-checklist.md) for launch deliverables.
