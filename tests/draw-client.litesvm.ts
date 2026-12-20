// Checks the IDL-free instruction builders in src/lib/draw.ts against the
// real program: hand-written discriminators and account order must match.
import { Keypair } from "@solana/web3.js";
import { expect } from "chai";

import {
  REQUEST_DRAW_DISCRIMINATOR,
  REVEAL_WINNER_DISCRIMINATOR,
  requestDrawInstruction,
  revealWinnerInstruction,
} from "../src/lib/draw";
import { Svm } from "./helpers/svm";

describe("src/lib/draw.ts instruction builders", () => {
  it("match the IDL discriminators", () => {
    const idl = new Svm().program.rawIdl;
    const disc = (name: string) => idl.instructions.find((i) => i.name === name)!.discriminator;
    expect([...REQUEST_DRAW_DISCRIMINATOR]).to.deep.equal(disc("request_draw"));
    expect([...REVEAL_WINNER_DISCRIMINATOR]).to.deep.equal(disc("reveal_winner"));
  });

  it("drive a real draw end to end", async () => {
    const t = new Svm();
    const seller = t.funded();
    const buyer = t.funded();
    const { raffle } = await t.createRaffle(seller, { maxTickets: 3 });
    await t.buy(buyer, raffle, 3);

    const randomness = Keypair.generate().publicKey;
    const seedSlot = t.slot - 1n;
    t.setRandomness(randomness, { seedSlot });
    t.send(
      [requestDrawInstruction(t.program.programId, buyer.publicKey, raffle, randomness)],
      [buyer],
    );

    t.warpSlots(3);
    t.setRandomness(randomness, { seedSlot, revealSlot: t.slot - 1n, value: 8n });
    t.send(
      [revealWinnerInstruction(t.program.programId, buyer.publicKey, raffle, randomness)],
      [buyer],
    );

    expect(t.raffle(raffle).winningTicket).to.equal(2); // 8 % 3
  });
});
