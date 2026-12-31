"""
AVX1 (VEX) -> Core 2 (Penryn: SSE4.1/SSSE3/SSE3/SSE2) lowering for the PascalVice
title-image translator.

ivb_lower.py turns the title's AVX2 / FMA / BMI / F16C code into AVX1 (Sandy
Bridge) code.  This module lowers everything AVX1 - original VEX instructions
and the ones ivb_lower itself emits - into legacy SSE instructions that a
Core 2 (Wolfdale / Penryn, SSE4.1) executes.

YMM registers
-------------
A Core 2 has no 256-bit registers.  Each architectural YMM register n is kept as

    low  128 bits : the real XMM register n
    high 128 bits : a 16-byte per-thread slot at TEB gs:[HI_BASE + 16*n]

The slots live in Windows TLS slots 0..31 (TEB offsets 0x1480..0x1580), reserved
by larp_loader::reserve_translation_scratch() together with the existing ivb
scratch slots 32..47 (0x1580..0x1600) and 16 more scratch slots 48..63
(0x1600..0x1680, used here for temporary XMM/GPR saves and constants-mirror).

A function that contains no VEX.256 instruction never reads or writes the upper
halves, so its VEX.128 instructions become plain legacy SSE with no bookkeeping.
In a function that does use YMM (the tracked set is the set of YMM registers it
mentions), every VEX.128 instruction that writes an XMM register in the tracked
set also zeroes that register's upper slot, because VEX.128 zeroes bits 255:128.

Scratch
-------
TEB 0x1600..0x165F : six 16-byte XMM save slots  (TMP_XMM(i) = 0x1600 + 16*i)
TEB 0x1660..0x167F : four 8-byte GPR save slots   (TMP_GPR(i) = 0x1660 + 8*i)
TEB 0x1480..0x157F : upper halves of YMM0..15
TEB 0x1580..0x15FF : ivb_lower's own scratch block (never touched here)

The start of the .ivb section holds a small constant pool and is followed by
the trampolines; see constant_pool_bytes() and IVB_HEAD_SIZE.
"""
import struct
from typing import List, Optional, Tuple

from iced_x86 import Code, CpuidFeature, FlowControl, Instruction, MemoryOperand, Mnemonic, OpKind, Register

HI_BASE = 0x1480
IVB_SCRATCH = 0x1580
TMP_XMM_BASE = 0x1600
N_TMP_XMM = 6
TMP_GPR_BASE = 0x1660
N_TMP_GPR = 4

# Fixed layout of the head of the .ivb section
CONST_BASE = 0x00
CONST_SIZE = 0x100
HELPER_BASE = 0x100
HELPER_SIZE = 0x4800
HELPER_ESTRI_OFF = 0x000
HELPER_ESTRM_OFF = 0x400
HELPER_AES_ENC_OFF = 0x800
HELPER_AES_ENCLAST_OFF = 0x1000
HELPER_AES_DEC_OFF = 0x1800
HELPER_AES_DECLAST_OFF = 0x2000
HELPER_AES_KEYGEN_OFF = 0x2800
HELPER_PCLMUL_OFF = 0x3000
HELPER_DATA_OFF = 0x4000
D_SBOX = 0x000
D_ISBOX = 0x100
D_SHIFT = 0x200
D_INVSHIFT = 0x210
IVB_HEAD_SIZE = HELPER_BASE + HELPER_SIZE

C_MASK3_D = 0x00      # dword 3 x4
C_PAT_PS = 0x10       # bytes 00 01 02 03 x4
C_MASK1_Q = 0x20      # qword 1 x2
C_PAT_PD = 0x30       # bytes 00..0f
C_REPL_Q = 0x40       # bytes 0 x8, 8 x8
C_SIGN_PS = 0x50      # dword 0x80000000 x4
C_SIGN_PD = 0x60      # qword 0x8000000000000000 x2
C_ONES_D = 0x70       # dword 0xffffffff x4
C_1B = 0x80           # byte 0x1b x16
C_ROT1 = 0x90         # per-dword byte rotate: 1,2,3,0
C_ROT2 = 0xA0         # 2,3,0,1
C_ROT3 = 0xB0         # 3,0,1,2
C_REPL_D = 0xC0       # pshufb mask replicating byte 0 of each dword (0,0,0,0,4,4,4,4,8,8,8,8,12,12,12,12)


def _aes_tables():
    """AES S-box / inverse S-box computed from GF(2^8)."""
    def xt(x):
        x <<= 1
        return (x ^ 0x1b) & 0xff if x & 0x100 else x

    def mul(a, b):
        r = 0
        while b:
            if b & 1:
                r ^= a
            a = xt(a)
            b >>= 1
        return r

    def inv(a):
        if a == 0:
            return 0
        for b in range(1, 256):
            if mul(a, b) == 1:
                return b
        raise AssertionError

    def rotl8(v, n):
        return ((v << n) | (v >> (8 - n))) & 0xff

    sbox = []
    for x in range(256):
        i = inv(x)
        s = i ^ rotl8(i, 1) ^ rotl8(i, 2) ^ rotl8(i, 3) ^ rotl8(i, 4) ^ 0x63
        sbox.append(s)
    isbox = [0] * 256
    for i, s in enumerate(sbox):
        isbox[s] = i
    return bytes(sbox), bytes(isbox)


AES_SBOX, AES_ISBOX = _aes_tables()
AES_SHIFT_MASK = bytes([0, 5, 10, 15, 4, 9, 14, 3, 8, 13, 2, 7, 12, 1, 6, 11])
AES_INV_SHIFT_MASK = bytes([0, 13, 10, 7, 4, 1, 14, 11, 8, 5, 2, 15, 12, 9, 6, 3])


def constant_pool_bytes() -> bytes:
    pool = bytearray(CONST_SIZE)

    def put(off, data):
        pool[off:off + len(data)] = data

    put(C_MASK3_D, struct.pack('<4I', *([3] * 4)))
    put(C_PAT_PS, bytes([0, 1, 2, 3]) * 4)
    put(C_PAT_PD, bytes(range(16)))
    put(C_REPL_Q, bytes([0] * 8 + [8] * 8))
    put(C_SIGN_PS, struct.pack('<4I', *([0x80000000] * 4)))
    put(C_SIGN_PD, struct.pack('<2Q', *([0x8000000000000000] * 2)))
    put(C_ONES_D, struct.pack('<4I', *([0xffffffff] * 4)))
    put(C_1B, bytes([0x1b] * 16))
    put(C_ROT1, bytes([4 * c + ((1 + i) & 3) for c in range(4) for i in range(4)]))
    put(C_ROT2, bytes([4 * c + ((2 + i) & 3) for c in range(4) for i in range(4)]))
    put(C_ROT3, bytes([4 * c + ((3 + i) & 3) for c in range(4) for i in range(4)]))
    put(C_REPL_D, bytes([4 * c for c in range(4) for _ in range(4)]))
    return bytes(pool)


# ---------------------------------------------------------------------------
#  CPUID feature handling
# ---------------------------------------------------------------------------
FEAT_NAMES = {getattr(CpuidFeature, k): k for k in dir(CpuidFeature) if k.isupper()}
CODE_NAMES = {getattr(Code, k): k for k in dir(Code) if not k.startswith('_')}
CODE_NAME_SET = set(CODE_NAMES.values())

CORE2_SUPPORTED = {
    'INTEL8086', 'INTEL8086_ONLY', 'INTEL186', 'INTEL286', 'INTEL286_ONLY',
    'INTEL386', 'INTEL386_ONLY', 'INTEL386_A0_ONLY', 'INTEL486', 'INTEL486_A_ONLY',
    'SMM', 'UMOV', 'X64', 'CYRIX_FPU', 'FPU', 'FPU287', 'FPU287XL_ONLY',
    'FPU387', 'FPU387SL_ONLY', 'CMOV', 'MMX', 'FXSR', 'SSE', 'SSE2', 'SSE3',
    'SSSE3', 'SSE4_1', 'CMPXCHG16B', 'SYSCALL', 'SYSRET', 'MSR', 'TSC', 'CX8',
    'LAHF_SAHF', 'PAUSE', 'MULTIBYTENOP', 'NOP', 'CLFSH', 'CPUID', 'SEP',
    'MONITOR', 'RDTSC',
}


def is_vex(ins: Instruction) -> bool:
    return CODE_NAMES.get(ins.code, '').startswith(('VEX_', 'EVEX_'))


def is_core2_supported(ins: Instruction) -> bool:
    """True if ins can run on a Penryn Core 2 (SSE4.1) exactly as encoded."""
    if is_vex(ins):
        return False
    for f in ins.cpuid_features():
        name = FEAT_NAMES.get(f)
        if name is None or name not in CORE2_SUPPORTED:
            return False
    return True


# ---------------------------------------------------------------------------
#  register tables and memory operands
# ---------------------------------------------------------------------------
XMM_REGS = [getattr(Register, f'XMM{i}') for i in range(16)]
YMM_REGS = [getattr(Register, f'YMM{i}') for i in range(16)]
REG_TO_VEC_IDX = {}
for _i in range(16):
    REG_TO_VEC_IDX[XMM_REGS[_i]] = _i
    REG_TO_VEC_IDX[YMM_REGS[_i]] = _i

GPR64_REGS = [Register.RAX, Register.RCX, Register.RDX, Register.RBX, Register.RSP, Register.RBP,
              Register.RSI, Register.RDI, Register.R8, Register.R9, Register.R10, Register.R11,
              Register.R12, Register.R13, Register.R14, Register.R15]
GPR32_REGS = [Register.EAX, Register.ECX, Register.EDX, Register.EBX, Register.ESP, Register.EBP,
              Register.ESI, Register.EDI, Register.R8D, Register.R9D, Register.R10D, Register.R11D,
              Register.R12D, Register.R13D, Register.R14D, Register.R15D]
GPR8_REGS = [Register.AL, Register.CL, Register.DL, Register.BL, Register.SPL, Register.BPL,
             Register.SIL, Register.DIL, Register.R8L, Register.R9L, Register.R10L, Register.R11L,
             Register.R12L, Register.R13L, Register.R14L, Register.R15L]
REG_TO_GPR_IDX = {}
for _i in range(16):
    REG_TO_GPR_IDX[GPR64_REGS[_i]] = _i
    REG_TO_GPR_IDX[GPR32_REGS[_i]] = _i
    REG_TO_GPR_IDX[GPR8_REGS[_i]] = _i


def gs_mem(off: int, delta: int = 0) -> MemoryOperand:
    return MemoryOperand(Register.NONE, Register.NONE, 1, off + delta, 8, False, Register.GS)


def hi_mem(n: int, delta: int = 0) -> MemoryOperand:
    return gs_mem(HI_BASE + 16 * n, delta)


def tmp_xmm_mem(slot: int) -> MemoryOperand:
    assert 0 <= slot < N_TMP_XMM
    return gs_mem(TMP_XMM_BASE + 16 * slot)


def tmp_gpr_mem(slot: int) -> MemoryOperand:
    assert 0 <= slot < N_TMP_GPR
    return gs_mem(TMP_GPR_BASE + 8 * slot)


def extract_mem(ins: Instruction, delta: int = 0) -> MemoryOperand:
    """Memory operand of ins with delta added to the effective address.
    For RIP-relative operands iced reports the absolute target in memory_displacement."""
    base = ins.memory_base
    index = ins.memory_index
    scale = ins.memory_index_scale
    disp = (ins.memory_displacement + delta) & ((1 << 64) - 1)
    seg = ins.segment_prefix
    if base == Register.RIP:
        return MemoryOperand.ctor_u64(Register.RIP, Register.NONE, 1, disp, 8, False, seg)
    sdisp = disp - (1 << 64) if disp >= (1 << 63) else disp
    if base == Register.NONE:
        dsize = 8
    else:
        dsize = 1 if sdisp != 0 else 0
    return MemoryOperand(base, index, scale, sdisp, dsize, False, seg)


class Ctx:
    """Lowering context: per-function tracked YMM registers and section RVAs."""
    def __init__(self, tracked=(), const_rva: int = 0, helper_rva: int = 0):
        self.tracked = set(tracked)
        self.const_rva = const_rva
        self.helper_rva = helper_rva
        self.vzu_zero = None  # optional per-site override for VZEROUPPER (set of regs to zero)
        self.live_out = None  # optional per-site upper-half live-out mask (dataflow-driven zeroing)

    def const(self, off: int) -> MemoryOperand:
        return MemoryOperand(Register.RIP, Register.NONE, 1, self.const_rva + off, 8, False, Register.NONE)


# ---------------------------------------------------------------------------
#  small emitters
# ---------------------------------------------------------------------------
MOVAPS = Code.MOVAPS_XMM_XMMM128
MOVUPS = Code.MOVUPS_XMM_XMMM128
MOVDQA = Code.MOVDQA_XMM_XMMM128
MOVDQU = Code.MOVDQU_XMM_XMMM128


def _movups_load(dst: int, mem: MemoryOperand) -> Instruction:
    return Instruction.create_reg_mem(MOVUPS, XMM_REGS[dst], mem)


def _movups_store(mem: MemoryOperand, src: int) -> Instruction:
    return Instruction.create_mem_reg(Code.MOVUPS_XMMM128_XMM, mem, XMM_REGS[src])


def _movaps_rr(dst: int, src: int) -> Instruction:
    return Instruction.create_reg_reg(MOVAPS, XMM_REGS[dst], XMM_REGS[src])


def _save_xmm(idx: int, slot: int) -> Instruction:
    return Instruction.create_mem_reg(Code.MOVUPS_XMMM128_XMM, tmp_xmm_mem(slot), XMM_REGS[idx])


def _restore_xmm(slot: int, idx: int) -> Instruction:
    return Instruction.create_reg_mem(MOVUPS, XMM_REGS[idx], tmp_xmm_mem(slot))


def _save_gpr(idx: int, slot: int) -> Instruction:
    return Instruction.create_mem_reg(Code.MOV_RM64_R64, tmp_gpr_mem(slot), GPR64_REGS[idx])


def _restore_gpr(slot: int, idx: int) -> Instruction:
    return Instruction.create_reg_mem(Code.MOV_R64_RM64, GPR64_REGS[idx], tmp_gpr_mem(slot))


def zero_hi(n: int) -> List[Instruction]:
    return [
        Instruction.create_mem_i32(Code.MOV_RM64_IMM32, hi_mem(n), 0),
        Instruction.create_mem_i32(Code.MOV_RM64_IMM32, hi_mem(n, 8), 0),
    ]


def _pick_temps(used: set, count: int) -> List[int]:
    out = []
    for i in range(15, -1, -1):
        if i not in used:
            out.append(i)
            if len(out) == count:
                return out
    raise AssertionError('not enough vector scratch registers')


def _pick_gprs(excluded: set, count: int) -> List[int]:
    out = []
    for i in (0, 1, 2, 3, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15):
        if i not in excluded:
            out.append(i)
            if len(out) == count:
                return out
    raise AssertionError('not enough GPR scratch registers')


def _finish(out: List[Instruction], dest_xmm: Optional[int], ctx: Ctx) -> List[Instruction]:
    if dest_xmm is not None and dest_xmm in ctx.tracked:
        out.extend(zero_hi(dest_xmm))
    return out


def _op_kind(ins: Instruction, i: int) -> str:
    k = ins.op_kind(i)
    if k == OpKind.REGISTER:
        r = ins.op_register(i)
        if r in REG_TO_VEC_IDX:
            return 'x' if r in XMM_REGS else 'y'
        if r in REG_TO_GPR_IDX:
            return 'g'
        raise AssertionError(f'register {r}')
    if k == OpKind.MEMORY:
        return 'm'
    if k in (OpKind.IMMEDIATE8, OpKind.IMMEDIATE8_2ND, OpKind.IMMEDIATE32, OpKind.IMMEDIATE16, OpKind.IMMEDIATE64):
        return 'i'
    raise AssertionError(f'operand kind {k}')


def _xi(ins: Instruction, i: int) -> int:
    return REG_TO_VEC_IDX[ins.op_register(i)]


def _imm(ins: Instruction, i: int) -> int:
    k = ins.op_kind(i)
    if k == OpKind.IMMEDIATE8:
        return ins.immediate8
    if k == OpKind.IMMEDIATE8_2ND:
        return ins.immediate8_2nd
    if k == OpKind.IMMEDIATE32:
        return ins.immediate32
    if k == OpKind.IMMEDIATE16:
        return ins.immediate16
    return ins.immediate8


# ---------------------------------------------------------------------------
#  legacy form lookup for 128-bit VEX forms (same rules as classify_vex_forms.py)
# ---------------------------------------------------------------------------
def strip_v_legacy_candidates(cname: str) -> List[str]:
    body = cname[4:] if cname.startswith('VEX_') else cname
    mnem, _, ops_s = body.partition('_')
    ops = ops_s.split('_') if ops_s else []
    bases = ([mnem[1:]] if mnem.startswith('V') else []) + [mnem]
    out = []

    def try_(b, o):
        c = b + ('_' + '_'.join(o) if o else '')
        if c in CODE_NAME_SET and c not in out:
            out.append(c)

    for b in bases:
        try_(b, ops)
        o2 = list(ops)
        if len(o2) >= 2 and o2[0] == 'XMM' and o2[1] in ('M32', 'M64', 'M128', 'M256'):
            m = {'M32': 'XMMM32', 'M64': 'XMMM64', 'M128': 'XMMM128', 'M256': 'XMMM256'}[o2[1]]
            try_(b, ['XMM', m] + o2[2:])
        if len(o2) >= 2 and o2[0] in ('M32', 'M64') and o2[1] == 'XMM':
            m = {'M32': 'XMMM32', 'M64': 'XMMM64'}[o2[0]]
            try_(b, [m, 'XMM'] + o2[2:])
        if len(o2) == 3 and o2[0] == 'XMM' and o2[1] == 'XMM' and (o2[2].startswith('XMMM') or o2[2] in ('XMM', 'RM32', 'RM64')):
            try_(b, [o2[0], o2[2]])
        if len(o2) == 3 and o2[0] == 'XMM' and o2[1] == 'XMM' and o2[2] == 'XMM':
            try_(b, ['XMM', 'XMM'])
        if len(o2) >= 4 and o2[0] == 'XMM' and o2[1] == 'XMM' and o2[2].startswith('XMMM') and o2[3] in ('XMM', 'IMM8'):
            try_(b, [o2[0], o2[2]] + o2[3:])
        if len(o2) == 3 and o2[0] == 'XMM' and o2[1] == 'XMM' and o2[2].startswith('RM'):
            try_(b, [o2[0], o2[2]])
        if len(o2) == 3 and o2[0] == 'XMM' and o2[1] == 'XMM' and o2[2] == 'IMM8':
            try_(b, [o2[0], 'IMM8'])
    return out


def legacy_code(cname: str) -> Optional[Code]:
    if 'YMM' in cname:
        return None
    c = strip_v_legacy_candidates(cname)
    if not c:
        return None
    return getattr(Code, c[0], None)


# ---------------------------------------------------------------------------
#  legacy SSE 128 instruction constructors
# ---------------------------------------------------------------------------
def _lc_rr(lc, d: int, s: int) -> Instruction:
    return Instruction.create_reg_reg(lc, XMM_REGS[d], XMM_REGS[s])


def _lc_rm(lc, d: int, mem: MemoryOperand) -> Instruction:
    return Instruction.create_reg_mem(lc, XMM_REGS[d], mem)


def _lc_mr(lc, mem: MemoryOperand, s: int) -> Instruction:
    return Instruction.create_mem_reg(lc, mem, XMM_REGS[s])


def _lc_rru(lc, d: int, s: int, imm: int) -> Instruction:
    return Instruction.create_reg_reg_u32(lc, XMM_REGS[d], XMM_REGS[s], imm)


def _lc_rmu(lc, d: int, mem: MemoryOperand, imm: int) -> Instruction:
    return Instruction.create_reg_mem_u32(lc, XMM_REGS[d], mem, imm)


def _lc_mru(lc, mem: MemoryOperand, s: int, imm: int) -> Instruction:
    return Instruction.create_mem_reg_u32(lc, mem, XMM_REGS[s], imm)


def _lc_ru(lc, d: int, imm: int) -> Instruction:
    return Instruction.create_reg_u32(lc, XMM_REGS[d], imm)


