use anchor_lang::prelude::*;
use anchor_lang::system_program::{self, Transfer};
use anchor_spl::associated_token::AssociatedToken;
use anchor_spl::token_interface::{
    self, CloseAccount, Mint, TokenAccount, TokenInterface, TransferChecked,
};

declare_id!("E7brtrXuqX5NXtxDNnz5DKdia3vStVWhkks7XdDh4FjM");

/// Metaplex Token Metadata program; the prize's royalty info lives in its PDA.
pub const TOKEN_METADATA_PROGRAM_ID: Pubkey = pubkey!("metaqbxxUerdq28cj1RbAWkYQm3ybzjb6a8bt518x1s");

const MAX_TITLE_LEN: usize = 80;
const MAX_DESCRIPTION_LEN: usize = 280;
const MAX_IMAGE_URL_LEN: usize = 300;
/// Longest a raffle may run, so a prize can never be locked indefinitely.
const MAX_RAFFLE_DURATION_SECS: i64 = 30 * 24 * 60 * 60;

/// Switchboard On-Demand program that owns randomness accounts. This is the
/// devnet deployment; mainnet uses SBondMDrcV3K4kxZR1HNVT7osZxAHVHgYXL5Ze1oMUv.
pub const SWITCHBOARD_ON_DEMAND_PROGRAM_ID: Pubkey =
    pubkey!("Aio4gaXjXzJNVLtzwtNVmSqGKpANtXhybbkhtAC94ji2");
/// If a committed draw hasn't been revealed after this many slots (~1 hour),
/// anyone may commit a new randomness account so the raffle can't get stuck.
pub const DRAW_TIMEOUT_SLOTS: u64 = 9_000;

#[program]
pub mod blink_bounties {
    use super::*;

    pub fn create_raffle(
        ctx: Context<CreateRaffle>,
        raffle_id: u64,
        ticket_price: u64,
        max_tickets: u32,
        end_time: i64,
        title: String,
        description: String,
        image_url: String,
    ) -> Result<()> {
        require!(ticket_price > 0, RaffleError::InvalidAmount);
        require!(max_tickets > 0, RaffleError::InvalidTicketQuantity);
        require!(title.len() <= MAX_TITLE_LEN, RaffleError::TitleTooLong);
        require!(description.len() <= MAX_DESCRIPTION_LEN, RaffleError::DescriptionTooLong);
        require!(image_url.len() <= MAX_IMAGE_URL_LEN, RaffleError::ImageUrlTooLong);

        let now = Clock::get()?.unix_timestamp;
        require!(
            end_time > now && end_time - now <= MAX_RAFFLE_DURATION_SECS,
            RaffleError::InvalidEndTime
        );

        let raffle = &mut ctx.accounts.raffle;
        raffle.seller = ctx.accounts.seller.key();
        raffle.raffle_id = raffle_id;
        raffle.prize_mint = ctx.accounts.prize_mint.key();
        raffle.status = RaffleStatus::Open;
        raffle.ticket_price = ticket_price;
        raffle.max_tickets = max_tickets;
        raffle.sold_tickets = 0;
        raffle.purchase_count = 0;
        raffle.end_time = end_time;
        raffle.randomness_account = Pubkey::default();
        raffle.draw_commit_slot = 0;
        raffle.winning_ticket = None;
        raffle.winner = None;
        raffle.refunded_tickets = 0;
        raffle.prize_returned = false;
        raffle.bump = ctx.bumps.raffle;
        raffle.title = title;
        raffle.description = description;
        raffle.image_url = image_url;

        // Lock the prize NFT in a vault owned by the raffle PDA. From here on
        // only the program can move it.
        token_interface::transfer_checked(
            CpiContext::new(
                ctx.accounts.token_program.to_account_info(),
                TransferChecked {
                    from: ctx.accounts.seller_prize_account.to_account_info(),
                    mint: ctx.accounts.prize_mint.to_account_info(),
                    to: ctx.accounts.prize_vault.to_account_info(),
                    authority: ctx.accounts.seller.to_account_info(),
                },
            ),
            1,
            0,
        )?;

        Ok(())
    }

