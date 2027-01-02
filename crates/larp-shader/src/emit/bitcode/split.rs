//! Split waves: a module written for waves of 32 lanes, rewritten for a host whose waves have
//! 64 and no fewer (GCN), where a host wave holds two of the console's: lanes 0..31 are one,
//! lanes 32..63 the other. The reverse of [`super::pairs`].
//!
//! Every thread stays a thread. What a wave operation says is made to be of the thread's own
//! half: the lane index is taken modulo 32, a ballot's dword is that of the half, and reads,
//! votes and reductions are made of those. The two halves go their own ways at a branch as
//! lanes do on any host; an operation then sees the lanes that are there, of which its own
//! half's are the ones it counts.
//!
//! A descriptor index that is one for a console wave can be two for the host's, so an index
//! that may differ between the halves is marked non-uniform.
//!
//! Quad operations stay as they are: a quad is lanes 4k..4k+3 in either wave.

use std::collections::HashMap;

use super::{Attr, Bin, Module, Op, Term, Ty, V, for_each_operand, map_operands, pred};

type Why = &'static str;

const FIRST_BIT_LOW: u32 = 32;
const THREAD_ID: i64 = 93;
const THREAD_ID_IN_GROUP: i64 = 95;
const FLAT_THREAD_ID: i64 = 96;
const WAVE_LANE_INDEX: i64 = 111;
const WAVE_LANE_COUNT: i64 = 112;
const WAVE_ANY: i64 = 113;
const WAVE_ALL: i64 = 114;
const WAVE_BALLOT: i64 = 116;
const WAVE_READ_AT: i64 = 117;
const WAVE_READ_FIRST: i64 = 118;
const WAVE_ACTIVE_OP: i64 = 119;
const WAVE_ACTIVE_BIT: i64 = 120;
const WAVE_PREFIX_OP: i64 = 121;
const QUAD_READ_AT: i64 = 122;
const QUAD_OP: i64 = 123;
const HANDLE_FROM_BINDING: i64 = 217;
const HANDLE_FROM_HEAP: i64 = 218;

const NOT_KNOWN: Why = "split waves: a wave operation the split does not know";
const BALLOT_USE: Why = "split waves: a ballot read other than by its dwords";
const REDUCTION: Why = "split waves: a wave reduction the split does not make";
const MALFORMED: Why = "split waves: the module is not well formed";

/// The thread's place in its host wave, made at the start of the entry block.
struct Half {
    /// The lane in the half (0..31), and the half's first lane (0 or 32).
    lane: V,
    base: V,
    /// Whether it is the second half.
    upper: V,
}

impl Module {
    /// Rewrites the module (one written for waves of 32 lanes, see the module notes) for host
    /// waves of 64. Refused, with the module as it was, where it holds something the split
    /// cannot make.
    pub fn split_waves(&mut self) -> Result<(), Why> {
        let (rpo, _, _) = self.analyze();
        for &b in &rpo {
            for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                self.can_split(i)?;
            }
            if matches!(self.blocks[b].term, Some(Term::CondBr(c, ..)) if self.is_ballot(c)) {
                return Err(BALLOT_USE);
            }
        }
        let varying = self.varies_between_halves(&rpo);

        let (i1t, i32t) = (self.int(1), self.int(32));
        let four = self.named_struct("dx.types.fouri32", vec![i32t; 4]);
        let lane_index = self.dx_func("waveGetLaneIndex", Attr::ReadOnly, i32t, &[]);
        let ballot = self.dx_func("waveActiveBallot", Attr::NoUnwind, four, &[i1t]);
        let bits = self.dx_func("unaryBits.i32", Attr::ReadNone, i32t, &[i32t]);
        let (k0, k31, k32) = (self.i32(0), self.i32(31), self.i32(32));
        let (yes, k_lane, k_ballot) =
            (self.bool(true), self.i32(WAVE_LANE_INDEX as u32), self.i32(WAVE_BALLOT as u32));
        let k_first_bit = self.i32(FIRST_BIT_LOW);

        let mut start = Vec::new();
        let raw = self.make(&mut start, i32t, Op::Call(lane_index, vec![k_lane]));
        let half = Half {
            lane: self.make(&mut start, i32t, Op::Bin(Bin::And, raw, k31)),
            base: self.make(&mut start, i32t, Op::Bin(Bin::And, raw, k32)),
            upper: self.make(&mut start, i1t, Op::Cmp(pred::IUGE, raw, k32)),
        };

