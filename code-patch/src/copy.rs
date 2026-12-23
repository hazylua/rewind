use crate::decode::{Kind, decode};
use crate::{Error, Result};

pub const ABSOLUTE_JUMP: usize = 14;

pub fn absolute_jump(target: usize) -> [u8; ABSOLUTE_JUMP] {
    let mut code = [0; ABSOLUTE_JUMP];
    code[..2].copy_from_slice(&[0xFF, 0x25]);
    code[6..].copy_from_slice(&(target as u64).to_le_bytes());
    code
}

pub fn near_jump(from: usize, to: usize) -> Result<[u8; 5]> {
    let to = distance(from + 5, to)?;
    let mut code = [0xE9; 5];
    code[1..].copy_from_slice(&to.to_le_bytes());
    Ok(code)
}

pub struct Source<'a> {
    pub code: &'a [u8],
    pub at: usize,
    pub may_hold_addresses: bool,
}

pub fn copy(
    source: &Source,
    least: usize,
    to: usize,
    read: impl Fn(usize) -> usize,
) -> Result<Vec<u8>> {
    let mut copied = Vec::new();
    let mut used = 0;
    while used < least {
        let rest = source.code.get(used..).unwrap_or_default();
        let instruction = decode(rest).ok_or(Error::UnknownCode)?;
        let code = rest.get(..instruction.length).ok_or(Error::UnknownCode)?;
        let after = source.at + used + instruction.length;
        let start = copied.len();
        match instruction.kind {
            Kind::Plain => copied.extend(code),
            Kind::Address if source.may_hold_addresses => copied.extend(code),
            Kind::Address => return Err(Error::UnknownCode),
            Kind::Relative { at } => {
                let bytes = code[at..at + 4].try_into().map_err(|_| Error::UnknownCode)?;
                let operand = after.wrapping_add_signed(i32::from_le_bytes(bytes) as isize);
                copied.extend(code);
                let moved = distance(to + copied.len(), operand)?;
                copied[start + at..start + at + 4].copy_from_slice(&moved.to_le_bytes());
            }
            Kind::Jump { by } => {
                copied.extend(absolute_jump(after.wrapping_add_signed(by as isize)));
                return Ok(copied);
            }
            Kind::JumpThrough { by } => {
                copied.extend(absolute_jump(read(after.wrapping_add_signed(by as isize))));
                return Ok(copied);
            }
        }
        used += instruction.length;
    }
    copied.extend(absolute_jump(source.at + used));
    Ok(copied)
}

pub fn starts_within(code: &[u8], length: usize) -> Result<Vec<usize>> {
    let mut starts = Vec::new();
    let mut at = 0;
    while at < length {
        at += decode(code.get(at..).unwrap_or_default()).ok_or(Error::UnknownCode)?.length;
        if at < length {
            starts.push(at);
        }
    }
    Ok(starts)
}

fn distance(from: usize, to: usize) -> Result<i32> {
    i32::try_from(to.wrapping_sub(from) as isize).map_err(|_| Error::TooFar)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: usize = 0x7FFC_0000_1000;
    const NEAR: usize = AT + 0x10_0000;

    fn copied(code: &[u8], least: usize) -> Result<Vec<u8>> {
        let source = Source { code, at: AT, may_hold_addresses: false };
        copy(&source, least, NEAR, |place| place + 7)
    }

    #[test]
    fn whole_instructions_are_copied_and_the_rest_runs_in_place() {
        let code = [0x48, 0x8B, 0xC4, 0x55, 0x41, 0x54, 0x41, 0x55];
        let expected = [&code[..6], &absolute_jump(AT + 6)].concat();
        assert_eq!(copied(&code, 5), Ok(expected));
    }

    #[test]
    fn a_moved_instruction_still_reads_the_same_address() {
        let mut expected = vec![0x48, 0x8B, 0x05];
        expected.extend((0x1234_i32 - 0x10_0000).to_le_bytes());
        expected.extend(absolute_jump(AT + 7));
        assert_eq!(copied(&[0x48, 0x8B, 0x05, 0x34, 0x12, 0, 0], 5), Ok(expected));
    }

    #[test]
    fn a_jump_leads_to_where_it_did() {
        let near = copied(&[0xE9, 0xFB, 0xFF, 0xFF, 0xFF], 5);
        assert_eq!(near, Ok(absolute_jump(AT).to_vec()));
        let through = copied(&[0xFF, 0x25, 0, 0, 0, 0], 5);
        assert_eq!(through, Ok(absolute_jump(AT + 6 + 7).to_vec()));
    }

    #[test]
    fn code_that_cannot_move_is_refused() {
        assert_eq!(copied(&[0xE8, 0, 0, 0, 0], 5), Err(Error::UnknownCode));
        assert_eq!(copied(&[0x55], 5), Err(Error::UnknownCode));
        assert_eq!(copied(&[0x48, 0xB8, 1, 2, 3, 4, 5, 6, 7, 8], 5), Err(Error::UnknownCode));
        assert_eq!(near_jump(AT, AT + (1 << 31) + 5), Err(Error::TooFar));
    }

    #[test]
    fn finds_the_starts_that_a_waiting_thread_could_run_into() {
        assert_eq!(starts_within(&[0x48, 0x8B, 0xC4, 0x55, 0x41, 0x54], 5), Ok(vec![3, 4]));
        assert_eq!(starts_within(&[0x48, 0x89, 0x5C, 0x24, 0x10], 5), Ok(vec![]));
    }
}