# mnemonic of flag-only instructions (operand 0 is not written)
FLAG_ONLY = {'PTEST', 'UCOMISS', 'UCOMISD', 'COMISS', 'COMISD', 'VPCMPISTRI', 'VPCMPESTRI', 'VPCMPISTRM', 'VPCMPESTRM'}
COMMUTATIVE_PACKED = {
    'ADDPS', 'ADDPD', 'MULPS', 'MULPD', 'ANDPS', 'ANDPD', 'ORPS', 'ORPD', 'XORPS', 'XORPD',
    'PXOR', 'PAND', 'POR', 'PADDB', 'PADDW', 'PADDD', 'PADDQ', 'PADDSB', 'PADDSW', 'PADDUSB', 'PADDUSW',
    'PMULLW', 'PMULLD', 'PMULUDQ', 'PMULDQ', 'PMULHW', 'PMULHUW', 'PMULHRSW', 'PMADDWD', 'PMADDUBSW',
    'PMINUB', 'PMINSW', 'PMINSB', 'PMINSD', 'PMINUW', 'PMINUD', 'PMAXUB', 'PMAXSW', 'PMAXSB', 'PMAXSD',
    'PMAXUW', 'PMAXUD', 'PCMPEQB', 'PCMPEQW', 'PCMPEQD', 'PCMPEQQ', 'PAVGB', 'PAVGW',
}


def _legacy_128(ins: Instruction, cname: str, lc: Code, ctx: Ctx) -> List[Instruction]:
    """Lower one 128-bit VEX instruction to legacy SSE using the legacy 2/3-operand code."""
    lcname = CODE_NAMES[lc]
    lmnem = lcname.split('_')[0]
    ks = [_op_kind(ins, i) for i in range(ins.op_count)]
    n = len(ks)
    out: List[Instruction] = []
    dest: Optional[int] = None

    def copy_to_dst(d: int, s1: int) -> None:
        if d != s1:
            out.append(_movaps_rr(d, s1))

    if n == 1 and ks == ['m']:
        # LDMXCSR / STMXCSR
        out.append(Instruction.create_mem(lc, extract_mem(ins)))
        return out

    if n == 2:
        if ks == ['x', 'x']:
            d, s = _xi(ins, 0), _xi(ins, 1)
            out.append(_lc_rr(lc, d, s))
            dest = None if lmnem in FLAG_ONLY else d
        elif ks == ['x', 'm']:
            d = _xi(ins, 0)
            out.append(_lc_rm(lc, d, extract_mem(ins)))
            dest = None if lmnem in FLAG_ONLY else d
        elif ks == ['m', 'x']:
            out.append(_lc_mr(lc, extract_mem(ins), _xi(ins, 1)))
        elif ks == ['g', 'x']:
            out.append(Instruction.create_reg_reg(lc, ins.op_register(0), XMM_REGS[_xi(ins, 1)]))
        elif ks == ['x', 'g']:
            d = _xi(ins, 0)
            out.append(Instruction.create_reg_reg(lc, XMM_REGS[d], ins.op_register(1)))
            dest = d
        elif ks == ['g', 'm']:
            out.append(Instruction.create_reg_mem(lc, ins.op_register(0), extract_mem(ins)))
        elif ks == ['m', 'g']:
            out.append(Instruction.create_mem_reg(lc, extract_mem(ins), ins.op_register(1)))
        elif ks == ['x', 'g']:
            out.append(Instruction.create_reg_reg(lc, XMM_REGS[_xi(ins, 0)], ins.op_register(1)))
            dest = _xi(ins, 0)
        else:
            raise NotImplementedError(f'legacy 128 n=2 kinds={ks} {cname} -> {lcname}')
        return _finish(out, dest, ctx)

    if n == 3:
        if ks[0] == 'x' and ks[1] == 'x' and ks[2] == 'i':
            d, s, imm = _xi(ins, 0), _xi(ins, 1), _imm(ins, 2)
            if lcname.endswith('_XMM_IMM8') or lcname.endswith('_XMM_IMM8'):
                # in-place shift by immediate
                copy_to_dst(d, s)
                out.append(_lc_ru(lc, d, imm))
            else:
                out.append(_lc_rru(lc, d, s, imm))
            dest = d
        elif ks == ['x', 'm', 'i']:
            d, imm = _xi(ins, 0), _imm(ins, 2)
            out.append(_lc_rmu(lc, d, extract_mem(ins), imm))
            dest = d
        elif ks in (['g', 'x', 'i'], ['m', 'x', 'i']):
            imm = _imm(ins, 2)
            if ks[0] == 'g':
                out.append(Instruction.create_reg_reg_u32(lc, ins.op_register(0), XMM_REGS[_xi(ins, 1)], imm))
            else:
                out.append(Instruction.create_mem_reg_u32(lc, extract_mem(ins), XMM_REGS[_xi(ins, 1)], imm))
        elif ks[0] == 'x' and ks[1] == 'x' and ks[2] in ('x', 'm'):
            d, s1 = _xi(ins, 0), _xi(ins, 1)
            if ks[2] == 'm':
                mem = extract_mem(ins)
                copy_to_dst(d, s1)
                if lcname.split('_', 1)[1].startswith('XMM_XMMM'):
                    out.append(_lc_rm(lc, d, mem))
                elif lcname.split('_', 1)[1].startswith('XMM_RM'):
                    out.append(_lc_rm(lc, d, mem))
                else:
                    raise NotImplementedError(f'{cname} -> {lcname}')
                dest = d
            else:
                s2 = _xi(ins, 2)
                if d == s1:
                    out.append(_lc_rr(lc, d, s2))
                elif d == s2 and lmnem in COMMUTATIVE_PACKED:
                    out.append(_lc_rr(lc, d, s1))
                elif d == s2:
                    # need a temp: copy s1 -> T, op T, s2, copy T -> d
                    t = _pick_temps({d, s1, s2}, 1)[0]
                    out.append(_save_xmm(t, 0))
                    out.append(_movaps_rr(t, s1))
                    out.append(_lc_rr(lc, t, s2))
                    out.append(_movaps_rr(d, t))
                    out.append(_restore_xmm(0, t))
                else:
                    out.append(_movaps_rr(d, s1))
                    out.append(_lc_rr(lc, d, s2))
                dest = d
        elif ks[0] == 'x' and ks[1] == 'x' and ks[2] == 'g':
            d, s1 = _xi(ins, 0), _xi(ins, 1)
            copy_to_dst(d, s1)
            out.append(Instruction.create_reg_reg(lc, XMM_REGS[d], ins.op_register(2)))
            dest = d
        elif ks == ['x', 'x', 'x']:
            raise AssertionError('unreachable')
        else:
            raise NotImplementedError(f'legacy 128 n=3 kinds={ks} {cname} -> {lcname}')
        return _finish(out, dest, ctx)

    if n == 4:
        # dst reg, base reg, src2 (xmm/gpr/mem), imm8
        d, s1 = _xi(ins, 0), _xi(ins, 1)
        imm = _imm(ins, 3)
        k2 = ks[2]
        if k2 == 'x' and d == _xi(ins, 2) and d != s1:
            t = _pick_temps({d, s1, _xi(ins, 2)}, 1)[0]
            out.append(_save_xmm(t, 0))
            out.append(_movaps_rr(t, s1))
            out.append(_lc_rru(lc, t, _xi(ins, 2), imm))
            out.append(_movaps_rr(d, t))
            out.append(_restore_xmm(0, t))
        else:
            copy_to_dst(d, s1)
            if k2 == 'x':
                out.append(_lc_rru(lc, d, _xi(ins, 2), imm))
            elif k2 == 'm':
                out.append(_lc_rmu(lc, d, extract_mem(ins), imm))
            elif k2 == 'g':
                out.append(Instruction.create_reg_reg_u32(lc, XMM_REGS[d], ins.op_register(2), imm))
            else:
                raise NotImplementedError(f'legacy 128 n=4 kinds={ks} {cname} -> {lcname}')
        return _finish(out, d, ctx)

    raise NotImplementedError(f'legacy 128 n={n} kinds={ks} {cname} -> {lcname}')


# ---------------------------------------------------------------------------
#  special 128-bit forms
# ---------------------------------------------------------------------------
def _expand_mask_128(dst: int, src: int, kind: str) -> List[Instruction]:
    """Expand sign bit of each element in XMM[src] to a full element mask in XMM[dst] (in place on dst)."""
    if kind == 'ps':
        return [Instruction.create_reg_u32(Code.PSRAD_XMM_IMM8, XMM_REGS[dst], 31)]
    if kind == 'pd':
        return [
            Instruction.create_reg_u32(Code.PSRAD_XMM_IMM8, XMM_REGS[dst], 31),
            Instruction.create_reg_reg_u32(Code.PSHUFD_XMM_XMMM128_IMM8, XMM_REGS[dst], XMM_REGS[dst], 0xF5),
        ]
    if kind == 'b':
        return [
            Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[dst], XMM_REGS[dst]),
            Instruction.create_reg_reg(Code.PCMPGTB_XMM_XMMM128, XMM_REGS[dst], XMM_REGS[src]),
        ]
    raise AssertionError(kind)


def _lower_blendv_128(ins: Instruction, ctx: Ctx, kind: str) -> List[Instruction]:
    """VBLENDVPS/VBLENDVPD/VPBLENDVB xmm d, xmm s1, xmm/m128 s2, xmm m.
    result = mask_msb ? s2 : s1.  Uses dst = s1 ^ ((s1 ^ s2) & mask_expanded)."""
    d, s1 = _xi(ins, 0), _xi(ins, 1)
    src2 = ins.op_kind(2)
    m = _xi(ins, 3)
    used = {d, s1, m} | ({_xi(ins, 2)} if src2 == OpKind.REGISTER else set())
    t1, t2 = _pick_temps(used, 2)
    out = [_save_xmm(t1, 0), _save_xmm(t2, 1)]
    if kind == 'b':
        # t1 = 0 > mask (signed bytes) = 0xFF where mask MSB is set
        out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[t1], XMM_REGS[t1]))
        out.append(Instruction.create_reg_reg(Code.PCMPGTB_XMM_XMMM128, XMM_REGS[t1], XMM_REGS[m]))
    else:
        out.append(_movaps_rr(t1, m))
        out.append(Instruction.create_reg_u32(Code.PSRAD_XMM_IMM8, XMM_REGS[t1], 31))
        if kind == 'pd':
            out.append(Instruction.create_reg_reg_u32(Code.PSHUFD_XMM_XMMM128_IMM8, XMM_REGS[t1], XMM_REGS[t1], 0xF5))
    # t2 = s1 ^ s2
    out.append(_movaps_rr(t2, s1))
    if src2 == OpKind.REGISTER:
        out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[_xi(ins, 2)]))
    else:
        out.append(Instruction.create_reg_mem(Code.PXOR_XMM_XMMM128, XMM_REGS[t2], extract_mem(ins)))
    out.append(Instruction.create_reg_reg(Code.PAND_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[t1]))
    if d == s1:
        out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[d], XMM_REGS[t2]))
    else:
        out.append(_movaps_rr(d, s1))
        out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[d], XMM_REGS[t2]))
    out.extend([_restore_xmm(1, t2), _restore_xmm(0, t1)])
    return _finish(out, d, ctx)


