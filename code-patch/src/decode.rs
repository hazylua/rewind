#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Plain,
    Address,
    Relative { at: usize },
    Jump { by: i32 },
    JumpThrough { by: i32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Instruction {
    pub length: usize,
    pub kind: Kind,
}

const WIDE: u8 = 0x48;

pub fn decode(code: &[u8]) -> Option<Instruction> {
    let mut at = 0;
    let mut has_short_operands = false;
    while let Some(0x66 | 0xF2 | 0xF3) = code.get(at) {
        has_short_operands |= code[at] == 0x66;
        at += 1;
    }
    let extended = *code.get(at)?;
    let is_wide = extended & 0xF8 == WIDE;
    if extended & 0xF0 == 0x40 {
        at += 1;
    }
    let opcode = *code.get(at)?;
    at += 1;
    let number = if has_short_operands && !is_wide { 2 } else { 4 };
    let plain = |length| Some(Instruction { length, kind: Kind::Plain });
    match opcode {
        0x50..=0x5F | 0x90 => plain(at),
        0x6A => plain(at + 1),
        0x68 | 0x05 | 0x0D | 0x25 | 0x2D | 0x35 | 0x3D | 0xA9 => plain(at + number),
        0xB8..=0xBF if is_wide => Some(Instruction { length: at + 8, kind: Kind::Address }),
        0xB8..=0xBF => plain(at + number),
        0xE9 => Some(Instruction { length: at + 4, kind: Kind::Jump { by: signed(code, at)? } }),
        0xEB => {
            let by = i32::from(*code.get(at)? as i8);
            Some(Instruction { length: at + 1, kind: Kind::Jump { by } })
        }
        0xFF if *code.get(at)? == 0x25 => {
            let by = signed(code, at + 1)?;
            Some(Instruction { length: at + 5, kind: Kind::JumpThrough { by } })
        }
        0xFF => match code.get(at)? >> 3 & 7 {
            0 | 1 | 4 | 6 => with_operand(code, at, 0),
            _ => None,
        },
        0x80 | 0x83 | 0xC0 | 0xC1 | 0x6B | 0xC6 => with_operand(code, at, 1),
        0x81 | 0x69 | 0xC7 => with_operand(code, at, number),
        0xF6 | 0xF7 => {
            let is_test = code.get(at)? >> 3 & 7 < 2;
            let size = if opcode == 0xF6 { 1 } else { number };
            with_operand(code, at, if is_test { size } else { 0 })
        }
        0x00..=0x3F if opcode & 7 < 4 => with_operand(code, at, 0),
        0x63 | 0x84..=0x8B | 0x8D | 0xD0..=0xD3 => with_operand(code, at, 0),
        0x0F => match *code.get(at)? {
            0x10..=0x17 | 0x1E | 0x1F | 0x28 | 0x29 | 0x2E | 0x2F | 0x40..=0x4F => {
                with_operand(code, at + 1, 0)
            }
            0x54..=0x5F | 0x6E | 0x6F | 0x7E | 0x7F | 0xAF | 0xB6 | 0xB7 | 0xBE | 0xBF | 0xEF => {
                with_operand(code, at + 1, 0)
            }
            _ => None,
        },
        _ => None,
    }
}

fn with_operand(code: &[u8], at: usize, after: usize) -> Option<Instruction> {
    let form = *code.get(at)?;
    let (mode, register) = (form >> 6, form & 7);
    let mut next = at + 1;
    let mut base = register;
    if mode != 3 && register == 4 {
        base = code.get(next)? & 7;
        next += 1;
    }
    if mode == 0 && register == 5 {
        return Some(Instruction { length: next + 4 + after, kind: Kind::Relative { at: next } });
    }
    let distance = match mode {
        0 if base == 5 => 4,
        1 => 1,
        2 => 4,
        _ => 0,
    };
    Some(Instruction { length: next + distance + after, kind: Kind::Plain })
}

fn signed(code: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_le_bytes(code.get(at..at + 4)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lengths(mut code: &[u8]) -> Vec<usize> {
        let mut lengths = Vec::new();
        while !code.is_empty() {
            let length = decode(code).unwrap().length;
            lengths.push(length);
            code = &code[length..];
        }
        lengths
    }

    #[test]
    fn finds_where_the_instructions_of_a_real_present_start() {
        let code = [
            0x48, 0x89, 0x5C, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x20, 0x55, 0x57, 0x41, 0x56,
            0x48, 0x8D, 0x6C, 0x24, 0x90, 0x48, 0x81, 0xEC, 0x70, 0x01, 0x00, 0x00, 0x48, 0x8B,
            0x05, 0x77, 0xCB, 0x0C, 0x00, 0x48, 0x33, 0xC4,
        ];
        assert_eq!(lengths(&code), [5, 5, 1, 1, 2, 5, 7, 7, 3]);
        let reads_near_code = decode(&code[26..]).unwrap();
        assert_eq!(reads_near_code.kind, Kind::Relative { at: 3 });
    }

    #[test]
    fn finds_where_the_instructions_of_a_real_resize_start() {
        let code = [
            0x48, 0x8B, 0xC4, 0x55, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D,
            0x68, 0xB1, 0x48, 0x81, 0xEC, 0xC0, 0x00, 0x00, 0x00, 0x48, 0xC7, 0x45, 0x1F, 0xFE,
            0xFF, 0xFF, 0xFF, 0x48, 0x89, 0x58, 0x10,
        ];
        assert_eq!(lengths(&code), [3, 1, 2, 2, 2, 2, 4, 7, 8, 4]);
    }

    #[test]
    fn knows_the_jumps_of_other_programs() {
        let jump = |code: &[u8]| decode(code).unwrap();
        let near = jump(&[0xE9, 0xFB, 0xFF, 0xFF, 0xFF]);
        assert_eq!(near, Instruction { length: 5, kind: Kind::Jump { by: -5 } });
        let through = jump(&[0xFF, 0x25, 0, 0, 0, 0]);
        assert_eq!(through, Instruction { length: 6, kind: Kind::JumpThrough { by: 0 } });
        let address = jump(&[0x48, 0xB8, 1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(address, Instruction { length: 10, kind: Kind::Address });
        assert_eq!(jump(&[0xFF, 0xE0]).length, 2);
    }

    #[test]
    fn refuses_what_it_does_not_know() {
        for code in [&[0xE8, 0, 0, 0, 0][..], &[0xC3], &[0xCC], &[0x74, 1], &[0xC5, 0xF8], &[]] {
            assert_eq!(decode(code), None, "{code:x?}");
        }
    }
}