        // values read in place of an instruction's; what they are made of is never one of them
        let mut instead: HashMap<u32, V> = HashMap::new();
        for &b in &rpo {
            let body = std::mem::take(&mut self.blocks[b].body);
            let mut out = if b == rpo[0] { std::mem::take(&mut start) } else { Vec::new() };
            // the half's dword of the ballot of `bit`
            let word_of = |m: &mut Self, out: &mut Vec<u32>, bit: V| {
                let r = m.make(out, four, Op::Call(ballot, vec![k_ballot, bit]));
                let low = m.make(out, i32t, Op::Extract(r, 0));
                let high = m.make(out, i32t, Op::Extract(r, 1));
                m.make(out, i32t, Op::Select(half.upper, high, low))
            };
            for i in body {
                if let Op::Extract(r, k) = self.insts[i as usize].op
                    && self.is_ballot(r)
                {
                    let v = if k == 0 {
                        let low = self.make(&mut out, i32t, Op::Extract(r, 0));
                        let high = self.make(&mut out, i32t, Op::Extract(r, 1));
                        self.make(&mut out, i32t, Op::Select(half.upper, high, low))
                    } else {
                        k0
                    };
                    instead.insert(i, v);
                    continue;
                }
                let ty = self.insts[i as usize].ty;
                let (Some(code), Op::Call(f, args)) = (self.dx_code(i), self.insts[i as usize].op.clone()) else {
                    out.push(i);
                    continue;
                };
                let op = match code {
                    WAVE_LANE_INDEX => {
                        instead.insert(i, half.lane);
                        continue;
                    }
                    WAVE_LANE_COUNT => {
                        instead.insert(i, k32);
                        continue;
                    }
                    WAVE_ANY => {
                        let word = word_of(self, &mut out, args[1]);
                        Op::Cmp(pred::NE, word, k0)
                    }
                    WAVE_ALL => {
                        let not = self.make(&mut out, i1t, Op::Bin(Bin::Xor, args[1], yes));
                        let word = word_of(self, &mut out, not);
                        Op::Cmp(pred::EQ, word, k0)
                    }
                    WAVE_READ_AT => {
                        let within = self.make(&mut out, i32t, Op::Bin(Bin::And, args[2], k31));
                        let at = self.make(&mut out, i32t, Op::Bin(Bin::Or, within, half.base));
                        Op::Call(f, vec![args[0], args[1], at])
                    }
                    WAVE_READ_FIRST => {
                        let word = word_of(self, &mut out, yes);
                        let first = self.make(&mut out, i32t, Op::Call(bits, vec![k_first_bit, word]));
                        let at = self.make(&mut out, i32t, Op::Bin(Bin::Or, first, half.base));
                        let name = self.funcs[f as usize].name.replace("dx.op.waveReadLaneFirst", "waveReadLaneAt");
                        let read = self.dx_func(&name, Attr::NoUnwind, ty, &[ty, i32t]);
                        let k = self.i32(WAVE_READ_AT as u32);
                        Op::Call(read, vec![k, args[1], at])
                    }
                    WAVE_ACTIVE_OP | WAVE_ACTIVE_BIT => {
                        // each half's reduction, the other's lanes giving what changes nothing
                        let none = self.changes_nothing(code, &args, ty).ok_or(REDUCTION)?;
                        let mut of = |m: &mut Self, first: V, second: V| {
                            let x = m.make(&mut out, ty, Op::Select(half.upper, second, first));
                            let mut args = args.clone();
                            args[1] = x;
                            m.make(&mut out, ty, Op::Call(f, args))
                        };
                        let low = of(self, args[1], none);
                        let high = of(self, none, args[1]);
                        Op::Select(half.upper, high, low)
                    }
                    WAVE_PREFIX_OP => {
                        let none = self.changes_nothing(code, &args, ty).ok_or(REDUCTION)?;
                        // (a first-half lane has only first-half lanes before it)
                        let mine = self.make(&mut out, ty, Op::Select(half.upper, args[1], none));
                        let low = self.make(&mut out, ty, Op::Call(f, args.clone()));
                        let mut args = args.clone();
                        args[1] = mine;
                        let high = self.make(&mut out, ty, Op::Call(f, args));
                        Op::Select(half.upper, high, low)
                    }
                    HANDLE_FROM_BINDING | HANDLE_FROM_HEAP => {
                        let mut args = args;
                        let index = if code == HANDLE_FROM_HEAP { args[1] } else { args[2] };
                        if matches!(index, V::Inst(x) if varying[x as usize]) {
                            args[3] = yes;
                        }
                        Op::Call(f, args)
                    }
                    _ => {
                        out.push(i);
                        continue;
                    }
                };
                self.insts[i as usize].op = op;
                out.push(i);
            }
            self.blocks[b].body = out;
        }
        for inst in &mut self.insts {
            map_operands(&mut inst.op, |v| {
                if let V::Inst(x) = *v
                    && let Some(&n) = instead.get(&x)
                {
                    *v = n;
                }
            });
        }
        for block in &mut self.blocks {
            if let Some(Term::CondBr(V::Inst(x), ..)) = block.term
                && let Some(&n) = instead.get(&x)
                && let Some(Term::CondBr(c, ..)) = &mut block.term
            {
                *c = n;
            }
        }
        self.well_formed().map_err(|_| MALFORMED)
    }

    fn is_ballot(&self, v: V) -> bool {
        matches!(v, V::Inst(x) if self.dx_code(x) == Some(WAVE_BALLOT))
    }

    fn can_split(&self, i: u32) -> Result<(), Why> {
        let inst = &self.insts[i as usize];
        if !matches!(inst.op, Op::Extract(..)) {
            let mut ballot = false;
            for_each_operand(&inst.op, |v| ballot |= self.is_ballot(v));
            if ballot {
                return Err(BALLOT_USE);
            }
        }
        let Op::Call(_, args) = &inst.op else { return Ok(()) };
        match self.dx_code(i) {
            Some(
                WAVE_LANE_INDEX | WAVE_LANE_COUNT | WAVE_ANY | WAVE_ALL | WAVE_BALLOT | WAVE_READ_AT | WAVE_READ_FIRST
                | QUAD_READ_AT | QUAD_OP,
            ) => Ok(()),
            Some(WAVE_ACTIVE_OP | WAVE_ACTIVE_BIT | WAVE_PREFIX_OP) => {
                // only the sums, and the bitwise reductions
                match args.get(2).and_then(|&k| self.int_value(k)) {
                    Some(0) => Ok(()),
                    Some(1 | 2) if self.dx_code(i) == Some(WAVE_ACTIVE_BIT) => Ok(()),
                    _ => Err(REDUCTION),
                }
            }
            Some(110..=123 | 135 | 136) => Err(NOT_KNOWN),
            _ => Ok(()),
        }
    }

    /// The value that changes nothing in a reduction [`Self::can_split`] lets through.
    fn changes_nothing(&mut self, code: i64, args: &[V], ty: Ty) -> Option<V> {
        let and = code == WAVE_ACTIVE_BIT && self.int_value(args[2]) == Some(0);
        if ty == self.float() {
            // (-0.0 + x is x, -0.0 too)
            return Some(self.f32((-0f32).to_bits()));
        }
        (ty == self.int(32)).then(|| self.i32(if and { u32::MAX } else { 0 }))
    }

    /// Per instruction: whether its value may differ between two console waves of a group.
    /// A value joined from several paths is taken to, as is one read from memory a lane may
    /// have written.
    fn varies_between_halves(&self, rpo: &[usize]) -> Vec<bool> {
        let mut var = vec![false; self.insts.len()];
        loop {
            let mut more = false;
            for &b in rpo {
                for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                    if var[i as usize] {
                        continue;
                    }
                    let inst = &self.insts[i as usize];
                    let own = match self.dx_code(i) {
                        Some(THREAD_ID | THREAD_ID_IN_GROUP | FLAT_THREAD_ID | 110..=123 | 135 | 136) => true,
                        _ => matches!(inst.op, Op::Phi(_) | Op::Load(_)) || self.effect(i),
                    };
                    let mut v = own;
                    for_each_operand(&inst.op, |x| v |= matches!(x, V::Inst(x) if var[x as usize]));
                    if v {
                        var[i as usize] = true;
                        more = true;
                    }
                }
            }
            if !more {
                return var;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a module of one block gives each of 64 lanes, by running it: the wave operations
    /// over the lanes of `active`, everything else as arithmetic.
    fn run(m: &Module, active: u64, input: impl Fn(u32) -> u32) -> Vec<HashMap<u32, [u32; 4]>> {
        let mut vals: Vec<HashMap<u32, [u32; 4]>> = vec![HashMap::new(); 64];
        let here = |l: u32| active >> l & 1 != 0;
        for &i in &m.blocks[0].body {
            let get = |vals: &[HashMap<u32, [u32; 4]>], l: u32, v: V| match v {
                V::Inst(x) => vals[l as usize][&x],
                k => [m.int_value(k).expect("an integer") as u32, 0, 0, 0],
            };
            let one = |vals: &[HashMap<u32, [u32; 4]>], l: u32, v: V| get(vals, l, v)[0];
            let mut new = Vec::new();
            for l in (0..64).filter(|&l| here(l)) {
                let word = |v: V| {
                    let set = (0..64).filter(|&n| here(n) && one(&vals, n, v) & 1 != 0).fold(0u64, |a, n| a | 1 << n);
                    [set as u32, (set >> 32) as u32, 0, 0]
                };
                let r = match &m.insts[i as usize].op {
                    Op::Bin(op, a, b) => {
                        let (a, b) = (one(&vals, l, *a), one(&vals, l, *b));
                        [match op {
                            Bin::And => a & b,
                            Bin::Or => a | b,
                            Bin::Xor => (a ^ b) & 1,
                            Bin::Add => a.wrapping_add(b),
                            _ => unreachable!(),
                        }, 0, 0, 0]
                    }
                    Op::Cmp(p, a, b) => {
                        let (a, b) = (one(&vals, l, *a), one(&vals, l, *b));
                        [u32::from(match *p {
                            pred::EQ => a == b,
                            pred::NE => a != b,
                            pred::IUGE => a >= b,
                            _ => unreachable!(),
                        }), 0, 0, 0]
                    }
                    Op::Select(c, t, f) => get(&vals, l, if one(&vals, l, *c) & 1 != 0 { *t } else { *f }),
                    Op::Extract(r, k) => [get(&vals, l, *r)[*k as usize], 0, 0, 0],
                    Op::Call(_, args) => match m.dx_code(i).unwrap() {
                        FLAT_THREAD_ID => [input(l), 0, 0, 0],
                        WAVE_LANE_INDEX => [l, 0, 0, 0],
                        32 => [one(&vals, l, args[1]).trailing_zeros(), 0, 0, 0],
                        WAVE_BALLOT => word(args[1]),
                        WAVE_READ_AT => {
                            let at = one(&vals, l, args[2]);
                            assert!(here(at), "a read of a lane that is not there");
                            [one(&vals, at, args[1]), 0, 0, 0]
                        }
                        WAVE_ACTIVE_OP => {
                            [(0..64).filter(|&n| here(n)).map(|n| one(&vals, n, args[1])).sum(), 0, 0, 0]
                        }
                        WAVE_PREFIX_OP => [(0..l).filter(|&n| here(n)).map(|n| one(&vals, n, args[1])).sum(), 0, 0, 0],
                        code => panic!("{code}"),
                    },
                    _ => unreachable!(),
                };
                new.push((l, r));
            }
            for (l, r) in new {
                vals[l as usize].insert(i, r);
            }
        }
        vals
    }

    /// Each operation, on lanes 0..63 of a host wave of which some are elsewhere, gives a lane
    /// what a console wave of its own 32 lanes gives.
    #[test]
    fn each_half_is_a_wave_of_its_own() {
        let mut m = Module::default();
        let (i1t, i32t, i8t) = (m.int(1), m.int(32), m.int(8));
        let four = m.named_struct("dx.types.fouri32", vec![i32t; 4]);
        let b = m.new_block();
        let call = |m: &mut Module, name: &str, ret: Ty, params: &[Ty], code: i64, args: &[V]| {
            let f = m.dx_func(name, Attr::NoUnwind, ret, params);
            let mut all = vec![m.i32(code as u32)];
            all.extend_from_slice(args);
            m.call(b, V::Func(f), all)
        };
        let x = call(&mut m, "flattenedThreadIdInGroup.i32", i32t, &[], FLAT_THREAD_ID, &[]);
        let one = m.i32(1);
        let zero = m.i32(0);
        let odd = m.bin(b, Bin::And, x, one);
        let odd = m.cmp(b, pred::NE, odd, zero);
        let lane = call(&mut m, "waveGetLaneIndex", i32t, &[], WAVE_LANE_INDEX, &[]);
        let lane = m.bin(b, Bin::Add, lane, zero);
        let r = call(&mut m, "waveActiveBallot", four, &[i1t], WAVE_BALLOT, &[odd]);
        let (lo, hi) = (m.extract(b, r, 0), m.extract(b, r, 1));
        let (lo, hi) = (m.bin(b, Bin::Add, lo, zero), m.bin(b, Bin::Add, hi, zero));
        let first = call(&mut m, "waveReadLaneFirst.i32", i32t, &[i32t], WAVE_READ_FIRST, &[x]);
        let five = m.i32(5);
        let at = call(&mut m, "waveReadLaneAt.i32", i32t, &[i32t, i32t], WAVE_READ_AT, &[x, five]);
        let any = call(&mut m, "waveAnyTrue", i1t, &[i1t], WAVE_ANY, &[odd]);
        let all = call(&mut m, "waveAllTrue", i1t, &[i1t], WAVE_ALL, &[odd]);
        let sum_op = m.i8(0);
        let sum = call(&mut m, "waveActiveOp.i32", i32t, &[i32t, i8t, i8t], WAVE_ACTIVE_OP, &[x, sum_op, sum_op]);
        let before = call(&mut m, "wavePrefixOp.i32", i32t, &[i32t, i8t, i8t], WAVE_PREFIX_OP, &[x, sum_op, sum_op]);
        m.terminate(b, Term::Ret);
        m.split_waves().expect("splits");

        // the halves differ in the lanes that are there and in what they hold
        let active = 0x0000_FFF0_F0F0_F0E0u64 | 1 << 37;
        let input = |l: u32| if l < 32 { 100 + l } else { 1001 + 2 * (l - 32) };
        let vals = run(&m, active, input);
        for l in (0..64u32).filter(|&l| active >> l & 1 != 0) {
            let base = l & 32;
            let mates: Vec<u32> = (base..base + 32).filter(|&n| active >> n & 1 != 0).collect();
            let want = |v: V| {
                let V::Inst(i) = v else { unreachable!() };
                vals[l as usize][&i][0]
            };
            let odds = mates.iter().filter(|&&n| input(n) & 1 != 0).fold(0u32, |a, n| a | 1 << (n - base));
            assert_eq!(want(lane), l - base, "lane {l}");
            assert_eq!((want(lo), want(hi)), (odds, 0), "lane {l}");
            assert_eq!(want(first), input(mates[0]), "lane {l}");
            assert_eq!(want(at), input(base + 5), "lane {l}");
            assert_eq!(want(any), u32::from(odds != 0), "lane {l}");
            assert_eq!(want(all), u32::from(mates.iter().all(|&n| input(n) & 1 != 0)), "lane {l}");
            assert_eq!(want(sum), mates.iter().map(|&n| input(n)).sum::<u32>(), "lane {l}");
            assert_eq!(want(before), mates.iter().filter(|&&n| n < l).map(|&n| input(n)).sum::<u32>(), "lane {l}");
        }
    }

    /// A heap index the halves agree on keeps its flag; one of a first-lane read is marked.
    #[test]
    fn an_index_of_one_half_is_marked_non_uniform() {
        let mut m = Module::default();
        let (i1t, i32t) = (m.int(1), m.int(32));
        let b = m.new_block();
        let group = m.dx_func("groupId.i32", Attr::ReadNone, i32t, &[i32t]);
        let first = m.dx_func("waveReadLaneFirst.i32", Attr::NoUnwind, i32t, &[i32t]);
        let heap = m.dx_func("createHandleFromHeap", Attr::ReadNone, i32t, &[i32t, i1t, i1t]);
        let (k94, k0, k118, k218, no) = (m.i32(94), m.i32(0), m.i32(118), m.i32(218), m.bool(false));
        let same = m.call(b, V::Func(group), vec![k94, k0]);
        let own = m.call(b, V::Func(first), vec![k118, same]);
        let handles = [same, own].map(|i| m.call(b, V::Func(heap), vec![k218, i, no, no]));
        m.terminate(b, Term::Ret);
        m.split_waves().expect("splits");
        let flags = handles.map(|h| {
            let V::Inst(i) = h else { unreachable!() };
            let Op::Call(_, args) = &m.insts[i as usize].op else { unreachable!() };
            m.int_value(args[3]) != Some(0)
        });
        assert_eq!(flags, [false, true]);
    }

    /// What the split cannot make leaves the module as it was.
    #[test]
    fn a_reduction_it_does_not_make_is_refused() {
        let mut m = Module::default();
        let (i32t, i8t) = (m.int(32), m.int(8));
        let b = m.new_block();
        let f = m.dx_func("waveActiveOp.i32", Attr::NoUnwind, i32t, &[i32t, i8t, i8t]);
        let (k, x, min, sign) = (m.i32(119), m.i32(7), m.i8(2), m.i8(0));
        m.call(b, V::Func(f), vec![k, x, min, sign]);
        m.terminate(b, Term::Ret);
        let before = m.insts.len();
        assert_eq!(m.split_waves(), Err(REDUCTION));
        assert_eq!((m.insts.len(), m.blocks[b].body.len()), (before, 1));
    }
}
