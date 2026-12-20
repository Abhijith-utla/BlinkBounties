# Grant final-check checklist

Due date: **2027-01-07** (issue #9, MLH grant launch).

Status column: all items start unchecked. Tick only after you have personally verified the item in a logged-out browser. Confirm the exact grant requirements against the official grant page before ticking the last row. <!-- VERIFY: the requirement list below comes from issue #9, not from the grant's own rules. Compare against the official grant requirements. -->

| Status | Requirement | How to verify | Owner | Evidence (URL) |
| --- | --- | --- | --- | --- |
| [ ] | Public repo | Open the repo URL in a logged-out browser; code and README visible | [FILL IN] | [FILL IN] |
| [ ] | README rewritten and accurate | No mention of the old bounty app; program ID filled in (no `TODO_DEVNET_PROGRAM_ID`); no `VERIFY` comments left unresolved | [FILL IN] | [FILL IN] |
| [ ] | Program deployed on devnet | Program ID resolves on Solana Explorer (devnet); upgrade authority decision written in README | [FILL IN] | [FILL IN] |
| [ ] | Live app link works | Open production URL; create, buy and settle a raffle end to end on devnet | [FILL IN] | [FILL IN] |
| [ ] | Blink works on the live domain | `/actions.json` and `/api/actions/raffle/<id>` respond; Blink renders on X | [FILL IN] | [FILL IN] |
| [ ] | Demo video (2 to 3 minutes) | Public link plays logged out; length within 2:00 to 3:00; shows the full flow ending on Explorer | [FILL IN] | [FILL IN] |
| [ ] | dev.to post published | Public URL; links to repo, live app and video; no `[FILL IN]` left | [FILL IN] | [FILL IN] |
| [ ] | LinkedIn post, Abhijith | Public; tags MLH and Solana; includes video | Abhijith | [FILL IN] |
| [ ] | LinkedIn post, Deeksha | Public; tags MLH and Solana; includes video | Deeksha | [FILL IN] |
| [ ] | X post, Abhijith | Public; tags MLH and Solana; includes video | Abhijith | [FILL IN] |
| [ ] | X post, Deeksha | Public; tags MLH and Solana; includes video | Deeksha | [FILL IN] |
| [ ] | Devnet-only / no-real-money statement present | Present in README, video, dev.to post and social posts | [FILL IN] | [FILL IN] |
| [ ] | Grant submission completed | Submitted through the grant's official channel before 2027-01-07 | [FILL IN] | [FILL IN] |

## Dependencies

These must be done first (see the GitHub issues):

| Status | Item |
| --- | --- |
| [ ] | Program issues #1 to #5 merged (layout, VRF draw, settle, refunds, tests + CI) |
| [ ] | Frontend #6 and Blink #7 merged |
| [ ] | Launch deploy #8 done (devnet program + production app) |

## Final pass (day before the deadline)

- [ ] All links above open in a logged-out or private window.
- [ ] Search every launch doc for `TODO`, `[FILL IN`, `[VIDEO LINK]`, `VERIFY` and resolve them.
- [ ] `git status` clean on `main`; the deployed commit matches `main`.
- [ ] CI is green on `main`. <!-- VERIFY after #5 merges. -->

Related docs: [demo-video-script.md](demo-video-script.md), [devto-post.md](devto-post.md), [social-posts.md](social-posts.md).
