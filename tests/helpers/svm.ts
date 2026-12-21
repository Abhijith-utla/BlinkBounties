// In-process Solana VM (LiteSVM) harness for tests that need control over
// the clock, the slot, or accounts owned by other programs (e.g. Switchboard
// randomness accounts). Bridges web3.js v1 transactions to LiteSVM's
// @solana/kit API.
import { BN, Program } from "@coral-xyz/anchor";
import {
  createAssociatedTokenAccountIdempotentInstruction,
  createInitializeMint2Instruction,
  createMintToInstruction,
  getAssociatedTokenAddressSync,
  MINT_SIZE,
  TOKEN_PROGRAM_ID,
} from "@solana/spl-token";
import {
  Connection,
  Keypair,
  LAMPORTS_PER_SOL,
  PublicKey,
  SystemProgram,
  Transaction,
  TransactionInstruction,
} from "@solana/web3.js";
import { Clock, FailedTransactionMetadata, LiteSVM } from "litesvm";
import fs from "fs";
import path from "path";

import { BlinkBounties } from "../../target/types/blink_bounties";

const TARGET = path.join(__dirname, "../../target");
const idl = JSON.parse(fs.readFileSync(path.join(TARGET, "idl/blink_bounties.json"), "utf8"));

/* eslint-disable @typescript-eslint/no-explicit-any */

export const TOKEN_METADATA_PROGRAM_ID = new PublicKey(
  "metaqbxxUerdq28cj1RbAWkYQm3ybzjb6a8bt518x1s",
);
export const SWITCHBOARD_DEVNET_PID = new PublicKey(
  "Aio4gaXjXzJNVLtzwtNVmSqGKpANtXhybbkhtAC94ji2",
);
const RANDOMNESS_DISCRIMINATOR = [10, 66, 229, 135, 220, 239, 217, 114];
const RANDOMNESS_ACCOUNT_LEN = 480; // size of real devnet randomness accounts

export class Svm {
  readonly svm: LiteSVM;
  readonly program: Program<BlinkBounties>;
  private raffleCounter = 1;

  constructor() {
    this.svm = new LiteSVM();
    this.program = new Program(idl as BlinkBounties, {
      // Never contacted: every account is passed explicitly.
      connection: new Connection("http://127.0.0.1:1"),
    } as any);
    this.svm.addProgramFromFile(
      this.program.programId.toBase58() as any,
      path.join(TARGET, "deploy/blink_bounties.so"),
    );
    const now = BigInt(Math.floor(Date.now() / 1000));
    this.setClock({ slot: 1_000n, unixTimestamp: now });
  }

  // ---- clock ----

  get slot(): bigint {
    return this.svm.getClock().slot;
  }

  get now(): number {
    return Number(this.svm.getClock().unixTimestamp);
  }

  setClock({ slot, unixTimestamp }: { slot?: bigint; unixTimestamp?: bigint }) {
    const c = this.svm.getClock();
    this.svm.setClock(
      new Clock(
        slot ?? c.slot,
        c.epochStartTimestamp,
        c.epoch,
        c.leaderScheduleEpoch,
        unixTimestamp ?? c.unixTimestamp,
      ),
    );
  }

  warpSlots(n: number) {
    this.setClock({ slot: this.slot + BigInt(n) });
  }

  // ---- accounts ----

  funded(sol = 10): Keypair {
    const kp = Keypair.generate();
    this.svm.airdrop(kp.publicKey.toBase58() as any, BigInt(sol * LAMPORTS_PER_SOL) as any);
    return kp;
  }

  balance(pk: PublicKey): number {
    return Number(this.svm.getBalance(pk.toBase58() as any) ?? 0n);
  }

  data(pk: PublicKey): Buffer | null {
    const acct: any = this.svm.getAccount(pk.toBase58() as any);
    return acct.exists ? Buffer.from(acct.data) : null;
  }

  raffle(pk: PublicKey) {
    return this.program.coder.accounts.decode("raffle", this.data(pk)!);
  }

  /**
   * Writes a Switchboard randomness account owned by `owner` (the real
   * Switchboard devnet program by default). `value` fills the first 8 bytes
   * of the revealed value, little-endian.
   */
  setRandomness(
    address: PublicKey,
    {
      seedSlot,
      revealSlot = 0n,
      value = 0n,
      owner = SWITCHBOARD_DEVNET_PID,
    }: { seedSlot: bigint; revealSlot?: bigint; value?: bigint; owner?: PublicKey },
  ) {
    const data = Buffer.alloc(RANDOMNESS_ACCOUNT_LEN);
    Buffer.from(RANDOMNESS_DISCRIMINATOR).copy(data, 0);
    data.writeBigUInt64LE(seedSlot, 8 + 96);
    data.writeBigUInt64LE(revealSlot, 8 + 136);
    data.writeBigUInt64LE(value, 8 + 144);
    this.svm.setAccount({
      address: address.toBase58() as any,
      programAddress: owner.toBase58() as any,
      lamports: BigInt(LAMPORTS_PER_SOL) as any,
      data: new Uint8Array(data),
      executable: false,
      space: BigInt(data.length),
    } as any);
  }