def _lower_broadcastss_xmm(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    d = _xi(ins, 0)
    if ins.op_kind(1) == OpKind.MEMORY:
        out = [Instruction.create_reg_mem(Code.MOVSS_XMM_XMMM32, XMM_REGS[d], extract_mem(ins))]
    else:
        s = _xi(ins, 1)
        out = [_movaps_rr(d, s)] if d != s else []
    out.append(Instruction.create_reg_reg_u32(Code.PSHUFD_XMM_XMMM128_IMM8, XMM_REGS[d], XMM_REGS[d], 0))
    return _finish(out, d, ctx)


def _lower_permilps_imm_128(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    d = _xi(ins, 0)
    imm = _imm(ins, 2)
    out = []
    if ins.op_kind(1) == OpKind.MEMORY:
        out.append(_movups_load(d, extract_mem(ins)))
    else:
        s = _xi(ins, 1)
        if d != s:
            out.append(_movaps_rr(d, s))
    out.append(Instruction.create_reg_reg_u32(Code.SHUFPS_XMM_XMMM128_IMM8, XMM_REGS[d], XMM_REGS[d], imm))
    return _finish(out, d, ctx)


def _lower_permilpd_imm_128(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    # VPERMILPD imm8: bit0 selects dest.low qword, bit1 selects dest.high qword (from src)
    d = _xi(ins, 0)
    imm = _imm(ins, 2)
    out = []
    if ins.op_kind(1) == OpKind.MEMORY:
        out.append(_movups_load(d, extract_mem(ins)))
    else:
        s = _xi(ins, 1)
        if d != s:
            out.append(_movaps_rr(d, s))
    out.append(Instruction.create_reg_reg_u32(Code.SHUFPD_XMM_XMMM128_IMM8, XMM_REGS[d], XMM_REGS[d], imm & 3))
    return _finish(out, d, ctx)


def _lower_permilps_var_128(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    d, s1 = _xi(ins, 0), _xi(ins, 1)
    ctrl_kind = ins.op_kind(2)
    used = {d, s1} | ({_xi(ins, 2)} if ctrl_kind == OpKind.REGISTER else set())
    t = _pick_temps(used, 1)[0]
    out = [_save_xmm(t, 0)]
    if ctrl_kind == OpKind.MEMORY:
        out.append(_movups_load(t, extract_mem(ins)))
    else:
        out.append(_movaps_rr(t, _xi(ins, 2)))
    out.append(Instruction.create_reg_mem(Code.PAND_XMM_XMMM128, XMM_REGS[t], ctx.const(C_MASK3_D)))
    out.append(Instruction.create_reg_u32(Code.PSLLD_XMM_IMM8, XMM_REGS[t], 2))
    out.append(Instruction.create_reg_mem(Code.PSHUFB_XMM_XMMM128, XMM_REGS[t], ctx.const(C_REPL_D)))
    out.append(Instruction.create_reg_mem(Code.PADDB_XMM_XMMM128, XMM_REGS[t], ctx.const(C_PAT_PS)))
    if d != s1:
        out.append(_movaps_rr(d, s1))
    out.append(Instruction.create_reg_reg(Code.PSHUFB_XMM_XMMM128, XMM_REGS[d], XMM_REGS[t]))
    out.append(_restore_xmm(0, t))
    return _finish(out, d, ctx)


def _lower_permilpd_var_128(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    d, s1 = _xi(ins, 0), _xi(ins, 1)
    ctrl_kind = ins.op_kind(2)
    used = {d, s1} | ({_xi(ins, 2)} if ctrl_kind == OpKind.REGISTER else set())
    t = _pick_temps(used, 1)[0]
    out = [_save_xmm(t, 0)]
    if ctrl_kind == OpKind.MEMORY:
        out.append(_movups_load(t, extract_mem(ins)))
    else:
        out.append(_movaps_rr(t, _xi(ins, 2)))
    out.append(Instruction.create_reg_mem(Code.PAND_XMM_XMMM128, XMM_REGS[t], ctx.const(C_MASK1_Q)))
    out.append(Instruction.create_reg_u32(Code.PSLLQ_XMM_IMM8, XMM_REGS[t], 3))
    out.append(Instruction.create_reg_mem(Code.PSHUFB_XMM_XMMM128, XMM_REGS[t], ctx.const(C_REPL_Q)))
    out.append(Instruction.create_reg_mem(Code.PADDB_XMM_XMMM128, XMM_REGS[t], ctx.const(C_PAT_PD)))
    if d != s1:
        out.append(_movaps_rr(d, s1))
    out.append(Instruction.create_reg_reg(Code.PSHUFB_XMM_XMMM128, XMM_REGS[d], XMM_REGS[t]))
    out.append(_restore_xmm(0, t))
    return _finish(out, d, ctx)


def _lower_scalar_merge_128(ins: Instruction, ctx: Ctx, is_sd: bool) -> List[Instruction]:
    """VEX_VMOVSS/SD_XMM_XMM_XMM: d.low = s2.low, d.upper = s1.upper."""
    d, s1, s2 = _xi(ins, 0), _xi(ins, 1), _xi(ins, 2)
    merge_code = Code.MOVSD_XMM_XMMM64 if is_sd else Code.MOVSS_XMM_XMMM32
    out = []
    if d == s1:
        out.append(Instruction.create_reg_reg(merge_code, XMM_REGS[d], XMM_REGS[s2]))
    elif d == s2:
        t = _pick_temps({d, s1, s2}, 1)[0]
        out.append(_save_xmm(t, 0))
        out.append(_movaps_rr(t, s1))
        out.append(Instruction.create_reg_reg(merge_code, XMM_REGS[t], XMM_REGS[s2]))
        out.append(_movaps_rr(d, t))
        out.append(_restore_xmm(0, t))
    else:
        out.append(_movaps_rr(d, s1))
        out.append(Instruction.create_reg_reg(merge_code, XMM_REGS[d], XMM_REGS[s2]))
    return _finish(out, d, ctx)


def _lower_vmovhl_merge(ins: Instruction, ctx: Ctx, which: str) -> List[Instruction]:
    """VMOVHPS/LPS/HPD/LPD xmm d, xmm s1, m64: d = s1 with upper/lower 64 bits replaced from m64."""
    d, s1 = _xi(ins, 0), _xi(ins, 1)
    mem = extract_mem(ins)
    lc = {'hps': Code.MOVHPS_XMM_M64, 'lps': Code.MOVLPS_XMM_M64,
          'hpd': Code.MOVHPD_XMM_M64, 'lpd': Code.MOVLPD_XMM_M64}[which]
    out = []
    if d != s1:
        out.append(_movaps_rr(d, s1))
    out.append(Instruction.create_reg_mem(lc, XMM_REGS[d], mem))
    return _finish(out, d, ctx)


def _lower_pinsr(ins: Instruction, ctx: Ctx, lc32: Code, lc64: Optional[Code] = None) -> List[Instruction]:
    d, s1 = _xi(ins, 0), _xi(ins, 1)
    imm = _imm(ins, 3)
    out = []
    if d != s1:
        out.append(_movaps_rr(d, s1))
    if ins.op_kind(2) == OpKind.MEMORY:
        out.append(Instruction.create_reg_mem_u32(lc32, XMM_REGS[d], extract_mem(ins), imm))
    else:
        r = ins.op_register(2)
        lc = lc32
        if lc64 is not None and r in GPR64_REGS:
            lc = lc64
        out.append(Instruction.create_reg_reg_u32(lc, XMM_REGS[d], r, imm))
    return _finish(out, d, ctx)


# ---------------------------------------------------------------------------
#  flag-building helpers (PTEST / VTESTPS / VTESTPD)
# ---------------------------------------------------------------------------
def _flags_from_zero_test(t_z: int, t_c: int) -> List[Instruction]:
    """Set ZF iff XMM[t_z]==0, CF iff XMM[t_c]==0, clear all other status flags.
    Clobbers XMM[t_z], XMM[t_c] (their high qword is shifted out) and RAX/RCX/RDX
    (caller saves/restores them)."""
    out: List[Instruction] = []
    # ZF <- (t_z == 0)
    out.append(Instruction.create_reg_reg(Code.MOVQ_RM64_XMM, Register.RAX, XMM_REGS[t_z]))
    out.append(Instruction.create_reg_u32(Code.PSRLDQ_XMM_IMM8, XMM_REGS[t_z], 8))
    out.append(Instruction.create_reg_reg(Code.MOVQ_RM64_XMM, Register.RCX, XMM_REGS[t_z]))
    out.append(Instruction.create_reg_reg(Code.OR_RM64_R64, Register.RAX, Register.RCX))
    out.append(Instruction.create_reg_reg(Code.TEST_RM64_R64, Register.RAX, Register.RAX))
    out.append(Instruction.create_reg(Code.SETE_RM8, Register.CL))
    out.append(Instruction.create_reg_reg(Code.MOVZX_R32_RM8, Register.ECX, Register.CL))
    # CF <- (t_c == 0)
    out.append(Instruction.create_reg_reg(Code.MOVQ_RM64_XMM, Register.RAX, XMM_REGS[t_c]))
    out.append(Instruction.create_reg_u32(Code.PSRLDQ_XMM_IMM8, XMM_REGS[t_c], 8))
    out.append(Instruction.create_reg_reg(Code.MOVQ_RM64_XMM, Register.RDX, XMM_REGS[t_c]))
    out.append(Instruction.create_reg_reg(Code.OR_RM64_R64, Register.RAX, Register.RDX))
    out.append(Instruction.create_reg_reg(Code.TEST_RM64_R64, Register.RAX, Register.RAX))
    out.append(Instruction.create_reg(Code.SETE_RM8, Register.DL))
    # build flags = (old flags & ~status) | zf<<6 | cf
    out.append(Instruction.create(Code.PUSHFQ))
    out.append(Instruction.create_reg(Code.POP_R64, Register.RAX))
    out.append(Instruction.create_reg_i32(Code.AND_RM64_IMM32, Register.RAX, -0x8D5))
    out.append(Instruction.create_reg_u32(Code.SHL_RM64_IMM8, Register.RCX, 6))
    out.append(Instruction.create_reg_reg(Code.OR_RM64_R64, Register.RAX, Register.RCX))
    out.append(Instruction.create_reg_i32(Code.AND_RM32_IMM8, Register.EDX, 1))
    out.append(Instruction.create_reg_reg(Code.OR_RM64_R64, Register.RAX, Register.RDX))
    out.append(Instruction.create_reg(Code.PUSH_R64, Register.RAX))
    out.append(Instruction.create(Code.POPFQ))
    return out


def _lower_vtest_128(ins: Instruction, ctx: Ctx, sign_only: bool, mask_const: int = C_SIGN_PS) -> List[Instruction]:
    """VTESTPS/PD xmm a, xmm/m128 b or VPTEST xmm a, xmm/m128 b."""
    a = _xi(ins, 0)
    b_kind = ins.op_kind(1)
    b_reg = _xi(ins, 1) if b_kind == OpKind.REGISTER else None
    used = {a} | ({b_reg} if b_reg is not None else set())
    t1, t2 = _pick_temps(used, 2)
    out: List[Instruction] = []
    # save XMM temps + GPRs
    out.append(_save_xmm(t1, 0))
    out.append(_save_xmm(t2, 1))
    # t1 = a & b  (then mask sign bits if sign_only)
    out.append(_movaps_rr(t1, a))
    if b_kind == OpKind.REGISTER:
        out.append(Instruction.create_reg_reg(Code.PAND_XMM_XMMM128, XMM_REGS[t1], XMM_REGS[b_reg]))
    else:
        out.append(Instruction.create_reg_mem(Code.PAND_XMM_XMMM128, XMM_REGS[t1], extract_mem(ins)))
    if sign_only:
        out.append(Instruction.create_reg_mem(Code.PAND_XMM_XMMM128, XMM_REGS[t1], ctx.const(mask_const)))
    # t2 = (~a) & b = ANDN(a, b): legacy ANDNPS dst, src: dst = ~dst & src
    out.append(_movaps_rr(t2, a))
    if b_kind == OpKind.REGISTER:
        out.append(Instruction.create_reg_reg(Code.ANDNPS_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[b_reg]))
    else:
        out.append(Instruction.create_reg_mem(Code.ANDNPS_XMM_XMMM128, XMM_REGS[t2], extract_mem(ins)))
    if sign_only:
        out.append(Instruction.create_reg_mem(Code.PAND_XMM_XMMM128, XMM_REGS[t2], ctx.const(mask_const)))
    out.append(_save_gpr(0, 0))  # RAX
    out.append(_save_gpr(1, 1))  # RCX
    out.append(_save_gpr(2, 2))  # RDX
    out.extend(_flags_from_zero_test(t1, t2))
    out.append(_restore_gpr(2, 2))
    out.append(_restore_gpr(1, 1))
    out.append(_restore_gpr(0, 0))
    out.append(_restore_xmm(1, t2))
    out.append(_restore_xmm(0, t1))
    return out


def _ykind(ins: Instruction, i: int) -> str:
    k = ins.op_kind(i)
    if k == OpKind.REGISTER:
        r = ins.op_register(i)
        return 'x' if r in XMM_REGS else 'y'
    if k == OpKind.MEMORY:
        return 'm'
    return 'i'


# ---------------------------------------------------------------------------
#  YMM lowering (256-bit registers split into XMM low + HI slot high)
# ---------------------------------------------------------------------------
def _hi_or_mem2(ins: Instruction, opi: int) -> MemoryOperand:
    """Memory operand holding the high 128 bits of the YMM operand at opi."""
    if ins.op_kind(opi) == OpKind.REGISTER:
        return hi_mem(_xi(ins, opi))
    return extract_mem(ins, 16)


def _hi_or_mem_lo(ins: Instruction, opi: int) -> MemoryOperand:
    if ins.op_kind(opi) == OpKind.MEMORY:
        return extract_mem(ins, 0)
    raise AssertionError('not memory')


def lower_ymm_move(ins: Instruction, ctx: Ctx, mnem: str, is_store_form: bool, nt: bool = False,
                   nt_code: Code = Code.MOVNTPS_M128_XMM) -> List[Instruction]:
    """VMOVUPS/APS/UPD/APD/DQU/DQA/NT* ymm moves."""
    if nt:
        mem = extract_mem(ins)
        s = _xi(ins, 1)
        t = _pick_temps({s}, 1)[0]
        return [
            _save_xmm(t, 0),
            Instruction.create_mem_reg(nt_code, mem, XMM_REGS[s]),
            _movups_load(t, hi_mem(s)),
            Instruction.create_mem_reg(nt_code, extract_mem(ins, 16), XMM_REGS[t]),
            _restore_xmm(0, t),
        ]
    if is_store_form and ins.op_kind(0) == OpKind.MEMORY:
        mem = extract_mem(ins)
        s = _xi(ins, 1)
        t = _pick_temps({s}, 1)[0]
        return [
            _save_xmm(t, 0),
            _movups_store(mem, s),
            _movups_load(t, hi_mem(s)),
            _movups_store(extract_mem(ins, 16), t),
            _restore_xmm(0, t),
        ]
    # register-register or load form: op0 is ymm reg
    d = _xi(ins, 0)
    if ins.op_kind(1) == OpKind.REGISTER:
        s = _xi(ins, 1)
        if d == s:
            return []
        t = _pick_temps({d, s}, 1)[0]
        return [
            _save_xmm(t, 0),
            _movaps_rr(d, s),
            _movups_load(t, hi_mem(s)),
            _movups_store(hi_mem(d), t),
            _restore_xmm(0, t),
        ]
    mem = extract_mem(ins)
    t = _pick_temps({d}, 1)[0]
    return [
        _save_xmm(t, 0),
        _movups_load(d, mem),
        _movups_load(t, extract_mem(ins, 16)),
        _movups_store(hi_mem(d), t),
        _restore_xmm(0, t),
    ]


def _legacy_bin_code(mnem_leg: str, imm: bool) -> Code:
    name = mnem_leg + '_XMM_XMMM128' + ('_IMM8' if imm else '')
    return getattr(Code, name)


def _emit_bin_dst(c: Code, imm: bool, dst: int, src_is_mem: bool, src_reg: int, src_mem: MemoryOperand, imm_val: int) -> Instruction:
    if imm:
        if src_is_mem:
            return _lc_rmu(c, dst, src_mem, imm_val)
        return _lc_rru(c, dst, src_reg, imm_val)
    if src_is_mem:
        return _lc_rm(c, dst, src_mem)
    return _lc_rr(c, dst, src_reg)


def lower_ymm_bin(ins: Instruction, ctx: Ctx, mnem_leg: str, imm: bool, imm_opi: int = 3,
                  lane_imm_shift: Optional[int] = None) -> List[Instruction]:
    """In-lane 256-bit binary op: dst ymm, src1 ymm, src2 ymm/m256 [, imm8].
    lane_imm_shift: for VBLENDPS/VBLENDPD the immediate selects elements across the full
    256 bits, so the high lane uses (imm >> lane_imm_shift) in the legacy per-lane op."""
    c = _legacy_bin_code(mnem_leg, imm)
    d, s1 = _xi(ins, 0), _xi(ins, 1)
    src2_mem = ins.op_kind(2) == OpKind.MEMORY
    s2 = _xi(ins, 2) if not src2_mem else -1
    imm_full = _imm(ins, imm_opi) if imm else 0
    if imm and lane_imm_shift is not None:
        iv_hi = (imm_full >> lane_imm_shift) & 0xF
        iv_lo = imm_full & 0xF
    else:
        iv_hi = iv_lo = imm_full
    used = {d, s1} | ({s2} if not src2_mem else set())
    t = _pick_temps(used, 1)[0]
    out: List[Instruction] = [_save_xmm(t, 0)]
    # high half: T = op(HI(s1), src2.hi)
    out.append(_movups_load(t, hi_mem(s1)))
    if src2_mem:
        out.append(_emit_bin_dst(c, imm, t, True, 0, extract_mem(ins, 16), iv_hi))
    else:
        # high half of src2 is in memory: op T, [HI(s2)]
        if imm:
            out.append(_lc_rmu(c, t, hi_mem(s2), iv_hi))
        else:
            out.append(_lc_rm(c, t, hi_mem(s2)))
    out.append(_movups_store(hi_mem(d), t))
    # low half
    if d == s1:
        out.append(_emit_bin_dst(c, imm, d, src2_mem, s2, extract_mem(ins) if src2_mem else None, iv_lo))
    elif not src2_mem and d == s2:
        out.append(_movaps_rr(t, s1))
        out.append(_emit_bin_dst(c, imm, t, False, s2, None, iv_lo))
        out.append(_movaps_rr(d, t))
    else:
        out.append(_movaps_rr(d, s1))
        out.append(_emit_bin_dst(c, imm, d, src2_mem, s2, extract_mem(ins) if src2_mem else None, iv_lo))
    out.append(_restore_xmm(0, t))
    return out


def lower_ymm_unary(ins: Instruction, ctx: Ctx, mnem_leg: str, imm: bool = False, imm_opi: int = 2, src_opi: int = 1) -> List[Instruction]:
    """dst ymm = unary(src ymm/m256 [, imm8])."""
    c = _legacy_bin_code(mnem_leg, imm)
    d = _xi(ins, 0)
    src_mem = ins.op_kind(src_opi) == OpKind.MEMORY
    s = _xi(ins, src_opi) if not src_mem else -1
    iv = _imm(ins, imm_opi) if imm else 0
    used = {d} | ({s} if not src_mem else set())
    t = _pick_temps(used, 1)[0]
    out: List[Instruction] = [_save_xmm(t, 0)]

    def emit(dst: int, is_mem: bool, reg: int, mem: MemoryOperand) -> Instruction:
        if imm:
            if is_mem:
                return _lc_rmu(c, dst, mem, iv)
            return _lc_rru(c, dst, reg, iv)
        if is_mem:
            return _lc_rm(c, dst, mem)
        return _lc_rr(c, dst, reg)

    # high
    if src_mem:
        out.append(emit(t, True, 0, extract_mem(ins, 16)))
    else:
        out.append(emit(t, True, 0, hi_mem(s)))
    out.append(_movups_store(hi_mem(d), t))
    # low
    if src_mem:
        out.append(emit(d, True, 0, extract_mem(ins)))
    else:
        out.append(emit(d, False, s, None))
    out.append(_restore_xmm(0, t))
    return out


def lower_ymm_permilps_imm(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    d = _xi(ins, 0)
    imm = _imm(ins, 2)
    shuf = Code.SHUFPS_XMM_XMMM128_IMM8
    if ins.op_kind(1) == OpKind.MEMORY:
        d_src = extract_mem(ins)
        d_hi = extract_mem(ins, 16)
        t = _pick_temps({d}, 1)[0]
        return [
            _save_xmm(t, 0),
            _movups_load(d, d_src),
            Instruction.create_reg_reg_u32(shuf, XMM_REGS[d], XMM_REGS[d], imm),
            _movups_load(t, d_hi),
            Instruction.create_reg_reg_u32(shuf, XMM_REGS[t], XMM_REGS[t], imm),
            _movups_store(hi_mem(d), t),
            _restore_xmm(0, t),
        ]
    s = _xi(ins, 1)
    t = _pick_temps({d, s}, 1)[0]
    out: List[Instruction] = [_save_xmm(t, 0)]
    if d != s:
        out.append(_movaps_rr(d, s))
    out.append(Instruction.create_reg_reg_u32(shuf, XMM_REGS[d], XMM_REGS[d], imm))
    out.append(_movups_load(t, hi_mem(s)))
    out.append(Instruction.create_reg_reg_u32(shuf, XMM_REGS[t], XMM_REGS[t], imm))
    out.append(_movups_store(hi_mem(d), t))
    out.append(_restore_xmm(0, t))
    return out


def lower_ymm_permilps_var(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    d, s1 = _xi(ins, 0), _xi(ins, 1)
    ctrl_mem = ins.op_kind(2) == OpKind.MEMORY
    c = _xi(ins, 2) if not ctrl_mem else -1
    used = {d, s1} | ({c} if not ctrl_mem else set())
    t1, t2, t3 = _pick_temps(used, 3)
    out: List[Instruction] = [_save_xmm(t1, 0), _save_xmm(t2, 1), _save_xmm(t3, 2)]

    def build_mask(dst: int, mem: bool) -> None:
        if mem:
            out.append(_movups_load(dst, extract_mem(ins, 0 if dst == t1 else 16)))
        else:
            out.append(_movaps_rr(dst, c))
        out.append(Instruction.create_reg_mem(Code.PAND_XMM_XMMM128, XMM_REGS[dst], ctx.const(C_MASK3_D)))
        out.append(Instruction.create_reg_u32(Code.PSLLD_XMM_IMM8, XMM_REGS[dst], 2))
        out.append(Instruction.create_reg_mem(Code.PSHUFB_XMM_XMMM128, XMM_REGS[dst], ctx.const(C_REPL_D)))
        out.append(Instruction.create_reg_mem(Code.PADDB_XMM_XMMM128, XMM_REGS[dst], ctx.const(C_PAT_PS)))

    # masks: low -> t1, high -> t2
    if ctrl_mem:
        build_mask(t1, True)
        out.append(_movups_load(t2, extract_mem(ins, 16)))
        out.append(Instruction.create_reg_mem(Code.PAND_XMM_XMMM128, XMM_REGS[t2], ctx.const(C_MASK3_D)))
        out.append(Instruction.create_reg_u32(Code.PSLLD_XMM_IMM8, XMM_REGS[t2], 2))
        out.append(Instruction.create_reg_mem(Code.PSHUFB_XMM_XMMM128, XMM_REGS[t2], ctx.const(C_REPL_D)))
        out.append(Instruction.create_reg_mem(Code.PADDB_XMM_XMMM128, XMM_REGS[t2], ctx.const(C_PAT_PS)))
    else:
        out.append(_movaps_rr(t1, c))
        out.append(Instruction.create_reg_mem(Code.PAND_XMM_XMMM128, XMM_REGS[t1], ctx.const(C_MASK3_D)))
        out.append(Instruction.create_reg_u32(Code.PSLLD_XMM_IMM8, XMM_REGS[t1], 2))
        out.append(Instruction.create_reg_mem(Code.PSHUFB_XMM_XMMM128, XMM_REGS[t1], ctx.const(C_REPL_D)))
        out.append(Instruction.create_reg_mem(Code.PADDB_XMM_XMMM128, XMM_REGS[t1], ctx.const(C_PAT_PS)))
        out.append(_movups_load(t2, hi_mem(c)))
        out.append(Instruction.create_reg_mem(Code.PAND_XMM_XMMM128, XMM_REGS[t2], ctx.const(C_MASK3_D)))
        out.append(Instruction.create_reg_u32(Code.PSLLD_XMM_IMM8, XMM_REGS[t2], 2))
        out.append(Instruction.create_reg_mem(Code.PSHUFB_XMM_XMMM128, XMM_REGS[t2], ctx.const(C_REPL_D)))
        out.append(Instruction.create_reg_mem(Code.PADDB_XMM_XMMM128, XMM_REGS[t2], ctx.const(C_PAT_PS)))
    # high result
    out.append(_movups_load(t3, hi_mem(s1)))
    out.append(Instruction.create_reg_reg(Code.PSHUFB_XMM_XMMM128, XMM_REGS[t3], XMM_REGS[t2]))
    # low result
    if d != s1:
        out.append(_movaps_rr(d, s1))
    out.append(Instruction.create_reg_reg(Code.PSHUFB_XMM_XMMM128, XMM_REGS[d], XMM_REGS[t1]))
    out.append(_movups_store(hi_mem(d), t3))
    out.extend([_restore_xmm(2, t3), _restore_xmm(1, t2), _restore_xmm(0, t1)])
    return out


def lower_ymm_blendv(ins: Instruction, ctx: Ctx, kind: str) -> List[Instruction]:
    """VBLENDVPS/VPD ymm d, ymm s1, ymm/m256 s2, ymm mask."""
    d, s1 = _xi(ins, 0), _xi(ins, 1)
    src2_mem = ins.op_kind(2) == OpKind.MEMORY
    s2 = _xi(ins, 2) if not src2_mem else -1
    m = _xi(ins, 3)
    used = {d, s1, m} | ({s2} if not src2_mem else set())
    t1, t2, t3 = _pick_temps(used, 3)
    out: List[Instruction] = [_save_xmm(t1, 0), _save_xmm(t2, 1), _save_xmm(t3, 2)]

    def expand(dst: int, src_is_mem: bool, reg_or_mem) -> None:
        if src_is_mem:
            out.append(_movups_load(dst, reg_or_mem))
        else:
            out.append(_movaps_rr(dst, reg_or_mem))
        if kind == 'ps':
            out.append(Instruction.create_reg_u32(Code.PSRAD_XMM_IMM8, XMM_REGS[dst], 31))
        elif kind == 'pd':
            out.append(Instruction.create_reg_u32(Code.PSRAD_XMM_IMM8, XMM_REGS[dst], 31))
            out.append(Instruction.create_reg_reg_u32(Code.PSHUFD_XMM_XMMM128_IMM8, XMM_REGS[dst], XMM_REGS[dst], 0xF5))
        else:
            out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[t2]))
            out.append(Instruction.create_reg_reg(Code.PCMPGTB_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[dst]))
            out.append(_movaps_rr(dst, t2))

    # ---- high half ----
    expand(t1, False, m if False else None) if False else None
    # mask high in t1: copy from HI(m), expand in place using t2 scratch for byte kind
    out.append(_movups_load(t1, hi_mem(m)))
    if kind == 'ps':
        out.append(Instruction.create_reg_u32(Code.PSRAD_XMM_IMM8, XMM_REGS[t1], 31))
    elif kind == 'pd':
        out.append(Instruction.create_reg_u32(Code.PSRAD_XMM_IMM8, XMM_REGS[t1], 31))
        out.append(Instruction.create_reg_reg_u32(Code.PSHUFD_XMM_XMMM128_IMM8, XMM_REGS[t1], XMM_REGS[t1], 0xF5))
    else:
        out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[t2]))
        out.append(Instruction.create_reg_reg(Code.PCMPGTB_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[t1]))
        out.append(_movaps_rr(t1, t2))
    out.append(_movups_load(t2, hi_mem(s1)))
    if src2_mem:
        out.append(Instruction.create_reg_mem(Code.PXOR_XMM_XMMM128, XMM_REGS[t2], extract_mem(ins, 16)))
    else:
        out.append(Instruction.create_reg_mem(Code.PXOR_XMM_XMMM128, XMM_REGS[t2], hi_mem(s2)))
    out.append(Instruction.create_reg_reg(Code.PAND_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[t1]))
    out.append(_movups_load(t3, hi_mem(s1)))
    out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[t3], XMM_REGS[t2]))
    out.append(_movups_store(hi_mem(d), t3))
    # ---- low half ----
    out.append(_movaps_rr(t1, m))
    if kind == 'ps':
        out.append(Instruction.create_reg_u32(Code.PSRAD_XMM_IMM8, XMM_REGS[t1], 31))
    elif kind == 'pd':
        out.append(Instruction.create_reg_u32(Code.PSRAD_XMM_IMM8, XMM_REGS[t1], 31))
        out.append(Instruction.create_reg_reg_u32(Code.PSHUFD_XMM_XMMM128_IMM8, XMM_REGS[t1], XMM_REGS[t1], 0xF5))
    else:
        out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[t2]))
        out.append(Instruction.create_reg_reg(Code.PCMPGTB_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[t1]))
        out.append(_movaps_rr(t1, t2))
    out.append(_movaps_rr(t2, s1))
    if src2_mem:
        out.append(Instruction.create_reg_mem(Code.PXOR_XMM_XMMM128, XMM_REGS[t2], extract_mem(ins)))
    else:
        out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[s2]))
    out.append(Instruction.create_reg_reg(Code.PAND_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[t1]))
    if d == s1:
        out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[d], XMM_REGS[t2]))
    else:
        out.append(_movaps_rr(d, s1))
        out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[d], XMM_REGS[t2]))
    out.extend([_restore_xmm(2, t3), _restore_xmm(1, t2), _restore_xmm(0, t1)])
    return out