    /// Buys `quantity` tickets. Each purchase gets its own `TicketRange`
    /// account covering ticket numbers `[start, end)`, so the winning ticket
    /// can later be matched to its owner without scanning every buyer.
    pub fn buy_tickets(ctx: Context<BuyTickets>, quantity: u8) -> Result<()> {
        require!(quantity > 0, RaffleError::InvalidTicketQuantity);

        let raffle = &mut ctx.accounts.raffle;
        require!(raffle.status == RaffleStatus::Open, RaffleError::RaffleClosed);
        require!(
            Clock::get()?.unix_timestamp < raffle.end_time,
            RaffleError::RaffleEnded
        );

        let quantity_u32 = quantity as u32;
        let start = raffle.sold_tickets;
        let end = start
            .checked_add(quantity_u32)
            .ok_or(RaffleError::MathOverflow)?;
        require!(end <= raffle.max_tickets, RaffleError::SoldOut);

        let total_cost = raffle
            .ticket_price
            .checked_mul(quantity as u64)
            .ok_or(RaffleError::MathOverflow)?;

        system_program::transfer(
            CpiContext::new(
                ctx.accounts.system_program.to_account_info(),
                Transfer {
                    from: ctx.accounts.buyer.to_account_info(),
                    to: raffle.to_account_info(),
                },
            ),
            total_cost,
        )?;

        let ticket_range = &mut ctx.accounts.ticket_range;
        ticket_range.raffle = raffle.key();
        ticket_range.buyer = ctx.accounts.buyer.key();
        ticket_range.start = start;
        ticket_range.end = end;
        ticket_range.bump = ctx.bumps.ticket_range;

        raffle.sold_tickets = end;
        raffle.purchase_count = raffle
            .purchase_count
            .checked_add(1)
            .ok_or(RaffleError::MathOverflow)?;
        if end == raffle.max_tickets {
            // Sold out: no more sales; the raffle now waits for the winner draw.
            raffle.status = RaffleStatus::Drawing;
        }

        let buyer_position = &mut ctx.accounts.buyer_position;
        if buyer_position.buyer == Pubkey::default() {
            buyer_position.raffle = raffle.key();
            buyer_position.buyer = ctx.accounts.buyer.key();
            buyer_position.tickets = 0;
            buyer_position.spent = 0;
            buyer_position.bump = ctx.bumps.buyer_position;
        }
        buyer_position.tickets = buyer_position
            .tickets
            .checked_add(quantity_u32)
            .ok_or(RaffleError::MathOverflow)?;
        buyer_position.spent = buyer_position
            .spent
            .checked_add(total_cost)
            .ok_or(RaffleError::MathOverflow)?;

        Ok(())
    }

    /// Seller withdraws a raffle nobody has bought into yet: the NFT goes back
    /// to the seller and the vault + raffle accounts are closed (rent refunded).
    /// Once any ticket is sold the seller can no longer pull the prize.
    pub fn cancel_raffle(ctx: Context<CancelRaffle>) -> Result<()> {
        let raffle = &ctx.accounts.raffle;
        require!(raffle.status == RaffleStatus::Open, RaffleError::RaffleClosed);
        require!(raffle.sold_tickets == 0, RaffleError::TicketsAlreadySold);

        let seller_key = raffle.seller;
        let raffle_id_bytes = raffle.raffle_id.to_le_bytes();
        let bump = [raffle.bump];
        let signer_seeds: &[&[&[u8]]] =
            &[&[b"raffle", seller_key.as_ref(), &raffle_id_bytes, &bump]];

        token_interface::transfer_checked(
            CpiContext::new_with_signer(
                ctx.accounts.token_program.to_account_info(),
                TransferChecked {
                    from: ctx.accounts.prize_vault.to_account_info(),
                    mint: ctx.accounts.prize_mint.to_account_info(),
                    to: ctx.accounts.seller_prize_account.to_account_info(),
                    authority: ctx.accounts.raffle.to_account_info(),
                },
                signer_seeds,
            ),
            1,
            0,
        )?;

        token_interface::close_account(CpiContext::new_with_signer(
            ctx.accounts.token_program.to_account_info(),
            CloseAccount {
                account: ctx.accounts.prize_vault.to_account_info(),
                destination: ctx.accounts.seller.to_account_info(),
                authority: ctx.accounts.raffle.to_account_info(),
            },
            signer_seeds,
        ))?;

        Ok(())
    }

    /// Permissionless. Commits a Switchboard randomness account to a sold-out
    /// raffle. The commit must come from the previous slot (in practice: the
    /// Switchboard commit instruction sits in the same transaction), so nobody
    /// can have fetched the reveal off-chain and chosen to draw only when they
    /// like the result.
    ///
    /// If the previous commit was never revealed within `DRAW_TIMEOUT_SLOTS`,
    /// anyone may call this again with a fresh account so the raffle can't get
    /// stuck in `Drawing`.
    pub fn request_draw(ctx: Context<RequestDraw>) -> Result<()> {
        let raffle = &mut ctx.accounts.raffle;
        require!(raffle.status == RaffleStatus::Drawing, RaffleError::RaffleNotDrawing);

        let clock = Clock::get()?;
        if raffle.randomness_account != Pubkey::default() {
            require!(
                clock.slot >= raffle.draw_commit_slot.saturating_add(DRAW_TIMEOUT_SLOTS),
                RaffleError::DrawNotStale
            );
        }

        let randomness = read_randomness(&ctx.accounts.randomness_account)?;
        require!(
            randomness.seed_slot == clock.slot.saturating_sub(1)
                && randomness.reveal_slot < randomness.seed_slot,
            RaffleError::RandomnessAlreadyRevealed
        );

        raffle.randomness_account = ctx.accounts.randomness_account.key();
        raffle.draw_commit_slot = randomness.seed_slot;

        emit!(DrawRequested {
            raffle: raffle.key(),
            randomness_account: raffle.randomness_account,
            seed_slot: randomness.seed_slot,
        });
        Ok(())
    }

