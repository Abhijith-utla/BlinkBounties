import { Keypair, PublicKey } from "@solana/web3.js";
import { expect } from "chai";

import { expectFailure, Svm } from "./helpers/svm";

const DRAW_TIMEOUT_SLOTS = 9_000;

describe("blink_bounties: VRF winner draw (LiteSVM)", () => {
  let t: Svm;

  beforeEach(() => {
    t = new Svm();
  });

  /** A raffle of 5 tickets: alice holds [0,2), bob holds [2,5). Status Drawing. */
  async function soldOutRaffle() {
    const seller = t.funded();
    const alice = t.funded();
    const bob = t.funded();
    const { raffle } = await t.createRaffle(seller, { maxTickets: 5 });
    await t.buy(alice, raffle, 2);
    await t.buy(bob, raffle, 3);
    expect(t.raffle(raffle).status).to.deep.equal({ drawing: {} });
    return { raffle, seller, alice, bob };
  }

  async function requestDraw(caller: Keypair, raffle: PublicKey, randomness: PublicKey) {
    const ix = await t.program.methods
      .requestDraw()
      .accountsPartial({ payer: caller.publicKey, raffle, randomnessAccount: randomness })
      .instruction();
    return t.send([ix], [caller]);
  }

  async function revealWinner(caller: Keypair, raffle: PublicKey, randomness: PublicKey) {
    const ix = await t.program.methods
      .revealWinner()
      .accountsPartial({ payer: caller.publicKey, raffle, randomnessAccount: randomness })
      .instruction();
    return t.send([ix], [caller]);
  }

  /** Commits a fresh randomness account (seed = previous slot) and requests the draw. */
  async function commit(caller: Keypair, raffle: PublicKey) {
    const randomness = Keypair.generate().publicKey;
    const seedSlot = t.slot - 1n;
    t.setRandomness(randomness, { seedSlot });
    await requestDraw(caller, raffle, randomness);
    return { randomness, seedSlot };
  }

  /** The oracle reveals `value` a few slots after the commit. */
  function reveal(randomness: PublicKey, seedSlot: bigint, value: bigint) {
    t.warpSlots(3);
    t.setRandomness(randomness, { seedSlot, revealSlot: t.slot - 1n, value });
  }

  it("draws the winning ticket from the revealed value", async () => {
    const { raffle, bob } = await soldOutRaffle();
    const { randomness, seedSlot } = await commit(bob, raffle);

    let state = t.raffle(raffle);
    expect(state.randomnessAccount.toBase58()).to.equal(randomness.toBase58());
    expect(state.drawCommitSlot.toString()).to.equal(seedSlot.toString());
    expect(state.status).to.deep.equal({ drawing: {} });

    reveal(randomness, seedSlot, 17n); // 17 % 5 = 2 → bob's range [2,5)
    await revealWinner(bob, raffle, randomness);

    state = t.raffle(raffle);
    expect(state.status).to.deep.equal({ drawn: {} });
    expect(state.winningTicket).to.equal(2);
    expect(state.winner).to.equal(null); // set by settle_raffle (#3)
  });

  it("uses all 8 low bytes of the value, so large values reduce correctly", async () => {
    const { raffle, alice } = await soldOutRaffle();
    const { randomness, seedSlot } = await commit(alice, raffle);
    const value = 0xfedcba9876543210n;
    reveal(randomness, seedSlot, value);
    await revealWinner(alice, raffle, randomness);
    expect(t.raffle(raffle).winningTicket).to.equal(Number(value % 5n));
  });

  it("can't draw a raffle that is still open", async () => {
    const seller = t.funded();
    const buyer = t.funded();
    const { raffle } = await t.createRaffle(seller, { maxTickets: 5 });
    await t.buy(buyer, raffle, 2);
    await expectFailure(() => commit(buyer, raffle), "RaffleNotDrawing");
  });

  it("rejects a commit that isn't from the previous slot", async () => {
    const { raffle, bob } = await soldOutRaffle();
    const randomness = Keypair.generate().publicKey;
    t.setRandomness(randomness, { seedSlot: t.slot - 5n });
    await expectFailure(() => requestDraw(bob, raffle, randomness), "RandomnessAlreadyRevealed");
  });

  it("rejects randomness that is already revealed", async () => {
    const { raffle, bob } = await soldOutRaffle();
    const randomness = Keypair.generate().publicKey;
    t.setRandomness(randomness, { seedSlot: t.slot - 1n, revealSlot: t.slot, value: 1n });
    await expectFailure(() => requestDraw(bob, raffle, randomness), "RandomnessAlreadyRevealed");
  });

  it("rejects a randomness account not owned by Switchboard", async () => {
    const { raffle, bob } = await soldOutRaffle();
    const fake = Keypair.generate().publicKey;
    t.setRandomness(fake, { seedSlot: t.slot - 1n, owner: bob.publicKey });
    await expectFailure(() => requestDraw(bob, raffle, fake), "WrongRandomnessAccount");
  });

  it("only accepts the committed randomness account on reveal", async () => {
    const { raffle, bob } = await soldOutRaffle();
    const { seedSlot } = await commit(bob, raffle);
    const other = Keypair.generate().publicKey;
    reveal(other, seedSlot, 3n);
    await expectFailure(() => revealWinner(bob, raffle, other), "WrongRandomnessAccount");
  });

  it("won't reveal before Switchboard has revealed", async () => {
    const { raffle, bob } = await soldOutRaffle();
    const { randomness } = await commit(bob, raffle);
    t.warpSlots(3);
    await expectFailure(() => revealWinner(bob, raffle, randomness), "RandomnessNotRevealed");
  });

  it("ignores a re-commit of the same account after the draw was requested", async () => {
    const { raffle, bob } = await soldOutRaffle();
    const { randomness } = await commit(bob, raffle);
    // The account's authority re-commits it to roll a different value.
    t.warpSlots(10);
    const newSeed = t.slot - 1n;
    reveal(randomness, newSeed, 4n);
    await expectFailure(() => revealWinner(bob, raffle, randomness), "WrongRandomnessAccount");
  });

  it("can only be drawn once", async () => {
    const { raffle, bob } = await soldOutRaffle();
    const { randomness, seedSlot } = await commit(bob, raffle);
    reveal(randomness, seedSlot, 9n);
    await revealWinner(bob, raffle, randomness);
    await expectFailure(() => revealWinner(bob, raffle, randomness), "RaffleNotDrawing");
    await expectFailure(() => commit(bob, raffle), "RaffleNotDrawing");
  });

  describe("stuck draw", () => {
    it("blocks a second request until the timeout", async () => {
      const { raffle, alice } = await soldOutRaffle();
      await commit(alice, raffle);
      t.warpSlots(DRAW_TIMEOUT_SLOTS - 10);
      await expectFailure(() => commit(alice, raffle), "DrawNotStale");
    });

    it("lets anyone re-request with fresh randomness after the timeout", async () => {
      const { raffle, alice, bob } = await soldOutRaffle();
      const first = await commit(alice, raffle);
      t.warpSlots(DRAW_TIMEOUT_SLOTS + 1);

      const second = await commit(bob, raffle);
      expect(t.raffle(raffle).randomnessAccount.toBase58()).to.equal(
        second.randomness.toBase58(),
      );

      // The abandoned account can no longer decide the winner.
      reveal(first.randomness, first.seedSlot, 1n);
      await expectFailure(
        () => revealWinner(alice, raffle, first.randomness),
        "WrongRandomnessAccount",
      );

      reveal(second.randomness, second.seedSlot, 1n);
      await revealWinner(bob, raffle, second.randomness);
      expect(t.raffle(raffle).winningTicket).to.equal(1);
    });
  });
});
