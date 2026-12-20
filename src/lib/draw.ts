/**
 * Client side of the on-chain winner draw (issue #2): Switchboard On-Demand
 * commit-reveal randomness, wired to the program's `request_draw` and
 * `reveal_winner` instructions.
 *
 * The draw takes three transactions, all signed by any wallet (the draw is
 * permissionless; the caller just pays fees and ~0.003 SOL of rent for the
 * randomness account):
 *
 *   1. buildCreateRandomnessTx: create a Switchboard randomness account.
 *      Also needs the returned `randomnessKeypair` as a signer.
 *   2. buildRequestDrawTx: Switchboard `commit` + our `request_draw` in ONE
 *      transaction. The program only accepts a commit from the previous slot,
 *      which in practice means the same transaction.
 *   3. buildRevealWinnerTx: Switchboard `reveal` + our `reveal_winner`. The
 *      oracle needs a few slots after the commit; `drawWinner` retries.
 *
 * After step 3 the raffle is `Drawn` and `winning_ticket` is set.
 *
 * Uses no IDL: both of our instructions take no arguments, so the 8-byte
 * discriminators below are the whole instruction data (checked against the
 * IDL in tests/draw-client.litesvm.ts).
 */
import * as sb from "@switchboard-xyz/on-demand";
import {
  ComputeBudgetProgram,
  type Connection,
  Keypair,
  PublicKey,
  Transaction,
  TransactionInstruction,
} from "@solana/web3.js";

export const REQUEST_DRAW_DISCRIMINATOR = Buffer.from([22, 180, 8, 81, 47, 21, 86, 159]);
export const REVEAL_WINNER_DISCRIMINATOR = Buffer.from([234, 209, 237, 109, 16, 196, 64, 254]);

function drawInstruction(
  discriminator: Buffer,
  programId: PublicKey,
  payer: PublicKey,
  raffle: PublicKey,
  randomness: PublicKey,
): TransactionInstruction {
  return new TransactionInstruction({
    programId,
    keys: [
      { pubkey: payer, isSigner: true, isWritable: false },
      { pubkey: raffle, isSigner: false, isWritable: true },
      { pubkey: randomness, isSigner: false, isWritable: false },
    ],
    data: discriminator,
  });
}

export function requestDrawInstruction(
  programId: PublicKey,
  payer: PublicKey,
  raffle: PublicKey,
  randomness: PublicKey,
) {
  return drawInstruction(REQUEST_DRAW_DISCRIMINATOR, programId, payer, raffle, randomness);
}

export function revealWinnerInstruction(
  programId: PublicKey,
  payer: PublicKey,
  raffle: PublicKey,
  randomness: PublicKey,
) {
  return drawInstruction(REVEAL_WINNER_DISCRIMINATOR, programId, payer, raffle, randomness);
}

async function switchboard(connection: Connection) {
  const program = await sb.AnchorUtils.loadProgramFromConnection(connection);
  const queue = await sb.getDefaultDevnetQueue(connection.rpcEndpoint);
  return { program, queue: queue.pubkey };
}

async function withBlockhash(connection: Connection, payer: PublicKey, ixs: TransactionInstruction[]) {
  const { blockhash, lastValidBlockHeight } = await connection.getLatestBlockhash("confirmed");
  const tx = new Transaction({ feePayer: payer, blockhash, lastValidBlockHeight });
  tx.add(ComputeBudgetProgram.setComputeUnitLimit({ units: 200_000 }), ...ixs);
  return tx;
}

/** Step 1. Sign with the wallet AND `randomnessKeypair`. */
export async function buildCreateRandomnessTx(connection: Connection, payer: PublicKey) {
  const { program, queue } = await switchboard(connection);
  const randomnessKeypair = Keypair.generate();
  const [, createIx] = await sb.Randomness.create(program, randomnessKeypair, queue, payer);
  const tx = await withBlockhash(connection, payer, [createIx]);
  return { tx, randomnessKeypair, randomness: randomnessKeypair.publicKey };
}

/** Step 2. Commit the randomness and request the draw in one transaction. */
export async function buildRequestDrawTx(
  connection: Connection,
  programId: PublicKey,
  payer: PublicKey,
  raffle: PublicKey,
  randomness: PublicKey,
) {
  const { program, queue } = await switchboard(connection);
  const commitIx = await new sb.Randomness(program, randomness).commitIx(queue, payer);
  return withBlockhash(connection, payer, [
    commitIx,
    requestDrawInstruction(programId, payer, raffle, randomness),
  ]);
}

/**
 * Step 3. Fetches the oracle's reveal and records the winning ticket. Throws
 * if the oracle isn't ready yet; call again a couple of seconds later.
 */
export async function buildRevealWinnerTx(
  connection: Connection,
  programId: PublicKey,
  payer: PublicKey,
  raffle: PublicKey,
  randomness: PublicKey,
) {
  const { program } = await switchboard(connection);
  const revealIx = await new sb.Randomness(program, randomness).revealIx(payer);
  return withBlockhash(connection, payer, [
    revealIx,
    revealWinnerInstruction(programId, payer, raffle, randomness),
  ]);
}

export type SendTx = (tx: Transaction, extraSigners?: Keypair[]) => Promise<string>;

export interface DrawProgress {
  step: "create" | "commit" | "reveal" | "done";
  signature?: string;
  randomness?: PublicKey;
}

/**
 * Runs the whole draw. `send` signs with the wallet (plus any extra signers)
 * and resolves once the transaction is confirmed, e.g. with wallet-adapter:
 *
 *   (tx, signers) => sendTransaction(tx, connection, { signers })
 *                      .then(async (sig) => { await connection.confirmTransaction(sig, "confirmed"); return sig; })
 *
 * Pass `randomness` to resume a draw whose step 1 already succeeded.
 */
export async function drawWinner(
  connection: Connection,
  programId: PublicKey,
  payer: PublicKey,
  raffle: PublicKey,
  send: SendTx,
  {
    onProgress,
    randomness,
    revealAttempts = 15,
    revealDelayMs = 2_000,
  }: {
    onProgress?: (p: DrawProgress) => void;
    randomness?: PublicKey;
    revealAttempts?: number;
    revealDelayMs?: number;
  } = {},
): Promise<{ randomness: PublicKey; signature: string }> {
  if (!randomness) {
    const created = await buildCreateRandomnessTx(connection, payer);
    const sig = await send(created.tx, [created.randomnessKeypair]);
    randomness = created.randomness;
    onProgress?.({ step: "create", signature: sig, randomness });
  }

  const commitSig = await send(
    await buildRequestDrawTx(connection, programId, payer, raffle, randomness),
  );
  onProgress?.({ step: "commit", signature: commitSig, randomness });

  let lastError: unknown;
  for (let attempt = 0; attempt < revealAttempts; attempt++) {
    await new Promise((r) => setTimeout(r, revealDelayMs));
    try {
      const tx = await buildRevealWinnerTx(connection, programId, payer, raffle, randomness);
      const signature = await send(tx);
      onProgress?.({ step: "done", signature, randomness });
      return { randomness, signature };
    } catch (e) {
      lastError = e;
    }
  }
  throw new Error(`Oracle did not reveal in time: ${String(lastError)}`);
}