    /// Permissionless. Reads the revealed value from the committed randomness
    /// account, stores `winning_ticket = value % sold_tickets`, and moves the
    /// raffle to `Drawn`. The owner of the winning ticket is the `TicketRange`
    /// with `start <= winning_ticket < end`; `settle_raffle` pays them.
    pub fn reveal_winner(ctx: Context<RevealWinner>) -> Result<()> {
        let raffle = &mut ctx.accounts.raffle;
        require!(raffle.status == RaffleStatus::Drawing, RaffleError::RaffleNotDrawing);
        // `address` constraint already pins the account to the committed one.
        let randomness = read_randomness(&ctx.accounts.randomness_account)?;
        // The account's authority could re-commit it after `request_draw`;
        // only the value for the seed slot we committed to counts.
        require!(
            randomness.seed_slot == raffle.draw_commit_slot,
            RaffleError::WrongRandomnessAccount
        );
        require!(
            randomness.reveal_slot > randomness.seed_slot,
            RaffleError::RandomnessNotRevealed
        );

        // Modulo bias of a u64 reduced by at most u32::MAX tickets is below
        // 2^-32 and can be ignored.
        let value = u64::from_le_bytes(randomness.value[..8].try_into().unwrap());
        let winning_ticket = (value % raffle.sold_tickets as u64) as u32;
        raffle.winning_ticket = Some(winning_ticket);
        raffle.status = RaffleStatus::Drawn;

        emit!(WinnerDrawn { raffle: raffle.key(), winning_ticket });
        Ok(())
    }

