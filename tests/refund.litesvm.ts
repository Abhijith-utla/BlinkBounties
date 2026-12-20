import { getAssociatedTokenAddressSync, TOKEN_PROGRAM_ID } from "@solana/spl-token";
import { Keypair, LAMPORTS_PER_SOL, PublicKey } from "@solana/web3.js";
import { expect } from "chai";

import { expectFailure, Svm } from "./helpers/svm";

const PRICE = 0.01 * LAMPORTS_PER_SOL;
const DURATION = 3600;

describe("blink_bounties: refunds after the deadline (LiteSVM)", () => {
  let t: Svm;

  beforeEach(() => {
    t = new Svm();
  });

  /** 10-ticket raffle, partly sold: alice 2 + 1 tickets, bob 3. */
  async function partlySoldRaffle() {
    const seller = t.funded();
    const alice = t.funded();
    const bob = t.funded();
    const anyone = t.funded();
    const { raffle, mint, sellerAta } = await t.createRaffle(seller, {
      maxTickets: 10,
      ticketPrice: PRICE,
      durationSecs: DURATION,
    });
    await t.buy(alice, raffle, 2);
    await t.buy(bob, raffle, 3);
    await t.buy(alice, raffle, 1);
    return { raffle, mint, sellerAta, seller, alice, bob, anyone };
  }

  function passDeadline() {
    t.setClock({ unixTimestamp: BigInt(t.now + DURATION + 1) });
  }

  function positionPda(raffle: PublicKey, buyer: PublicKey) {
    return PublicKey.findProgramAddressSync(
      [Buffer.from("position"), raffle.toBuffer(), buyer.toBuffer()],
      t.program.programId,
    )[0];
  }

  async function refund(caller: Keypair, raffle: PublicKey, buyer: PublicKey, position?: PublicKey) {
    const ix = await t.program.methods
      .refundTickets()
      .accountsPartial({
        payer: caller.publicKey,
        raffle,
        buyer,
        buyerPosition: position ?? positionPda(raffle, buyer),
      })
      .instruction();
    return t.send([ix], [caller]);
  }

  async function reclaim(seller: Keypair, raffle: PublicKey, mint: PublicKey) {
    const ix = await t.program.methods
      .reclaimPrize()
      .accountsPartial({
        seller: seller.publicKey,
        raffle,
        prizeMint: mint,
        prizeVault: getAssociatedTokenAddressSync(mint, raffle, true),
        sellerPrizeAccount: getAssociatedTokenAddressSync(mint, seller.publicKey),
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .instruction();
    return t.send([ix], [seller]);
  }

  function snapshot(...keys: PublicKey[]) {
    const before = keys.map((k) => t.balance(k));
    return () => keys.map((k, i) => t.balance(k) - before[i]);
  }

  it("refunds each buyer everything they spent after the deadline", async () => {
    const { raffle, alice, bob, anyone } = await partlySoldRaffle();
    passDeadline();

    const alicePosRent = t.balance(positionPda(raffle, alice.publicKey));
    const deltas = snapshot(alice.publicKey, bob.publicKey, raffle);

    // A third party pays the fees; buyers don't need to come back.
    await refund(anyone, raffle, alice.publicKey);
    let state = t.raffle(raffle);
    expect(state.status).to.deep.equal({ expired: {} });
    expect(state.refundedTickets).to.equal(3);

    await refund(anyone, raffle, bob.publicKey);
    state = t.raffle(raffle);
    expect(state.refundedTickets).to.equal(6);
    expect(state.refundedTickets).to.equal(state.soldTickets);

    const [aliceD, bobD, raffleD] = deltas();
    expect(aliceD).to.equal(3 * PRICE + alicePosRent);
    expect(bobD).to.be.greaterThan(3 * PRICE); // + position rent
    expect(raffleD).to.equal(-6 * PRICE);
    expect(t.data(positionPda(raffle, alice.publicKey))).to.equal(null);
    // Only the raffle's own rent is left.
    expect(t.balance(raffle)).to.equal(
      Number(t.svm.minimumBalanceForRentExemption(BigInt(t.data(raffle)!.length))),
    );
  });

  it("does nothing before the deadline", async () => {
    const { raffle, mint, seller, alice } = await partlySoldRaffle();
    await expectFailure(() => refund(alice, raffle, alice.publicKey), "RaffleNotEnded");
    await expectFailure(() => reclaim(seller, raffle, mint), "RaffleNotEnded");
  });

  it("can't refund a buyer twice", async () => {
    const { raffle, alice, anyone } = await partlySoldRaffle();
    passDeadline();
    await refund(anyone, raffle, alice.publicKey);
    // The position was closed by the first refund.
    await expectFailure(() => refund(anyone, raffle, alice.publicKey), "AccountNotInitialized");
  });

  it("only pays a refund to the position's own buyer", async () => {
    const { raffle, alice, bob, anyone } = await partlySoldRaffle();
    passDeadline();
    const deltas = snapshot(alice.publicKey, bob.publicKey);
    // Rejected by the position PDA's seeds (raffle + buyer) before has_one.
    await expectFailure(
      () => refund(anyone, raffle, bob.publicKey, positionPda(raffle, alice.publicKey)),
      "ConstraintSeeds",
    );
    expect(deltas()).to.deep.equal([0, 0]);
  });

  it("never refunds a sold-out raffle, even past the deadline", async () => {
    const seller = t.funded();
    const buyer = t.funded();
    const { raffle, mint } = await t.createRaffle(seller, { maxTickets: 2, durationSecs: DURATION });
    await t.buy(buyer, raffle, 2); // sold out → Drawing
    passDeadline();
    await expectFailure(() => refund(buyer, raffle, buyer.publicKey), "RaffleNotEnded");
    await expectFailure(() => reclaim(seller, raffle, mint), "RaffleNotEnded");

    await t.draw(buyer, raffle, 1n); // → Drawn
    await expectFailure(() => refund(buyer, raffle, buyer.publicKey), "RaffleNotEnded");
  });

  it("returns the NFT to the seller after the deadline", async () => {
    const { raffle, mint, sellerAta, seller } = await partlySoldRaffle();
    passDeadline();
    const vault = getAssociatedTokenAddressSync(mint, raffle, true);
    const vaultRent = t.balance(vault);
    const deltas = snapshot(seller.publicKey);

    await reclaim(seller, raffle, mint);

    expect(t.tokenBalance(seller.publicKey, mint)).to.equal(1);
    expect(t.data(vault)).to.equal(null);
    expect(deltas()[0]).to.equal(vaultRent - 5000); // minus the tx fee
    expect(sellerAta.toBase58()).to.equal(
      getAssociatedTokenAddressSync(mint, seller.publicKey).toBase58(),
    );
    const state = t.raffle(raffle);
    expect(state.prizeReturned).to.equal(true);
    expect(state.status).to.deep.equal({ expired: {} });
  });

  it("recreates the seller's token account if their wallet closed it", async () => {
    const { raffle, mint, sellerAta, seller } = await partlySoldRaffle();
    // Simulate the wallet closing the now-empty token account.
    t.svm.setAccount({
      address: sellerAta.toBase58() as never,
      programAddress: "11111111111111111111111111111111" as never,
      lamports: 0n as never,
      data: new Uint8Array(0),
      executable: false,
      space: 0n,
    } as never);
    expect(t.data(sellerAta)).to.equal(null);

    passDeadline();
    await reclaim(seller, raffle, mint);
    expect(t.tokenBalance(seller.publicKey, mint)).to.equal(1);
  });

  it("only lets the seller reclaim, and only once", async () => {
    const { raffle, mint, seller, alice } = await partlySoldRaffle();
    passDeadline();
    await expectFailure(() => reclaim(alice, raffle, mint), "Unauthorized");
    await reclaim(seller, raffle, mint);
    // The vault was closed by the first reclaim.
    await expectFailure(() => reclaim(seller, raffle, mint), "AccountNotInitialized");
  });

  it("works in any order: reclaim first, then refunds, and stops new sales", async () => {
    const { raffle, mint, seller, alice, bob, anyone } = await partlySoldRaffle();
    passDeadline();
    await reclaim(seller, raffle, mint);
    await expectFailure(() => t.buy(anyone, raffle, 1), "RaffleClosed");
    await refund(anyone, raffle, bob.publicKey);
    await refund(anyone, raffle, alice.publicKey);
    const state = t.raffle(raffle);
    expect(state.refundedTickets).to.equal(6);
    expect(state.prizeReturned).to.equal(true);
  });

  it("lets buyers reclaim ticket-range rent once expired", async () => {
    const { raffle, alice, anyone } = await partlySoldRaffle();
    passDeadline();
    const close = async () =>
      t.send(
        [
          await t.program.methods
            .closeTicketRange()
            .accountsPartial({
              raffle,
              buyer: alice.publicKey,
              ticketRange: t.ticketRangePda(raffle, 0),
            })
            .instruction(),
        ],
        [anyone],
      );

    // Past the deadline but still Open until someone refunds or reclaims.
    await expectFailure(close, "RaffleNotFinished");
    await refund(anyone, raffle, alice.publicKey);
    const deltas = snapshot(alice.publicKey);
    const rangeRent = t.balance(t.ticketRangePda(raffle, 0));
    await close();
    expect(deltas()[0]).to.equal(rangeRent);
  });

  it("lets a seller with no buyers reclaim after the deadline", async () => {
    const seller = t.funded();
    const { raffle, mint } = await t.createRaffle(seller, { durationSecs: DURATION });
    passDeadline();
    await reclaim(seller, raffle, mint);
    expect(t.tokenBalance(seller.publicKey, mint)).to.equal(1);
  });
});