def lower_ymm_maskmov(ins: Instruction, ctx: Ctx, is_load: bool, kind: str) -> List[Instruction]:
    """VMASKMOVPS/PD ymm load/store.  load: d, mask, mem; store: mem, mask, src."""
    exp_ops = (
        [Instruction.create_reg_u32(Code.PSRAD_XMM_IMM8, None, 31)] if False else []
    )

    def expand(dst: int) -> None:
        if kind == 'ps':
            out.append(Instruction.create_reg_u32(Code.PSRAD_XMM_IMM8, XMM_REGS[dst], 31))
        else:
            out.append(Instruction.create_reg_u32(Code.PSRAD_XMM_IMM8, XMM_REGS[dst], 31))
            out.append(Instruction.create_reg_reg_u32(Code.PSHUFD_XMM_XMMM128_IMM8, XMM_REGS[dst], XMM_REGS[dst], 0xF5))

    out: List[Instruction] = []
    if is_load:
        d = _xi(ins, 0)
        m = _xi(ins, 1)
        used = {d, m}
        t1, t2 = _pick_temps(used, 2)
        out.extend([_save_xmm(t1, 0), _save_xmm(t2, 1)])
        # high: t1 = expand(HI(m)); t2 = [mem+16]; t2 &= t1; store HI(d)
        out.append(_movups_load(t1, hi_mem(m)))
        expand(t1)
        out.append(_movups_load(t2, extract_mem(ins, 16)))
        out.append(Instruction.create_reg_reg(Code.PAND_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[t1]))
        out.append(_movups_store(hi_mem(d), t2))
        # low: t1 = expand(X[m]); t2 = [mem]; t2 &= t1; d = t2
        out.append(_movaps_rr(t1, m))
        expand(t1)
        out.append(_movups_load(t2, extract_mem(ins)))
        out.append(Instruction.create_reg_reg(Code.PAND_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[t1]))
        out.append(_movaps_rr(d, t2))
        out.extend([_restore_xmm(1, t2), _restore_xmm(0, t1)])
    else:
        m = _xi(ins, 1)   # mask
        s = _xi(ins, 2)   # data source
        mem = extract_mem(ins)
        used = {m, s}
        t1, t2, t3 = _pick_temps(used, 3)
        out.extend([_save_xmm(t1, 0), _save_xmm(t2, 1), _save_xmm(t3, 2)])

        def do_store(mask_src, data_src_reg, mem_off: int) -> None:
            if mask_src == 'reg':
                out.append(_movaps_rr(t1, m))
            else:
                out.append(_movups_load(t1, hi_mem(m)))
            expand(t1)
            if data_src_reg == 'lo':
                out.append(_movaps_rr(t3, s))
            else:
                out.append(_movups_load(t3, hi_mem(s)))
            out.append(Instruction.create_reg_reg(Code.PAND_XMM_XMMM128, XMM_REGS[t3], XMM_REGS[t1]))
            out.append(Instruction.create_reg_mem(Code.PXOR_XMM_XMMM128, XMM_REGS[t1], ctx.const(C_ONES_D)))
            out.append(_movups_load(t2, extract_mem(ins, mem_off)))
            out.append(Instruction.create_reg_reg(Code.PAND_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[t1]))
            out.append(Instruction.create_reg_reg(Code.POR_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[t3]))
            out.append(_movups_store(extract_mem(ins, mem_off), t2))

        do_store('reg', 'lo', 0)
        do_store('hi', 'hi', 16)
        out.extend([_restore_xmm(2, t3), _restore_xmm(1, t2), _restore_xmm(0, t1)])
    return out


def lower_maskmov_128(ins: Instruction, ctx: Ctx, is_load: bool, kind: str) -> List[Instruction]:
    out: List[Instruction] = []

    def expand(dst: int) -> None:
        if kind == 'ps':
            out.append(Instruction.create_reg_u32(Code.PSRAD_XMM_IMM8, XMM_REGS[dst], 31))
        else:
            out.append(Instruction.create_reg_u32(Code.PSRAD_XMM_IMM8, XMM_REGS[dst], 31))
            out.append(Instruction.create_reg_reg_u32(Code.PSHUFD_XMM_XMMM128_IMM8, XMM_REGS[dst], XMM_REGS[dst], 0xF5))

    if is_load:
        # ops: d xmm, mask xmm, mem
        d = _xi(ins, 0)
        m = _xi(ins, 1)
        t1, t2 = _pick_temps({d, m}, 2)
        out.extend([_save_xmm(t1, 0), _save_xmm(t2, 1)])
        out.append(_movaps_rr(t1, m))
        expand(t1)
        out.append(_movups_load(t2, extract_mem(ins)))
        out.append(Instruction.create_reg_reg(Code.PAND_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[t1]))
        out.append(_movaps_rr(d, t2))
        out.extend([_restore_xmm(1, t2), _restore_xmm(0, t1)])
        return _finish(out, d, ctx)
    # store: ops: mem, mask xmm, src xmm
    m = _xi(ins, 1)
    s = _xi(ins, 2)
    t1, t2, t3 = _pick_temps({m, s}, 3)
    out.extend([_save_xmm(t1, 0), _save_xmm(t2, 1), _save_xmm(t3, 2)])
    out.append(_movaps_rr(t1, m))
    expand(t1)
    out.append(_movaps_rr(t3, s))
    out.append(Instruction.create_reg_reg(Code.PAND_XMM_XMMM128, XMM_REGS[t3], XMM_REGS[t1]))
    out.append(Instruction.create_reg_mem(Code.PXOR_XMM_XMMM128, XMM_REGS[t1], ctx.const(C_ONES_D)))
    out.append(_movups_load(t2, extract_mem(ins)))
    out.append(Instruction.create_reg_reg(Code.PAND_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[t1]))
    out.append(Instruction.create_reg_reg(Code.POR_XMM_XMMM128, XMM_REGS[t2], XMM_REGS[t3]))
    out.append(_movups_store(extract_mem(ins), t2))
    out.extend([_restore_xmm(2, t3), _restore_xmm(1, t2), _restore_xmm(0, t1)])
    return out