    /// Permissionless once the raffle is `Drawn`. Given the `TicketRange`
    /// holding the winning ticket: sends the NFT to that range's buyer, pays
    /// creator royalties from the Metaplex metadata (creator accounts passed
    /// as remaining accounts, in metadata order), sends the rest of the
    /// proceeds to the seller, records `winner`, and moves the raffle to
    /// `Settled`. The raffle account is kept so the result stays visible.
    pub fn settle_raffle<'info>(
        ctx: Context<'_, '_, 'info, 'info, SettleRaffle<'info>>,
    ) -> Result<()> {
        let raffle = &ctx.accounts.raffle;
        require!(raffle.status == RaffleStatus::Drawn, RaffleError::RaffleNotDrawn);
        let winning_ticket = raffle.winning_ticket.ok_or(RaffleError::RaffleNotDrawn)?;
        let range = &ctx.accounts.winning_range;
        require!(
            range.start <= winning_ticket && winning_ticket < range.end,
            RaffleError::WrongTicketRange
        );

        let seller_key = raffle.seller;
        let raffle_id_bytes = raffle.raffle_id.to_le_bytes();
        let bump = [raffle.bump];
        let signer_seeds: &[&[&[u8]]] =
            &[&[b"raffle", seller_key.as_ref(), &raffle_id_bytes, &bump]];

        // 1. Prize to the winner; vault rent back to the seller who paid it.
        token_interface::transfer_checked(
            CpiContext::new_with_signer(
                ctx.accounts.token_program.to_account_info(),
                TransferChecked {
                    from: ctx.accounts.prize_vault.to_account_info(),
                    mint: ctx.accounts.prize_mint.to_account_info(),
                    to: ctx.accounts.winner_prize_account.to_account_info(),
                    authority: ctx.accounts.raffle.to_account_info(),
                },
                signer_seeds,
            ),
            1,
            0,
        )?;
        token_interface::close_account(CpiContext::new_with_signer(
            ctx.accounts.token_program.to_account_info(),
            CloseAccount {
                account: ctx.accounts.prize_vault.to_account_info(),
                destination: ctx.accounts.seller.to_account_info(),
                authority: ctx.accounts.raffle.to_account_info(),
            },
            signer_seeds,
        ))?;

        // 2. Proceeds: everything above the raffle account's rent floor.
        let raffle_info = ctx.accounts.raffle.to_account_info();
        let rent = Rent::get()?;
        let proceeds = raffle_info
            .lamports()
            .saturating_sub(rent.minimum_balance(raffle_info.data_len()));

        // 3. Royalties.
        let royalty = read_royalty(&ctx.accounts.prize_metadata)?;
        let creator_accounts = ctx.remaining_accounts;
        let mut royalties_paid: u64 = 0;
        match &royalty {
            Some(r) => {
                require!(
                    creator_accounts.len() == r.creators.len(),
                    RaffleError::InvalidCreatorAccounts
                );
                let royalty_total = (proceeds as u128)
                    .checked_mul(r.seller_fee_basis_points.min(10_000) as u128)
                    .ok_or(RaffleError::MathOverflow)?
                    / 10_000;
                for ((address, share), account) in r.creators.iter().zip(creator_accounts) {
                    require_keys_eq!(*address, account.key(), RaffleError::InvalidCreatorAccounts);
                    require!(account.is_writable, RaffleError::InvalidCreatorAccounts);
                    let amount = (royalty_total * *share as u128 / 100) as u64;
                    // A creator share too small to open an empty account, or a
                    // non-creditable account (a program, or the raffle itself),
                    // would fail or distort the settlement; that share goes to
                    // the seller instead.
                    let creditable = !account.executable
                        && account.key() != raffle_info.key()
                        && (account.lamports() > 0 || amount >= rent.minimum_balance(0));
                    if amount > 0 && creditable {
                        move_lamports(&raffle_info, account, amount)?;
                        royalties_paid += amount;
                    }
                }
            }
            None => require!(creator_accounts.is_empty(), RaffleError::InvalidCreatorAccounts),
        }

        // 4. The rest (including rounding dust) to the seller.
        let seller_amount = proceeds
            .checked_sub(royalties_paid)
            .ok_or(RaffleError::MathOverflow)?;
        move_lamports(&raffle_info, &ctx.accounts.seller.to_account_info(), seller_amount)?;

        let winner = ctx.accounts.winner.key();
        let raffle = &mut ctx.accounts.raffle;
        raffle.winner = Some(winner);
        raffle.status = RaffleStatus::Settled;

        emit!(RaffleSettled {
            raffle: raffle.key(),
            winner,
            winning_ticket,
            proceeds,
            royalties: royalties_paid,
            seller_amount,
        });
        Ok(())
    }

    /// Permissionless once `end_time` has passed on a raffle that didn't sell
    /// out: pays one buyer back everything they spent, closes their
    /// `BuyerPosition` (its rent goes to them too), and moves the raffle to
    /// `Expired`. Anyone can call it, so a frontend or crank can refund buyers
    /// who never come back.
    pub fn refund_tickets(ctx: Context<RefundTickets>) -> Result<()> {
        let raffle = &mut ctx.accounts.raffle;
        require!(
            has_expired(raffle, Clock::get()?.unix_timestamp),
            RaffleError::RaffleNotEnded
        );
        raffle.status = RaffleStatus::Expired;

        let position = &ctx.accounts.buyer_position;
        let (tickets, spent) = (position.tickets, position.spent);
        raffle.refunded_tickets = raffle
            .refunded_tickets
            .checked_add(tickets)
            .ok_or(RaffleError::MathOverflow)?;
        move_lamports(
            &raffle.to_account_info(),
            &ctx.accounts.buyer.to_account_info(),
            spent,
        )?;

        emit!(TicketsRefunded {
            raffle: raffle.key(),
            buyer: ctx.accounts.buyer.key(),
            tickets,
            amount: spent,
        });
        Ok(())
    }

    /// The seller takes the NFT back once `end_time` has passed on a raffle
    /// that didn't sell out (before or after buyers are refunded; the two are
    /// independent), and the raffle moves to `Expired`. Recreates the seller's
    /// token account if their wallet closed it in the meantime.
    pub fn reclaim_prize(ctx: Context<ReclaimPrize>) -> Result<()> {
        let raffle = &ctx.accounts.raffle;
        require!(
            has_expired(raffle, Clock::get()?.unix_timestamp),
            RaffleError::RaffleNotEnded
        );
        require!(!raffle.prize_returned, RaffleError::PrizeAlreadyReturned);

        let seller_key = raffle.seller;
        let raffle_id_bytes = raffle.raffle_id.to_le_bytes();
        let bump = [raffle.bump];
        let signer_seeds: &[&[&[u8]]] =
            &[&[b"raffle", seller_key.as_ref(), &raffle_id_bytes, &bump]];

        token_interface::transfer_checked(
            CpiContext::new_with_signer(
                ctx.accounts.token_program.to_account_info(),
                TransferChecked {
                    from: ctx.accounts.prize_vault.to_account_info(),
                    mint: ctx.accounts.prize_mint.to_account_info(),
                    to: ctx.accounts.seller_prize_account.to_account_info(),
                    authority: ctx.accounts.raffle.to_account_info(),
                },
                signer_seeds,
            ),
            1,
            0,
        )?;
        token_interface::close_account(CpiContext::new_with_signer(
            ctx.accounts.token_program.to_account_info(),
            CloseAccount {
                account: ctx.accounts.prize_vault.to_account_info(),
                destination: ctx.accounts.seller.to_account_info(),
                authority: ctx.accounts.raffle.to_account_info(),
            },
            signer_seeds,
        ))?;

        let raffle = &mut ctx.accounts.raffle;
        raffle.prize_returned = true;
        raffle.status = RaffleStatus::Expired;
        emit!(PrizeReclaimed { raffle: raffle.key(), seller: seller_key });
        Ok(())
    }

    /// Permissionless. Returns a `TicketRange`'s rent to its buyer once the
    /// raffle is finished (`Settled` or `Expired`) and the range is no longer
    /// needed to identify the winner.
    pub fn close_ticket_range(ctx: Context<CloseTicketRange>) -> Result<()> {
        let status = &ctx.accounts.raffle.status;
        require!(
            *status == RaffleStatus::Settled || *status == RaffleStatus::Expired,
            RaffleError::RaffleNotFinished
        );
        Ok(())
    }
}

