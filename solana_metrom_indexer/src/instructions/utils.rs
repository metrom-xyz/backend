use carbon_core::instruction::NestedInstructions;
use solana_pubkey::Pubkey;

const SPL_TOKEN: Pubkey = Pubkey::from_str_const("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
const SPL_TOKEN_2022: Pubkey =
    Pubkey::from_str_const("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");

/// Claim and recover both carry a cumulative Merkle-leaf `amount` in the
/// instruction, while the program only transfers `amount - already_claimed`. We
/// therefore read the amount actually moved from the SPL transfer the
/// instruction CPIs into. carbon scopes these nested instructions to the
/// specific instruction, so multi-claim/recover transactions stay correctly
/// attributed.
pub fn transferred_amount(nested_instructions: &NestedInstructions) -> Option<u64> {
    for nested_instruction in &nested_instructions.0 {
        let instruction = &nested_instruction.instruction;
        // SPL `Transfer` (3) and `TransferChecked` (12) both carry the amount as
        // a little-endian u64 right after the 1-byte tag.
        if (instruction.program_id == SPL_TOKEN || instruction.program_id == SPL_TOKEN_2022)
            && matches!(instruction.data.first(), Some(3) | Some(12))
            && instruction.data.len() >= 9
        {
            let bytes: [u8; 8] = instruction.data[1..9].try_into().ok()?;
            return Some(u64::from_le_bytes(bytes));
        }

        if let Some(amount) = transferred_amount(&nested_instruction.inner_instructions) {
            return Some(amount);
        }
    }

    None
}
