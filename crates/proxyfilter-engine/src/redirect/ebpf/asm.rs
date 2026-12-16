//! A minimal eBPF assembler, enough for the connect and recvmsg hooks. Writing
//! the bytecode here keeps the build free of clang and of prebuilt objects.

/// One 8-byte instruction: opcode, registers, offset, immediate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub(crate) struct Insn {
    pub code: u8,
    pub regs: u8,
    pub off: i16,
    pub imm: i32,
}

/// Registers. `R1`..`R5` are helper arguments, `R6`..`R9` survive calls,
/// `R10` is the read-only frame pointer.
pub(crate) type Reg = u8;
pub(crate) const R0: Reg = 0;
pub(crate) const R1: Reg = 1;
pub(crate) const R2: Reg = 2;
pub(crate) const R3: Reg = 3;
pub(crate) const R4: Reg = 4;
pub(crate) const R6: Reg = 6;
pub(crate) const R7: Reg = 7;
pub(crate) const R8: Reg = 8;
pub(crate) const R9: Reg = 9;
pub(crate) const FP: Reg = 10;

// Instruction classes and fields from the kernel's uapi bpf headers.
const LDX: u8 = 0x01;
const ST: u8 = 0x02;
const STX: u8 = 0x03;
const ALU: u8 = 0x04;
const JMP: u8 = 0x05;
const ALU64: u8 = 0x07;
const MEM: u8 = 0x60;
const IMM: u8 = 0x00;
const K: u8 = 0x00;
const X: u8 = 0x08;

/// Access width.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Size {
    W = 0x00,
    H = 0x08,
    DW = 0x18,
}

/// ALU operation.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Op {
    Add = 0x00,
    Mul = 0x20,
    Or = 0x40,
    And = 0x50,
    Lsh = 0x60,
    Rsh = 0x70,
    Xor = 0xa0,
    Mov = 0xb0,
}

/// Jump condition (unsigned comparisons).
#[derive(Debug, Clone, Copy)]
pub(crate) enum Cond {
    Always = 0x00,
    Eq = 0x10,
    Ge = 0x30,
    Ne = 0x50,
}

/// Named jump target, resolved by [`Asm::finish`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Label(usize);

/// Builds one program; forward and backward jumps use labels.
#[derive(Default)]
pub(crate) struct Asm {
    insns: Vec<Insn>,
    labels: Vec<Option<usize>>,
    fixups: Vec<(usize, Label)>,
}

fn regs(dst: Reg, src: Reg) -> u8 {
    (src << 4) | (dst & 0x0f)
}

impl Asm {
    fn push(&mut self, code: u8, dst: Reg, src: Reg, off: i16, imm: i32) -> &mut Self {
        self.insns.push(Insn {
            code,
            regs: regs(dst, src),
            off,
            imm,
        });
        self
    }

    pub(crate) fn label(&mut self) -> Label {
        self.labels.push(None);
        Label(self.labels.len() - 1)
    }

    /// Place `label` at the next instruction.
    pub(crate) fn bind(&mut self, label: Label) -> &mut Self {
        self.labels[label.0] = Some(self.insns.len());
        self
    }

    /// 64-bit `dst op= imm`.
    pub(crate) fn alu64(&mut self, op: Op, dst: Reg, imm: i32) -> &mut Self {
        self.push(ALU64 | op as u8 | K, dst, 0, 0, imm)
    }

    /// 64-bit `dst op= src`.
    pub(crate) fn alu64_reg(&mut self, op: Op, dst: Reg, src: Reg) -> &mut Self {
        self.push(ALU64 | op as u8 | X, dst, src, 0, 0)
    }

    /// 32-bit `dst op= imm`; the upper half of `dst` becomes zero.
    pub(crate) fn alu32(&mut self, op: Op, dst: Reg, imm: i32) -> &mut Self {
        self.push(ALU | op as u8 | K, dst, 0, 0, imm)
    }

    /// 32-bit `dst op= src`.
    pub(crate) fn alu32_reg(&mut self, op: Op, dst: Reg, src: Reg) -> &mut Self {
        self.push(ALU | op as u8 | X, dst, src, 0, 0)
    }

    pub(crate) fn mov(&mut self, dst: Reg, imm: i32) -> &mut Self {
        self.alu64(Op::Mov, dst, imm)
    }

    pub(crate) fn mov_reg(&mut self, dst: Reg, src: Reg) -> &mut Self {
        self.alu64_reg(Op::Mov, dst, src)
    }