def lower_vextractf128(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    imm = _imm(ins, 2)
    s = _xi(ins, 1)
    if ins.op_kind(0) == OpKind.MEMORY:
        mem = extract_mem(ins)
        if imm & 1:
            t = _pick_temps({s}, 1)[0]
            return [
                _save_xmm(t, 0),
                _movups_load(t, hi_mem(s)),
                _movups_store(mem, t),
                _restore_xmm(0, t),
            ]
        return [_movups_store(mem, s)]
    d = _xi(ins, 0)
    if imm & 1:
        out = [_movups_load(d, hi_mem(s))]
    else:
        out = [] if d == s else [_movaps_rr(d, s)]
    return _finish(out, d, ctx)


def lower_vinsertf128(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    d, s1 = _xi(ins, 0), _xi(ins, 1)
    imm = _imm(ins, 3)
    src_mem = ins.op_kind(2) == OpKind.MEMORY
    s2 = _xi(ins, 2) if not src_mem else -1
    out: List[Instruction] = []
    if imm & 1:
        # high = src2, low = s1
        if src_mem:
            t = _pick_temps({d, s1}, 1)[0]
            out.extend([_save_xmm(t, 0), _movups_load(t, extract_mem(ins)), _movups_store(hi_mem(d), t), _restore_xmm(0, t)])
            if d != s1:
                out.append(_movaps_rr(d, s1))
        else:
            # store HI(d) = X[s2] first (handles d == s2)
            out.append(_movups_store(hi_mem(d), s2))
            if d != s1:
                out.append(_movaps_rr(d, s1))
    else:
        # low = src2, high = HI(s1)
        if d != s1:
            t = _pick_temps({d, s1} | ({s2} if not src_mem else set()), 1)[0]
            out.extend([_save_xmm(t, 0), _movups_load(t, hi_mem(s1)), _movups_store(hi_mem(d), t), _restore_xmm(0, t)])
        if src_mem:
            out.append(_movups_load(d, extract_mem(ins)))
        elif d != s2:
            out.append(_movaps_rr(d, s2))
    return out


def lower_vperm2f128(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    d, s1 = _xi(ins, 0), _xi(ins, 1)
    imm = _imm(ins, 3)
    src_mem = ins.op_kind(2) == OpKind.MEMORY
    s2 = _xi(ins, 2) if not src_mem else -1
    used = {d, s1} | ({s2} if not src_mem else set())
    t1, t2 = _pick_temps(used, 2)
    out: List[Instruction] = [_save_xmm(t1, 0), _save_xmm(t2, 1)]

    def sel(dst: int, sel_val: int, zero: bool) -> None:
        if zero:
            out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[dst], XMM_REGS[dst]))
            return
        v = sel_val & 3
        if v == 0:
            out.append(_movaps_rr(dst, s1))
        elif v == 1:
            out.append(_movups_load(dst, hi_mem(s1)))
        elif v == 2:
            if src_mem:
                out.append(_movups_load(dst, extract_mem(ins)))
            else:
                out.append(_movaps_rr(dst, s2))
        else:
            if src_mem:
                out.append(_movups_load(dst, extract_mem(ins, 16)))
            else:
                out.append(_movups_load(dst, hi_mem(s2)))

    sel(t1, imm & 3, bool(imm & 8))
    sel(t2, (imm >> 4) & 3, bool(imm & 0x80))
    out.append(_movaps_rr(d, t1))
    out.append(_movups_store(hi_mem(d), t2))
    out.extend([_restore_xmm(1, t2), _restore_xmm(0, t1)])
    return out


def lower_vbroadcast_ymm(ins: Instruction, ctx: Ctx, kind: str) -> List[Instruction]:
    """VBROADCASTSS/SD/F128 ymm d, m32/m64/m128 (or xmm reg for ss/sd)."""
    d = _xi(ins, 0)
    out: List[Instruction] = []
    if kind == 'ss':
        if ins.op_kind(1) == OpKind.MEMORY:
            out.append(Instruction.create_reg_mem(Code.MOVSS_XMM_XMMM32, XMM_REGS[d], extract_mem(ins)))
        else:
            s = _xi(ins, 1)
            if d != s:
                out.append(_movaps_rr(d, s))
        out.append(Instruction.create_reg_reg_u32(Code.PSHUFD_XMM_XMMM128_IMM8, XMM_REGS[d], XMM_REGS[d], 0))
        out.append(_movups_store(hi_mem(d), d))
        return out
    if kind == 'sd':
        if ins.op_kind(1) == OpKind.MEMORY:
            out.append(Instruction.create_reg_mem(Code.MOVDDUP_XMM_XMMM64, XMM_REGS[d], extract_mem(ins)))
        else:
            s = _xi(ins, 1)
            out.append(Instruction.create_reg_reg(Code.MOVDDUP_XMM_XMMM64, XMM_REGS[d], XMM_REGS[s]))
        out.append(_movups_store(hi_mem(d), d))
        return out
    # f128
    mem = extract_mem(ins)
    t = _pick_temps({d}, 1)[0]
    out.extend([
        _save_xmm(t, 0),
        _movups_load(d, mem),
        _movups_load(t, extract_mem(ins)),
        _movups_store(hi_mem(d), t),
        _restore_xmm(0, t),
    ])
    return out


def lower_ymm_reduce(ins: Instruction, ctx: Ctx, mnem_leg: str) -> List[Instruction]:
    """VCVTPD2PS/VCVTTPD2DQ xmm d, ymm src/m256."""
    c = _legacy_bin_code(mnem_leg, False)
    d = _xi(ins, 0)
    src_mem = ins.op_kind(1) == OpKind.MEMORY
    s = _xi(ins, 1) if not src_mem else -1
    used = {d} | ({s} if not src_mem else set())
    t = _pick_temps(used, 1)[0]
    out: List[Instruction] = [_save_xmm(t, 0)]
    # low half first -> X[d]
    if src_mem:
        out.append(_lc_rm(c, d, extract_mem(ins)))
    else:
        out.append(_lc_rr(c, d, s))
    # high half -> temp
    out.append(_lc_rm(c, t, extract_mem(ins, 16) if src_mem else hi_mem(s)))
    out.append(Instruction.create_reg_reg(Code.MOVLHPS_XMM_XMM, XMM_REGS[d], XMM_REGS[t]))
    out.append(_restore_xmm(0, t))
    return _finish(out, d, ctx)


def lower_ymm_widen(ins: Instruction, ctx: Ctx, mnem_leg: str) -> List[Instruction]:
    """VCVTPS2PD/VCVTDQ2PD ymm d, xmm src/m128."""
    c = getattr(Code, mnem_leg + '_XMM_XMMM64')  # legacy converts the low 64 bits
    d = _xi(ins, 0)
    src_mem = ins.op_kind(1) == OpKind.MEMORY
    s = _xi(ins, 1) if not src_mem else -1
    used = {d} | ({s} if not src_mem else set())
    t = _pick_temps(used, 1)[0]
    out: List[Instruction] = [_save_xmm(t, 0)]
    if src_mem:
        out.append(Instruction.create_reg_mem(Code.MOVQ_XMM_XMMM64, XMM_REGS[t], extract_mem(ins, 8)))
        out.append(_lc_rr(c, t, t))
        out.append(_movups_store(hi_mem(d), t))
        out.append(_lc_rm(c, d, extract_mem(ins)))
    else:
        out.append(Instruction.create_reg_reg(Code.MOVHLPS_XMM_XMM, XMM_REGS[t], XMM_REGS[s]))
        out.append(_lc_rr(c, t, t))
        out.append(_movups_store(hi_mem(d), t))
        out.append(_lc_rr(c, d, s))
    out.append(_restore_xmm(0, t))
    return out


def lower_ymm_movmsk(ins: Instruction, ctx: Ctx, is_pd: bool) -> List[Instruction]:
    d = REG_TO_GPR_IDX[ins.op_register(0)]
    s = _xi(ins, 1)
    t = _pick_temps({s}, 1)[0]
    g = _pick_gprs({d, 4}, 1)[0]
    code = Code.MOVMSKPD_R32_XMM if is_pd else Code.MOVMSKPS_R32_XMM
    out: List[Instruction] = [
        Instruction.create(Code.PUSHFQ),
        _save_xmm(t, 0),
        _save_gpr(g, 0),
        Instruction.create_reg_reg(code, GPR32_REGS[g], XMM_REGS[s]),
        _movups_load(t, hi_mem(s)),
        Instruction.create_reg_reg(code, GPR32_REGS[d], XMM_REGS[t]),
        Instruction.create_reg_u32(Code.SHL_RM32_IMM8, GPR32_REGS[d], 2 if is_pd else 4),
        Instruction.create_reg_reg(Code.OR_RM32_R32, GPR32_REGS[d], GPR32_REGS[g]),
        _restore_gpr(0, g),
        _restore_xmm(0, t),
        Instruction.create(Code.POPFQ),
    ]
    return out


def lower_ymm_flag_test(ins: Instruction, ctx: Ctx, sign_only: bool, mask_const: int) -> List[Instruction]:
    """VPTEST/VTESTPS/VTESTPD ymm a, ymm/m256 b."""
    a = _xi(ins, 0)
    b_mem = ins.op_kind(1) == OpKind.MEMORY
    b = _xi(ins, 1) if not b_mem else -1
    used = {a} | ({b} if not b_mem else set())
    t1, t2, t3, t4 = _pick_temps(used, 4)
    out: List[Instruction] = [_save_xmm(t1, 0), _save_xmm(t2, 1), _save_xmm(t3, 2), _save_xmm(t4, 3)]
    # t1 = (a_lo & b_lo) | (a_hi & b_hi)
    out.append(_movaps_rr(t1, a))
    if b_mem:
        out.append(Instruction.create_reg_mem(Code.PAND_XMM_XMMM128, XMM_REGS[t1], extract_mem(ins)))
    else:
        out.append(Instruction.create_reg_reg(Code.PAND_XMM_XMMM128, XMM_REGS[t1], XMM_REGS[b]))
    out.append(_movups_load(t2, hi_mem(a)))
    if b_mem:
        out.append(Instruction.create_reg_mem(Code.PAND_XMM_XMMM128, XMM_REGS[t2], extract_mem(ins, 16)))
    else:
        out.append(Instruction.create_reg_mem(Code.PAND_XMM_XMMM128, XMM_REGS[t2], hi_mem(b)))
    out.append(Instruction.create_reg_reg(Code.POR_XMM_XMMM128, XMM_REGS[t1], XMM_REGS[t2]))
    if sign_only:
        out.append(Instruction.create_reg_mem(Code.PAND_XMM_XMMM128, XMM_REGS[t1], ctx.const(mask_const)))
    # t3 = (~a_lo & b_lo) | (~a_hi & b_hi)
    out.append(_movaps_rr(t3, a))
    if b_mem:
        out.append(Instruction.create_reg_mem(Code.ANDNPS_XMM_XMMM128, XMM_REGS[t3], extract_mem(ins)))
    else:
        out.append(Instruction.create_reg_reg(Code.ANDNPS_XMM_XMMM128, XMM_REGS[t3], XMM_REGS[b]))
    out.append(_movups_load(t4, hi_mem(a)))
    if b_mem:
        out.append(Instruction.create_reg_mem(Code.ANDNPS_XMM_XMMM128, XMM_REGS[t4], extract_mem(ins, 16)))
    else:
        out.append(Instruction.create_reg_mem(Code.ANDNPS_XMM_XMMM128, XMM_REGS[t4], hi_mem(b)))
    out.append(Instruction.create_reg_reg(Code.POR_XMM_XMMM128, XMM_REGS[t3], XMM_REGS[t4]))
    if sign_only:
        out.append(Instruction.create_reg_mem(Code.PAND_XMM_XMMM128, XMM_REGS[t3], ctx.const(mask_const)))
    out.append(_save_gpr(0, 0))
    out.append(_save_gpr(1, 1))
    out.append(_save_gpr(2, 2))
    out.extend(_flags_from_zero_test(t1, t3))
    out.append(_restore_gpr(2, 2))
    out.append(_restore_gpr(1, 1))
    out.append(_restore_gpr(0, 0))
    out.extend([_restore_xmm(3, t4), _restore_xmm(2, t3), _restore_xmm(1, t2), _restore_xmm(0, t1)])
    return out


# ---------------------------------------------------------------------------
#  main dispatcher
# ---------------------------------------------------------------------------
YMM_MOVES = {
    'VMOVUPS': 'u', 'VMOVAPS': 'a', 'VMOVUPD': 'u', 'VMOVAPD': 'a',
    'VMOVDQU': 'q', 'VMOVDQA': 'q',
}
YMM_BIN_MNEMS = {
    'VADDPS': 'ADDPS', 'VADDPD': 'ADDPD', 'VSUBPS': 'SUBPS', 'VSUBPD': 'SUBPD',
    'VMULPS': 'MULPS', 'VMULPD': 'MULPD', 'VDIVPS': 'DIVPS', 'VDIVPD': 'DIVPD',
    'VMAXPS': 'MAXPS', 'VMAXPD': 'MAXPD', 'VMINPS': 'MINPS', 'VMINPD': 'MINPD',
    'VANDPS': 'ANDPS', 'VANDNPS': 'ANDNPS', 'VORPS': 'ORPS', 'VXORPS': 'XORPS',
    'VANDPD': 'ANDPD', 'VANDNPD': 'ANDNPD', 'VORPD': 'ORPD', 'VXORPD': 'XORPD',
    'VUNPCKLPS': 'UNPCKLPS', 'VUNPCKHPS': 'UNPCKHPS', 'VUNPCKLPD': 'UNPCKLPD', 'VUNPCKHPD': 'UNPCKHPD',
    'VHADDPS': 'HADDPS', 'VHADDPD': 'HADDPD', 'VHSUBPS': 'HSUBPS', 'VHSUBPD': 'HSUBPD',
    'VADDSUBPS': 'ADDSUBPS', 'VADDSUBPD': 'ADDSUBPD',
}
YMM_BIN_IMM_MNEMS = {
    'VSHUFPS': 'SHUFPS', 'VSHUFPD': 'SHUFPD', 'VBLENDPS': 'BLENDPS', 'VBLENDPD': 'BLENDPD',
    'VCMPPS': 'CMPPS', 'VCMPPD': 'CMPPD',
}
YMM_UNARY_MNEMS = {
    'VSQRTPS': 'SQRTPS', 'VSQRTPD': 'SQRTPD', 'VRCPPS': 'RCPPS', 'VRSQRTPS': 'RSQRTPS',
    'VCVTDQ2PS': 'CVTDQ2PS', 'VCVTPS2DQ': 'CVTPS2DQ', 'VCVTTPS2DQ': 'CVTTPS2DQ',
    'VMOVSHDUP': 'MOVSHDUP', 'VMOVSLDUP': 'MOVSLDUP',
}


def lower_vex(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    cname = CODE_NAMES[ins.code]
    if not cname.startswith('VEX_'):
        raise NotImplementedError(f'not a VEX instruction: {cname}')
    body = cname[4:]
    mnem, _, ops_s = body.partition('_')
    ops = ops_s.split('_') if ops_s else []
    is_ymm = 'YMM' in cname

    # ---------------- 256-bit forms ----------------
    if is_ymm:
        if mnem in YMM_MOVES:
            store_form = '_YMMM256_YMM' in cname or '_M256_' in cname
            return lower_ymm_move(ins, ctx, mnem, store_form)
        if mnem in ('VMOVNTPS', 'VMOVNTDQ', 'VMOVNTPD'):
            nt_code = {'VMOVNTPS': Code.MOVNTPS_M128_XMM, 'VMOVNTDQ': Code.MOVNTDQ_M128_XMM,
                       'VMOVNTPD': Code.MOVNTPD_M128_XMM}[mnem]
            return lower_ymm_move(ins, ctx, mnem[1:], True, nt=True, nt_code=nt_code)
        if mnem in YMM_BIN_MNEMS and 'XMM' not in cname:
            return lower_ymm_bin(ins, ctx, YMM_BIN_MNEMS[mnem], False)
        if mnem in YMM_BIN_IMM_MNEMS:
            shift = 4 if mnem == 'VBLENDPS' else (2 if mnem in ('VBLENDPD', 'VSHUFPD') else None)
            return lower_ymm_bin(ins, ctx, YMM_BIN_IMM_MNEMS[mnem], True, 3, lane_imm_shift=shift)
        if mnem in YMM_UNARY_MNEMS:
            return lower_ymm_unary(ins, ctx, YMM_UNARY_MNEMS[mnem])
        if mnem == 'VROUNDPS':
            return lower_ymm_unary(ins, ctx, 'ROUNDPS', True, 2)
        if mnem == 'VROUNDPD':
            return lower_ymm_unary(ins, ctx, 'ROUNDPD', True, 2)
        if mnem == 'VMOVDDUP':
            # legacy MOVDDUP_XMM_XMMM64 works on a 64-bit source: for high half read [HI(s)]
            d = _xi(ins, 0)
            s_mem = ins.op_kind(1) == OpKind.MEMORY
            s = _xi(ins, 1) if not s_mem else -1
            t = _pick_temps({d} | ({s} if not s_mem else set()), 1)[0]
            out: List[Instruction] = [_save_xmm(t, 0)]
            if s_mem:
                out.append(_lc_rm(Code.MOVDDUP_XMM_XMMM64, d, extract_mem(ins)))
                out.append(_lc_rm(Code.MOVDDUP_XMM_XMMM64, t, extract_mem(ins, 16)))
            else:
                out.append(_lc_rr(Code.MOVDDUP_XMM_XMMM64, d, s))
                out.append(_lc_rm(Code.MOVDDUP_XMM_XMMM64, t, hi_mem(s)))
            out.append(_movups_store(hi_mem(d), t))
            out.append(_restore_xmm(0, t))
            return out
        if mnem == 'VPERMILPS':
            if 'IMM8' in cname:
                return lower_ymm_permilps_imm(ins, ctx)
            return lower_ymm_permilps_var(ins, ctx)
        if mnem in ('VBLENDVPS', 'VBLENDVPD'):
            return lower_ymm_blendv(ins, ctx, 'ps' if mnem == 'VBLENDVPS' else 'pd')
        if mnem == 'VPBLENDVB':
            return lower_ymm_blendv(ins, ctx, 'b')
        if mnem in ('VMASKMOVPS', 'VMASKMOVPD'):
            kind = 'ps' if mnem == 'VMASKMOVPS' else 'pd'
            return lower_ymm_maskmov(ins, ctx, is_load='_M256_' not in cname or '_YMMM256_' in cname, kind=kind)
        if mnem == 'VEXTRACTF128':
            return lower_vextractf128(ins, ctx)
        if mnem == 'VINSERTF128':
            return lower_vinsertf128(ins, ctx)
        if mnem == 'VPERM2F128':
            return lower_vperm2f128(ins, ctx)
        if mnem == 'VBROADCASTSS':
            return lower_vbroadcast_ymm(ins, ctx, 'ss')
        if mnem == 'VBROADCASTSD':
            return lower_vbroadcast_ymm(ins, ctx, 'sd')
        if mnem == 'VBROADCASTF128':
            return lower_vbroadcast_ymm(ins, ctx, 'f128')
        if mnem == 'VCVTPD2PS':
            return lower_ymm_reduce(ins, ctx, 'CVTPD2PS')
        if mnem == 'VCVTTPD2DQ':
            return lower_ymm_reduce(ins, ctx, 'CVTTPD2DQ')
        if mnem == 'VCVTPS2PD':
            return lower_ymm_widen(ins, ctx, 'CVTPS2PD')
        if mnem == 'VCVTDQ2PD':
            return lower_ymm_widen(ins, ctx, 'CVTDQ2PD')
        if mnem == 'VMOVMSKPS':
            return lower_ymm_movmsk(ins, ctx, False)
        if mnem == 'VMOVMSKPD':
            return lower_ymm_movmsk(ins, ctx, True)
        if mnem == 'VPTEST':
            return lower_ymm_flag_test(ins, ctx, False, 0)
        if mnem == 'VTESTPS':
            return lower_ymm_flag_test(ins, ctx, True, C_SIGN_PS)
        if mnem == 'VTESTPD':
            return lower_ymm_flag_test(ins, ctx, True, C_SIGN_PD)
        raise NotImplementedError(f'YMM form not handled: {cname}')

    # ---------------- 128-bit forms ----------------
    if cname == 'VEX_VZEROUPPER':
        zset = ctx.vzu_zero if ctx.vzu_zero is not None else ctx.tracked
        if not zset:
            return []
        out: List[Instruction] = []
        for n in sorted(zset):
            out.extend(zero_hi(n))
        return out
    if cname == 'VEX_VZEROALL':
        out = [Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[i], XMM_REGS[i]) for i in range(16)]
        zset = ctx.vzu_zero if ctx.vzu_zero is not None else ctx.tracked
        for n in sorted(zset):
            out.extend(zero_hi(n))
        return out
    if cname == 'VEX_VAESIMC_XMM_XMMM128':
        return _lower_aesimc(ins, ctx)
    if cname == 'VEX_VPCMPGTQ_XMM_XMM_XMMM128':
        return _lower_vpcmpgtq_vex(ins, ctx)
    if cname == 'VEX_VAESENC_XMM_XMM_XMMM128':
        return _lower_aes_vex(ins, ctx, 'enc')
    if cname == 'VEX_VAESENCLAST_XMM_XMM_XMMM128':
        return _lower_aes_vex(ins, ctx, 'enclast')
    if cname == 'VEX_VAESDEC_XMM_XMM_XMMM128':
        return _lower_aes_vex(ins, ctx, 'dec')
    if cname == 'VEX_VAESDECLAST_XMM_XMM_XMMM128':
        return _lower_aes_vex(ins, ctx, 'declast')
    if cname == 'VEX_VAESKEYGENASSIST_XMM_XMMM128_IMM8':
        d = _xi(ins, 0)
        return _emit_call_keygen_helper(ctx, d, _op_xmm_or_mem(ins, 1), _imm(ins, 2), d in ctx.tracked)
    if cname == 'VEX_VPCLMULQDQ_XMM_XMM_XMMM128_IMM8':
        return _lower_pclmul_vex(ins, ctx)
    if cname in ('VEX_VBLENDVPS_XMM_XMM_XMMM128_XMM', 'VEX_VBLENDVPD_XMM_XMM_XMMM128_XMM'):
        return _lower_blendv_128(ins, ctx, 'ps' if 'VPS' in cname else 'pd')
    if cname == 'VEX_VPBLENDVB_XMM_XMM_XMMM128_XMM':
        return _lower_blendv_128(ins, ctx, 'b')
    if cname == 'VEX_VBROADCASTSS_XMM_M32':
        return _lower_broadcastss_xmm(ins, ctx)
    if cname in ('VEX_VPERMILPS_XMM_XMMM128_IMM8',):
        return _lower_permilps_imm_128(ins, ctx)
    if cname in ('VEX_VPERMILPD_XMM_XMMM128_IMM8',):
        return _lower_permilpd_imm_128(ins, ctx)
    if cname == 'VEX_VPERMILPS_XMM_XMM_XMMM128':
        return _lower_permilps_var_128(ins, ctx)
    if cname == 'VEX_VPERMILPD_XMM_XMM_XMMM128':
        return _lower_permilpd_var_128(ins, ctx)
    if cname == 'VEX_VMOVSS_XMM_XMM_XMM':
        return _lower_scalar_merge_128(ins, ctx, False)
    if cname == 'VEX_VMOVSD_XMM_XMM_XMM':
        return _lower_scalar_merge_128(ins, ctx, True)
    if cname in ('VEX_VMOVHPS_XMM_XMM_M64', 'VEX_VMOVLPS_XMM_XMM_M64', 'VEX_VMOVHPD_XMM_XMM_M64', 'VEX_VMOVLPD_XMM_XMM_M64'):
        which = cname.split('_')[1][4:].lower()  # HPS/LPS/HPD/LPD
        return _lower_vmovhl_merge(ins, ctx, which)
    if cname == 'VEX_VPINSRB_XMM_XMM_R32M8_IMM8':
        return _lower_pinsr(ins, ctx, Code.PINSRB_XMM_R32M8_IMM8, Code.PINSRB_XMM_R64M8_IMM8)
    if cname == 'VEX_VPINSRW_XMM_XMM_R32M16_IMM8':
        return _lower_pinsr(ins, ctx, Code.PINSRW_XMM_R32M16_IMM8, Code.PINSRW_XMM_R64M16_IMM8)
    if cname == 'VEX_VPINSRD_XMM_XMM_RM32_IMM8':
        return _lower_pinsr(ins, ctx, Code.PINSRD_XMM_RM32_IMM8)
    if cname == 'VEX_VPINSRQ_XMM_XMM_RM64_IMM8':
        return _lower_pinsr(ins, ctx, Code.PINSRQ_XMM_RM64_IMM8)
    if cname == 'VEX_VTESTPS_XMM_XMMM128':
        return _lower_vtest_128(ins, ctx, True, C_SIGN_PS)
    if cname == 'VEX_VTESTPD_XMM_XMMM128':
        return _lower_vtest_128(ins, ctx, True, C_SIGN_PD)
    if cname == 'VEX_VMASKMOVPS_XMM_XMM_M128':
        return lower_maskmov_128(ins, ctx, True, 'ps')
    if cname == 'VEX_VMASKMOVPD_XMM_XMM_M128':
        return lower_maskmov_128(ins, ctx, True, 'pd')
    if cname == 'VEX_VMASKMOVPS_M128_XMM_XMM':
        return lower_maskmov_128(ins, ctx, False, 'ps')
    if cname == 'VEX_VMASKMOVPD_M128_XMM_XMM':
        return lower_maskmov_128(ins, ctx, False, 'pd')

    lc = legacy_code(cname)
    if lc is None:
        raise NotImplementedError(f'128-bit VEX form not handled: {cname}')
    return _legacy_128(ins, cname, lc, ctx)


# ---------------------------------------------------------------------------
#  site lowering / flattening of ivb_lower output
# ---------------------------------------------------------------------------
import copy as _copy

LABEL_MIN = 1 << 60


def ymm_regs_in_ins(ins: Instruction) -> set:
    s = set()
    for i in range(ins.op_count):
        if ins.op_kind(i) == OpKind.REGISTER:
            r = ins.op_register(i)
            if r in YMM_REGS:
                s.add(REG_TO_VEC_IDX[r])
    return s


def function_tracked(insns) -> set:
    out = set()
    for ins in insns:
        out |= ymm_regs_in_ins(ins)
    return out


FLAG_ONLY_MNEMS = {'VTESTPS', 'VTESTPD', 'VPTEST', 'VUCOMISS', 'VUCOMISD', 'VCOMISS', 'VCOMISD',
                   'VPCMPISTRI', 'VPCMPESTRI', 'VPCMPISTRM', 'VPCMPESTRM'}


def _vex_upper_rw(ins: Instruction):
    """(reads_upper_mask, writes_upper_mask) for the 128-bit upper halves of YMM regs.
    A VEX/EVEX instruction writing an XMM or YMM register also resets/defines its upper half;
    only YMM source operands observe an upper half."""
    cname = CODE_NAMES.get(ins.code, '')
    if not cname.startswith(('VEX_', 'EVEX_')):
        return 0, 0
    if cname.startswith('VEX_'):
        mnem = cname[4:].partition('_')[0]
        if mnem in ('VZEROUPPER', 'VZEROALL'):
            return 0, 0xFFFF
    else:
        mnem = ''
    reads = 0
    writes = 0
    if ins.op_count > 0 and ins.op_kind(0) == OpKind.REGISTER:
        r0 = ins.op_register(0)
        if r0 in YMM_REGS:
            writes |= 1 << REG_TO_VEC_IDX[r0]
        elif r0 in XMM_REGS and mnem not in FLAG_ONLY_MNEMS:
            writes |= 1 << REG_TO_VEC_IDX[r0]
    for i in range(ins.op_count):
        if ins.op_kind(i) == OpKind.REGISTER:
            rr = ins.op_register(i)
            if rr in YMM_REGS:
                d = REG_TO_VEC_IDX[rr]
                if i == 0 and (writes & (1 << d)) and mnem not in FLAG_ONLY_MNEMS:
                    continue
                reads |= 1 << d
    return reads, writes


def compute_live_out(insns, exit_live: int = 0):
    """Live-out mask per instruction: bit n set when some path from just after the
    instruction reads the upper half of YMM n (as a YMM source) before any VEX
    instruction writes/zeroes YMM n and before leaving the list/call."""
    n = len(insns)
    if n == 0:
        return []
    ipmap = {}
    for i, x in enumerate(insns):
        if x.ip:
            ipmap[x.ip] = i
    readm = [0] * n
    writem = [0] * n
    succ = [None] * n
    unknown = [False] * n
    all_read = 0
    for i, x in enumerate(insns):
        r, w = _vex_upper_rw(x)
        readm[i] = r
        writem[i] = w
        all_read |= r
        fc = x.flow_control
        if fc in (FlowControl.CALL, FlowControl.INDIRECT_CALL, FlowControl.RETURN):
            succ[i] = []
        elif fc == FlowControl.CONDITIONAL_BRANCH:
            lst = [i + 1 if i + 1 < n else -1]
            j = ipmap.get(x.near_branch_target)
            lst.append(j if j is not None else -1)
            succ[i] = lst
        elif fc == FlowControl.UNCONDITIONAL_BRANCH:
            j = ipmap.get(x.near_branch_target)
            succ[i] = [j] if j is not None else [-1]
        elif fc == FlowControl.INDIRECT_BRANCH:
            succ[i] = []
            unknown[i] = True
        elif fc == FlowControl.NEXT:
            succ[i] = [i + 1 if i + 1 < n else -1]
        else:
            # interrupt, xbegin abort paths etc.: treat as leaving the list
            succ[i] = [-1]
    live_in = [0] * n
    live_out = [0] * n
    changed = True
    while changed:
        changed = False
        for i in range(n - 1, -1, -1):
            out = 0
            for s in succ[i]:
                out |= live_in[s] if s >= 0 else exit_live
            if unknown[i]:
                out |= all_read
            new_in = (out & ~writem[i]) | readm[i]
            if out != live_out[i] or new_in != live_in[i]:
                live_out[i] = out
                live_in[i] = new_in
                changed = True
    return live_out


def prepare_vex_ctx(ins: Instruction, ctx: Ctx, live_mask: int) -> None:
    """Set ctx.tracked / ctx.vzu_zero for one VEX instruction from its live-out mask."""
    ctx.tracked = set()
    ctx.vzu_zero = None
    cname = CODE_NAMES.get(ins.code, '')
    if cname in ('VEX_VZEROUPPER', 'VEX_VZEROALL'):
        ctx.vzu_zero = {i for i in range(16) if (live_mask >> i) & 1}
        return
    if cname.startswith('VEX_') and ins.op_count > 0 and ins.op_kind(0) == OpKind.REGISTER:
        r0 = ins.op_register(0)
        mnem = cname[4:].partition('_')[0]
        if r0 in XMM_REGS and mnem not in FLAG_ONLY_MNEMS:
            d = REG_TO_VEC_IDX[r0]
            if (live_mask >> d) & 1:
                ctx.tracked = {d}


def vzeroupper_zero_set(insns, idx, tracked) -> set:
    """Upper halves a VZEROUPPER at insns[idx] still has to zero: only registers whose
    upper half can be observed later in this function before being overwritten/reset.
    Conservative version: any YMM instruction after the site, or a backward jump after it
    into code with YMM instructions, keeps its registers needed."""
    if not tracked:
        return set()
    tr = set(tracked)
    addr = insns[idx].ip
    need = set()
    for k in range(idx + 1, len(insns)):
        x = insns[k]
        y = ymm_regs_in_ins(x)
        if y:
            need |= (y & tr)
        fc = x.flow_control
        if fc in (FlowControl.CONDITIONAL_BRANCH, FlowControl.UNCONDITIONAL_BRANCH):
            tgt = x.near_branch_target
            if tgt and tgt <= addr:
                for j in range(0, idx):
                    yj = ymm_regs_in_ins(insns[j])
                    if yj:
                        need |= (yj & tr)
    return need


def _nopd() -> Instruction:
    return Instruction.create(Code.NOPD)


def flatten_seq(seq: List[Instruction], ctx: Ctx) -> List[Instruction]:
    """Lower every instruction of an ivb_lower output sequence to Core 2, keeping labels.
    With ctx.live_out set, zeroing decisions inside the sequence come from a backward
    liveness pass over the sequence seeded with the function's live-out mask; with
    ctx.live_out None (tests), the conservative tracked-register set is used."""
    out: List[Instruction] = []
    seq_live = None
    if ctx.live_out is not None:
        seq_live = compute_live_out(seq, ctx.live_out)
    else:
        tracked2 = set(ctx.tracked)
        for x in seq:
            tracked2 |= ymm_regs_in_ins(x)
        ctx = Ctx(tracked2, ctx.const_rva, ctx.helper_rva)
    for pos, x in enumerate(seq):
        label = x.ip if x.ip >= LABEL_MIN else None
        cname = CODE_NAMES.get(x.code, '')
        if is_core2_supported(x):
            c = _copy.copy(x)
            out.append(c)
            continue
        if cname.startswith('VEX_'):
            if seq_live is not None:
                child = Ctx((), ctx.const_rva, ctx.helper_rva)
                prepare_vex_ctx(x, child, seq_live[pos])
                part = lower_vex(x, child)
            else:
                part = lower_vex(x, ctx)
        else:
            part, _ = lower_nonvex(x, ctx, LABEL_MIN)
            if part is None:
                raise NotImplementedError(f'unhandled non-VEX instruction in lowered sequence: {cname}')
        if not part:
            part = [_nopd()]
        if label is not None:
            first = _copy.copy(part[0])
            first.ip = label
            part[0] = first
        out.extend(part)
    return out


def lower_site(ins: Instruction, label_base: int, ctx: Ctx):
    """Lower one original (unsupported-on-Core2) instruction; returns (instructions, next_label)."""
    import ivb_lower
    cname = CODE_NAMES[ins.code]
    # Direct VEX.128/VEX.256 AVX1 forms (what ivb_lower would pass through) go straight to
    # the AVX1->SSE lowering; AVX2/FMA/... VEX forms first go through ivb_lower.
    if cname.startswith('VEX_') and ivb_lower.is_ivb_supported(ins):
        if ctx.live_out is not None:
            prepare_vex_ctx(ins, ctx, ctx.live_out)
        out = lower_vex(ins, ctx)
        if not out:
            out = [_nopd()]
        return out, label_base
    nv, lbl = lower_nonvex(ins, ctx, label_base)
    if nv is not None:
        if not nv:
            nv = [_nopd()]
        return nv, lbl
    seq, lbl = ivb_lower.lower_single(ins, label_base)
    out = flatten_seq(seq, ctx)
    if not out:
        out = [_nopd()]
    return out, lbl


# ---------------------------------------------------------------------------
#  AESIMC (VAESIMC xmm, xmm/m128)
# ---------------------------------------------------------------------------
def _lower_aesimc(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    d = _xi(ins, 0)
    src_kind = ins.op_kind(1)
    src_reg = _xi(ins, 1) if src_kind == OpKind.REGISTER else None
    used = {d} | ({src_reg} if src_reg is not None else set())
    t0, t1, t2, t3, t4, t5 = _pick_temps(used, 6)
    out: List[Instruction] = []
    for slot, tr in enumerate((t0, t1, t2, t3, t4, t5)):
        out.append(_save_xmm(tr, slot))
    # t0 = src
    if src_kind == OpKind.MEMORY:
        out.append(_movups_load(t0, extract_mem(ins)))
    else:
        out.append(_movaps_rr(t0, src_reg))
    # t4 = zero
    out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[t4], XMM_REGS[t4]))

    def xtime(dst: int, src: int) -> None:
        out.append(_movaps_rr(dst, src))
        out.append(Instruction.create_reg_reg(Code.PADDB_XMM_XMMM128, XMM_REGS[dst], XMM_REGS[dst]))
        out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[t5], XMM_REGS[t5]))
        out.append(Instruction.create_reg_reg(Code.PCMPGTB_XMM_XMMM128, XMM_REGS[t5], XMM_REGS[src]))
        out.append(Instruction.create_reg_mem(Code.PAND_XMM_XMMM128, XMM_REGS[t5], ctx.const(C_1B)))
        out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[dst], XMM_REGS[t5]))

    xtime(t1, t0)   # x2
    xtime(t2, t1)   # x4
    xtime(t3, t2)   # x8
    # accumulator in d
    # rot3(m9) = rot3(x8 ^ src)
    out.append(_movaps_rr(t5, t3))
    out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[t5], XMM_REGS[t0]))
    out.append(Instruction.create_reg_mem(Code.PSHUFB_XMM_XMMM128, XMM_REGS[t5], ctx.const(C_ROT3)))
    out.append(_movaps_rr(d, t5))
    # rot1(m11) = rot1(x8 ^ x2 ^ src)
    out.append(_movaps_rr(t5, t3))
    out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[t5], XMM_REGS[t1]))
    out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[t5], XMM_REGS[t0]))
    out.append(Instruction.create_reg_mem(Code.PSHUFB_XMM_XMMM128, XMM_REGS[t5], ctx.const(C_ROT1)))
    out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[d], XMM_REGS[t5]))
    # rot2(m13) = rot2(x8 ^ x4 ^ src)
    out.append(_movaps_rr(t5, t3))
    out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[t5], XMM_REGS[t2]))
    out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[t5], XMM_REGS[t0]))
    out.append(Instruction.create_reg_mem(Code.PSHUFB_XMM_XMMM128, XMM_REGS[t5], ctx.const(C_ROT2)))
    out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[d], XMM_REGS[t5]))
    # m14 = x8 ^ x4 ^ x2
    out.append(_movaps_rr(t5, t3))
    out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[t5], XMM_REGS[t2]))
    out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[t5], XMM_REGS[t1]))
    out.append(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, XMM_REGS[d], XMM_REGS[t5]))
    for slot, tr in reversed(list(enumerate((t0, t1, t2, t3, t4, t5)))):
        out.append(_restore_xmm(slot, tr))
    return _finish(out, d, ctx)