  metadataPda(mint: PublicKey): PublicKey {
    return PublicKey.findProgramAddressSync(
      [Buffer.from("metadata"), TOKEN_METADATA_PROGRAM_ID.toBuffer(), mint.toBuffer()],
      TOKEN_METADATA_PROGRAM_ID,
    )[0];
  }

  /**
   * Writes a Metaplex Token Metadata account for `mint` with the given
   * royalty. Strings are padded like Metaplex does (name 32, symbol 10,
   * uri 200) so parsing has to honor the length prefixes.
   */
  setMetadata(
    mint: PublicKey,
    {
      sellerFeeBasisPoints,
      creators,
    }: { sellerFeeBasisPoints: number; creators: { address: PublicKey; share: number }[] | null },
  ) {
    const str = (s: string, pad: number) => {
      const body = Buffer.alloc(pad);
      body.write(s);
      const len = Buffer.alloc(4);
      len.writeUInt32LE(pad);
      return Buffer.concat([len, body]);
    };
    const fee = Buffer.alloc(2);
    fee.writeUInt16LE(sellerFeeBasisPoints);
    const parts = [
      Buffer.from([4]), // Key::MetadataV1
      Keypair.generate().publicKey.toBuffer(), // update authority
      mint.toBuffer(),
      str("Prize NFT", 32),
      str("PRZ", 10),
      str("https://example.com/nft.json", 200),
      fee,
    ];
    if (creators) {
      const count = Buffer.alloc(4);
      count.writeUInt32LE(creators.length);
      parts.push(Buffer.from([1]), count);
      for (const c of creators) parts.push(c.address.toBuffer(), Buffer.from([1, c.share]));
    } else {
      parts.push(Buffer.from([0]));
    }
    parts.push(Buffer.from([0, 1, 0]), Buffer.alloc(200)); // trailing fields we don't read
    const data = Buffer.concat(parts);
    this.svm.setAccount({
      address: this.metadataPda(mint).toBase58() as any,
      programAddress: TOKEN_METADATA_PROGRAM_ID.toBase58() as any,
      lamports: BigInt(LAMPORTS_PER_SOL) as any,
      data: new Uint8Array(data),
      executable: false,
      space: BigInt(data.length),
    } as any);
  }

  /** Runs request_draw + reveal_winner with a faked Switchboard value. */
  async draw(caller: Keypair, raffle: PublicKey, value: bigint) {
    const randomness = Keypair.generate().publicKey;
    const seedSlot = this.slot - 1n;
    this.setRandomness(randomness, { seedSlot });
    const accounts = { payer: caller.publicKey, raffle, randomnessAccount: randomness };
    this.send([await this.program.methods.requestDraw().accountsPartial(accounts).instruction()], [caller]);
    this.warpSlots(3);
    this.setRandomness(randomness, { seedSlot, revealSlot: this.slot - 1n, value });
    this.send([await this.program.methods.revealWinner().accountsPartial(accounts).instruction()], [caller]);
    return this.raffle(raffle).winningTicket as number;
  }

  /** Index of the TicketRange holding `ticket` (scans purchases in order). */
  rangeIndexFor(raffle: PublicKey, ticket: number): number {
    const count = this.raffle(raffle).purchaseCount as number;
    for (let i = 0; i < count; i++) {
      const r = this.program.coder.accounts.decode("ticketRange", this.data(this.ticketRangePda(raffle, i))!);
      if (r.start <= ticket && ticket < r.end) return i;
    }
    throw new Error(`no range holds ticket ${ticket}`);
  }

