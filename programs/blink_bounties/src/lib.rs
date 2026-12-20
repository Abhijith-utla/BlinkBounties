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

    /// Issue #2. Permissionless. Commits a Switchboard randomness account to a
    /// sold-out raffle and records the commit slot. May be called again with a
    /// fresh randomness account if the previous one was never revealed within
    /// the timeout, so a raffle can't get stuck in `Drawing`.
    pub fn request_draw(ctx: Context<RequestDraw>) -> Result<()> {
        require!(
            ctx.accounts.raffle.status == RaffleStatus::Drawing,
            RaffleError::RaffleNotDrawing
        );
        err!(RaffleError::NotImplemented)
    }

    /// Issue #2. Permissionless. Reads the revealed randomness from the
    /// committed account, stores `winning_ticket = value % sold_tickets`, and
    /// moves the raffle to `Drawn`.
    pub fn reveal_winner(ctx: Context<RevealWinner>) -> Result<()> {
        require!(
            ctx.accounts.raffle.status == RaffleStatus::Drawing,
            RaffleError::RaffleNotDrawing
        );
        err!(RaffleError::NotImplemented)
    }

    /// Issue #3. Permissionless. Given the `TicketRange` containing the winning
    /// ticket: sends the NFT to that range's buyer, pays creator royalties
    /// (creator accounts passed as remaining accounts, in metadata order), sends
    /// the rest of the proceeds to the seller, records `winner`, and moves the
    /// raffle to `Settled`.
    pub fn settle_raffle<'info>(
        ctx: Context<'_, '_, 'info, 'info, SettleRaffle<'info>>,
    ) -> Result<()> {
        require!(
            ctx.accounts.raffle.status == RaffleStatus::Drawn,
            RaffleError::RaffleNotDrawn
        );
        err!(RaffleError::NotImplemented)
    }

    /// Issue #4. Permissionless once `end_time` has passed on a raffle that
    /// didn't sell out. Refunds everything one buyer spent, closes their
    /// `BuyerPosition`, and moves the raffle to `Expired`.
    pub fn refund_tickets(ctx: Context<RefundTickets>) -> Result<()> {
        let raffle = &ctx.accounts.raffle;
        require!(
            raffle.status == RaffleStatus::Expired
                || (raffle.status == RaffleStatus::Open
                    && Clock::get()?.unix_timestamp >= raffle.end_time),
            RaffleError::RaffleNotEnded
        );
        err!(RaffleError::NotImplemented)
    }

    /// Issue #4. The seller takes the NFT back once `end_time` has passed on a
    /// raffle that didn't sell out, and the raffle moves to `Expired`.
    pub fn reclaim_prize(ctx: Context<ReclaimPrize>) -> Result<()> {
        let raffle = &ctx.accounts.raffle;
        require!(
            raffle.status == RaffleStatus::Expired
                || (raffle.status == RaffleStatus::Open
                    && Clock::get()?.unix_timestamp >= raffle.end_time),
            RaffleError::RaffleNotEnded
        );
        require!(!raffle.prize_returned, RaffleError::PrizeAlreadyReturned);
        err!(RaffleError::NotImplemented)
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
    /// CHECK: Switchboard On-Demand randomness account; parsed and validated
    /// in the handler (issue #2).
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
    /// royalty is paid); parsed in the handler (issue #3).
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
    #[msg("Randomness was already revealed before the commit")]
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
    #[msg("Not implemented yet")]
    NotImplemented,
}