# ---------------------------------------------------------------------------
#  non-VEX Core 2 gaps: POPCNT and XGETBV
# ---------------------------------------------------------------------------
def _lower_popcnt(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    cname = CODE_NAMES[ins.code]
    is64 = cname == 'POPCNT_R64_RM64'
    d = REG_TO_GPR_IDX[ins.op_register(0)]
    src_kind = ins.op_kind(1)
    src_reg = REG_TO_GPR_IDX[ins.op_register(1)] if src_kind == OpKind.REGISTER else None
    excluded = {d, 0}  # never pick RAX (used for sahf) nor dest
    a, b = _pick_gprs(excluded, 2)
    # working: b = result, a = temp, RAX = flags (AH)
    out: List[Instruction] = []
    out.append(_save_gpr(0, 0))
    out.append(_save_gpr(a, 1))
    out.append(_save_gpr(b, 2))
    R = GPR64_REGS if is64 else GPR32_REGS
    mv = Code.MOV_R64_RM64 if is64 else Code.MOV_R32_RM32
    # load source into b
    if src_kind == OpKind.REGISTER:
        if src_reg != b:
            out.append(Instruction.create_reg_reg(mv, R[b], R[src_reg]))
    else:
        out.append(Instruction.create_reg_mem(mv, R[b], extract_mem(ins)))
    # SWAR popcount; a is also used as a 64-bit constant register for the 64-bit masks
    if is64:
        out.append(Instruction.create_reg_i64(Code.MOV_R64_IMM64, R[a], 0x5555555555555555))
        out.append(Instruction.create_reg_reg(Code.MOV_R64_RM64, R[0], R[b]))
        out.append(Instruction.create_reg_u32(Code.SHR_RM64_IMM8, R[0], 1))
        out.append(Instruction.create_reg_reg(Code.AND_RM64_R64, R[0], R[a]))
        out.append(Instruction.create_reg_reg(Code.SUB_RM64_R64, R[b], R[0]))
        out.append(Instruction.create_reg_i64(Code.MOV_R64_IMM64, R[a], 0x3333333333333333))
        out.append(Instruction.create_reg_reg(Code.MOV_R64_RM64, R[0], R[b]))
        out.append(Instruction.create_reg_u32(Code.SHR_RM64_IMM8, R[0], 2))
        out.append(Instruction.create_reg_reg(Code.AND_RM64_R64, R[b], R[a]))
        out.append(Instruction.create_reg_reg(Code.AND_RM64_R64, R[0], R[a]))
        out.append(Instruction.create_reg_reg(Code.ADD_RM64_R64, R[b], R[0]))
        out.append(Instruction.create_reg_i64(Code.MOV_R64_IMM64, R[a], 0x0F0F0F0F0F0F0F0F))
        out.append(Instruction.create_reg_reg(Code.MOV_R64_RM64, R[0], R[b]))
        out.append(Instruction.create_reg_u32(Code.SHR_RM64_IMM8, R[0], 4))
        out.append(Instruction.create_reg_reg(Code.ADD_RM64_R64, R[b], R[0]))
        out.append(Instruction.create_reg_reg(Code.AND_RM64_R64, R[b], R[a]))
        out.append(Instruction.create_reg_i64(Code.MOV_R64_IMM64, R[0], 0x0101010101010101))
        out.append(Instruction.create_reg_reg(Code.IMUL_R64_RM64, R[b], R[0]))
        out.append(Instruction.create_reg_u32(Code.SHR_RM64_IMM8, R[b], 56))
        out.append(Instruction.create_reg_reg(Code.TEST_RM64_R64, R[b], R[b]))
    else:
        out.append(Instruction.create_reg_reg(Code.MOV_R32_RM32, R[a], R[b]))
        out.append(Instruction.create_reg_u32(Code.SHR_RM32_IMM8, R[a], 1))
        out.append(Instruction.create_reg_i32(Code.AND_RM32_IMM32, R[a], 0x55555555))
        out.append(Instruction.create_reg_reg(Code.SUB_RM32_R32, R[b], R[a]))
        out.append(Instruction.create_reg_reg(Code.MOV_R32_RM32, R[a], R[b]))
        out.append(Instruction.create_reg_u32(Code.SHR_RM32_IMM8, R[a], 2))
        out.append(Instruction.create_reg_i32(Code.AND_RM32_IMM32, R[b], 0x33333333))
        out.append(Instruction.create_reg_i32(Code.AND_RM32_IMM32, R[a], 0x33333333))
        out.append(Instruction.create_reg_reg(Code.ADD_RM32_R32, R[b], R[a]))
        out.append(Instruction.create_reg_reg(Code.MOV_R32_RM32, R[a], R[b]))
        out.append(Instruction.create_reg_u32(Code.SHR_RM32_IMM8, R[a], 4))
        out.append(Instruction.create_reg_reg(Code.ADD_RM32_R32, R[b], R[a]))
        out.append(Instruction.create_reg_i32(Code.AND_RM32_IMM32, R[b], 0x0F0F0F0F))
        out.append(Instruction.create_reg_reg_i32(Code.IMUL_R32_RM32_IMM32, R[b], R[b], 0x01010101))
        out.append(Instruction.create_reg_u32(Code.SHR_RM32_IMM8, R[b], 24))
        out.append(Instruction.create_reg_reg(Code.TEST_RM32_R32, R[b], R[b]))
    # translate flags: ZF from the test; SF is already 0 (result is small), CF/OF/AF cleared by TEST;
    # clear PF in AH (bit 10 of EAX = AH bit 2) before SAHF.
    out.append(Instruction.create(Code.LAHF))
    out.append(Instruction.create_reg_i32(Code.AND_RM32_IMM32, Register.EAX, -0x401))
    out.append(Instruction.create(Code.SAHF))
    if d != b:
        out.append(Instruction.create_reg_reg(mv, R[d], R[b]))
    if d != b:
        out.append(_restore_gpr(2, b))
    if d != a:
        out.append(_restore_gpr(1, a))
    if d != 0:
        out.append(_restore_gpr(0, 0))
    return out


def _lower_xgetbv(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    return [
        Instruction.create_reg_i32(Code.MOV_R32_IMM32, Register.EAX, 0),
        Instruction.create_reg_i32(Code.MOV_R32_IMM32, Register.EDX, 0),
    ]


def _lower_pcmpgtq_core(ins: Instruction, ctx: Ctx, dst: int, a_kind: str, a_reg: int, a_mem,
                        b_kind: str, b_reg: int, b_mem) -> List[Instruction]:
    """dst_xmm = packed signed qword compare (a > b) per 64-bit lane, using SSE4.1."""
    used = {dst}
    for kind, reg in ((a_kind, a_reg), (b_kind, b_reg)):
        if kind == 'reg':
            used.add(reg)
    t1, t2, t3, t4 = _pick_temps(used, 4)
    out: List[Instruction] = [_save_xmm(t1, 0), _save_xmm(t2, 1), _save_xmm(t3, 2), _save_xmm(t4, 3)]

    def load(reg: int, kind: str, sreg: int, mem) -> Instruction:
        if kind == 'reg':
            return _movaps_rr(reg, sreg)
        return _movups_load(reg, mem)

    # t1 = hi(A) dup, t2 = hi(B) dup
    out.append(load(t1, a_kind, a_reg, a_mem))
    out.append(Instruction.create_reg_reg_u32(Code.PSHUFD_XMM_XMMM128_IMM8, XMM_REGS[t1], XMM_REGS[t1], 0xF5))
    out.append(load(t2, b_kind, b_reg, b_mem))
    out.append(Instruction.create_reg_reg_u32(Code.PSHUFD_XMM_XMMM128_IMM8, XMM_REGS[t2], XMM_REGS[t2], 0xF5))
    # t3 = gt_hi, t1 = eq_hi
    out.append(_movaps_rr(t3, t1))
    out.append(_lc_rr(Code.PCMPGTD_XMM_XMMM128, t3, t2))
    out.append(_lc_rr(Code.PCMPEQD_XMM_XMMM128, t1, t2))
    # t2 = lo(A) dup ^ sign, t4 = lo(B) dup ^ sign
    out.append(load(t2, a_kind, a_reg, a_mem))
    out.append(Instruction.create_reg_reg_u32(Code.PSHUFD_XMM_XMMM128_IMM8, XMM_REGS[t2], XMM_REGS[t2], 0xA0))
    out.append(Instruction.create_reg_mem(Code.PXOR_XMM_XMMM128, XMM_REGS[t2], ctx.const(C_SIGN_PS)))
    out.append(load(t4, b_kind, b_reg, b_mem))
    out.append(Instruction.create_reg_reg_u32(Code.PSHUFD_XMM_XMMM128_IMM8, XMM_REGS[t4], XMM_REGS[t4], 0xA0))
    out.append(Instruction.create_reg_mem(Code.PXOR_XMM_XMMM128, XMM_REGS[t4], ctx.const(C_SIGN_PS)))
    out.append(_lc_rr(Code.PCMPGTD_XMM_XMMM128, t2, t4))
    out.append(_lc_rr(Code.PAND_XMM_XMMM128, t1, t2))
    out.append(_lc_rr(Code.POR_XMM_XMMM128, t3, t1))
    out.append(_movaps_rr(dst, t3))
    out.extend([_restore_xmm(3, t4), _restore_xmm(2, t3), _restore_xmm(1, t2), _restore_xmm(0, t1)])
    return out


def _lower_vpcmpgtq_vex(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    d, s1 = _xi(ins, 0), _xi(ins, 1)
    if ins.op_kind(2) == OpKind.REGISTER:
        out = _lower_pcmpgtq_core(ins, ctx, d, 'reg', s1, None, 'reg', _xi(ins, 2), None)
    else:
        out = _lower_pcmpgtq_core(ins, ctx, d, 'reg', s1, None, 'mem', 0, extract_mem(ins))
    return _finish(out, d, ctx)


def _lower_pcmpgtq_legacy(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    d = _xi(ins, 0)
    if ins.op_kind(1) == OpKind.REGISTER:
        return _lower_pcmpgtq_core(ins, ctx, d, 'reg', d, None, 'reg', _xi(ins, 1), None)
    return _lower_pcmpgtq_core(ins, ctx, d, 'reg', d, None, 'mem', 0, extract_mem(ins))


def _lower_crc32(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    """CRC32 (SSE4.2, Castagnoli) without SSE4.2: bitwise loop, flags preserved."""
    cname = CODE_NAMES[ins.code]
    d = REG_TO_GPR_IDX[ins.op_register(0)]
    src_kind = ins.op_kind(1)
    src_reg = REG_TO_GPR_IDX[ins.op_register(1)] if src_kind == OpKind.REGISTER else None
    if cname == 'CRC32_R32_RM8':
        nbytes = 1
        is64 = False
    elif cname == 'CRC32_R32_RM32':
        nbytes = 4
        is64 = False
    elif cname == 'CRC32_R64_RM64':
        nbytes = 8
        is64 = True
    elif cname == 'CRC32_R64_RM8':
        nbytes = 1
        is64 = True
    elif cname == 'CRC32_R64_RM16':
        nbytes = 2
        is64 = True
    else:
        raise NotImplementedError(cname)
    a, b, c = _pick_gprs({d, 4}, 3)
    A, B, C = GPR32_REGS[a], GPR32_REGS[b], GPR32_REGS[c]
    out: List[Instruction] = [Instruction.create(Code.PUSHFQ)]
    out.append(_save_gpr(a, 0))
    out.append(_save_gpr(b, 1))
    out.append(_save_gpr(c, 2))
    # load source into b (zero-extended raw bits)
    if src_kind == OpKind.REGISTER:
        if cname.endswith('_RM8'):
            out.append(Instruction.create_reg_reg(Code.MOVZX_R32_RM8, B, ins.op_register(1)))
        elif cname.endswith('_RM16'):
            out.append(Instruction.create_reg_reg(Code.MOVZX_R32_RM16, B, ins.op_register(1)))
        elif is64:
            out.append(Instruction.create_reg_reg(Code.MOV_R64_RM64, GPR64_REGS[b], ins.op_register(1)))
        else:
            out.append(Instruction.create_reg_reg(Code.MOV_R32_RM32, B, ins.op_register(1)))
    else:
        mem = extract_mem(ins)
        if cname.endswith('_RM8'):
            out.append(Instruction.create_reg_mem(Code.MOVZX_R32_RM8, B, mem))
        elif cname.endswith('_RM16'):
            out.append(Instruction.create_reg_mem(Code.MOVZX_R32_RM16, B, mem))
        elif is64:
            out.append(Instruction.create_reg_mem(Code.MOV_R64_RM64, GPR64_REGS[b], mem))
        else:
            out.append(Instruction.create_reg_mem(Code.MOV_R32_RM32, B, mem))
    # a = initial crc (low 32 of dest, zero-extended)
    out.append(Instruction.create_reg_reg(Code.MOV_R32_RM32, A, GPR32_REGS[d]))
    for bi in range(nbytes):
        out.append(Instruction.create_reg_reg(Code.MOV_R32_RM32, C, B))
        out.append(Instruction.create_reg_i32(Code.AND_RM32_IMM32, C, 0xFF))
        out.append(Instruction.create_reg_reg(Code.XOR_RM32_R32, A, C))
        if bi != nbytes - 1:
            if is64:
                out.append(Instruction.create_reg_u32(Code.SHR_RM64_IMM8, GPR64_REGS[b], 8))
            else:
                out.append(Instruction.create_reg_u32(Code.SHR_RM32_IMM8, B, 8))
        for _ in range(8):
            out.append(Instruction.create_reg_reg(Code.MOV_R32_RM32, C, A))
            out.append(Instruction.create_reg_i32(Code.AND_RM32_IMM32, C, 1))
            out.append(Instruction.create_reg(Code.NEG_RM32, C))
            out.append(Instruction.create_reg_i32(Code.AND_RM32_IMM32, C, -0x7D09C488))
            out.append(Instruction.create_reg_u32(Code.SHR_RM32_IMM8, A, 1))
            out.append(Instruction.create_reg_reg(Code.XOR_RM32_R32, A, C))
    # result: zero-extended 32-bit into d
    if d != a:
        out.append(Instruction.create_reg_reg(Code.MOV_R32_RM32, GPR32_REGS[d], A))
    if d != c:
        out.append(_restore_gpr(2, c))
    if d != b:
        out.append(_restore_gpr(1, b))
    if d != a:
        out.append(_restore_gpr(0, a))
    out.append(Instruction.create(Code.POPFQ))
    return out


# ---------------------------------------------------------------------------
#  PCMPESTRI / PCMPESTRM helper (SSE4.2 string compare, scalar emulation)
# ---------------------------------------------------------------------------
class _Asm:
    def __init__(self):
        self.items = []
        self.next = 1 << 60

    def label(self):
        v = self.next
        self.next += 1
        return v

    def emit(self, ins, label=None):
        if label is not None:
            ins.ip = label
        self.items.append(ins)

    def jmp(self, code, label):
        self.items.append(Instruction.create_branch(code, label))


_PCMP_FRAME = dict(A=0, B=16, RCX=32, RDX=40, RAX=48, R15=56, R14=64, R13=72, R12=80,
                   R11=88, R10=96, R9=104, R8=112, RDI=120, RSI=128, RBP=136, RBX=144)


def _pcmp_helper_bytes(is_mask: bool) -> bytes:
    """Assemble the scalar PCMPESTRI/PCMPESTRM helper.  Inputs: XMM14 = xmm1 data,
    XMM15 = xmm2 data, R11D = imm8, EAX/EDX = lengths.  Outputs: ESTRI -> ECX (index,
    zero-extended), ESTRM -> XMM0 (bit mask); flags exact.  All other registers kept."""
    from iced_x86 import BlockEncoder

    F = _PCMP_FRAME
    a = _Asm()
    R32 = {n: getattr(Register, n) for n in
           ('EAX', 'EBX', 'ECX', 'EDX', 'ESI', 'EDI', 'EBP', 'R8D', 'R9D', 'R10D', 'R11D', 'R12D', 'R13D', 'R14D', 'R15D')}

    def push(reg):
        a.emit(Instruction.create_reg(Code.PUSH_R64, reg))

    def pop(reg):
        a.emit(Instruction.create_reg(Code.POP_R64, reg))

    def mov32(d, s):
        a.emit(Instruction.create_reg_reg(Code.MOV_R32_RM32, R32[d], R32[s]))

    def mov32i(d, v):
        a.emit(Instruction.create_reg_i32(Code.MOV_R32_IMM32, R32[d], v))

    def ld(d, off):
        a.emit(Instruction.create_reg_mem(Code.MOV_R32_RM32, R32[d], MemoryOperand(Register.RSP, Register.NONE, 1, off, 8, False, Register.NONE)))

    def st(off, s):
        a.emit(Instruction.create_mem_reg(Code.MOV_RM32_R32, MemoryOperand(Register.RSP, Register.NONE, 1, off, 8, False, Register.NONE), R32[s]))

    def ld64(dreg, off):
        a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, dreg, MemoryOperand(Register.RSP, Register.NONE, 1, off, 8, False, Register.NONE)))

    def alu(code, d, s):
        a.emit(Instruction.create_reg_reg(code, R32[d], R32[s]))

    def alui(code, d, imm):
        a.emit(Instruction.create_reg_i32(code, R32[d], imm))

    # prologue: save all GPRs (frame layout in _PCMP_FRAME)
    for reg in (Register.RBX, Register.RBP, Register.RSI, Register.RDI, Register.R8, Register.R9,
                Register.R10, Register.R11, Register.R12, Register.R13, Register.R14, Register.R15,
                Register.RAX, Register.RDX, Register.RCX):
        push(reg)
    a.emit(Instruction.create_reg_i32(Code.SUB_RM64_IMM8, Register.RSP, 32))
    a.emit(Instruction.create_mem_reg(Code.MOVDQU_XMMM128_XMM, MemoryOperand(Register.RSP, Register.NONE, 1, 0, 8, False, Register.NONE), Register.XMM14))
    a.emit(Instruction.create_mem_reg(Code.MOVDQU_XMMM128_XMM, MemoryOperand(Register.RSP, Register.NONE, 1, 16, 8, False, Register.NONE), Register.XMM15))

    # imm -> r12d; raw lengths -> r10d (eax), r11d (edx)
    mov32('R12D', 'R11D')
    mov32('R10D', 'EAX')
    mov32('R11D', 'EDX')
    # abs32(r10d), abs32(r11d) using eax/edx
    for raw in ('R10D', 'R11D'):
        mov32('EAX', raw)
        a.emit(Instruction.create(Code.CDQ))
        alu(Code.XOR_RM32_R32, 'EAX', 'EDX')
        alu(Code.SUB_RM32_R32, 'EAX', 'EDX')
        mov32(raw, 'EAX')

    # n (ebx) and esz (esi) from imm bit0: bytes -> n=16, esz=1; words -> n=8, esz=2
    mov32i('EBX', 8)
    mov32i('ESI', 2)
    a.emit(Instruction.create_reg_i32(Code.TEST_RM32_IMM32, R32['R12D'], 1))
    lbl_words = a.label()
    a.jmp(Code.JNE_REL32_64, lbl_words)
    mov32i('EBX', 16)
    mov32i('ESI', 1)
    a.emit(Instruction.create(Code.NOPD), lbl_words)
    # la = min(abs_eax, n) -> r8d ; lb = min(abs_edx, n) -> r9d
    mov32('R8D', 'R10D')
    a.emit(Instruction.create_reg_reg(Code.CMP_RM32_R32, R32['R8D'], R32['EBX']))
    l1 = a.label()
    a.jmp(Code.JBE_REL32_64, l1)
    mov32('R8D', 'EBX')
    a.emit(Instruction.create(Code.NOPD), l1)
    mov32('R9D', 'R11D')
    a.emit(Instruction.create_reg_reg(Code.CMP_RM32_R32, R32['R9D'], R32['EBX']))
    l2 = a.label()
    a.jmp(Code.JBE_REL32_64, l2)
    mov32('R9D', 'EBX')
    a.emit(Instruction.create(Code.NOPD), l2)

    # element mask in edi: 0xFF bytes / 0xFFFF words
    mov32i('EDI', 0xFF)
    a.emit(Instruction.create_reg_i32(Code.CMP_RM32_IMM8, R32['ESI'], 1))
    l3 = a.label()
    a.jmp(Code.JE_REL32_64, l3)
    mov32i('EDI', 0xFFFF)
    a.emit(Instruction.create(Code.NOPD), l3)

    # result bits r13d = 0; j = ebp = 0
    alu(Code.XOR_RM32_R32, 'R13D', 'R13D')

    after = a.label()
    any_lbl = a.label()
    ord_lbl = a.label()
    # if agg == 0 -> any ; if agg == 3 -> ordered ; else -> after (no bits)
    mov32('EAX', 'R12D')
    a.emit(Instruction.create_reg_u32(Code.SHR_RM32_IMM8, R32['EAX'], 2))
    alui(Code.AND_RM32_IMM32, 'EAX', 3)
    a.emit(Instruction.create_reg_i32(Code.CMP_RM32_IMM8, R32['EAX'], 0))
    a.jmp(Code.JE_REL32_64, any_lbl)
    a.emit(Instruction.create_reg_i32(Code.CMP_RM32_IMM8, R32['EAX'], 3))
    a.jmp(Code.JE_REL32_64, ord_lbl)
    a.jmp(Code.JMP_REL32_64, after)

    # ---------------- equal any ----------------
    a.emit(Instruction.create(Code.NOPD), any_lbl)
    alu(Code.XOR_RM32_R32, 'EBP', 'EBP')
    any_loop = a.label()
    any_next = a.label()
    any_match = a.label()
    any_iloop = a.label()
    a.emit(Instruction.create(Code.NOPD), any_loop)
    a.emit(Instruction.create_reg_reg(Code.CMP_RM32_R32, R32['EBP'], R32['R9D']))
    a.jmp(Code.JAE_REL32_64, any_next)          # j >= lb -> no match
    # load B[j] -> r14d
    mov32('EAX', 'EBP')
    a.emit(Instruction.create_reg_reg(Code.IMUL_R32_RM32, R32['EAX'], R32['ESI']))
    a.emit(Instruction.create_reg_mem(Code.MOVZX_R32_RM16, R32['R14D'], MemoryOperand(Register.RSP, Register.RAX, 1, F['B'], 8, False, Register.NONE)))  # base rsp + index rax
    alu(Code.AND_RM32_R32, 'R14D', 'EDI')
    alu(Code.XOR_RM32_R32, 'R15D', 'R15D')
    a.emit(Instruction.create(Code.NOPD), any_iloop)
    a.emit(Instruction.create_reg_reg(Code.CMP_RM32_R32, R32['R15D'], R32['R8D']))
    a.jmp(Code.JAE_REL32_64, any_next)          # i >= la -> no match
    mov32('EAX', 'R15D')
    a.emit(Instruction.create_reg_reg(Code.IMUL_R32_RM32, R32['EAX'], R32['ESI']))
    a.emit(Instruction.create_reg_mem(Code.MOVZX_R32_RM16, R32['ECX'], MemoryOperand(Register.RSP, Register.RAX, 1, F['A'], 8, False, Register.NONE)))
    alu(Code.AND_RM32_R32, 'ECX', 'EDI')
    a.emit(Instruction.create_reg_reg(Code.CMP_RM32_R32, R32['ECX'], R32['R14D']))
    a.jmp(Code.JE_REL32_64, any_match)
    a.emit(Instruction.create_reg_i32(Code.ADD_RM32_IMM8, R32['R15D'], 1))
    a.jmp(Code.JMP_REL32_64, any_iloop)
    a.emit(Instruction.create_reg_reg(Code.BTS_RM32_R32, R32['R13D'], R32['EBP']), any_match)
    a.emit(Instruction.create(Code.NOPD), any_next)
    a.emit(Instruction.create_reg_i32(Code.ADD_RM32_IMM8, R32['EBP'], 1))
    a.emit(Instruction.create_reg_reg(Code.CMP_RM32_R32, R32['EBP'], R32['EBX']))
    a.jmp(Code.JB_REL32_64, any_loop)
    a.jmp(Code.JMP_REL32_64, after)

    # ---------------- equal ordered ----------------
    a.emit(Instruction.create(Code.NOPD), ord_lbl)
    alu(Code.XOR_RM32_R32, 'EBP', 'EBP')
    ord_loop = a.label()
    ord_inext = a.label()
    ord_fail = a.label()
    ord_done = a.label()
    ord_next = a.label()
    a.emit(Instruction.create(Code.NOPD), ord_loop)
    mov32i('R14D', 1)                            # ok = 1
    alu(Code.XOR_RM32_R32, 'R15D', 'R15D')       # i = 0
    a.emit(Instruction.create(Code.NOPD), ord_inext)
    a.emit(Instruction.create_reg_reg(Code.CMP_RM32_R32, R32['R15D'], R32['R8D']))
    a.jmp(Code.JAE_REL32_64, ord_done)          # i >= la -> ok
    mov32('EAX', 'EBP')
    alu(Code.ADD_RM32_R32, 'EAX', 'R15D')       # k = j + i
    a.emit(Instruction.create_reg_reg(Code.CMP_RM32_R32, R32['EAX'], R32['EBX']))
    a.jmp(Code.JAE_REL32_64, ord_done)          # k >= n -> break, ok
    a.emit(Instruction.create_reg_reg(Code.CMP_RM32_R32, R32['EAX'], R32['R9D']))
    a.jmp(Code.JAE_REL32_64, ord_fail)          # k >= lb -> fail
    # A[i] -> edx
    mov32('ECX', 'R15D')
    a.emit(Instruction.create_reg_reg(Code.IMUL_R32_RM32, R32['ECX'], R32['ESI']))
    a.emit(Instruction.create_reg_mem(Code.MOVZX_R32_RM16, R32['EDX'], MemoryOperand(Register.RSP, Register.RCX, 1, F['A'], 8, False, Register.NONE)))
    alu(Code.AND_RM32_R32, 'EDX', 'EDI')
    # B[k] -> ecx
    a.emit(Instruction.create_reg_reg(Code.IMUL_R32_RM32, R32['EAX'], R32['ESI']))
    a.emit(Instruction.create_reg_mem(Code.MOVZX_R32_RM16, R32['ECX'], MemoryOperand(Register.RSP, Register.RAX, 1, F['B'], 8, False, Register.NONE)))
    alu(Code.AND_RM32_R32, 'ECX', 'EDI')
    a.emit(Instruction.create_reg_reg(Code.CMP_RM32_R32, R32['EDX'], R32['ECX']))
    a.jmp(Code.JNE_REL32_64, ord_fail)
    a.emit(Instruction.create_reg_i32(Code.ADD_RM32_IMM8, R32['R15D'], 1))
    a.jmp(Code.JMP_REL32_64, ord_inext)
    a.emit(Instruction.create_reg_i32(Code.XOR_RM32_IMM32, R32['R14D'], 0), ord_fail)  # ok = 0 (xor r,0 doesn't clear; replace below)
    # fix: use MOV R14D, 0
    a.items.pop()
    a.emit(Instruction.create_reg_i32(Code.MOV_R32_IMM32, R32['R14D'], 0), ord_fail)
    a.emit(Instruction.create(Code.NOPD), ord_done)
    a.emit(Instruction.create_reg_reg(Code.TEST_RM32_R32, R32['R14D'], R32['R14D']))
    a.jmp(Code.JE_REL32_64, ord_next)
    a.emit(Instruction.create_reg_reg(Code.BTS_RM32_R32, R32['R13D'], R32['EBP']))
    a.emit(Instruction.create(Code.NOPD), ord_next)
    a.emit(Instruction.create_reg_i32(Code.ADD_RM32_IMM8, R32['EBP'], 1))
    a.emit(Instruction.create_reg_reg(Code.CMP_RM32_R32, R32['EBP'], R32['EBX']))
    a.jmp(Code.JB_REL32_64, ord_loop)

    # ---------------- output + flags ----------------
    a.emit(Instruction.create(Code.NOPD), after)
    if is_mask:
        mov32('EAX', 'R13D')
        a.emit(Instruction.create_reg_reg(Code.MOVQ_XMM_RM64, Register.XMM0, Register.RAX))
    else:
        # ECX = index or n; bit6 of imm selects MSB index
        is_zero = a.label()
        have_idx = a.label()
        a.emit(Instruction.create_reg_reg(Code.TEST_RM32_R32, R32['R13D'], R32['R13D']))
        a.jmp(Code.JE_REL32_64, is_zero)
        mov32('ECX', 'R13D')
        # test bit6 in imm (r12d)
        use_bsr = a.label()
        a.emit(Instruction.create_reg_i32(Code.TEST_RM32_IMM32, R32['R12D'], 0x40))
        a.jmp(Code.JNE_REL32_64, use_bsr)
        a.emit(Instruction.create_reg_reg(Code.BSF_R32_RM32, R32['ECX'], R32['ECX']))
        a.jmp(Code.JMP_REL32_64, have_idx)
        a.emit(Instruction.create_reg_reg(Code.BSR_R32_RM32, R32['ECX'], R32['ECX']), use_bsr)
        a.jmp(Code.JMP_REL32_64, have_idx)
        a.emit(Instruction.create_reg_reg(Code.MOV_R32_RM32, R32['ECX'], R32['EBX']), is_zero)
        a.emit(Instruction.create(Code.NOPD), have_idx)

    # flags value in r14d
    alu(Code.XOR_RM32_R32, 'R14D', 'R14D')
    no_cf = a.label()
    a.emit(Instruction.create_reg_reg(Code.TEST_RM32_R32, R32['R13D'], R32['R13D']))
    a.jmp(Code.JE_REL32_64, no_cf)
    alui(Code.OR_RM32_IMM32, 'R14D', 1)
    a.emit(Instruction.create(Code.NOPD), no_cf)
    no_of = a.label()
    a.emit(Instruction.create_reg_i32(Code.TEST_RM32_IMM32, R32['R13D'], 1))
    a.jmp(Code.JE_REL32_64, no_of)
    alui(Code.OR_RM32_IMM32, 'R14D', 0x800)
    a.emit(Instruction.create(Code.NOPD), no_of)
    no_zf = a.label()
    a.emit(Instruction.create_reg_reg(Code.CMP_RM32_R32, R32['R11D'], R32['EBX']))
    a.jmp(Code.JAE_REL32_64, no_zf)
    alui(Code.OR_RM32_IMM32, 'R14D', 0x40)
    a.emit(Instruction.create(Code.NOPD), no_zf)
    no_sf = a.label()
    a.emit(Instruction.create_reg_reg(Code.CMP_RM32_R32, R32['R10D'], R32['EBX']))
    a.jmp(Code.JAE_REL32_64, no_sf)
    alui(Code.OR_RM32_IMM32, 'R14D', 0x80)
    a.emit(Instruction.create(Code.NOPD), no_sf)
    # write flags: pushfq; pop rax; and eax, ~0x8D5; or eax, r14d; push rax; popfq
    a.emit(Instruction.create(Code.PUSHFQ))
    pop(Register.RAX)
    alui(Code.AND_RM32_IMM32, 'EAX', -0x8D5)
    alu(Code.OR_RM32_R32, 'EAX', 'R14D')
    push(Register.RAX)
    a.emit(Instruction.create(Code.POPFQ))

    # restore GPRs (skip RCX for ESTRI since it holds the result)
    a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.RBX, MemoryOperand(Register.RSP, Register.NONE, 1, F['RBX'], 8, False, Register.NONE)))
    a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.RBP, MemoryOperand(Register.RSP, Register.NONE, 1, F['RBP'], 8, False, Register.NONE)))
    a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.RSI, MemoryOperand(Register.RSP, Register.NONE, 1, F['RSI'], 8, False, Register.NONE)))
    a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.RDI, MemoryOperand(Register.RSP, Register.NONE, 1, F['RDI'], 8, False, Register.NONE)))
    a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.R8, MemoryOperand(Register.RSP, Register.NONE, 1, F['R8'], 8, False, Register.NONE)))
    a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.R9, MemoryOperand(Register.RSP, Register.NONE, 1, F['R9'], 8, False, Register.NONE)))
    a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.R10, MemoryOperand(Register.RSP, Register.NONE, 1, F['R10'], 8, False, Register.NONE)))
    a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.R11, MemoryOperand(Register.RSP, Register.NONE, 1, F['R11'], 8, False, Register.NONE)))
    a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.R12, MemoryOperand(Register.RSP, Register.NONE, 1, F['R12'], 8, False, Register.NONE)))
    a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.R13, MemoryOperand(Register.RSP, Register.NONE, 1, F['R13'], 8, False, Register.NONE)))
    a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.R14, MemoryOperand(Register.RSP, Register.NONE, 1, F['R14'], 8, False, Register.NONE)))
    a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.R15, MemoryOperand(Register.RSP, Register.NONE, 1, F['R15'], 8, False, Register.NONE)))
    a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.RAX, MemoryOperand(Register.RSP, Register.NONE, 1, F['RAX'], 8, False, Register.NONE)))
    a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.RDX, MemoryOperand(Register.RSP, Register.NONE, 1, F['RDX'], 8, False, Register.NONE)))
    if is_mask:
        a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.RCX, MemoryOperand(Register.RSP, Register.NONE, 1, F['RCX'], 8, False, Register.NONE)))
    # LEA does not touch EFLAGS (the result flags must survive the stack cleanup)
    a.emit(Instruction.create_reg_mem(Code.LEA_R64_M, Register.RSP, MemoryOperand(Register.RSP, Register.NONE, 1, 32 + 120, 8, False, Register.NONE)))
    a.emit(Instruction.create(Code.RETNQ))

    be = BlockEncoder(64)
    be.add_many(a.items)
    return be.encode(0)


