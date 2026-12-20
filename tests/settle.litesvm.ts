import { getAssociatedTokenAddressSync } from "@solana/spl-token";
import { Keypair, LAMPORTS_PER_SOL, PublicKey } from "@solana/web3.js";
import { expect } from "chai";

import { expectFailure, Svm } from "./helpers/svm";

const PRICE = 0.01 * LAMPORTS_PER_SOL;

describe("blink_bounties: settlement and royalties (LiteSVM)", () => {
  let t: Svm;

  beforeEach(() => {
    t = new Svm();
  });

  /**
   * 5-ticket raffle: alice holds [0,2), bob holds [2,5). Drawn with value 17,
   * so ticket 2 (bob's) wins. Proceeds: 5 × 0.01 SOL.
   */
  async function drawnRaffle() {
    const seller = t.funded();
    const alice = t.funded();
    const bob = t.funded();
    const anyone = t.funded();
    const { raffle, mint } = await t.createRaffle(seller, { maxTickets: 5, ticketPrice: PRICE });
    await t.buy(alice, raffle, 2);
    await t.buy(bob, raffle, 3);
    expect(await t.draw(anyone, raffle, 17n)).to.equal(2);
    return { raffle, mint, seller, alice, bob, anyone };
  }

  function snapshot(...keys: PublicKey[]) {
    const before = keys.map((k) => t.balance(k));
    return () => keys.map((k, i) => t.balance(k) - before[i]);
  }

  it("sends the NFT to the winner, royalties to creators, and the rest to the seller", async () => {
    const { raffle, mint, seller, bob, anyone } = await drawnRaffle();
    const creatorA = t.funded(1).publicKey;
    const creatorB = t.funded(1).publicKey;
    t.setMetadata(mint, {
      sellerFeeBasisPoints: 500, // 5%
      creators: [
        { address: creatorA, share: 70 },
        { address: creatorB, share: 30 },
      ],
    });
    const vault = getAssociatedTokenAddressSync(mint, raffle, true);
    const vaultRent = t.balance(vault);
    const deltas = snapshot(seller.publicKey, creatorA, creatorB, raffle);

    t.send([await t.settleIx(anyone, raffle, { creators: [creatorA, creatorB] })], [anyone]);

    const proceeds = 5 * PRICE;
    const royalty = proceeds * 0.05;
    const [sellerD, aD, bD, raffleD] = deltas();
    expect(aD).to.equal(royalty * 0.7);
    expect(bD).to.equal(royalty * 0.3);
    expect(sellerD).to.equal(proceeds - royalty + vaultRent);
    expect(raffleD).to.equal(-proceeds);

    expect(t.tokenBalance(bob.publicKey, mint)).to.equal(1);
    expect(t.data(vault)).to.equal(null);

    const state = t.raffle(raffle);
    expect(state.status).to.deep.equal({ settled: {} });
    expect(state.winner.toBase58()).to.equal(bob.publicKey.toBase58());
    // The raffle account stays, holding exactly its rent.
    expect(t.balance(raffle)).to.equal(
      Number(t.svm.minimumBalanceForRentExemption(BigInt(t.data(raffle)!.length))),
    );
  });

  it("pays no royalty when the NFT has no metadata", async () => {
    const { raffle, seller, anyone, mint } = await drawnRaffle();
    const vaultRent = t.balance(getAssociatedTokenAddressSync(mint, raffle, true));
    const deltas = snapshot(seller.publicKey);
    t.send([await t.settleIx(anyone, raffle)], [anyone]);
    expect(deltas()[0]).to.equal(5 * PRICE + vaultRent);
  });

  it("pays no royalty when the metadata lists no creators", async () => {
    const { raffle, seller, anyone, mint } = await drawnRaffle();
    t.setMetadata(mint, { sellerFeeBasisPoints: 1000, creators: null });
    const vaultRent = t.balance(getAssociatedTokenAddressSync(mint, raffle, true));
    const deltas = snapshot(seller.publicKey);
    t.send([await t.settleIx(anyone, raffle)], [anyone]);
    expect(deltas()[0]).to.equal(5 * PRICE + vaultRent);
  });

  it("handles the seller also being the creator", async () => {
    const { raffle, seller, anyone, mint } = await drawnRaffle();
    t.setMetadata(mint, {
      sellerFeeBasisPoints: 1000,
      creators: [{ address: seller.publicKey, share: 100 }],
    });
    const vaultRent = t.balance(getAssociatedTokenAddressSync(mint, raffle, true));
    const deltas = snapshot(seller.publicKey);
    t.send([await t.settleIx(anyone, raffle, { creators: [seller.publicKey] })], [anyone]);
    expect(deltas()[0]).to.equal(5 * PRICE + vaultRent);
  });

  it("gives a creator share too small to open a new account to the seller", async () => {
    const { raffle, seller, anyone, mint } = await drawnRaffle();
    const brandNew = Keypair.generate().publicKey; // 0 lamports
    const existing = t.funded(1).publicKey;
    // 1% of 0.05 SOL = 500_000 lamports; each half (250_000) is below the
    // ~890_880 lamports an empty account needs.
    t.setMetadata(mint, {
      sellerFeeBasisPoints: 100,
      creators: [
        { address: brandNew, share: 50 },
        { address: existing, share: 50 },
      ],
    });
    const vaultRent = t.balance(getAssociatedTokenAddressSync(mint, raffle, true));
    const deltas = snapshot(seller.publicKey, brandNew, existing);
    t.send([await t.settleIx(anyone, raffle, { creators: [brandNew, existing] })], [anyone]);
    const [sellerD, newD, existingD] = deltas();
    expect(newD).to.equal(0);
    expect(existingD).to.equal(250_000);
    expect(sellerD).to.equal(5 * PRICE - 250_000 + vaultRent);
  });

  it("rejects creator accounts that don't match the metadata", async () => {
    const { raffle, anyone, mint } = await drawnRaffle();
    const a = t.funded(1).publicKey;
    const b = t.funded(1).publicKey;
    t.setMetadata(mint, {
      sellerFeeBasisPoints: 500,
      creators: [
        { address: a, share: 50 },
        { address: b, share: 50 },
      ],
    });
    const settleWith = async (creators: PublicKey[]) =>
      t.send([await t.settleIx(anyone, raffle, { creators })], [anyone]);

    await expectFailure(() => settleWith([b, a]), "InvalidCreatorAccounts"); // wrong order
    await expectFailure(() => settleWith([a]), "InvalidCreatorAccounts"); // missing one
    await expectFailure(() => settleWith([a, anyone.publicKey]), "InvalidCreatorAccounts");
  });

  it("rejects creator accounts when the NFT has no metadata", async () => {
    const { raffle, anyone } = await drawnRaffle();
    await expectFailure(
      async () =>
        t.send(
          [await t.settleIx(anyone, raffle, { creators: [anyone.publicKey] })],
          [anyone],
        ),
      "InvalidCreatorAccounts",
    );
  });

  it("rejects a ticket range that doesn't hold the winning ticket", async () => {
    const { raffle, anyone } = await drawnRaffle();
    // Range 0 is alice's [0,2); ticket 2 won.
    await expectFailure(
      async () => t.send([await t.settleIx(anyone, raffle, { rangeIndex: 0 })], [anyone]),
      "WrongTicketRange",
    );
  });

  it("rejects a ticket range from another raffle", async () => {
    const { raffle, anyone } = await drawnRaffle();
    const other = await t.createRaffle(t.funded(), { maxTickets: 5 });
    const outsider = t.funded();
    await t.buy(outsider, other.raffle, 5); // other raffle's range 0 covers [0,5)
    const ix = await t.settleIx(anyone, raffle, { winner: outsider.publicKey });
    ix.keys[3].pubkey = t.ticketRangePda(other.raffle, 0); // winning_range
    await expectFailure(() => t.send([ix], [anyone]), "WrongTicketRange");
  });

  it("only pays the NFT to the winning range's buyer", async () => {
    const { raffle, alice, anyone } = await drawnRaffle();
    await expectFailure(
      async () =>
        t.send([await t.settleIx(anyone, raffle, { winner: alice.publicKey })], [anyone]),
      "WrongWinner",
    );
  });

  it("can't be settled twice", async () => {
    const { raffle, anyone } = await drawnRaffle();
    t.send([await t.settleIx(anyone, raffle)], [anyone]);
    // The first settlement closed the prize vault, so a second one is
    // stopped at account validation, before the status check.
    await expectFailure(
      async () => t.send([await t.settleIx(anyone, raffle, { rangeIndex: 1 })], [anyone]),
      "AccountNotInitialized",
    );
    expect(t.raffle(raffle).status).to.deep.equal({ settled: {} });
  });

  it("lets buyers reclaim ticket-range rent once settled", async () => {
    const { raffle, alice, bob, anyone } = await drawnRaffle();
    const close = async (index: number, buyer: PublicKey) =>
      t.send(
        [
          await t.program.methods
            .closeTicketRange()
            .accountsPartial({ raffle, buyer, ticketRange: t.ticketRangePda(raffle, index) })
            .instruction(),
        ],
        [anyone],
      );

    // Not while the raffle is only Drawn: the range still proves the winner.
    await expectFailure(() => close(1, bob.publicKey), "RaffleNotFinished");

    t.send([await t.settleIx(anyone, raffle)], [anyone]);
    const rangeRent = t.balance(t.ticketRangePda(raffle, 0));
    const deltas = snapshot(alice.publicKey);
    await expectFailure(() => close(0, bob.publicKey), "WrongBuyer");
    await close(0, alice.publicKey);
    expect(deltas()[0]).to.equal(rangeRent);
    expect(t.data(t.ticketRangePda(raffle, 0))).to.equal(null);
  });
});