  async settleIx(
    payer: Keypair,
    raffle: PublicKey,
    {
      rangeIndex,
      winner,
      creators = [],
    }: { rangeIndex?: number; winner?: PublicKey; creators?: PublicKey[] } = {},
  ) {
    const state = this.raffle(raffle);
    const index = rangeIndex ?? this.rangeIndexFor(raffle, state.winningTicket);
    const range = this.ticketRangePda(raffle, index);
    const rangeBuyer: PublicKey = this.data(range)
      ? this.program.coder.accounts.decode("ticketRange", this.data(range)!).buyer
      : payer.publicKey;
    const winnerKey = winner ?? rangeBuyer;
    const mint: PublicKey = state.prizeMint;
    return this.program.methods
      .settleRaffle()
      .accountsPartial({
        payer: payer.publicKey,
        raffle,
        seller: state.seller,
        winningRange: range,
        winner: winnerKey,
        prizeMint: mint,
        prizeVault: getAssociatedTokenAddressSync(mint, raffle, true),
        winnerPrizeAccount: getAssociatedTokenAddressSync(mint, winnerKey, true),
        prizeMetadata: this.metadataPda(mint),
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .remainingAccounts(creators.map((pubkey) => ({ pubkey, isSigner: false, isWritable: true })))
      .instruction();
  }

  tokenBalance(owner: PublicKey, mint: PublicKey): number {
    const data = this.data(getAssociatedTokenAddressSync(mint, owner, true));
    return data ? Number(data.readBigUInt64LE(64)) : 0;
  }

  // ---- transactions ----

  /** Sends the instructions; throws an Error carrying the program logs on failure. */
  send(ixs: TransactionInstruction[], signers: Keypair[]) {
    this.svm.expireBlockhash();
    const tx = new Transaction();
    tx.recentBlockhash = this.svm.latestBlockhash();
    tx.feePayer = signers[0].publicKey;
    tx.add(...ixs);
    tx.sign(...signers);
    const signatures: Record<string, Uint8Array> = {};
    for (const s of tx.signatures) signatures[s.publicKey.toBase58()] = s.signature!;
    const res = this.svm.sendTransaction({
      messageBytes: tx.serializeMessage(),
      signatures,
    } as any);
    if (res instanceof FailedTransactionMetadata) {
      throw new Error(`${res.toString()}\n${res.meta().logs().join("\n")}`);
    }
    return res;
  }

  // ---- raffle helpers ----

  mintNft(owner: Keypair): { mint: PublicKey; ata: PublicKey } {
    const mint = Keypair.generate();
    const ata = getAssociatedTokenAddressSync(mint.publicKey, owner.publicKey);
    const rent = Number(this.svm.minimumBalanceForRentExemption(BigInt(MINT_SIZE)));
    this.send(
      [
        SystemProgram.createAccount({
          fromPubkey: owner.publicKey,
          newAccountPubkey: mint.publicKey,
          lamports: rent,
          space: MINT_SIZE,
          programId: TOKEN_PROGRAM_ID,
        }),
        createInitializeMint2Instruction(mint.publicKey, 0, owner.publicKey, null),
        createAssociatedTokenAccountIdempotentInstruction(
          owner.publicKey, ata, owner.publicKey, mint.publicKey,
        ),
        createMintToInstruction(mint.publicKey, ata, owner.publicKey, 1),
      ],
      [owner, mint],
    );
    return { mint: mint.publicKey, ata };
  }

  rafflePda(seller: PublicKey, raffleId: BN): PublicKey {
    return PublicKey.findProgramAddressSync(
      [Buffer.from("raffle"), seller.toBuffer(), raffleId.toArrayLike(Buffer, "le", 8)],
      this.program.programId,
    )[0];
  }

  ticketRangePda(raffle: PublicKey, index: number): PublicKey {
    const idx = Buffer.alloc(4);
    idx.writeUInt32LE(index);
    return PublicKey.findProgramAddressSync(
      [Buffer.from("tickets"), raffle.toBuffer(), idx],
      this.program.programId,
    )[0];
  }

  async createRaffle(
    seller: Keypair,
    { maxTickets = 10, ticketPrice = 0.01 * LAMPORTS_PER_SOL, durationSecs = 3600 } = {},
  ) {
    const { mint, ata } = this.mintNft(seller);
    const raffleId = new BN(this.raffleCounter++);
    const raffle = this.rafflePda(seller.publicKey, raffleId);
    const ix = await this.program.methods
      .createRaffle(
        raffleId,
        new BN(ticketPrice),
        maxTickets,
        new BN(this.now + durationSecs),
        "Test NFT",
        "desc",
        "",
      )
      .accountsPartial({
        seller: seller.publicKey,
        raffle,
        prizeMint: mint,
        sellerPrizeAccount: ata,
        prizeVault: getAssociatedTokenAddressSync(mint, raffle, true),
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .instruction();
    this.send([ix], [seller]);
    return { raffle, mint, sellerAta: ata };
  }

  async buy(buyer: Keypair, raffle: PublicKey, quantity: number) {
    const purchaseIndex = this.raffle(raffle).purchaseCount as number;
    const ix = await this.program.methods
      .buyTickets(quantity)
      .accountsPartial({
        buyer: buyer.publicKey,
        raffle,
        buyerPosition: PublicKey.findProgramAddressSync(
          [Buffer.from("position"), raffle.toBuffer(), buyer.publicKey.toBuffer()],
          this.program.programId,
        )[0],
        ticketRange: this.ticketRangePda(raffle, purchaseIndex),
      })
      .instruction();
    this.send([ix], [buyer]);
  }
}

export function expectFailure(fn: () => unknown, code: string): void;
export function expectFailure(fn: () => Promise<unknown>, code: string): Promise<void>;
export function expectFailure(fn: () => unknown, code: string): void | Promise<void> {
  const check = (e: unknown) => {
    if (!String(e).includes(code)) {
      throw new Error(`expected error ${code}, got:\n${String(e)}`);
    }
  };
  let result: unknown;
  try {
    result = fn();
  } catch (e) {
    return check(e);
  }
  if (result instanceof Promise) {
    return result.then(
      () => {
        throw new Error(`expected error ${code}, but it succeeded`);
      },
      check,
    );
  }
  throw new Error(`expected error ${code}, but it succeeded`);
}
