use crate::isa::{Image, Sys, TEXT_OFFSET};

const EHDR: usize = 64;
const PHDR: usize = 56;
const SHDR: usize = 64;

fn put16(buf: &mut Vec<u8>, value: u16) {
    buf.extend(value.to_le_bytes());
}

fn put32(buf: &mut Vec<u8>, value: u32) {
    buf.extend(value.to_le_bytes());
}

fn put64(buf: &mut Vec<u8>, value: u64) {
    buf.extend(value.to_le_bytes());
}

fn pad_to(buf: &mut Vec<u8>, align: usize) {
    while buf.len() % align != 0 {
        buf.push(0);
    }
}

struct Section {
    name: u32,
    kind: u32,
    flags: u64,
    offset: u64,
    size: u64,
    link: u32,
    info: u32,
    align: u64,
    entsize: u64,
}

fn section_header(buf: &mut Vec<u8>, s: &Section) {
    put32(buf, s.name);
    put32(buf, s.kind);
    put64(buf, s.flags);
    put64(buf, if s.flags & 2 != 0 { s.offset } else { 0 });
    put64(buf, s.offset);
    put64(buf, s.size);
    put32(buf, s.link);
    put32(buf, s.info);
    put64(buf, s.align);
    put64(buf, s.entsize);
}