def _rip_mem(head_target: int) -> MemoryOperand:
    """RIP-relative memory operand whose target is at `head_target` (offset from .ivb start).
    Helpers are encoded with ip = their absolute head offset, so the relative
    displacement stays right wherever the section lands."""
    return MemoryOperand(Register.RIP, Register.NONE, 1, head_target, 8, False, Register.NONE)


def _rsp_mem(off: int) -> MemoryOperand:
    return MemoryOperand(Register.RSP, Register.NONE, 1, off, 8, False, Register.NONE)


def _aes_round_helper_bytes(kind: str, slot_off: int) -> bytes:
    from iced_x86 import BlockEncoder
    slot_abs = HELPER_BASE + slot_off
    data_abs = HELPER_BASE + HELPER_DATA_OFF
    sbox_abs = data_abs + (D_SBOX if kind in ('enc', 'enclast') else D_ISBOX)
    mask_abs = data_abs + (D_SHIFT if kind in ('enc', 'enclast') else D_INVSHIFT)

    items = []

    def e(i):
        items.append(i)

    X = [getattr(Register, f'XMM{i}') for i in range(7)]
    e(Instruction.create(Code.PUSHFQ))
    for r in (Register.RAX, Register.RCX, Register.RDX):
        e(Instruction.create_reg(Code.PUSH_R64, r))
    e(Instruction.create_reg_i32(Code.SUB_RM64_IMM32, Register.RSP, 160))
    # save xmm0..6
    for i in range(7):
        e(Instruction.create_mem_reg(Code.MOVUPS_XMMM128_XMM, _rsp_mem(16 * i), X[i]))
    # key -> [rsp+112]
    e(Instruction.create_mem_reg(Code.MOVUPS_XMMM128_XMM, _rsp_mem(112), Register.XMM15))
    # state -> xmm0, ShiftRows
    e(Instruction.create_reg_reg(Code.MOVUPS_XMM_XMMM128, X[0], Register.XMM14))
    e(Instruction.create_reg_mem(Code.PSHUFB_XMM_XMMM128, X[0], _rip_mem(mask_abs)))
    # store state + SubBytes via scalar table lookups
    e(Instruction.create_mem_reg(Code.MOVUPS_XMMM128_XMM, _rsp_mem(128), X[0]))
    e(Instruction.create_reg_mem(Code.LEA_R64_M, Register.RDX, _rip_mem(sbox_abs)))
    for i in range(16):
        e(Instruction.create_reg_mem(Code.MOVZX_R32_RM8, Register.EAX, _rsp_mem(128 + i)))
        e(Instruction.create_reg_mem(Code.MOVZX_R32_RM8, Register.ECX,
                                     MemoryOperand(Register.RDX, Register.RAX, 1, 0, 0, False, Register.NONE)))
        e(Instruction.create_mem_reg(Code.MOV_RM8_R8, _rsp_mem(128 + i), Register.CL))
    e(Instruction.create_reg_mem(Code.MOVUPS_XMM_XMMM128, X[0], _rsp_mem(128)))

    c_1b = MemoryOperand(Register.RIP, Register.NONE, 1, C_1B, 8, False, Register.NONE)
    c_rot1 = _rip_mem(C_ROT1)
    c_rot2 = _rip_mem(C_ROT2)
    c_rot3 = _rip_mem(C_ROT3)

    def movaps(d, s):
        e(Instruction.create_reg_reg(Code.MOVAPS_XMM_XMMM128, d, s))

    def pxor_rr(d, s):
        e(Instruction.create_reg_reg(Code.PXOR_XMM_XMMM128, d, s))

    def pxor_rm(d, m):
        e(Instruction.create_reg_mem(Code.PXOR_XMM_XMMM128, d, m))

    def xtime(dst, src, temp):
        movaps(dst, src)
        e(Instruction.create_reg_reg(Code.PADDB_XMM_XMMM128, dst, dst))
        pxor_rr(temp, temp)
        e(Instruction.create_reg_reg(Code.PCMPGTB_XMM_XMMM128, temp, src))
        e(Instruction.create_reg_mem(Code.PAND_XMM_XMMM128, temp, c_1b))
        pxor_rr(dst, temp)

    if kind == 'enc':
        xtime(X[2], X[0], X[6])          # x2
        movaps(X[3], X[2]); pxor_rr(X[3], X[0])   # x3
        movaps(X[1], X[2])               # acc = x2
        movaps(X[6], X[3]); e(Instruction.create_reg_mem(Code.PSHUFB_XMM_XMMM128, X[6], c_rot1)); pxor_rr(X[1], X[6])
        movaps(X[6], X[0]); e(Instruction.create_reg_mem(Code.PSHUFB_XMM_XMMM128, X[6], c_rot2)); pxor_rr(X[1], X[6])
        movaps(X[6], X[0]); e(Instruction.create_reg_mem(Code.PSHUFB_XMM_XMMM128, X[6], c_rot3)); pxor_rr(X[1], X[6])
        movaps(X[0], X[1])
    elif kind == 'dec':
        xtime(X[2], X[0], X[6])          # x2
        xtime(X[3], X[2], X[6])          # x4
        xtime(X[5], X[3], X[6])          # x8
        # acc = m14 = x8 ^ x4 ^ x2
        movaps(X[1], X[5]); pxor_rr(X[1], X[3]); pxor_rr(X[1], X[2])
        # rot1(m11) = rot1(x8 ^ x2 ^ x1)
        movaps(X[6], X[5]); pxor_rr(X[6], X[2]); pxor_rr(X[6], X[0])
        e(Instruction.create_reg_mem(Code.PSHUFB_XMM_XMMM128, X[6], c_rot1)); pxor_rr(X[1], X[6])
        # rot2(m13) = rot2(x8 ^ x4 ^ x1)
        movaps(X[6], X[5]); pxor_rr(X[6], X[3]); pxor_rr(X[6], X[0])
        e(Instruction.create_reg_mem(Code.PSHUFB_XMM_XMMM128, X[6], c_rot2)); pxor_rr(X[1], X[6])
        # rot3(m9) = rot3(x8 ^ x1)
        movaps(X[6], X[5]); pxor_rr(X[6], X[0])
        e(Instruction.create_reg_mem(Code.PSHUFB_XMM_XMMM128, X[6], c_rot3)); pxor_rr(X[1], X[6])
        movaps(X[0], X[1])
    # xor key (load through movups: the stack slot need not be 16-byte aligned)
    e(Instruction.create_reg_mem(Code.MOVUPS_XMM_XMMM128, X[1], _rsp_mem(112)))
    pxor_rr(X[0], X[1])
    e(Instruction.create_reg_reg(Code.MOVUPS_XMM_XMMM128, Register.XMM14, X[0]))
    # restore xmm0..6
    for i in range(7):
        e(Instruction.create_reg_mem(Code.MOVUPS_XMM_XMMM128, X[i], _rsp_mem(16 * i)))
    e(Instruction.create_reg_mem(Code.LEA_R64_M, Register.RSP, _rsp_mem(160)))
    for r in (Register.RDX, Register.RCX, Register.RAX):
        e(Instruction.create_reg(Code.POP_R64, r))
    e(Instruction.create(Code.POPFQ))
    e(Instruction.create(Code.RETNQ))
    be = BlockEncoder(64)
    be.add_many(items)
    return be.encode(slot_abs)


