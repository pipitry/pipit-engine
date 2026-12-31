//! A closed SPIR-V 1.3 subset. Decode ID positions, not raw word matches:
//! literal indices, image operand masks and string bytes can equal live IDs.
use super::{Result, Unsupported};
use std::collections::BTreeMap;

const MAX_BOUND: u32 = 0x3f_ffff;

#[derive(Clone, Copy)]
pub(super) struct Inst<'a> {
    pub op: u16,
    pub a: &'a [u32],
    pub at: usize,
    pub block: u32,
}

impl Inst<'_> {
    pub fn error(self, reason: &str) -> Unsupported {
        let operation = match self.op {
            57 => "OpFunctionCall ",
            83 => "OpCopyObject ",
            169 => "OpSelect ",
            245 => "OpPhi ",
            61 => "OpLoad ",
            _ => "",
        };
        Unsupported(format!(
            "word {}, {operation}opcode {}: {reason}",
            self.at, self.op
        ))
    }

    // Result ID index, and whether an operand is an ID (including results).
    fn result(self) -> Option<usize> {
        match self.op {
            11 | 19..=33 | 248 => Some(0),
            1 | 12 | 41..=46 | 54 | 55 | 57 | 59 | 61 | 65..=67 | 79..=98 | 100..=215 | 245 => {
                Some(1)
            }
            _ => None,
        }
    }

    fn is_id(self, i: usize) -> bool {
        match self.op {
            0 | 3 | 14 | 17 | 56 | 252 | 253 | 255 => false,
            5 | 6 | 11 | 16 | 21 | 22 | 71 | 72 | 247 => i == 0,
            12 => i != 3,
            15 => i == 1 || i >= self.interface_start(),
            23..=25 | 43 | 246 => i < 2,
            250 => i < 3,
            32 => i != 1,
            54 | 59 => i != 2,
            79 | 82 => i < 4,
            81 => i < 3,
            87 | 88 | 95 | 98 => i != 4,
            99 => i != 3,
            251 => i < 2 || i % 2 == 1,
            _ => true,
        }
    }

    // The package entry is at most 255 bytes, including at most 64 words
    // with its SPIR-V terminator. Bound the search on malformed input too.
    fn interface_start(self) -> usize {
        self.a[2..]
            .iter()
            .take(64)
            .position(|w| w.to_le_bytes().contains(&0))
            .map_or(usize::MAX, |index| index + 3)
    }

    pub fn uses(self) -> impl Iterator<Item = (usize, u32)> {
        self.a
            .iter()
            .copied()
            .enumerate()
            .filter(move |&(i, _)| self.result() != Some(i) && self.is_id(i))
    }

    // Only accept the operand forms decoded above. Full semantics are still
    // the responsibility of the input and output Vulkan validators.
    fn section(self, inside: bool) -> Result<u8> {
        let n = self.a.len();
        let ok = match self.op {
            0 | 56 | 252 | 253 | 255 => n == 0,
            17 | 19 | 20 | 26 | 248 | 249 | 254 => n == 1,
            1 | 3 | 14 | 22 | 27 | 29 | 41 | 42 | 46 | 55 | 62 | 247 => n == 2,
            21 | 23 | 24 | 28 | 32 | 43 | 61 | 83 | 100 | 104 | 224 | 246 => n == 3,
            54 | 86 | 103 => n == 4,
            25 => n == 8,
            5 | 11 | 16 | 33 | 71 => n >= 2,
            6 | 44 | 57 | 72 | 80 | 99 => n >= 3,
            12 | 65..=67 | 81 | 95 | 98 | 245 => n >= 4,
            79 | 82 => n >= 5,
            87 | 88 => n >= 4,
            15 => n >= 3 && self.interface_start() <= n,
            30 => n >= 1,
            59 => (3..=4).contains(&n),
            109..=124 | 126..=152 | 154..=191 | 194..=205 | 207..=215 => n >= 3,
            250 => matches!(n, 3 | 5),
            251 => n >= 2 && n.is_multiple_of(2),
            _ => false,
        };
        if !ok {
            return Err(self.error("unsupported opcode or operand count"));
        }
        Ok(match self.op {
            17 => 1,
            11 => 2,
            14 => 3,
            15 => 4,
            16 => 5,
            3 => 6,
            5 | 6 => 7,
            71 | 72 => 8,
            1 | 19..=33 | 41..=46 => 9,
            59 if self.a[2] != 7 => 9,
            54 if !inside => 10,
            54 => return Err(self.error("nested function")),
            _ if inside => 10,
            _ => return Err(self.error("expected function scope")),
        })
    }
}

pub(super) struct Module<'a> {
    pub header: [u32; 5],
    pub ops: Vec<Inst<'a>>,
    pub defs: BTreeMap<u32, Inst<'a>>,
}

impl<'a> Module<'a> {
    pub fn parse(words: &'a [u32]) -> Result<Self> {
        let Some(&header) = words.first_chunk::<5>() else {
            return Err(Unsupported::new("short header"));
        };
        let [0x07230203, 0x00010300, _, bound @ 1..=MAX_BOUND, 0] = header else {
            return Err(Unsupported::new("invalid SPIR-V 1.3 header or ID bound"));
        };
        let mut module = Self {
            header,
            ops: Vec::new(),
            defs: BTreeMap::new(),
        };
        let (mut section, mut inside, mut block) = (0, false, 0);
        let (mut memory, mut entry) = (false, None);
        let mut at = 5;
        while let Some(&word) = words.get(at) {
            let end = at + (word >> 16) as usize;
            let a = words
                .get(at + 1..end)
                .ok_or_else(|| Unsupported(format!("word {at}: invalid instruction size")))?;
            let op = word as u16;
            let inst = Inst { op, a, at, block };
            let next = inst.section(inside)?;
            if next < section {
                return Err(inst.error("invalid section order"));
            }
            section = next;
            match op {
                14 if memory => return Err(inst.error("duplicate memory model")),
                14 => memory = true,
                15 if entry.is_some() => return Err(inst.error("multiple entry points")),
                15 => entry = Some(a[1]),
                54 => inside = true,
                248 => block = a[0],
                56 => {
                    inside = false;
                    block = 0;
                }
                _ => {}
            }
            if let Some(i) = inst.result() {
                let id = a[i];
                if id == 0 || id >= bound || module.defs.insert(id, inst).is_some() {
                    return Err(inst.error(&format!("invalid or duplicate result %{id}")));
                }
            }
            module.ops.push(inst);
            at = end;
        }
        if inside
            || !memory
            || entry
                .and_then(|id| module.defs.get(&id))
                .is_none_or(|i| i.op != 54)
        {
            return Err(Unsupported::new("incomplete module or entry"));
        }
        for &inst in &module.ops {
            for (_, id) in inst.uses() {
                if !module.defs.contains_key(&id) {
                    return Err(inst.error(&format!("undefined ID %{id}")));
                }
            }
        }
        Ok(module)
    }

    pub fn fresh(&mut self) -> Result<u32> {
        let id = self.header[3];
        if id >= MAX_BOUND {
            return Err(Unsupported::new("ID bound exhausted"));
        }
        self.header[3] += 1;
        Ok(id)
    }
}

pub(super) fn emit(words: &mut Vec<u32>, op: u16, args: &[u32]) {
    words.push(((args.len() as u32 + 1) << 16) | u32::from(op));
    words.extend(args);
}