/// The fields we use from a Switchboard On-Demand `RandomnessAccountData`.
struct Randomness {
    seed_slot: u64,
    reveal_slot: u64,
    value: [u8; 32],
}

/// Layout of `RandomnessAccountData` (switchboard-on-demand 0.13, `repr(C)`),
/// after the 8-byte discriminator: authority 0..32, queue 32..64,
/// seed_slothash 64..96, seed_slot 96..104, oracle 104..136,
/// reveal_slot 136..144, value 144..176, padding to 400. Parsed by hand to
/// avoid pulling a second Solana SDK into the program.
const RANDOMNESS_DISCRIMINATOR: [u8; 8] = [10, 66, 229, 135, 220, 239, 217, 114];
const RANDOMNESS_ACCOUNT_LEN: usize = 8 + 400;

fn read_randomness(account: &AccountInfo) -> Result<Randomness> {
    require_keys_eq!(
        *account.owner,
        SWITCHBOARD_ON_DEMAND_PROGRAM_ID,
        RaffleError::WrongRandomnessAccount
    );
    let data = account.try_borrow_data()?;
    require!(
        data.len() >= RANDOMNESS_ACCOUNT_LEN && data[..8] == RANDOMNESS_DISCRIMINATOR,
        RaffleError::WrongRandomnessAccount
    );
    let body = &data[8..];
    let u64_at = |o: usize| u64::from_le_bytes(body[o..o + 8].try_into().unwrap());
    Ok(Randomness {
        seed_slot: u64_at(96),
        reveal_slot: u64_at(136),
        value: body[144..176].try_into().unwrap(),
    })
}

/// Royalty info from a Metaplex Token Metadata account.
struct Royalty {
    seller_fee_basis_points: u16,
    /// (creator address, share in percent)
    creators: Vec<(Pubkey, u8)>,
}

/// Reads `seller_fee_basis_points` and `creators` from the prize's Metaplex
/// metadata. Returns `None` if the mint has no metadata account. The account's
/// address is already pinned to the metadata PDA by the accounts constraint,
/// and only the Metaplex program can create an account there.
///
/// Borsh layout: key u8, update_authority 32, mint 32, name String,
/// symbol String, uri String, seller_fee_basis_points u16,
/// creators Option<Vec<{ address 32, verified bool, share u8 }>>, ...
fn read_royalty(metadata: &AccountInfo) -> Result<Option<Royalty>> {
    if metadata.data_is_empty() || *metadata.owner != TOKEN_METADATA_PROGRAM_ID {
        return Ok(None);
    }
    let data = metadata.try_borrow_data()?;
    let mut r = ByteReader { data: &data, pos: 1 + 32 + 32 };
    for _ in 0..3 {
        let len = r.u32()? as usize;
        r.skip(len)?;
    }
    let seller_fee_basis_points = r.u16()?;
    let mut creators = Vec::new();
    if r.u8()? == 1 {
        let count = r.u32()? as usize;
        require!(count <= 5, RaffleError::InvalidCreatorAccounts); // Metaplex max
        for _ in 0..count {
            let address = Pubkey::try_from(r.take(32)?).unwrap();
            let _verified = r.u8()?;
            let share = r.u8()?;
            creators.push((address, share));
        }
    }
    Ok(Some(Royalty { seller_fee_basis_points, creators }))
}

struct ByteReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> ByteReader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).ok_or(RaffleError::MathOverflow)?;
        require!(end <= self.data.len(), RaffleError::InvalidMetadata);
        let out = &self.data[self.pos..end];
        self.pos = end;
        Ok(out)
    }
    fn skip(&mut self, n: usize) -> Result<()> {
        self.take(n).map(|_| ())
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
}

/// True once a raffle can no longer sell out: already `Expired`, or still
/// `Open` past its `end_time`. (A sold-out raffle is `Drawing` or later and
/// never expires.)
fn has_expired(raffle: &Raffle, now: i64) -> bool {
    raffle.status == RaffleStatus::Expired
        || (raffle.status == RaffleStatus::Open && now >= raffle.end_time)
}