pub fn write(image: &Image, rodata: &[u8]) -> Vec<u8> {
    let mut names: Vec<Sys> = Vec::new();
    for (_, sys) in &image.syscalls {
        if !names.contains(sys) {
            names.push(*sys);
        }
    }

    let mut dynstr = vec![0u8];
    let entry_name = dynstr.len() as u32;
    dynstr.extend(b"entrypoint\0");
    let mut name_offsets = Vec::new();
    for sys in &names {
        name_offsets.push(dynstr.len() as u32);
        dynstr.extend(sys.name().as_bytes());
        dynstr.push(0);
    }

    let text_len = image.text.len();
    let mut out = vec![0u8; TEXT_OFFSET as usize];
    out.extend(&image.text);
    let rodata_off = out.len();
    out.extend(rodata);

    pad_to(&mut out, 8);
    let dynsym_off = out.len();
    out.extend([0u8; 24]);
    put32(&mut out, entry_name);
    out.push(0x12);
    out.push(0);
    put16(&mut out, 1);
    put64(&mut out, TEXT_OFFSET);
    put64(&mut out, text_len as u64);
    for offset in &name_offsets {
        put32(&mut out, *offset);
        out.push(0x10);
        out.push(0);
        put16(&mut out, 0);
        put64(&mut out, 0);
        put64(&mut out, 0);
    }
    let dynsym_len = out.len() - dynsym_off;

    let dynstr_off = out.len();
    out.extend(&dynstr);
    pad_to(&mut out, 8);

    let rel_off = out.len();
    for (slot, sys) in &image.syscalls {
        let symbol = 2 + names.iter().position(|n| n == sys).unwrap() as u64;
        put64(&mut out, TEXT_OFFSET + *slot as u64 * 8);
        put64(&mut out, (symbol << 32) | 10);
    }
    let rel_len = out.len() - rel_off;

    let dynamic_off = out.len();
    for (tag, value) in [
        (0x11u64, rel_off as u64),
        (0x12, rel_len as u64),
        (0x13, 16),
        (6, dynsym_off as u64),
        (0xb, 24),
        (5, dynstr_off as u64),
        (0xa, dynstr.len() as u64),
        (0, 0),
    ] {
        put64(&mut out, tag);
        put64(&mut out, value);
    }
    let dynamic_len = out.len() - dynamic_off;
    let load_end = out.len();

    let mut shstr = vec![0u8];
    let mut label = |text: &str| {
        let at = shstr.len() as u32;
        shstr.extend(text.as_bytes());
        shstr.push(0);
        at
    };
    let n_text = label(".text");
    let n_rodata = label(".rodata");
    let n_dynsym = label(".dynsym");
    let n_dynstr = label(".dynstr");
    let n_rel = label(".rel.dyn");
    let n_dynamic = label(".dynamic");
    let n_shstr = label(".shstrtab");
    let shstr_off = out.len();
    out.extend(&shstr);
    pad_to(&mut out, 8);
    let shoff = out.len();

    section_header(
        &mut out,
        &Section {
            name: 0,
            kind: 0,
            flags: 0,
            offset: 0,
            size: 0,
            link: 0,
            info: 0,
            align: 0,
            entsize: 0,
        },
    );
    let sections = [
        Section {
            name: n_text,
            kind: 1,
            flags: 6,
            offset: TEXT_OFFSET,
            size: text_len as u64,
            link: 0,
            info: 0,
            align: 8,
            entsize: 0,
        },
        Section {
            name: n_rodata,
            kind: 1,
            flags: 2,
            offset: rodata_off as u64,
            size: rodata.len() as u64,
            link: 0,
            info: 0,
            align: 8,
            entsize: 0,
        },
        Section {
            name: n_dynsym,
            kind: 11,
            flags: 2,
            offset: dynsym_off as u64,
            size: dynsym_len as u64,
            link: 4,
            info: 1,
            align: 8,
            entsize: 24,
        },
        Section {
            name: n_dynstr,
            kind: 3,
            flags: 2,
            offset: dynstr_off as u64,
            size: dynstr.len() as u64,
            link: 0,
            info: 0,
            align: 1,
            entsize: 0,
        },
        Section {
            name: n_rel,
            kind: 9,
            flags: 2,
            offset: rel_off as u64,
            size: rel_len as u64,
            link: 3,
            info: 0,
            align: 8,
            entsize: 16,
        },
        Section {
            name: n_dynamic,
            kind: 6,
            flags: 3,
            offset: dynamic_off as u64,
            size: dynamic_len as u64,
            link: 4,
            info: 0,
            align: 8,
            entsize: 16,
        },
        Section {
            name: n_shstr,
            kind: 3,
            flags: 0,
            offset: shstr_off as u64,
            size: shstr.len() as u64,
            link: 0,
            info: 0,
            align: 1,
            entsize: 0,
        },
    ];
    for section in &sections {
        section_header(&mut out, section);
    }

    let mut header = Vec::with_capacity(EHDR + 2 * PHDR);
    header.extend([0x7f, b'E', b'L', b'F', 2, 1, 1, 0]);
    header.extend([0u8; 8]);
    put16(&mut header, 3);
    put16(&mut header, 247);
    put32(&mut header, 1);
    put64(&mut header, TEXT_OFFSET);
    put64(&mut header, EHDR as u64);
    put64(&mut header, shoff as u64);
    put32(&mut header, 0);
    put16(&mut header, EHDR as u16);
    put16(&mut header, PHDR as u16);
    put16(&mut header, 2);
    put16(&mut header, SHDR as u16);
    put16(&mut header, 8);
    put16(&mut header, 7);

    put32(&mut header, 1);
    put32(&mut header, 5);
    put64(&mut header, TEXT_OFFSET);
    put64(&mut header, TEXT_OFFSET);
    put64(&mut header, TEXT_OFFSET);
    put64(&mut header, (load_end as u64) - TEXT_OFFSET);
    put64(&mut header, (load_end as u64) - TEXT_OFFSET);
    put64(&mut header, 8);

    put32(&mut header, 2);
    put32(&mut header, 6);
    put64(&mut header, dynamic_off as u64);
    put64(&mut header, dynamic_off as u64);
    put64(&mut header, dynamic_off as u64);
    put64(&mut header, dynamic_len as u64);
    put64(&mut header, dynamic_len as u64);
    put64(&mut header, 8);

    out[..header.len()].copy_from_slice(&header);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::isa::{Insn, Op, Program, EXIT};

    #[test]
    fn layout_matches_a_solana_program() {
        let program = Program {
            ops: vec![
                Op::Syscall(Sys::Log64),
                Op::Plain(Insn::new(EXIT, 0, 0, 0, 0)),
            ],
        };
        let image = program.assemble();
        let bytes = write(&image, &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(&bytes[..4], b"\x7fELF");
        assert_eq!(u16::from_le_bytes([bytes[18], bytes[19]]), 247);
        assert_eq!(u16::from_le_bytes([bytes[60], bytes[61]]), 8);
        let text = TEXT_OFFSET as usize;
        assert_eq!(&bytes[text..text + image.text.len()], &image.text[..]);
        let rodata = text + image.text.len();
        assert_eq!(&bytes[rodata..rodata + 8], &[1, 2, 3, 4, 5, 6, 7, 8]);
    }
}
