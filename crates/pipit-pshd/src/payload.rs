//! Cheap framing checks only. The offline tool validates the actual programs.
use crate::{Format, Stage};

pub(super) fn validate(
    format: Format,
    stage: Stage,
    entry: &str,
    code: &[u8],
) -> Result<(), &'static str> {
    match format {
        Format::SpirV => spirv(stage, entry, code),
        Format::Dxil => dxil(stage, code),
        Format::Wgsl => {
            if code.is_empty() || code.contains(&0) || str::from_utf8(code).is_err() {
                return Err("expected nonempty UTF-8 WGSL without NUL");
            }
            Ok(())
        }
        Format::Msl => {
            let source = std::ffi::CStr::from_bytes_with_nul(code)
                .map_err(|_| "invalid MSL terminator")?
                .to_str()
                .map_err(|_| "invalid MSL encoding")?;
            let keyword = match stage {
                Stage::Vertex => "vertex ",
                Stage::Fragment => "fragment ",
                Stage::Compute => "kernel ",
            };
            let signature = format!(" {entry}(");
            if !source
                .lines()
                .any(|line| line.starts_with(keyword) && line.contains(&signature))
            {
                return Err("missing MSL entry for stage");
            }
            Ok(())
        }
    }
}

fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, &'static str> {
    let word = bytes
        .get(offset..)
        .and_then(|b| b.first_chunk())
        .ok_or("truncated payload word")?;
    Ok(u32::from_le_bytes(*word))
}

fn spirv(stage: Stage, entry: &str, code: &[u8]) -> Result<(), &'static str> {
    let mut instructions = code.get(20..).ok_or("short SPIR-V header")?;
    if u32_at(code, 0)? != 0x07230203
        || u32_at(code, 4)? != 0x00010300
        || u32_at(code, 12)? == 0
        || u32_at(code, 16)? != 0
        || !code.len().is_multiple_of(4)
    {
        return Err("invalid SPIR-V 1.3 header or alignment");
    }
    let expected = match stage {
        Stage::Vertex => 0,
        Stage::Fragment => 4,
        Stage::Compute => 5,
    };
    let mut found = false;
    while !instructions.is_empty() {
        let op = u32_at(instructions, 0)?;
        let size = (op >> 16) as usize * 4;
        if size == 0 || size > instructions.len() {
            return Err("invalid SPIR-V instruction size");
        }
        let (inst, rest) = instructions.split_at(size);
        instructions = rest;
        if op & 0xffff == 15 {
            // OpEntryPoint
            let name = inst
                .get(12..)
                .and_then(|s| std::ffi::CStr::from_bytes_until_nul(s).ok());
            if found
                || name.map(|s| s.to_bytes()) != Some(entry.as_bytes())
                || u32_at(inst, 4)? != expected
            {
                return Err("SPIR-V entry or stage mismatch");
            }
            found = true;
        }
    }
    found.then_some(()).ok_or("missing SPIR-V entry")
}

fn dxil(stage: Stage, code: &[u8]) -> Result<(), &'static str> {
    if code.len() < 32 || !code.starts_with(b"DXBC") || u32_at(code, 24)? as usize != code.len() {
        return Err("invalid DXIL container");
    }
    let count = u32_at(code, 28)? as usize;
    if !(1..=64).contains(&count) || 32 + 4 * count > code.len() {
        return Err("invalid DXIL part count");
    }
    let expected = match stage {
        Stage::Vertex => 1,
        Stage::Fragment => 0,
        Stage::Compute => 5,
    };
    let mut end = 32 + count * 4;
    let mut found = false;
    for i in 0..count {
        let start = u32_at(code, 32 + 4 * i)? as usize;
        if start < end || start > code.len() - 8 {
            return Err("invalid DXIL part offset");
        }
        let size = u32_at(code, start + 4)? as usize;
        if size > code.len() - start - 8 {
            return Err("invalid DXIL part size");
        }
        end = start + 8 + size;
        if code[start..].starts_with(b"DXIL") {
            let program = &code[start + 8..end];
            if found
                || size <= 24
                || &program[8..12] != b"DXIL"
                || u32_at(program, 0)? >> 16 != expected
            {
                return Err("invalid DXIL program or stage");
            }
            if !size.is_multiple_of(4) {
                return Err("unaligned DXIL program");
            }
            let declared = (u32_at(program, 4)? as usize)
                .checked_mul(4)
                .filter(|&bytes| bytes == size)
                .ok_or("invalid DXIL program size")?;
            // BitcodeOffset is relative to the nested bitcode header, not
            // to the part header or the beginning of the DXBC container.
            let offset = u32_at(program, 16)? as usize;
            let len = u32_at(program, 20)? as usize;
            let bitcode = program[8..declared]
                .get(offset..)
                .and_then(|b| b.get(..len));
            if offset < 16 || !bitcode.is_some_and(|b| b.starts_with(b"BC\xc0\xde")) {
                return Err("invalid DXIL bitcode range or magic");
            }
            found = true;
        }
    }
    found.then_some(()).ok_or("missing DXIL program")
}