/// Moves lamports out of a program-owned account (the raffle).
fn move_lamports(from: &AccountInfo, to: &AccountInfo, amount: u64) -> Result<()> {
    if amount == 0 {
        return Ok(());
    }
    **from.try_borrow_mut_lamports()? = from
        .lamports()
        .checked_sub(amount)
        .ok_or(RaffleError::MathOverflow)?;
    **to.try_borrow_mut_lamports()? = to
        .lamports()
        .checked_add(amount)
        .ok_or(RaffleError::MathOverflow)?;
    Ok(())
}

#[event]
pub struct TicketsRefunded {
    pub raffle: Pubkey,
    pub buyer: Pubkey,
    pub tickets: u32,
    pub amount: u64,
}

#[event]
pub struct PrizeReclaimed {
    pub raffle: Pubkey,
    pub seller: Pubkey,
}

#[event]
pub struct RaffleSettled {
    pub raffle: Pubkey,
    pub winner: Pubkey,
    pub winning_ticket: u32,
    /// Total ticket money paid out.
    pub proceeds: u64,
    pub royalties: u64,
    pub seller_amount: u64,
}

#[event]
pub struct DrawRequested {
    pub raffle: Pubkey,
    pub randomness_account: Pubkey,
    pub seed_slot: u64,
}

#[event]
pub struct WinnerDrawn {
    pub raffle: Pubkey,
    pub winning_ticket: u32,
}

#[derive(Accounts)]
#[instruction(raffle_id: u64)]
pub struct CreateRaffle<'info> {
    #[account(mut)]
    pub seller: Signer<'info>,
    #[account(
        init,
        payer = seller,
        space = 8 + Raffle::INIT_SPACE,
        seeds = [b"raffle", seller.key().as_ref(), &raffle_id.to_le_bytes()],
        bump
    )]
    pub raffle: Account<'info, Raffle>,
    #[account(
        mint::token_program = token_program,
        constraint = prize_mint.decimals == 0 && prize_mint.supply == 1 @ RaffleError::NotAnNft
    )]
    pub prize_mint: InterfaceAccount<'info, Mint>,
    #[account(
        mut,
        token::mint = prize_mint,
        token::authority = seller,
        token::token_program = token_program,
    )]
    pub seller_prize_account: InterfaceAccount<'info, TokenAccount>,
    #[account(
        init,
        payer = seller,
        associated_token::mint = prize_mint,
        associated_token::authority = raffle,
        associated_token::token_program = token_program,
    )]
    pub prize_vault: InterfaceAccount<'info, TokenAccount>,
    pub token_program: Interface<'info, TokenInterface>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct BuyTickets<'info> {
    #[account(mut)]
    pub buyer: Signer<'info>,
    #[account(mut)]
    pub raffle: Account<'info, Raffle>,
    #[account(
        init_if_needed,
        payer = buyer,
        space = 8 + BuyerPosition::INIT_SPACE,
        seeds = [b"position", raffle.key().as_ref(), buyer.key().as_ref()],
        bump
    )]
    pub buyer_position: Account<'info, BuyerPosition>,
    /// One per purchase, at the raffle's next `purchase_count`. If two buyers
    /// race for the same index, the second transaction fails and can retry.
    #[account(
        init,
        payer = buyer,
        space = 8 + TicketRange::INIT_SPACE,
        seeds = [b"tickets", raffle.key().as_ref(), &raffle.purchase_count.to_le_bytes()],
        bump
    )]
    pub ticket_range: Account<'info, TicketRange>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct CancelRaffle<'info> {
    #[account(mut)]
    pub seller: Signer<'info>,
    #[account(
        mut,
        close = seller,
        has_one = seller @ RaffleError::Unauthorized,
        has_one = prize_mint @ RaffleError::WrongPrizeMint,
    )]
    pub raffle: Account<'info, Raffle>,
    #[account(mint::token_program = token_program)]
    pub prize_mint: InterfaceAccount<'info, Mint>,
    #[account(
        mut,
        associated_token::mint = prize_mint,
        associated_token::authority = raffle,
        associated_token::token_program = token_program,
    )]
    pub prize_vault: InterfaceAccount<'info, TokenAccount>,
    #[account(
        mut,
        token::mint = prize_mint,
        token::authority = seller,
        token::token_program = token_program,
    )]
    pub seller_prize_account: InterfaceAccount<'info, TokenAccount>,
    pub token_program: Interface<'info, TokenInterface>,
}