    /// `dst = *(size *)(src + off)`.
    pub(crate) fn load(&mut self, size: Size, dst: Reg, src: Reg, off: i16) -> &mut Self {
        self.push(LDX | MEM | size as u8, dst, src, off, 0)
    }

    /// `*(size *)(dst + off) = src`.
    pub(crate) fn store(&mut self, size: Size, dst: Reg, off: i16, src: Reg) -> &mut Self {
        self.push(STX | MEM | size as u8, dst, src, off, 0)
    }

    /// `*(size *)(dst + off) = imm`.
    pub(crate) fn store_imm(&mut self, size: Size, dst: Reg, off: i16, imm: i32) -> &mut Self {
        self.push(ST | MEM | size as u8, dst, 0, off, imm)
    }

    /// Load a map file descriptor as a map pointer (two instructions).
    pub(crate) fn load_map(&mut self, dst: Reg, map_fd: i32) -> &mut Self {
        const PSEUDO_MAP_FD: Reg = 1;
        self.push(0x18 | IMM, dst, PSEUDO_MAP_FD, 0, map_fd);
        self.push(0, 0, 0, 0, 0)
    }

    /// `dst = imm` for a full 64-bit constant (two instructions).
    pub(crate) fn load_imm64(&mut self, dst: Reg, imm: u64) -> &mut Self {
        self.push(0x18 | IMM, dst, 0, 0, imm as u32 as i32);
        self.push(0, 0, 0, 0, (imm >> 32) as u32 as i32)
    }

    /// `dst = imm` as an unsigned 32-bit value, upper half zero.
    pub(crate) fn mov32(&mut self, dst: Reg, imm: u32) -> &mut Self {
        self.alu32(Op::Mov, dst, imm as i32)
    }

    pub(crate) fn call(&mut self, helper: i32) -> &mut Self {
        self.push(JMP | 0x80, 0, 0, 0, helper)
    }

    pub(crate) fn exit(&mut self) -> &mut Self {
        self.push(JMP | 0x90, 0, 0, 0, 0)
    }

    /// `if dst cond imm goto target` (64-bit compare).
    pub(crate) fn jump(&mut self, cond: Cond, dst: Reg, imm: i32, target: Label) -> &mut Self {
        self.fixups.push((self.insns.len(), target));
        self.push(JMP | cond as u8 | K, dst, 0, 0, imm)
    }

    /// `if dst cond src goto target` (64-bit compare).
    pub(crate) fn jump_reg(&mut self, cond: Cond, dst: Reg, src: Reg, target: Label) -> &mut Self {
        self.fixups.push((self.insns.len(), target));
        self.push(JMP | cond as u8 | X, dst, src, 0, 0)
    }

    pub(crate) fn goto(&mut self, target: Label) -> &mut Self {
        self.jump(Cond::Always, 0, 0, target)
    }

    /// `r0 = value; exit`.
    pub(crate) fn ret(&mut self, value: i32) -> &mut Self {
        self.mov(R0, value).exit()
    }

    /// Resolve labels. Panics on an unbound label, which is a bug in a generator.
    pub(crate) fn finish(mut self) -> Vec<Insn> {
        for (at, label) in std::mem::take(&mut self.fixups) {
            let target = self.labels[label.0].expect("unbound eBPF label");
            let off = target as i64 - at as i64 - 1;
            self.insns[at].off = i16::try_from(off).expect("eBPF jump too far");
        }
        self.insns
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_like_the_kernel_macros() {
        let mut a = Asm::default();
        let end = a.label();
        a.mov(R0, 1) // BPF_MOV64_IMM(R0, 1) = b7 00 .. 01
            .load(Size::W, R2, R6, 36) // BPF_LDX_MEM(W, R2, R6, 36) = 61 62 24 00
            .jump(Cond::Ne, R2, 6, end)
            .load_map(R1, 7)
            .bind(end)
            .exit();
        let p = a.finish();
        assert_eq!((p[0].code, p[0].regs, p[0].imm), (0xb7, 0x00, 1));
        assert_eq!((p[1].code, p[1].regs, p[1].off), (0x61, 0x62, 36));
        assert_eq!((p[2].code, p[2].off, p[2].imm), (0x55, 2, 6));
        assert_eq!((p[3].code, p[3].regs, p[3].imm), (0x18, 0x11, 7));
        assert_eq!(p[5].code, 0x95);
        assert_eq!(std::mem::size_of::<Insn>(), 8);
    }
}