def _aes_keygen_helper_bytes(slot_off: int) -> bytes:
    from iced_x86 import BlockEncoder
    slot_abs = HELPER_BASE + slot_off
    data_abs = HELPER_BASE + HELPER_DATA_OFF
    sbox_abs = data_abs + D_SBOX
    items = []

    def e(i):
        items.append(i)

    e(Instruction.create(Code.PUSHFQ))
    for r in (Register.RAX, Register.RCX, Register.RDX, Register.R8, Register.R11):
        e(Instruction.create_reg(Code.PUSH_R64, r))
    e(Instruction.create_reg_i32(Code.SUB_RM64_IMM32, Register.RSP, 32))
    e(Instruction.create_mem_reg(Code.MOVUPS_XMMM128_XMM, _rsp_mem(0), Register.XMM14))
    e(Instruction.create_reg_mem(Code.LEA_R64_M, Register.RDX, _rip_mem(sbox_abs)))
    for h, in_off in ((0, 4), (1, 12)):
        e(Instruction.create_reg_reg(Code.XOR_RM32_R32, Register.R8D, Register.R8D))
        for k in range(4):
            e(Instruction.create_reg_mem(Code.MOVZX_R32_RM8, Register.EAX, _rsp_mem(in_off + k)))
            e(Instruction.create_reg_mem(Code.MOVZX_R32_RM8, Register.ECX,
                                         MemoryOperand(Register.RDX, Register.RAX, 1, 0, 0, False, Register.NONE)))
            if k:
                e(Instruction.create_reg_u32(Code.SHL_RM32_IMM8, Register.ECX, 8 * k))
            e(Instruction.create_reg_reg(Code.OR_RM32_R32, Register.R8D, Register.ECX))
        e(Instruction.create_mem_reg(Code.MOV_RM32_R32, _rsp_mem(16 + 8 * h), Register.R8D))
        e(Instruction.create_reg_u32(Code.ROR_RM32_IMM8, Register.R8D, 8))
        e(Instruction.create_reg_reg(Code.XOR_RM32_R32, Register.R8D, Register.R11D))
        e(Instruction.create_mem_reg(Code.MOV_RM32_R32, _rsp_mem(16 + 8 * h + 4), Register.R8D))
    e(Instruction.create_reg_mem(Code.MOVUPS_XMM_XMMM128, Register.XMM14, _rsp_mem(16)))
    e(Instruction.create_reg_mem(Code.LEA_R64_M, Register.RSP, _rsp_mem(32)))
    for r in (Register.R11, Register.R8, Register.RDX, Register.RCX, Register.RAX):
        e(Instruction.create_reg(Code.POP_R64, r))
    e(Instruction.create(Code.POPFQ))
    e(Instruction.create(Code.RETNQ))
    be = BlockEncoder(64)
    be.add_many(items)
    return be.encode(slot_abs)


def _pclmul_helper_bytes(slot_off: int) -> bytes:
    from iced_x86 import BlockEncoder
    slot_abs = HELPER_BASE + slot_off
    a = _Asm()
    a.emit(Instruction.create(Code.PUSHFQ))
    saved = (Register.RAX, Register.RCX, Register.RDX, Register.RSI, Register.RDI, Register.R8, Register.R9,
             Register.R10, Register.R11)
    for r in saved:
        a.emit(Instruction.create_reg(Code.PUSH_R64, r))
    a.emit(Instruction.create_reg_i32(Code.SUB_RM64_IMM32, Register.RSP, 32))
    a.emit(Instruction.create_mem_reg(Code.MOVUPS_XMMM128_XMM, _rsp_mem(0), Register.XMM14))
    a.emit(Instruction.create_mem_reg(Code.MOVUPS_XMMM128_XMM, _rsp_mem(16), Register.XMM15))

    def rr(code, d, s):
        a.emit(Instruction.create_reg_reg(code, d, s))

    def ii(code, d, v):
        a.emit(Instruction.create_reg_i32(code, d, v))

    l_a_lo, l_a_done, l_b_lo, l_b_done, l_loop = (a.label() for _ in range(5))
    # select a (src1) qword: imm8[0]
    a.emit(Instruction.create_reg_i32(Code.TEST_RM32_IMM32, Register.R11D, 1))
    a.jmp(Code.JE_REL32_64, l_a_lo)
    a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.RSI, _rsp_mem(8)))
    a.jmp(Code.JMP_REL32_64, l_a_done)
    a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.RSI, _rsp_mem(0)), l_a_lo)
    a.emit(Instruction.create(Code.NOPD), l_a_done)
    # select b (src2) qword: imm8[4]
    a.emit(Instruction.create_reg_i32(Code.TEST_RM32_IMM32, Register.R11D, 0x10))
    a.jmp(Code.JE_REL32_64, l_b_lo)
    a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.RDX, _rsp_mem(24)))
    a.jmp(Code.JMP_REL32_64, l_b_done)
    a.emit(Instruction.create_reg_mem(Code.MOV_R64_RM64, Register.RDX, _rsp_mem(16)), l_b_lo)
    a.emit(Instruction.create(Code.NOPD), l_b_done)
    # 64x64 -> 128 carry-less multiply: a in (rdi:rsi), b in rdx, result in (r9:r8)
    rr(Code.XOR_RM32_R32, Register.EDI, Register.EDI)
    rr(Code.XOR_RM32_R32, Register.R8D, Register.R8D)
    rr(Code.XOR_RM32_R32, Register.R9D, Register.R9D)
    ii(Code.MOV_R32_IMM32, Register.R10D, 64)
    a.emit(Instruction.create(Code.NOPD), l_loop)
    rr(Code.MOV_R64_RM64, Register.RAX, Register.RDX)
    ii(Code.AND_RM32_IMM32, Register.EAX, 1)
    a.emit(Instruction.create_reg(Code.NEG_RM64, Register.RAX))
    rr(Code.MOV_R64_RM64, Register.RCX, Register.RSI)
    rr(Code.AND_RM64_R64, Register.RCX, Register.RAX)
    rr(Code.XOR_RM64_R64, Register.R8, Register.RCX)
    rr(Code.MOV_R64_RM64, Register.RCX, Register.RDI)
    rr(Code.AND_RM64_R64, Register.RCX, Register.RAX)
    rr(Code.XOR_RM64_R64, Register.R9, Register.RCX)
    a.emit(Instruction.create_reg_u32(Code.SHR_RM64_IMM8, Register.RDX, 1))
    a.emit(Instruction.create_reg_reg_u32(Code.SHLD_RM64_R64_IMM8, Register.RDI, Register.RSI, 1))
    a.emit(Instruction.create_reg_u32(Code.SHL_RM64_IMM8, Register.RSI, 1))
    a.emit(Instruction.create_reg(Code.DEC_RM32, Register.R10D))
    a.jmp(Code.JNE_REL32_64, l_loop)
    # result -> XMM14 (low qword r8, high qword r9)
    a.emit(Instruction.create_reg_reg(Code.MOVQ_XMM_RM64, Register.XMM14, Register.R8))
    a.emit(Instruction.create_reg_reg_u32(Code.PINSRQ_XMM_RM64_IMM8, Register.XMM14, Register.R9, 1))
    a.emit(Instruction.create_reg_i32(Code.ADD_RM64_IMM32, Register.RSP, 32))
    for r in reversed(saved):
        a.emit(Instruction.create_reg(Code.POP_R64, r))
    a.emit(Instruction.create(Code.POPFQ))
    a.emit(Instruction.create(Code.RETNQ))
    be = BlockEncoder(64)
    be.add_many(a.items)
    return be.encode(slot_abs)


_helper_cache = {}


def helper_region_bytes() -> bytes:
    """Bytes for the fixed helper area at .ivb + HELPER_BASE (helper functions and their data)."""
    if not _helper_cache:
        estri = _pcmp_helper_bytes(False)
        estrm = _pcmp_helper_bytes(True)
        region = bytearray(HELPER_SIZE)
        region[HELPER_ESTRI_OFF:HELPER_ESTRI_OFF + len(estri)] = estri
        region[HELPER_ESTRM_OFF:HELPER_ESTRM_OFF + len(estrm)] = estrm
        for kind, off, nxt in (('enc', HELPER_AES_ENC_OFF, HELPER_AES_ENCLAST_OFF),
                               ('enclast', HELPER_AES_ENCLAST_OFF, HELPER_AES_DEC_OFF),
                               ('dec', HELPER_AES_DEC_OFF, HELPER_AES_DECLAST_OFF),
                               ('declast', HELPER_AES_DECLAST_OFF, HELPER_AES_KEYGEN_OFF)):
            b = _aes_round_helper_bytes(kind, off)
            assert len(b) <= nxt - off, (kind, len(b), nxt - off)
            region[off:off + len(b)] = b
        kg = _aes_keygen_helper_bytes(HELPER_AES_KEYGEN_OFF)
        assert len(kg) <= HELPER_PCLMUL_OFF - HELPER_AES_KEYGEN_OFF, len(kg)
        region[HELPER_AES_KEYGEN_OFF:HELPER_AES_KEYGEN_OFF + len(kg)] = kg
        pc = _pclmul_helper_bytes(HELPER_PCLMUL_OFF)
        assert len(pc) <= HELPER_DATA_OFF - HELPER_PCLMUL_OFF, len(pc)
        region[HELPER_PCLMUL_OFF:HELPER_PCLMUL_OFF + len(pc)] = pc
        dbase = HELPER_DATA_OFF
        region[dbase + D_SBOX:dbase + D_SBOX + 256] = AES_SBOX
        region[dbase + D_ISBOX:dbase + D_ISBOX + 256] = AES_ISBOX
        region[dbase + D_SHIFT:dbase + D_SHIFT + 16] = AES_SHIFT_MASK
        region[dbase + D_INVSHIFT:dbase + D_INVSHIFT + 16] = AES_INV_SHIFT_MASK
        _helper_cache['region'] = bytes(region)
    return _helper_cache['region']


_PCMP_ESTRI_IMMS = {0x00, 0x01, 0x0c, 0x0d, 0x40, 0x41}  # equal any / equal ordered, bytes/words
_PCMP_ESTRM_IMMS = {0x00, 0x01, 0x0c, 0x0d}


def _lower_pcmpestr(ins: Instruction, ctx: Ctx, is_mask: bool) -> List[Instruction]:
    imm = _imm(ins, 2)
    if is_mask:
        if imm not in _PCMP_ESTRM_IMMS:
            raise NotImplementedError(f'PCMPESTRM imm8 {imm:#x} not modelled')
    else:
        if imm not in _PCMP_ESTRI_IMMS:
            raise NotImplementedError(f'PCMPESTRI imm8 {imm:#x} not modelled')
    out: List[Instruction] = [
        _save_xmm(14, 0),
        _save_xmm(15, 1),
        _save_gpr(11, 0),
    ]
    # xmm14 <- operand 0 (always an xmm register)
    r1 = _xi(ins, 0)
    if r1 == 15:
        out.append(_restore_xmm(1, 14))   # old xmm15 from TMP slot 1
    elif r1 != 14:
        out.append(_movaps_rr(14, r1))
    # xmm15 <- operand 1 (xmm reg or memory)
    if ins.op_kind(1) == OpKind.MEMORY:
        out.append(_movups_load(15, extract_mem(ins)))
    else:
        s1 = _xi(ins, 1)
        if s1 == 14:
            out.append(_restore_xmm(0, 15))
        elif s1 != 15:
            out.append(_movaps_rr(15, s1))
    out.append(Instruction.create_reg_i32(Code.MOV_R32_IMM32, Register.R11D, imm))
    target = ctx.helper_rva + (HELPER_ESTRM_OFF if is_mask else HELPER_ESTRI_OFF)
    out.append(Instruction.create_branch(Code.CALL_REL32_64, target))
    out.append(_restore_gpr(0, 11))
    out.append(_restore_xmm(1, 15))
    out.append(_restore_xmm(0, 14))
    return out


# ---------------------------------------------------------------------------
#  AES (AESENC/AESDEC/AESENCLAST/AESDECLAST/AESKEYGENASSIST) and PCLMULQDQ
# ---------------------------------------------------------------------------
def _emit_call_xmm_bin_helper(ctx: Ctx, slot_off: int, d: int, a, b, imm: Optional[int] = None,
                              zero_after: bool = False) -> List[Instruction]:
    """Call a helper taking XMM14 = a, XMM15 = b (and optionally R11D = imm8), result in XMM14,
    then write the result to XMM[d] and put every other register back."""
    out: List[Instruction] = [_save_xmm(14, 0), _save_xmm(15, 1)]
    if imm is not None:
        out.append(_save_gpr(11, 0))

    def load_x(dst: int, spec):
        kind, val = spec
        if kind == 'mem':
            return _movups_load(dst, val)
        if val == dst:
            return None
        if val == 14:
            return _restore_xmm(0, dst)
        if val == 15:
            return _restore_xmm(1, dst)
        return _movaps_rr(dst, val)

    r = load_x(14, a)
    if r is not None:
        out.append(r)
    r = load_x(15, b)
    if r is not None:
        out.append(r)
    if imm is not None:
        out.append(Instruction.create_reg_i32(Code.MOV_R32_IMM32, Register.R11D, imm))
    out.append(Instruction.create_branch(Code.CALL_REL32_64, ctx.helper_rva + slot_off))
    if d == 14:
        out.append(_restore_xmm(1, 15))
    elif d == 15:
        out.append(_movaps_rr(15, 14))
        out.append(_restore_xmm(0, 14))
    else:
        out.append(_movaps_rr(d, 14))
        out.append(_restore_xmm(1, 15))
        out.append(_restore_xmm(0, 14))
    if imm is not None:
        out.append(_restore_gpr(0, 11))
    if zero_after:
        out.extend(zero_hi(d))
    return out


def _emit_call_keygen_helper(ctx: Ctx, d: int, src, imm: int, zero_after: bool) -> List[Instruction]:
    out: List[Instruction] = [_save_xmm(14, 0), _save_gpr(11, 0)]
    kind, val = src
    if kind == 'mem':
        out.append(_movups_load(14, val))
    elif val == 14:
        pass
    elif val == 15:
        out.append(_movaps_rr(14, 15))
    else:
        out.append(_movaps_rr(14, val))
    out.append(Instruction.create_reg_i32(Code.MOV_R32_IMM32, Register.R11D, imm))
    out.append(Instruction.create_branch(Code.CALL_REL32_64, ctx.helper_rva + HELPER_AES_KEYGEN_OFF))
    if d != 14:
        out.append(_movaps_rr(d, 14))
        out.append(_restore_xmm(0, 14))
    out.append(_restore_gpr(0, 11))
    if zero_after:
        out.extend(zero_hi(d))
    return out


def _op_xmm_or_mem(ins: Instruction, i: int):
    if ins.op_kind(i) == OpKind.MEMORY:
        return ('mem', extract_mem(ins))
    return ('reg', _xi(ins, i))


def _lower_aes_legacy(ins: Instruction, ctx: Ctx, kind: str) -> List[Instruction]:
    d = _xi(ins, 0)
    src = _op_xmm_or_mem(ins, 1)
    slot = {'enc': HELPER_AES_ENC_OFF, 'enclast': HELPER_AES_ENCLAST_OFF,
            'dec': HELPER_AES_DEC_OFF, 'declast': HELPER_AES_DECLAST_OFF}[kind]
    return _emit_call_xmm_bin_helper(ctx, slot, d, ('reg', d), src)


def _lower_aes_vex(ins: Instruction, ctx: Ctx, kind: str) -> List[Instruction]:
    d = _xi(ins, 0)
    a = ('reg', _xi(ins, 1))
    b = _op_xmm_or_mem(ins, 2)
    slot = {'enc': HELPER_AES_ENC_OFF, 'enclast': HELPER_AES_ENCLAST_OFF,
            'dec': HELPER_AES_DEC_OFF, 'declast': HELPER_AES_DECLAST_OFF}[kind]
    return _emit_call_xmm_bin_helper(ctx, slot, d, a, b, zero_after=(d in ctx.tracked))


def _lower_pclmul_legacy(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    d = _xi(ins, 0)
    src = _op_xmm_or_mem(ins, 1)
    imm = _imm(ins, 2)
    return _emit_call_xmm_bin_helper(ctx, HELPER_PCLMUL_OFF, d, ('reg', d), src, imm=imm)


def _lower_pclmul_vex(ins: Instruction, ctx: Ctx) -> List[Instruction]:
    d = _xi(ins, 0)
    a = ('reg', _xi(ins, 1))
    b = _op_xmm_or_mem(ins, 2)
    imm = _imm(ins, 3)
    return _emit_call_xmm_bin_helper(ctx, HELPER_PCLMUL_OFF, d, a, b, imm=imm, zero_after=(d in ctx.tracked))


def lower_nonvex(ins: Instruction, ctx: Ctx, label_base: int = (1 << 60)):
    cname = CODE_NAMES[ins.code]
    if cname.startswith('POPCNT_'):
        return _lower_popcnt(ins, ctx), label_base
    if cname == 'XGETBV':
        return _lower_xgetbv(ins, ctx), label_base
    if cname == 'PCMPGTQ_XMM_XMMM128':
        return _lower_pcmpgtq_legacy(ins, ctx), label_base
    if cname.startswith('CRC32_'):
        return _lower_crc32(ins, ctx), label_base
    if cname.startswith('PREFETCHW'):
        return [Instruction.create(Code.NOPD)], label_base
    if cname == 'PCMPESTRI_XMM_XMMM128_IMM8':
        return _lower_pcmpestr(ins, ctx, False), label_base
    if cname == 'PCMPESTRM_XMM_XMMM128_IMM8':
        return _lower_pcmpestr(ins, ctx, True), label_base
    if cname == 'AESENC_XMM_XMMM128':
        return _lower_aes_legacy(ins, ctx, 'enc'), label_base
    if cname == 'AESENCLAST_XMM_XMMM128':
        return _lower_aes_legacy(ins, ctx, 'enclast'), label_base
    if cname == 'AESDEC_XMM_XMMM128':
        return _lower_aes_legacy(ins, ctx, 'dec'), label_base
    if cname == 'AESDECLAST_XMM_XMMM128':
        return _lower_aes_legacy(ins, ctx, 'declast'), label_base
    if cname == 'AESKEYGENASSIST_XMM_XMMM128_IMM8':
        d = _xi(ins, 0)
        return _emit_call_keygen_helper(ctx, d, _op_xmm_or_mem(ins, 1), _imm(ins, 2), False), label_base
    if cname == 'PCLMULQDQ_XMM_XMMM128_IMM8':
        return _lower_pclmul_legacy(ins, ctx), label_base
    return None, label_base