#[derive(Accounts)]
pub struct RequestDraw<'info> {
    pub payer: Signer<'info>,
    #[account(mut)]
    pub raffle: Account<'info, Raffle>,
    /// CHECK: Switchboard On-Demand randomness account; owner, discriminator
    /// and commit slot are checked by `read_randomness` and the handler.
    pub randomness_account: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct RevealWinner<'info> {
    pub payer: Signer<'info>,
    #[account(mut)]
    pub raffle: Account<'info, Raffle>,
    /// CHECK: must be the account committed in `request_draw`.
    #[account(address = raffle.randomness_account @ RaffleError::WrongRandomnessAccount)]
    pub randomness_account: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct SettleRaffle<'info> {
    /// Pays for the winner's token account if it doesn't exist yet.
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(
        mut,
        has_one = seller @ RaffleError::Unauthorized,
        has_one = prize_mint @ RaffleError::WrongPrizeMint,
    )]
    pub raffle: Account<'info, Raffle>,
    /// CHECK: receives the proceeds; must be `raffle.seller`.
    #[account(mut)]
    pub seller: UncheckedAccount<'info>,
    /// The purchase that contains `raffle.winning_ticket`.
    #[account(has_one = raffle @ RaffleError::WrongTicketRange)]
    pub winning_range: Account<'info, TicketRange>,
    /// CHECK: receives the NFT; must be the buyer of `winning_range`.
    #[account(address = winning_range.buyer @ RaffleError::WrongWinner)]
    pub winner: UncheckedAccount<'info>,
    #[account(mint::token_program = token_program)]
    pub prize_mint: InterfaceAccount<'info, Mint>,
    #[account(
        mut,
        associated_token::mint = prize_mint,
        associated_token::authority = raffle,
        associated_token::token_program = token_program,
    )]
    pub prize_vault: InterfaceAccount<'info, TokenAccount>,
    #[account(
        init_if_needed,
        payer = payer,
        associated_token::mint = prize_mint,
        associated_token::authority = winner,
        associated_token::token_program = token_program,
    )]
    pub winner_prize_account: InterfaceAccount<'info, TokenAccount>,
    /// CHECK: Metaplex metadata PDA for `prize_mint`. May not exist (then no
    /// royalty is paid); parsed by `read_royalty`.
    #[account(
        seeds = [b"metadata", token_metadata_program.key().as_ref(), prize_mint.key().as_ref()],
        seeds::program = token_metadata_program.key(),
        bump
    )]
    pub prize_metadata: UncheckedAccount<'info>,
    /// CHECK: address-constrained to the Metaplex Token Metadata program.
    #[account(address = TOKEN_METADATA_PROGRAM_ID)]
    pub token_metadata_program: UncheckedAccount<'info>,
    pub token_program: Interface<'info, TokenInterface>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct RefundTickets<'info> {
    pub payer: Signer<'info>,
    #[account(mut)]
    pub raffle: Account<'info, Raffle>,
    /// CHECK: receives the refund; must be `buyer_position.buyer`.
    #[account(mut)]
    pub buyer: UncheckedAccount<'info>,
    #[account(
        mut,
        close = buyer,
        has_one = raffle @ RaffleError::Unauthorized,
        has_one = buyer @ RaffleError::WrongBuyer,
        seeds = [b"position", raffle.key().as_ref(), buyer.key().as_ref()],
        bump = buyer_position.bump
    )]
    pub buyer_position: Account<'info, BuyerPosition>,
}

#[derive(Accounts)]
pub struct ReclaimPrize<'info> {
    #[account(mut)]
    pub seller: Signer<'info>,
    #[account(
        mut,
        has_one = seller @ RaffleError::Unauthorized,
        has_one = prize_mint @ RaffleError::WrongPrizeMint,
    )]
    pub raffle: Account<'info, Raffle>,
    #[account(mint::token_program = token_program)]
    pub prize_mint: InterfaceAccount<'info, Mint>,
    #[account(
        mut,
        associated_token::mint = prize_mint,
        associated_token::authority = raffle,
        associated_token::token_program = token_program,
    )]
    pub prize_vault: InterfaceAccount<'info, TokenAccount>,
    /// The seller's associated token account; recreated if it was closed.
    #[account(
        init_if_needed,
        payer = seller,
        associated_token::mint = prize_mint,
        associated_token::authority = seller,
        associated_token::token_program = token_program,
    )]
    pub seller_prize_account: InterfaceAccount<'info, TokenAccount>,
    pub token_program: Interface<'info, TokenInterface>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct CloseTicketRange<'info> {
    pub raffle: Account<'info, Raffle>,
    /// CHECK: receives the rent; must be the range's buyer.
    #[account(mut)]
    pub buyer: UncheckedAccount<'info>,
    #[account(
        mut,
        close = buyer,
        has_one = raffle @ RaffleError::WrongTicketRange,
        has_one = buyer @ RaffleError::WrongBuyer,
    )]
    pub ticket_range: Account<'info, TicketRange>,
}

