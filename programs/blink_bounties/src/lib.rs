use anchor_lang::prelude::*;
use anchor_lang::system_program::{self, Transfer};
use anchor_spl::associated_token::AssociatedToken;
use anchor_spl::token_interface::{
    self, CloseAccount, Mint, TokenAccount, TokenInterface, TransferChecked,
};

declare_id!("E7brtrXuqX5NXtxDNnz5DKdia3vStVWhkks7XdDh4FjM");

const MAX_TITLE_LEN: usize = 80;
const MAX_DESCRIPTION_LEN: usize = 280;
const MAX_IMAGE_URL_LEN: usize = 300;

#[program]
pub mod blink_bounties {
    use super::*;

    pub fn create_raffle(
        ctx: Context<CreateRaffle>,
        raffle_id: u64,
        ticket_price: u64,
        max_tickets: u32,
        title: String,
        description: String,
        image_url: String,
    ) -> Result<()> {
        require!(ticket_price > 0, RaffleError::InvalidAmount);
        require!(max_tickets > 0, RaffleError::InvalidTicketQuantity);
        require!(title.as_bytes().len() <= MAX_TITLE_LEN, RaffleError::TitleTooLong);
        require!(
            description.as_bytes().len() <= MAX_DESCRIPTION_LEN,
            RaffleError::DescriptionTooLong
        );
        require!(
            image_url.as_bytes().len() <= MAX_IMAGE_URL_LEN,
            RaffleError::ImageUrlTooLong
        );

        let raffle = &mut ctx.accounts.raffle;
        raffle.seller = ctx.accounts.seller.key();
        raffle.raffle_id = raffle_id;
        raffle.ticket_price = ticket_price;
        raffle.max_tickets = max_tickets;
        raffle.sold_tickets = 0;
        raffle.title = title;
        raffle.description = description;
        raffle.image_url = image_url;
        raffle.prize_mint = ctx.accounts.prize_mint.key();
        raffle.status = RaffleStatus::Open;
        raffle.bump = ctx.bumps.raffle;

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

    pub fn buy_tickets(ctx: Context<BuyTickets>, quantity: u8) -> Result<()> {
        require!(quantity > 0, RaffleError::InvalidTicketQuantity);

        let raffle = &mut ctx.accounts.raffle;
        require!(raffle.status == RaffleStatus::Open, RaffleError::RaffleClosed);

        let quantity_u32 = quantity as u32;
        let new_sold_tickets = raffle
            .sold_tickets
            .checked_add(quantity_u32)
            .ok_or(RaffleError::MathOverflow)?;
        require!(new_sold_tickets <= raffle.max_tickets, RaffleError::SoldOut);

        let total_cost = raffle
            .ticket_price
            .checked_mul(quantity as u64)
            .ok_or(RaffleError::MathOverflow)?;

        let cpi_accounts = Transfer {
            from: ctx.accounts.buyer.to_account_info(),
            to: raffle.to_account_info(),
        };
        let cpi_ctx = CpiContext::new(ctx.accounts.system_program.to_account_info(), cpi_accounts);
        system_program::transfer(cpi_ctx, total_cost)?;

        raffle.sold_tickets = new_sold_tickets;
        if new_sold_tickets == raffle.max_tickets {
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

    pub fn claim_proceeds(ctx: Context<ClaimProceeds>) -> Result<()> {
        let raffle = &mut ctx.accounts.raffle;
        require_keys_eq!(raffle.seller, ctx.accounts.seller.key(), RaffleError::Unauthorized);
        // Ticket money stays locked in the raffle until a winner has been drawn.
        require!(raffle.status == RaffleStatus::Drawn, RaffleError::ProceedsLocked);

        let rent_floor = Rent::get()?.minimum_balance(Raffle::INIT_SPACE);
        let raffle_info = raffle.to_account_info();
        let seller_info = ctx.accounts.seller.to_account_info();

        let raffle_lamports = **raffle_info.lamports.borrow();
        let available = raffle_lamports.saturating_sub(rent_floor);
        require!(available > 0, RaffleError::NothingToClaim);

        {
            let raffle_lamports_mut = &mut **raffle_info.try_borrow_mut_lamports()?;
            let seller_lamports_mut = &mut **seller_info.try_borrow_mut_lamports()?;
            *raffle_lamports_mut = raffle_lamports_mut
                .checked_sub(available)
                .ok_or(RaffleError::MathOverflow)?;
            *seller_lamports_mut = seller_lamports_mut
                .checked_add(available)
                .ok_or(RaffleError::MathOverflow)?;
        }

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
        space = Raffle::INIT_SPACE,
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
        space = BuyerPosition::INIT_SPACE,
        seeds = [b"position", raffle.key().as_ref(), buyer.key().as_ref()],
        bump
    )]
    pub buyer_position: Account<'info, BuyerPosition>,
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
pub struct ClaimProceeds<'info> {
    #[account(mut)]
    pub seller: Signer<'info>,
    #[account(mut)]
    pub raffle: Account<'info, Raffle>,
}

#[account]
pub struct Raffle {
    pub seller: Pubkey,
    pub raffle_id: u64,
    pub ticket_price: u64,
    pub max_tickets: u32,
    pub sold_tickets: u32,
    pub title: String,
    pub description: String,
    pub image_url: String,
    pub prize_mint: Pubkey,
    pub status: RaffleStatus,
    pub bump: u8,
}

impl Raffle {
    pub const INIT_SPACE: usize = 8 + // discriminator
        32 + // seller
        8 + // raffle_id
        8 + // ticket_price
        4 + // max_tickets
        4 + // sold_tickets
        (4 + MAX_TITLE_LEN) + // title
        (4 + MAX_DESCRIPTION_LEN) + // description
        (4 + MAX_IMAGE_URL_LEN) + // image_url
        32 + // prize_mint
        1 + // status
        1; // bump
}

#[account]
pub struct BuyerPosition {
    pub raffle: Pubkey,
    pub buyer: Pubkey,
    pub tickets: u32,
    pub spent: u64,
    pub bump: u8,
}

impl BuyerPosition {
    pub const INIT_SPACE: usize = 8 + 32 + 32 + 4 + 8 + 1;
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, PartialEq, Eq)]
pub enum RaffleStatus {
    /// Accepting ticket purchases.
    Open,
    /// Sold out; waiting for on-chain randomness to pick the winner.
    Drawing,
    /// Winner picked; prize and proceeds can be settled.
    Drawn,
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
    #[msg("Raffle is closed")]
    RaffleClosed,
    #[msg("No tickets left")]
    SoldOut,
    #[msg("Unauthorized signer or account")]
    Unauthorized,
    #[msg("Nothing to claim")]
    NothingToClaim,
    #[msg("Math overflow")]
    MathOverflow,
    #[msg("Prize must be an NFT (0 decimals, supply of 1)")]
    NotAnNft,
    #[msg("Prize mint does not match this raffle")]
    WrongPrizeMint,
    #[msg("Cannot cancel after tickets have been sold")]
    TicketsAlreadySold,
    #[msg("Proceeds are locked until the winner is drawn")]
    ProceedsLocked,
}
