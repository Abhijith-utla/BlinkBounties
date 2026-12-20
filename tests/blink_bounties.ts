import * as anchor from "@coral-xyz/anchor";
import { BN, Program } from "@coral-xyz/anchor";
import {
  createAssociatedTokenAccount,
  createMint,
  getAccount,
  getAssociatedTokenAddressSync,
  mintTo,
  TOKEN_2022_PROGRAM_ID,
  TOKEN_PROGRAM_ID,
} from "@solana/spl-token";
import { Keypair, LAMPORTS_PER_SOL, PublicKey } from "@solana/web3.js";
import { expect } from "chai";

import { BlinkBounties } from "../target/types/blink_bounties";

describe("blink_bounties: prize escrow", () => {
  const provider = anchor.AnchorProvider.env();
  anchor.setProvider(provider);
  const program = anchor.workspace.BlinkBounties as Program<BlinkBounties>;
  const connection = provider.connection;

  let raffleCounter = 1;

  async function fundedKeypair(sol = 5): Promise<Keypair> {
    const kp = Keypair.generate();
    const sig = await connection.requestAirdrop(kp.publicKey, sol * LAMPORTS_PER_SOL);
    await connection.confirmTransaction(sig, "confirmed");
    return kp;
  }

  /** Mint a token to `owner`'s ATA. Defaults produce a standard NFT (0 decimals, supply 1). */
  async function mintPrize(
    owner: Keypair,
    { decimals = 0, amount = 1, tokenProgram = TOKEN_PROGRAM_ID } = {},
  ) {
    const mint = await createMint(
      connection, owner, owner.publicKey, null, decimals, undefined, undefined, tokenProgram,
    );
    const ata = await createAssociatedTokenAccount(
      connection, owner, mint, owner.publicKey, undefined, tokenProgram,
    );
    await mintTo(connection, owner, mint, ata, owner, amount, [], undefined, tokenProgram);
    return { mint, ata };
  }

  function rafflePda(seller: PublicKey, raffleId: BN): PublicKey {
    return PublicKey.findProgramAddressSync(
      [Buffer.from("raffle"), seller.toBuffer(), raffleId.toArrayLike(Buffer, "le", 8)],
      program.programId,
    )[0];
  }

  const nowSecs = () => Math.floor(Date.now() / 1000);
  const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

  async function createRaffle(
    seller: Keypair,
    mint: PublicKey,
    sellerAta: PublicKey,
    tokenProgram = TOKEN_PROGRAM_ID,
    { maxTickets = 10, endTime = nowSecs() + 3600 } = {},
  ) {
    const raffleId = new BN(raffleCounter++);
    const raffle = rafflePda(seller.publicKey, raffleId);
    const vault = getAssociatedTokenAddressSync(mint, raffle, true, tokenProgram);
    await program.methods
      .createRaffle(
        raffleId,
        new BN(0.01 * LAMPORTS_PER_SOL),
        maxTickets,
        new BN(endTime),
        "Test NFT",
        "desc",
        "",
      )
      .accounts({
        seller: seller.publicKey,
        prizeMint: mint,
        sellerPrizeAccount: sellerAta,
        tokenProgram,
      })
      .signers([seller])
      .rpc();
    return { raffle, vault, raffleId };
  }

  async function expectError(p: Promise<unknown>, code: string) {
    try {
      await p;
    } catch (e) {
      expect(String(e)).to.include(code);
      return;
    }
    expect.fail(`expected error ${code}, but the transaction succeeded`);
  }

  it("locks the NFT in a vault owned by the raffle PDA", async () => {
    const seller = await fundedKeypair();
    const { mint, ata } = await mintPrize(seller);

    const { raffle, vault } = await createRaffle(seller, mint, ata);

    expect(Number((await getAccount(connection, ata)).amount)).to.equal(0);
    const vaultAcct = await getAccount(connection, vault);
    expect(Number(vaultAcct.amount)).to.equal(1);
    expect(vaultAcct.owner.toBase58()).to.equal(raffle.toBase58());

    const state = await program.account.raffle.fetch(raffle);
    expect(state.prizeMint.toBase58()).to.equal(mint.toBase58());
    expect(state.soldTickets).to.equal(0);
    expect(state.status).to.deep.equal({ open: {} });
    expect(state.winningTicket).to.equal(null);
    expect(state.winner).to.equal(null);
  });

  it("works with Token-2022 NFTs", async () => {
    const seller = await fundedKeypair();
    const { mint, ata } = await mintPrize(seller, { tokenProgram: TOKEN_2022_PROGRAM_ID });

    const { vault } = await createRaffle(seller, mint, ata, TOKEN_2022_PROGRAM_ID);

    const vaultAcct = await getAccount(connection, vault, undefined, TOKEN_2022_PROGRAM_ID);
    expect(Number(vaultAcct.amount)).to.equal(1);
  });

  it("rejects a fungible token (decimals > 0)", async () => {
    const seller = await fundedKeypair();
    const { mint, ata } = await mintPrize(seller, { decimals: 6, amount: 1 });
    await expectError(createRaffle(seller, mint, ata), "NotAnNft");
  });

  it("rejects a 0-decimal token with supply > 1", async () => {
    const seller = await fundedKeypair();
    const { mint, ata } = await mintPrize(seller, { amount: 2 });
    await expectError(createRaffle(seller, mint, ata), "NotAnNft");
  });

  it("lets the seller cancel before any tickets sell and returns the NFT", async () => {
    const seller = await fundedKeypair();
    const { mint, ata } = await mintPrize(seller);
    const { raffle, vault } = await createRaffle(seller, mint, ata);

    await program.methods
      .cancelRaffle()
      .accountsPartial({
        seller: seller.publicKey,
        raffle,
        prizeMint: mint,
        prizeVault: vault,
        sellerPrizeAccount: ata,
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .signers([seller])
      .rpc();

    expect(Number((await getAccount(connection, ata)).amount)).to.equal(1);
    expect(await connection.getAccountInfo(vault)).to.equal(null);
    expect(await connection.getAccountInfo(raffle)).to.equal(null);
  });

  it("blocks cancel once a ticket has been sold", async () => {
    const seller = await fundedKeypair();
    const buyer = await fundedKeypair();
    const { mint, ata } = await mintPrize(seller);
    const { raffle, vault } = await createRaffle(seller, mint, ata);

    await program.methods
      .buyTickets(1)
      .accounts({ buyer: buyer.publicKey, raffle })
      .signers([buyer])
      .rpc();

    await expectError(
      program.methods
        .cancelRaffle()
        .accountsPartial({
          seller: seller.publicKey,
          raffle,
          prizeMint: mint,
          prizeVault: vault,
          sellerPrizeAccount: ata,
          tokenProgram: TOKEN_PROGRAM_ID,
        })
        .signers([seller])
        .rpc(),
      "TicketsAlreadySold",
    );
    expect(Number((await getAccount(connection, vault)).amount)).to.equal(1);
  });

  it("does not let anyone but the seller cancel", async () => {
    const seller = await fundedKeypair();
    const attacker = await fundedKeypair();
    const { mint, ata } = await mintPrize(seller);
    const { raffle, vault } = await createRaffle(seller, mint, ata);
    const attackerAta = await createAssociatedTokenAccount(
      connection, attacker, mint, attacker.publicKey,
    );

    await expectError(
      program.methods
        .cancelRaffle()
        .accountsPartial({
          seller: attacker.publicKey,
          raffle,
          prizeMint: mint,
          prizeVault: vault,
          sellerPrizeAccount: attackerAta,
          tokenProgram: TOKEN_PROGRAM_ID,
        })
        .signers([attacker])
        .rpc(),
      "Unauthorized",
    );
    expect(Number((await getAccount(connection, vault)).amount)).to.equal(1);
  });

  async function buy(buyer: Keypair, raffle: PublicKey, qty: number) {
    return program.methods
      .buyTickets(qty)
      .accounts({ buyer: buyer.publicKey, raffle })
      .signers([buyer])
      .rpc();
  }

  function ticketRangePda(raffle: PublicKey, index: number): PublicKey {
    const idx = Buffer.alloc(4);
    idx.writeUInt32LE(index);
    return PublicKey.findProgramAddressSync(
      [Buffer.from("tickets"), raffle.toBuffer(), idx],
      program.programId,
    )[0];
  }

  describe("raffle deadline", () => {
    it("rejects an end time in the past", async () => {
      const seller = await fundedKeypair();
      const { mint, ata } = await mintPrize(seller);
      await expectError(
        createRaffle(seller, mint, ata, TOKEN_PROGRAM_ID, { endTime: nowSecs() - 60 }),
        "InvalidEndTime",
      );
    });

    it("rejects an end time more than 30 days away", async () => {
      const seller = await fundedKeypair();
      const { mint, ata } = await mintPrize(seller);
      await expectError(
        createRaffle(seller, mint, ata, TOKEN_PROGRAM_ID, {
          endTime: nowSecs() + 31 * 24 * 3600,
        }),
        "InvalidEndTime",
      );
    });

    it("stops ticket sales after the end time", async () => {
      const seller = await fundedKeypair();
      const buyer = await fundedKeypair();
      const { mint, ata } = await mintPrize(seller);
      const { raffle } = await createRaffle(seller, mint, ata, TOKEN_PROGRAM_ID, {
        endTime: nowSecs() + 3,
      });

      await buy(buyer, raffle, 1);
      await sleep(5000);
      await expectError(buy(buyer, raffle, 1), "RaffleEnded");
    });
  });

  describe("ticket ranges", () => {
    it("gives each purchase its own non-overlapping range of ticket numbers", async () => {
      const seller = await fundedKeypair();
      const alice = await fundedKeypair();
      const bob = await fundedKeypair();
      const { mint, ata } = await mintPrize(seller);
      const { raffle } = await createRaffle(seller, mint, ata);

      await buy(alice, raffle, 2);
      await buy(bob, raffle, 3);
      await buy(alice, raffle, 1);

      const ranges = await Promise.all(
        [0, 1, 2].map((i) => program.account.ticketRange.fetch(ticketRangePda(raffle, i))),
      );
      expect(ranges.map((r) => [r.start, r.end])).to.deep.equal([
        [0, 2],
        [2, 5],
        [5, 6],
      ]);
      expect(ranges.map((r) => r.buyer.toBase58())).to.deep.equal([
        alice.publicKey.toBase58(),
        bob.publicKey.toBase58(),
        alice.publicKey.toBase58(),
      ]);
      ranges.forEach((r) => expect(r.raffle.toBase58()).to.equal(raffle.toBase58()));

      const state = await program.account.raffle.fetch(raffle);
      expect(state.soldTickets).to.equal(6);
      expect(state.purchaseCount).to.equal(3);

      // BuyerPosition still keeps per-buyer totals for refunds.
      const [alicePos] = PublicKey.findProgramAddressSync(
        [Buffer.from("position"), raffle.toBuffer(), alice.publicKey.toBuffer()],
        program.programId,
      );
      const pos = await program.account.buyerPosition.fetch(alicePos);
      expect(pos.tickets).to.equal(3);
      expect(pos.spent.toNumber()).to.equal(3 * 0.01 * LAMPORTS_PER_SOL);
    });
  });

  describe("proceeds lock", () => {
    function settle(payer: Keypair, raffle: PublicKey, seller: PublicKey, mint: PublicKey) {
      return program.methods
        .settleRaffle()
        .accountsPartial({
          payer: payer.publicKey,
          raffle,
          seller,
          winningRange: ticketRangePda(raffle, 0),
          winner: payer.publicKey,
          prizeMint: mint,
          tokenProgram: TOKEN_PROGRAM_ID,
        })
        .signers([payer])
        .rpc();
    }

    it("moves to Drawing on sell-out, blocks further buys, and can't be settled before a draw", async () => {
      const seller = await fundedKeypair();
      const buyer = await fundedKeypair(10);
      const { mint, ata } = await mintPrize(seller);
      const { raffle } = await createRaffle(seller, mint, ata); // max 10 tickets

      await buy(buyer, raffle, 3);
      await expectError(settle(buyer, raffle, seller.publicKey, mint), "RaffleNotDrawn");

      await buy(buyer, raffle, 3);
      await buy(buyer, raffle, 3);
      await buy(buyer, raffle, 1);

      const state = await program.account.raffle.fetch(raffle);
      expect(state.soldTickets).to.equal(10);
      expect(state.status).to.deep.equal({ drawing: {} });

      const before = await connection.getBalance(raffle);
      await expectError(buy(buyer, raffle, 1), "RaffleClosed");
      await expectError(settle(buyer, raffle, seller.publicKey, mint), "RaffleNotDrawn");
      expect(await connection.getBalance(raffle)).to.equal(before);
    });

    it("does not refund a raffle that is still running", async () => {
      const seller = await fundedKeypair();
      const buyer = await fundedKeypair();
      const { mint, ata } = await mintPrize(seller);
      const { raffle } = await createRaffle(seller, mint, ata);
      await buy(buyer, raffle, 2);

      await expectError(
        program.methods
          .refundTickets()
          .accountsPartial({ payer: buyer.publicKey, raffle, buyer: buyer.publicKey })
          .signers([buyer])
          .rpc(),
        "RaffleNotEnded",
      );
    });
  });
});