/// Fixed-size fields come first so their byte offsets are stable for
/// `getProgramAccounts` memcmp filters: discriminator 0..8, `seller` 8..40,
/// `raffle_id` 40..48, `prize_mint` 48..80, `status` 80.
#[account]
#[derive(InitSpace)]
pub struct Raffle {
    pub seller: Pubkey,
    pub raffle_id: u64,
    pub prize_mint: Pubkey,
    pub status: RaffleStatus,
    pub ticket_price: u64,
    pub max_tickets: u32,
    pub sold_tickets: u32,
    /// Number of `buy_tickets` calls so far; the next `TicketRange` PDA index.
    pub purchase_count: u32,
    /// Unix timestamp. Ticket sales stop here; if not sold out by then, the
    /// raffle can be refunded.
    pub end_time: i64,
    /// Switchboard randomness account committed by `request_draw`
    /// (`Pubkey::default()` until then).
    pub randomness_account: Pubkey,
    /// The randomness account's `seed_slot` at commit time.
    pub draw_commit_slot: u64,
    /// Set by `reveal_winner`.
    pub winning_ticket: Option<u32>,
    /// Set by `settle_raffle`.
    pub winner: Option<Pubkey>,
    /// Tickets refunded so far after expiry.
    pub refunded_tickets: u32,
    /// The NFT was returned to the seller after expiry.
    pub prize_returned: bool,
    pub bump: u8,
    #[max_len(MAX_TITLE_LEN)]
    pub title: String,
    #[max_len(MAX_DESCRIPTION_LEN)]
    pub description: String,
    #[max_len(MAX_IMAGE_URL_LEN)]
    pub image_url: String,
}

/// Running totals for one buyer in one raffle; used for refunds.
/// Offsets: `raffle` 8..40, `buyer` 40..72.
#[account]
#[derive(InitSpace)]
pub struct BuyerPosition {
    pub raffle: Pubkey,
    pub buyer: Pubkey,
    pub tickets: u32,
    pub spent: u64,
    pub bump: u8,
}

/// One purchase: the buyer owns ticket numbers `start..end` (end exclusive).
/// PDA: `["tickets", raffle, purchase_index (u32 LE)]`.
/// Offsets: `raffle` 8..40, `buyer` 40..72.
#[account]
#[derive(InitSpace)]
pub struct TicketRange {
    pub raffle: Pubkey,
    pub buyer: Pubkey,
    pub start: u32,
    pub end: u32,
    pub bump: u8,
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, PartialEq, Eq, InitSpace)]
pub enum RaffleStatus {
    /// Accepting ticket purchases until sold out or `end_time`. A raffle still
    /// `Open` after `end_time` is expired; it becomes `Expired` on the first
    /// refund or prize reclaim.
    Open,
    /// Sold out; waiting for on-chain randomness to pick the winner.
    Drawing,
    /// Winning ticket picked; waiting for settlement.
    Drawn,
    /// NFT delivered to the winner and proceeds paid out. Final.
    Settled,
    /// Ended without selling out; buyers are refunded and the seller reclaims
    /// the NFT. Final.
    Expired,
}

#[error_code]
pub enum RaffleError {
    #[msg("Only positive amounts are allowed")]
    InvalidAmount,
    #[msg("Invalid ticket quantity")]
    InvalidTicketQuantity,
    #[msg("Raffle title exceeds max length")]
    TitleTooLong,
    #[msg("Raffle description exceeds max length")]
    DescriptionTooLong,
    #[msg("Image URL exceeds max length")]
    ImageUrlTooLong,
    #[msg("End time must be in the future and at most 30 days away")]
    InvalidEndTime,
    #[msg("Raffle is closed")]
    RaffleClosed,
    #[msg("Raffle has ended")]
    RaffleEnded,
    #[msg("No tickets left")]
    SoldOut,
    #[msg("Unauthorized signer or account")]
    Unauthorized,
    #[msg("Math overflow")]
    MathOverflow,
    #[msg("Prize must be an NFT (0 decimals, supply of 1)")]
    NotAnNft,
    #[msg("Prize mint does not match this raffle")]
    WrongPrizeMint,
    #[msg("Cannot cancel after tickets have been sold")]
    TicketsAlreadySold,
    #[msg("Raffle is not waiting for a draw")]
    RaffleNotDrawing,
    #[msg("Winner has not been drawn yet")]
    RaffleNotDrawn,
    #[msg("Raffle has not ended, or it sold out")]
    RaffleNotEnded,
    #[msg("Raffle is not finished yet")]
    RaffleNotFinished,
    #[msg("Randomness account does not match the committed one")]
    WrongRandomnessAccount,
    #[msg("Randomness has not been revealed yet")]
    RandomnessNotRevealed,
    #[msg("Randomness must be committed in the previous slot and not yet revealed")]
    RandomnessAlreadyRevealed,
    #[msg("Previous draw request has not timed out yet")]
    DrawNotStale,
    #[msg("Ticket range does not belong to this raffle or does not hold the winning ticket")]
    WrongTicketRange,
    #[msg("Winner account does not match the winning ticket's buyer")]
    WrongWinner,
    #[msg("Buyer account does not match")]
    WrongBuyer,
    #[msg("Creator accounts do not match the NFT metadata")]
    InvalidCreatorAccounts,
    #[msg("Prize was already returned")]
    PrizeAlreadyReturned,
    #[msg("Could not parse the NFT metadata")]
    InvalidMetadata,
}
