/**
 * Devnet smoke test for the Switchboard draw (issue #2).
 *
 *   npm run devnet:draw                 # new 2-ticket raffle, sell out, draw
 *   npm run devnet:draw -- <raffle>     # draw an existing sold-out raffle
 *
 * Uses ~/.config/solana/id.json (or $ANCHOR_WALLET) as seller, buyer and
 * drawer, and $SOLANA_RPC_URL or the public devnet RPC. Needs the program
 * deployed on devnet and ~0.05 SOL in the wallet.
 */
import { AnchorProvider, BN, Program, Wallet } from "@coral-xyz/anchor";
import {
  createMint,
  getOrCreateAssociatedTokenAccount,
  mintTo,
  TOKEN_PROGRAM_ID,
} from "@solana/spl-token";
import {
  clusterApiUrl,
  Connection,
  Keypair,
  LAMPORTS_PER_SOL,
  PublicKey,
  sendAndConfirmTransaction,
} from "@solana/web3.js";
import fs from "fs";
import os from "os";
import path from "path";

import { drawWinner } from "../src/lib/draw";
import { BlinkBounties } from "../target/types/blink_bounties";

async function main() {
  const connection = new Connection(
    process.env.SOLANA_RPC_URL ?? clusterApiUrl("devnet"),
    "confirmed",
  );
  const walletPath =
    process.env.ANCHOR_WALLET ?? path.join(os.homedir(), ".config/solana/id.json");
  const payer = Keypair.fromSecretKey(
    Uint8Array.from(JSON.parse(fs.readFileSync(walletPath, "utf8"))),
  );
  const provider = new AnchorProvider(connection, new Wallet(payer), { commitment: "confirmed" });
  const idl = JSON.parse(
    fs.readFileSync(path.join(__dirname, "../target/idl/blink_bounties.json"), "utf8"),
  );
  const program = new Program<BlinkBounties>(idl, provider);
  console.log(`program ${program.programId.toBase58()}, wallet ${payer.publicKey.toBase58()}`);
  console.log(`balance ${(await connection.getBalance(payer.publicKey)) / LAMPORTS_PER_SOL} SOL`);

  let raffle: PublicKey;
  if (process.argv[2]) {
    raffle = new PublicKey(process.argv[2]);
  } else {
    const mint = await createMint(connection, payer, payer.publicKey, null, 0);
    const ata = await getOrCreateAssociatedTokenAccount(connection, payer, mint, payer.publicKey);
    await mintTo(connection, payer, mint, ata.address, payer, 1);

    const raffleId = new BN(Date.now());
    raffle = PublicKey.findProgramAddressSync(
      [Buffer.from("raffle"), payer.publicKey.toBuffer(), raffleId.toArrayLike(Buffer, "le", 8)],
      program.programId,
    )[0];
    const endTime = new BN(Math.floor(Date.now() / 1000) + 3600);
    await program.methods
      .createRaffle(raffleId, new BN(0.001 * LAMPORTS_PER_SOL), 2, endTime, "Devnet draw test", "", "")
      .accounts({
        seller: payer.publicKey,
        prizeMint: mint,
        sellerPrizeAccount: ata.address,
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .rpc();
    console.log(`created raffle ${raffle.toBase58()}`);
    await program.methods.buyTickets(2).accounts({ buyer: payer.publicKey, raffle }).rpc();
    console.log("sold out");
  }

  const state = await program.account.raffle.fetch(raffle);
  console.log("status", Object.keys(state.status)[0], `${state.soldTickets}/${state.maxTickets}`);

  const send = (tx: import("@solana/web3.js").Transaction, extra: Keypair[] = []) =>
    sendAndConfirmTransaction(connection, tx, [payer, ...extra], { commitment: "confirmed" });

  await drawWinner(connection, program.programId, payer.publicKey, raffle, send, {
    onProgress: (p) =>
      console.log(`  ${p.step}: ${p.signature} (randomness ${p.randomness?.toBase58()})`),
  });

  const drawn = await program.account.raffle.fetch(raffle);
  console.log("status", Object.keys(drawn.status)[0], "winning ticket", drawn.winningTicket);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
