// The game's materials carry their own compiled Direct3D 9 programs (vs_3_0 and ps_3_0). This
// reads that bytecode and rewrites it as WGSL, so a zone is drawn by the same programs the client
// runs.
//
// Token format (d3d9types.h, "Direct3D Shader Codes"): a version token, then instructions. An
// instruction token holds the opcode in bits 0-15 and its length in bits 24-27. A parameter token
// holds the register number in bits 0-10 and its type in bits 28-30 and 11-12; a destination adds
// a write mask (16-19) and modifiers (20-23), a source a swizzle (16-23) and a modifier (24-27).
// A comment block tagged 'CTAB' names the constants the program reads.

use super::Bytes;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};

const MAX_INSTRUCTIONS: usize = 8192;
const MAX_CONSTANTS: usize = 512;

// Register types.
const TEMP: u8 = 0;
const INPUT: u8 = 1;
const CONST: u8 = 2;
const ADDR: u8 = 3;
const RAST_OUT: u8 = 4;
const ATTR_OUT: u8 = 5;
const OUTPUT: u8 = 6;
const COLOR_OUT: u8 = 8;
const DEPTH_OUT: u8 = 9;
const SAMPLER: u8 = 10;
const CONST_BOOL: u8 = 14;
const LOOP: u8 = 15;
const MISC: u8 = 17;

// Declaration usages (D3DDECLUSAGE).
pub const POSITION: u8 = 0;
pub const BLEND_INDICES: u8 = 2;
pub const NORMAL: u8 = 3;
pub const TEXCOORD: u8 = 5;
pub const COLOR: u8 = 10;

// What the engine sets each frame, by the name the programs know it by, and how many registers
// each takes. A few of these are also material settings in the files; the engine's value wins,
// as it does in the client.
pub const FRAME: &[(&str, usize)] = &[
    ("worldMatrix", 4),
    ("worldITMatrix", 4),
    ("worldViewProjMatrix", 4),
    ("worldViewMatrix", 4),
    ("viewITMatrix", 4),
    ("PointLightColors", 2),
    ("PointLightParams", 2),
    ("PointLightPositions", 2),
    ("DirLightColors", 2),
    ("DirLightDirections", 2),
    ("shadowOffset0", 4),
    ("ambientLightColor", 1),
    ("latitudeParam", 1),
    ("shadowColor", 1),
    ("shadowFadeParam", 1),
    ("shadowProjMatrix0", 1),
    ("shadowProjMatrix1", 1),
    ("shadowProjMatrix2", 1),
    ("shadowProjMatrix3", 1),
    ("fogParam", 1),
    ("fogColor", 1),
    ("pixelClippingDistance", 1),
    ("EnableShadowFlag", 1),
    ("glareLdrScale", 1),
];

pub fn frame_len() -> usize {
    FRAME.iter().map(|(_, n)| n).sum()
}

pub fn frame_slot(name: &str) -> Option<usize> {
    let mut at = 0;
    for (n, len) in FRAME {
        if *n == name {
            return Some(at);
        }
        at += len;
    }
    None
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Set {
    Bool,
    Int,
    Float,
    Sampler,
}

#[derive(Clone, Debug)]
struct Constant {
    name: String,
    set: Set,
    index: u16,
    count: u16,
}

#[derive(Clone, Copy, Debug)]
struct Reg {
    ty: u8,
    num: u16,
    // Relative addressing: the register type and component that is added to `num`.
    rel: Option<(u8, u8)>,
}

#[derive(Clone, Copy, Debug)]
struct Dst {
    reg: Reg,
    mask: u8,
    saturate: bool,
}

#[derive(Clone, Copy, Debug)]
struct Src {
    reg: Reg,
    swizzle: u8,
    modifier: u8,
}

#[derive(Clone, Debug)]
enum Ins {
    Dcl {
        usage: u8,
        index: u8,
        cube: bool,
        reg: Reg,
    },
    Def(u16, [f32; 4]),
    DefInt(u16, [i32; 4]),
    Op {
        op: u16,
        control: u8,
        dst: Option<Dst>,
        src: Vec<Src>,
    },
}

#[derive(Clone, Debug)]
pub struct Program {
    vertex: bool,
    ins: Vec<Ins>,
    constants: Vec<Constant>,
    // Two materials with the same code share one compiled program.
    pub hash: u64,
}

fn reg(b: Bytes, at: &mut usize, end: usize) -> Option<(u32, Reg)> {
    let token = b.u32(*at)?;
    *at += 4;
    let mut r = Reg {
        ty: (((token >> 28) & 7) | (((token >> 11) & 3) << 3)) as u8,
        num: (token & 0x7ff) as u16,
        rel: None,
    };
    if token & 0x2000 != 0 && *at < end {
        let rel = b.u32(*at)?;
        *at += 4;
        let ty = (((rel >> 28) & 7) | (((rel >> 11) & 3) << 3)) as u8;
        r.rel = Some((ty, ((rel >> 16) & 3) as u8));
    }
    Some((token, r))
}

fn constant_table(b: Bytes, base: usize, len: usize) -> Option<Vec<Constant>> {
    let count = (b.u32(base + 12)? as usize).min(MAX_CONSTANTS);
    let info = base.checked_add(b.u32(base + 16)? as usize)?;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let e = info + i * 20;
        if e + 20 > base + len + 8 {
            break;
        }
        let set = match b.u16(e + 4)? {
            0 => Set::Bool,
            1 => Set::Int,
            2 => Set::Float,
            _ => Set::Sampler,
        };
        out.push(Constant {
            name: b.text(base.checked_add(b.u32(e)? as usize)?, 64)?,
            set,
            index: b.u16(e + 6)?,
            count: b.u16(e + 8)?,
        });
    }
    Some(out)
}

const NO_DST: &[u16] = &[
    0, 25, 26, 27, 28, 29, 30, 38, 39, 40, 41, 42, 43, 44, 45, 65,
];

// Reads one program that starts at `at`. Returns it and its length in bytes.
fn parse(b: Bytes, start: usize, limit: usize) -> Option<(Program, usize)> {
    let version = b.u32(start)?;
    let vertex = match version >> 16 {
        0xfffe => true,
        0xffff => false,
        _ => return None,
    };
    if (version >> 8) & 0xff != 3 {
        return None;
    }
    let end = limit.min(b.len());
    let mut at = start + 4;
    let mut ins = Vec::new();
    let mut constants = Vec::new();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    vertex.hash(&mut hasher);
    loop {
        let token = b.u32(at).filter(|_| at + 4 <= end)?;
        let op = (token & 0xffff) as u16;
        if op == 0xffff {
            at += 4;
            break;
        }
        if op == 0xfffe {
            let len = ((token >> 16) & 0x7fff) as usize * 4;
            if b.u32(at + 4) == Some(0x4241_5443) {
                constants = constant_table(b, at + 8, len.saturating_sub(4)).unwrap_or_default();
            }
            at = at.checked_add(4 + len)?;
            continue;
        }
        let len = ((token >> 24) & 0xf) as usize * 4;
        let stop = at.checked_add(4 + len).filter(|&s| s <= end)?;
        b.slice(at, 4 + len)?.hash(&mut hasher);
        let mut p = at + 4;
        let control = ((token >> 16) & 0xff) as u8;
        ins.push(match op {
            31 => {
                let d = b.u32(p)?;
                p += 4;
                let (_, r) = reg(b, &mut p, stop)?;
                Ins::Dcl {
                    usage: (d & 0x1f) as u8,
                    index: ((d >> 16) & 0xf) as u8,
                    cube: (d >> 27) & 0xf == 3,
                    reg: r,
                }
            }
            81 => {
                let (_, r) = reg(b, &mut p, stop)?;
                let v = [b.f32(p)?, b.f32(p + 4)?, b.f32(p + 8)?, b.f32(p + 12)?];
                Ins::Def(r.num, v)
            }
            48 => {
                let (_, r) = reg(b, &mut p, stop)?;
                let word = |k: usize| b.u32(p + k * 4).map(|w| w as i32);
                Ins::DefInt(r.num, [word(0)?, word(1)?, word(2)?, word(3)?])
            }
            _ => {
                let mut dst = None;
                let mut src = Vec::new();
                if !NO_DST.contains(&op) && p < stop {
                    let (token, r) = reg(b, &mut p, stop)?;
                    dst = Some(Dst {
                        reg: r,
                        mask: ((token >> 16) & 0xf) as u8,
                        saturate: (token >> 20) & 1 != 0,
                    });
                }
                while p < stop {
                    let (token, r) = reg(b, &mut p, stop)?;
                    src.push(Src {
                        reg: r,
                        swizzle: ((token >> 16) & 0xff) as u8,
                        modifier: ((token >> 24) & 0xf) as u8,
                    });
                }
                Ins::Op {
                    op,
                    control,
                    dst,
                    src,
                }
            }
        });
        if ins.len() > MAX_INSTRUCTIONS {
            return None;
        }
        at = stop;
    }
    if ins.is_empty() {
        return None;
    }
    let program = Program {
        vertex,
        ins,
        constants,
        hash: hasher.finish(),
    };
    Some((program, at - start))
}

// The first vertex and pixel program inside a stretch of a file.
pub fn find(b: Bytes, from: usize, to: usize) -> Option<(Program, Program)> {
    let (mut vs, mut ps) = (None, None);
    let mut at = from;
    while at + 4 <= to.min(b.len()) {
        let v = b.u32(at)?;
        if v == 0xfffe_0300 || v == 0xffff_0300 {
            if let Some((program, len)) = parse(b, at, to) {
                let slot = if program.vertex { &mut vs } else { &mut ps };
                if slot.is_none() {
                    *slot = Some(program);
                    // The body's constant table repeats the version token; skip over it.
                    at += (len & !3).max(4);
                    continue;
                }
            }
        }
        at += 4;
    }
    Some((vs?, ps?))
}

// A vertex program input, by what it means.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Semantic {
    pub usage: u8,
    pub index: u8,
}

pub struct VertexInput {
    pub location: u32,
    pub semantic: Semantic,
}

pub struct Wgsl {
    pub source: String,
    // The inputs the vertex stage reads from buffers.
    pub inputs: Vec<VertexInput>,
    // Material constants by name, each with how many registers it takes, in buffer order.
    pub constants: Vec<(String, usize)>,
    // Material texture names, in binding order from binding 1.
    pub textures: Vec<String>,
}

impl Wgsl {
    pub fn constant_len(&self) -> usize {
        self.constants.iter().map(|(_, n)| n).sum::<usize>().max(1)
    }
}

const ENGINE_TEXTURES: &[(&str, &str)] = &[
    ("reflectMap", "env_reflect"),
    ("lightDiffuseMap", "env_light"),
    ("shadowMap0", "env_shadow"),
    ("BRDFMap", "env_lookup"),
];

const SWIZZLE: [char; 4] = ['x', 'y', 'z', 'w'];

fn swizzle(s: u8) -> [char; 4] {
    [0, 2, 4, 6].map(|shift| SWIZZLE[usize::from((s >> shift) & 3)])
}

fn mask(m: u8) -> String {
    (0..4)
        .filter(|k| m & (1 << k) != 0)
        .map(|k| SWIZZLE[k])
        .collect()
}

fn float(v: f32) -> String {
    if v.is_finite() {
        format!("{v:?}")
    } else {
        "0.0".to_owned()
    }
}

fn vec_of(n: usize, scalar: &str) -> String {
    if n == 1 {
        scalar.to_owned()
    } else {
        format!("vec{n}f({scalar})")
    }
}

// The constants and textures the two stages of one material share.
#[derive(Default)]
struct Shared {
    constants: Vec<(String, usize)>,
    textures: Vec<String>,
}

impl Shared {
    fn constant(&mut self, name: &str, count: usize) -> usize {
        let mut at = 0;
        for (n, len) in &mut self.constants {
            if n == name {
                *len = (*len).max(count);
                return at;
            }
            at += *len;
        }
        self.constants.push((name.to_owned(), count));
        at
    }

    fn texture(&mut self, name: &str) -> usize {
        if let Some(i) = self.textures.iter().position(|t| t == name) {
            return i;
        }
        self.textures.push(name.to_owned());
        self.textures.len() - 1
    }
}

struct Stage<'p> {
    program: &'p Program,
    // 'v' or 'p', so the two stages' names don't collide in one module.
    tag: char,
    defs: HashMap<u16, [f32; 4]>,
    ints: HashMap<u16, [i32; 4]>,
    cubes: HashSet<u16>,
    body: String,
    indent: usize,
    loops: usize,
    temps: BTreeSet<u16>,
    writes_depth: bool,
    reads_position: bool,
}

impl<'p> Stage<'p> {
    fn new(program: &'p Program) -> Stage<'p> {
        let mut s = Stage {
            program,
            tag: if program.vertex { 'v' } else { 'p' },
            defs: HashMap::new(),
            ints: HashMap::new(),
            cubes: HashSet::new(),
            body: String::new(),
            indent: 1,
            loops: 0,
            temps: BTreeSet::new(),
            writes_depth: false,
            reads_position: false,
        };
        for ins in &program.ins {
            match ins {
                Ins::Def(n, v) => {
                    s.defs.insert(*n, *v);
                }
                Ins::DefInt(n, v) => {
                    s.ints.insert(*n, *v);
                }
                Ins::Dcl {
                    cube: true, reg, ..
                } if reg.ty == SAMPLER => {
                    s.cubes.insert(reg.num);
                }
                _ => {}
            }
        }
        s
    }

    fn constant(&self, set: Set, num: u16) -> Option<&'p Constant> {
        self.program
            .constants
            .iter()
            .find(|c| c.set == set && c.index <= num && num - c.index < c.count.max(1))
    }

    fn line(&mut self, text: &str) {
        for _ in 0..self.indent {
            self.body.push_str("  ");
        }
        self.body.push_str(text);
        self.body.push('\n');
    }

    // The expression for a whole register.
    fn register(&mut self, r: Reg, shared: &mut Shared) -> String {
        match r.ty {
            TEMP => {
                self.temps.insert(r.num);
                format!("r{}", r.num)
            }
            INPUT => format!("in{}", r.num),
            CONST | 11..=13 => self.float_constant(r, shared),
            ADDR if self.program.vertex => "vec4f(a0)".to_owned(),
            RAST_OUT | ATTR_OUT | OUTPUT if self.program.vertex => format!("o{}", r.num),
            COLOR_OUT if r.num == 0 => "oc".to_owned(),
            DEPTH_OUT => {
                self.writes_depth = true;
                "od".to_owned()
            }
            MISC if r.num == 0 => {
                self.reads_position = true;
                "v.pos".to_owned()
            }
            MISC => "vec4f(select(-1.0, 1.0, facing))".to_owned(),
            _ => "vec4f(0.0)".to_owned(),
        }
    }

    fn float_constant(&mut self, r: Reg, shared: &mut Shared) -> String {
        if r.rel.is_none() && self.defs.contains_key(&r.num) {
            return format!("c{}{}", self.tag, r.num);
        }
        let Some(c) = self.constant(Set::Float, r.num) else {
            return "vec4f(0.0)".to_owned();
        };
        let offset = usize::from(r.num - c.index);
        let count = usize::from(c.count.max(1));
        let (array, base, len) = if let Some(slot) = frame_slot(&c.name) {
            let len = FRAME.iter().find(|(n, _)| *n == c.name).map_or(1, |f| f.1);
            ("frame.c", slot, len)
        } else if c.name == "jointMatrices" {
            // Zones have no skinned parts.
            return "vec4f(0.0)".to_owned();
        } else {
            ("mat.c", shared.constant(&c.name, count), count)
        };
        match r.rel {
            None if offset < len => format!("{array}[{}]", base + offset),
            None => "vec4f(0.0)".to_owned(),
            Some((ty, comp)) => {
                let step = if ty == LOOP {
                    "al".to_owned()
                } else {
                    format!("a0.{}", SWIZZLE[usize::from(comp)])
                };
                let last = len.saturating_sub(1);
                format!("{array}[{base} + clamp({offset} + {step}, 0, {last})]")
            }
        }
    }

    // A source operand narrowed to the components named by `pick`.
    fn source(&mut self, s: Src, pick: &str, shared: &mut Shared) -> String {
        let sw = swizzle(s.swizzle);
        let comps: String = pick
            .chars()
            .map(|c| sw[SWIZZLE.iter().position(|&x| x == c).unwrap_or(0)])
            .collect();
        let e = format!("{}.{comps}", self.register(s.reg, shared));
        match s.modifier {
            1 => format!("(-{e})"),
            2 => format!("({e} - 0.5)"),
            3 => format!("(0.5 - {e})"),
            4 => format!("({e} * 2.0 - 1.0)"),
            5 => format!("(1.0 - {e} * 2.0)"),
            6 => format!("(1.0 - {e})"),
            7 => format!("({e} * 2.0)"),
            8 => format!("(-{e} * 2.0)"),
            11 => format!("abs({e})"),
            12 => format!("(-abs({e}))"),
            _ => e,
        }
    }

    // Writes `expr`, which has as many components as the mask, to the destination.
    fn assign(&mut self, d: Dst, expr: &str, shared: &mut Shared) {
        let m = mask(d.mask);
        let n = m.len();
        if n == 0 {
            return;
        }
        let mut e = expr.to_owned();
        if d.saturate {
            e = format!("saturate({e})");
        }
        if d.reg.ty == ADDR && self.program.vertex {
            let t = if n == 1 {
                "i32".to_owned()
            } else {
                format!("vec{n}i")
            };
            e = format!("{t}(floor({e} + 0.5))");
        }
        let target = if d.reg.ty == ADDR && self.program.vertex {
            "a0".to_owned()
        } else {
            self.register(d.reg, shared)
        };
        if n == 4 {
            self.line(&format!("{target} = {e};"));
        } else if n == 1 {
            self.line(&format!("{target}.{m} = {e};"));
        } else {
            // WGSL can't assign to a swizzle, so write the components one at a time.
            self.line(&format!("{{ let t = {e};"));
            for (k, c) in m.chars().enumerate() {
                self.line(&format!("  {target}.{c} = t.{};", SWIZZLE[k]));
            }
            self.line("}");
        }
    }

    fn texture(&mut self, sampler: u16, shared: &mut Shared) -> (String, &'static str) {
        let name = self
            .constant(Set::Sampler, sampler)
            .map(|c| c.name.as_str());
        let cube = self.cubes.contains(&sampler);
        if let Some((_, var)) = ENGINE_TEXTURES.iter().find(|(n, _)| Some(*n) == name) {
            return ((*var).to_owned(), "samp_env");
        }
        if cube {
            return ("env_reflect".to_owned(), "samp_env");
        }
        let name = name.map_or_else(|| format!("_sampler_{sampler:02}"), str::to_owned);
        (format!("tex{}", shared.texture(&name)), "samp")
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one arm per instruction; splitting it would hide the table"
    )]
    fn op(
        &mut self,
        op: u16,
        control: u8,
        d: Option<Dst>,
        s: &[Src],
        shared: &mut Shared,
    ) -> Result<(), String> {
        let m = d.map(|d| mask(d.mask)).unwrap_or_default();
        let n = m.len().max(1);
        let need = |count: usize| {
            if s.len() < count {
                Err(format!("instruction {op} is cut short"))
            } else {
                Ok(())
            }
        };
        // Component-wise sources follow the write mask; scalar ones read their first component.
        macro_rules! cw {
            ($k:expr) => {
                self.source(s[$k], &m, shared)
            };
        }
        macro_rules! pick {
            ($k:expr, $c:expr) => {
                self.source(s[$k], $c, shared)
            };
        }
        let set = |stage: &mut Self, e: String, shared: &mut Shared| {
            if let Some(d) = d {
                stage.assign(d, &e, shared);
            }
        };
        let compare = ["", ">", "==", ">=", "<", "!=", "<="];
        match op {
            0 | 28 | 30 => {}
            1 | 46 => {
                need(1)?;
                let e = cw!(0);
                set(self, e, shared);
            }
            2 | 3 | 5 => {
                need(2)?;
                let sign = ["+", "-", "", "*"][usize::from(op - 2)];
                let e = format!("{} {sign} {}", cw!(0), cw!(1));
                set(self, e, shared);
            }
            4 => {
                need(3)?;
                let e = format!("{} * {} + {}", cw!(0), cw!(1), cw!(2));
                set(self, e, shared);
            }
            10 | 11 => {
                need(2)?;
                let f = if op == 10 { "min" } else { "max" };
                let e = format!("{f}({}, {})", cw!(0), cw!(1));
                set(self, e, shared);
            }
            12 | 13 => {
                need(2)?;
                let cmp = if op == 12 { "<" } else { ">=" };
                let (zero, one) = (vec_of(n, "0.0"), vec_of(n, "1.0"));
                let e = format!("select({zero}, {one}, {} {cmp} {})", cw!(0), cw!(1));
                set(self, e, shared);
            }
            18 => {
                need(3)?;
                let e = format!("mix({}, {}, {})", cw!(2), cw!(1), cw!(0));
                set(self, e, shared);
            }
            19 | 35 | 34 | 91 | 92 => {
                need(1)?;
                let f = match op {
                    19 => "fract",
                    35 => "abs",
                    34 => "sign",
                    91 => "dpdx",
                    _ => "dpdy",
                };
                let e = format!("{f}({})", cw!(0));
                set(self, e, shared);
            }
            88 => {
                need(3)?;
                let zero = vec_of(n, "0.0");
                let e = format!("select({}, {}, {} >= {zero})", cw!(2), cw!(1), cw!(0));
                set(self, e, shared);
            }
            6 | 7 | 14 | 15 => {
                need(1)?;
                let x = pick!(0, "x");
                let e = match op {
                    6 => format!("(1.0 / {x})"),
                    7 => format!("inverseSqrt(abs({x}))"),
                    14 => format!("exp2({x})"),
                    _ => format!("log2(abs({x}))"),
                };
                set(self, vec_of(n, &e), shared);
            }
            32 => {
                need(2)?;
                let e = format!("pow(abs({}), {})", pick!(0, "x"), pick!(1, "x"));
                set(self, vec_of(n, &e), shared);
            }
            8 | 9 => {
                need(2)?;
                let c = if op == 8 { "xyz" } else { "xyzw" };
                let e = format!("dot({}, {})", pick!(0, c), pick!(1, c));
                set(self, vec_of(n, &e), shared);
            }
            90 => {
                need(3)?;
                let e = format!(
                    "(dot({}, {}) + {})",
                    pick!(0, "xy"),
                    pick!(1, "xy"),
                    pick!(2, "x")
                );
                set(self, vec_of(n, &e), shared);
            }
            36 => {
                need(1)?;
                let e = format!("normalize({}).{}", pick!(0, "xyz"), m.replace('w', "z"));
                set(self, e, shared);
            }
            33 => {
                need(2)?;
                let e = format!("cross({}, {}).{m}", pick!(0, "xyz"), pick!(1, "xyz"));
                set(self, e, shared);
            }
            66 | 95 => {
                need(2)?;
                let (tex, samp) = self.texture(s[1].reg.num, shared);
                let cube = tex.starts_with("env_r") || tex == "env_light";
                let coord = pick!(0, "xyzw");
                let at = if cube {
                    format!("{coord}.xyz")
                } else if op == 66 && control & 1 != 0 {
                    format!("({coord}.xy / {coord}.w)")
                } else {
                    format!("{coord}.xy")
                };
                let call = if op == 95 {
                    format!("textureSampleLevel({tex}, {samp}, {at}, {coord}.w)")
                } else if control & 2 != 0 {
                    format!("textureSampleBias({tex}, {samp}, {at}, {coord}.w)")
                } else {
                    format!("textureSample({tex}, {samp}, {at})")
                };
                set(self, format!("{call}.{m}"), shared);
            }
            27 | 38 => {
                let counter = s.last().ok_or("a loop has no count")?;
                let [count, start, step, _] = *self
                    .ints
                    .get(&counter.reg.num)
                    .ok_or("a loop count is set at run time")?;
                let k = self.loops;
                self.loops += 1;
                self.line(&format!(
                    "for (var l{k}: i32 = 0; l{k} < {count}; l{k}++) {{"
                ));
                self.indent += 1;
                if op == 27 {
                    self.line(&format!("let al = {start} + l{k} * {step};"));
                }
            }
            29 | 39 | 43 => {
                self.indent = self.indent.saturating_sub(1).max(1);
                self.line("}");
            }
            44 => self.line("break;"),
            45 | 41 => {
                need(2)?;
                let cmp = compare
                    .get(usize::from(control & 7))
                    .copied()
                    .unwrap_or(">");
                let cmp = if cmp.is_empty() { ">" } else { cmp };
                let test = format!("{} {cmp} {}", pick!(0, "x"), pick!(1, "x"));
                if op == 45 {
                    self.line(&format!("if ({test}) {{ break; }}"));
                } else {
                    self.line(&format!("if ({test}) {{"));
                    self.indent += 1;
                }
            }
            40 => {
                need(1)?;
                let test = if s[0].reg.ty == CONST_BOOL {
                    let name = self
                        .constant(Set::Bool, s[0].reg.num)
                        .map(|c| c.name.as_str());
                    // Zone parts are always drawn in batches, each with its own placement.
                    (name == Some("isUseInstancing")).to_string()
                } else {
                    format!("{} != 0.0", pick!(0, "x"))
                };
                self.line(&format!("if ({test}) {{"));
                self.indent += 1;
            }
            42 => {
                self.indent = self.indent.saturating_sub(1).max(1);
                self.line("} else {");
                self.indent += 1;
            }
            65 => {
                let r = d.map(|d| d.reg).or(s.first().map(|s| s.reg));
                let r = r.ok_or("texkill names no register")?;
                let e = self.register(r, shared);
                self.line(&format!("if (any({e}.xyz < vec3f(0.0))) {{ discard; }}"));
            }
            _ => {
                return Err(format!(
                    "the program uses instruction {op}, which isn't supported"
                ))
            }
        }
        Ok(())
    }

    fn run(&mut self, shared: &mut Shared) -> Result<(), String> {
        for ins in &self.program.ins {
            if let Ins::Op {
                op,
                control,
                dst,
                src,
            } = ins
            {
                if *op == 28 {
                    break;
                }
                self.op(*op, *control, *dst, src, shared)?;
            }
        }
        if self.indent != 1 {
            return Err("the program's blocks don't close".into());
        }
        Ok(())
    }

    fn constants(&self) -> String {
        let mut out = String::new();
        let mut defs: Vec<_> = self.defs.iter().collect();
        defs.sort_by_key(|(n, _)| **n);
        for (n, v) in defs {
            let [x, y, z, w] = v.map(float);
            let _ = writeln!(out, "const c{}{n} = vec4f({x}, {y}, {z}, {w});", self.tag);
        }
        out
    }

    fn temps(&self) -> String {
        let mut out = String::new();
        for n in &self.temps {
            let _ = writeln!(out, "  var r{n}: vec4f;");
        }
        out
    }
}

fn semantic_name(s: Semantic) -> String {
    format!("s{}_{}", s.usage, s.index)
}

// Where a value handed from the vertex stage to the pixel stage travels.
fn location(s: Semantic) -> Option<u32> {
    let index = u32::from(s.index);
    match s.usage {
        TEXCOORD if index < 8 => Some(index),
        COLOR if index < 2 => Some(8 + index),
        // Fog and the rest.
        11 => Some(10),
        _ => None,
    }
}

// Rewrites one material's two programs as a WGSL module with entry points `vs` and `fs`.
// `available` says which vertex inputs the mesh, or the placement, can supply; the rest read
// as zero.
#[allow(
    clippy::too_many_lines,
    reason = "writes one module top to bottom; split up it reads worse"
)]
pub fn translate(
    vs: &Program,
    ps: &Program,
    available: &dyn Fn(Semantic) -> bool,
) -> Result<Wgsl, String> {
    if !vs.vertex || ps.vertex {
        return Err("the material's programs are the wrong kinds".into());
    }
    let mut shared = Shared::default();
    let (mut v, mut p) = (Stage::new(vs), Stage::new(ps));
    v.run(&mut shared)?;
    p.run(&mut shared)?;

    let mut inputs = Vec::new();
    let mut vs_in = String::new();
    let mut vs_locals = String::new();
    let mut outputs: Vec<(u16, Semantic)> = Vec::new();
    for ins in &vs.ins {
        let Ins::Dcl {
            usage, index, reg, ..
        } = ins
        else {
            continue;
        };
        let semantic = Semantic {
            usage: *usage,
            index: *index,
        };
        match reg.ty {
            INPUT if available(semantic) && reg.num < 16 => {
                let _ = writeln!(vs_in, "  @location({0}) in{0}: vec4f,", reg.num);
                let _ = writeln!(vs_locals, "  let in{0} = i.in{0};", reg.num);
                inputs.push(VertexInput {
                    location: u32::from(reg.num),
                    semantic,
                });
            }
            INPUT => {
                let _ = writeln!(
                    vs_locals,
                    "  let in{} = vec4f(0.0, 0.0, 0.0, 1.0);",
                    reg.num
                );
            }
            RAST_OUT | ATTR_OUT | OUTPUT => outputs.push((reg.num, semantic)),
            _ => {}
        }
    }
    if inputs.is_empty() {
        return Err("the vertex program reads nothing the mesh has".into());
    }

    let position = Semantic {
        usage: POSITION,
        index: 0,
    };
    let mut varyings: Vec<Semantic> = Vec::new();
    let mut fs_locals = String::new();
    for ins in &ps.ins {
        let Ins::Dcl {
            usage, index, reg, ..
        } = ins
        else {
            continue;
        };
        if reg.ty != INPUT {
            continue;
        }
        let semantic = Semantic {
            usage: *usage,
            index: *index,
        };
        if location(semantic).is_some() {
            if !varyings.contains(&semantic) {
                varyings.push(semantic);
            }
            let _ = writeln!(
                fs_locals,
                "  let in{} = v.{};",
                reg.num,
                semantic_name(semantic)
            );
        } else {
            let _ = writeln!(fs_locals, "  let in{} = vec4f(0.0);", reg.num);
        }
    }
    let mut vs_tail = String::new();
    let mut vs_outs = String::new();
    let mut seen = HashSet::new();
    for (num, semantic) in &outputs {
        if !seen.insert(*num) {
            continue;
        }
        let _ = writeln!(vs_outs, "  var o{num} = vec4f(0.0, 0.0, 0.0, 1.0);");
        if *semantic == position {
            let _ = writeln!(vs_tail, "  res.pos = o{num};");
        } else if varyings.contains(semantic) {
            let _ = writeln!(vs_tail, "  res.{} = o{num};", semantic_name(*semantic));
        }
    }

    let mut src = String::new();
    let _ = writeln!(src, "struct Frame {{ c: array<vec4f, {}> }}", frame_len());
    let _ = writeln!(
        src,
        "struct Mat {{ c: array<vec4f, {}> }}",
        shared
            .constants
            .iter()
            .map(|(_, n)| n)
            .sum::<usize>()
            .max(1)
            + 1
    );
    src.push_str(
        "@group(0) @binding(0) var<uniform> frame: Frame;\n\
         @group(0) @binding(1) var samp: sampler;\n\
         @group(0) @binding(2) var samp_env: sampler;\n\
         @group(0) @binding(3) var env_reflect: texture_cube<f32>;\n\
         @group(0) @binding(4) var env_light: texture_cube<f32>;\n\
         @group(0) @binding(5) var env_shadow: texture_2d<f32>;\n\
         @group(0) @binding(6) var env_lookup: texture_2d<f32>;\n\
         @group(1) @binding(0) var<uniform> mat: Mat;\n",
    );
    for k in 0..shared.textures.len() {
        let _ = writeln!(
            src,
            "@group(1) @binding({}) var tex{k}: texture_2d<f32>;",
            k + 1
        );
    }
    src.push_str(&v.constants());
    src.push_str(&p.constants());
    let _ = writeln!(src, "struct VsIn {{\n{vs_in}}}");
    src.push_str("struct Varyings {\n  @builtin(position) pos: vec4f,\n");
    for s in &varyings {
        let at = location(*s).unwrap_or(0);
        let _ = writeln!(src, "  @location({at}) {}: vec4f,", semantic_name(*s));
    }
    src.push_str("}\n@vertex fn vs(i: VsIn) -> Varyings {\n");
    src.push_str(&vs_locals);
    src.push_str(&v.temps());
    src.push_str("  var a0: vec4i;\n");
    src.push_str(&vs_outs);
    src.push_str(&v.body);
    src.push_str("  var res: Varyings;\n");
    for s in &varyings {
        let _ = writeln!(
            src,
            "  res.{} = vec4f(0.0, 0.0, 0.0, 1.0);",
            semantic_name(*s)
        );
    }
    src.push_str(&vs_tail);
    src.push_str("  return res;\n}\n");

    src.push_str("struct FsOut {\n  @location(0) color: vec4f,\n");
    if p.writes_depth {
        src.push_str("  @builtin(frag_depth) depth: f32,\n");
    }
    src.push_str(
        "}\n@fragment fn fs(v: Varyings, @builtin(front_facing) facing: bool) -> FsOut {\n",
    );
    src.push_str(&fs_locals);
    src.push_str(&p.temps());
    src.push_str("  var oc: vec4f;\n  var od: vec4f;\n");
    src.push_str(&p.body);
    // The slot after the material's own constants is ours: x is the alpha below which a pixel
    // is dropped, y is the least alpha a pixel leaves with.
    let ours = shared
        .constants
        .iter()
        .map(|(_, n)| n)
        .sum::<usize>()
        .max(1);
    let _ = writeln!(src, "  if (oc.w < mat.c[{ours}].x) {{ discard; }}");
    let _ = writeln!(
        src,
        "  var res: FsOut;\n  res.color = vec4f(oc.xyz, max(oc.w, mat.c[{ours}].y));"
    );
    if p.writes_depth {
        src.push_str("  res.depth = od.x;\n");
    }
    src.push_str("  return res;\n}\n");

    Ok(Wgsl {
        source: src,
        inputs,
        constants: shared.constants,
        textures: shared.textures,
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const VS: u32 = 0xfffe_0300;
    const PS: u32 = 0xffff_0300;

    fn token(ty: u8, num: u32, bits: u32) -> u32 {
        let ty = u32::from(ty);
        0x8000_0000 | ((ty & 7) << 28) | ((ty >> 3) << 11) | num | bits
    }

    fn dst(ty: u8, num: u32) -> u32 {
        token(ty, num, 0xf << 16)
    }

    fn src(ty: u8, num: u32) -> u32 {
        token(ty, num, 0xe4 << 16)
    }

    fn op(code: u32, operands: &[u32]) -> Vec<u32> {
        let mut out = vec![code | ((operands.len() as u32) << 24)];
        out.extend_from_slice(operands);
        out
    }

    fn dcl(usage: u32, index: u32, register: u32) -> Vec<u32> {
        op(31, &[0x8000_0000 | usage | (index << 16), register])
    }

    fn bytes(words: &[Vec<u32>]) -> Vec<u8> {
        words
            .iter()
            .flatten()
            .flat_map(|w| w.to_le_bytes())
            .collect()
    }

    // A pass-through pair: position and one texture coordinate in, the coordinate as the colour.
    pub fn tiny_pair() -> Vec<u8> {
        let texcoord = u32::from(TEXCOORD);
        bytes(&[
            vec![VS],
            dcl(0, 0, dst(INPUT, 0)),
            dcl(texcoord, 0, dst(INPUT, 1)),
            dcl(0, 0, dst(OUTPUT, 0)),
            dcl(texcoord, 0, dst(OUTPUT, 1)),
            op(1, &[dst(OUTPUT, 0), src(INPUT, 0)]),
            op(1, &[token(OUTPUT, 1, 0x3 << 16), src(INPUT, 1)]),
            vec![0xffff],
            vec![PS],
            dcl(texcoord, 0, dst(INPUT, 0)),
            op(2, &[dst(TEMP, 0), src(INPUT, 0), src(INPUT, 0)]),
            op(1, &[dst(COLOR_OUT, 0), src(TEMP, 0)]),
            vec![0xffff],
        ])
    }

    #[test]
    fn a_pair_of_programs_becomes_one_module() {
        let code = tiny_pair();
        let (vs, ps) = find(Bytes(&code), 0, code.len()).unwrap();
        assert_ne!(vs.hash, ps.hash);
        let wgsl = translate(&vs, &ps, &|s| s.usage == POSITION).unwrap();
        assert_eq!(wgsl.inputs.len(), 1, "the mesh has no texture coordinate");
        assert!(wgsl.source.contains("let in1 = vec4f(0.0, 0.0, 0.0, 1.0);"));
        assert!(wgsl.source.contains("o1.x = t.x;"), "{}", wgsl.source);
        assert!(wgsl.source.contains("r0 = in0.xyzw + in0.xyzw;"));
        assert!(wgsl.source.contains("@location(0) s5_0: vec4f"));
    }

    #[test]
    fn cut_off_code_is_not_a_program() {
        let code = tiny_pair();
        assert!(find(Bytes(&code[..code.len() - 8]), 0, code.len()).is_none());
        assert!(find(Bytes(&[]), 0, 64).is_none());
    }

    #[test]
    fn the_frame_table_has_no_holes() {
        assert_eq!(frame_slot("worldMatrix"), Some(0));
        assert_eq!(frame_slot("worldITMatrix"), Some(4));
        assert_eq!(frame_slot("nope"), None);
        assert_eq!(frame_slot("glareLdrScale"), Some(frame_len() - 1));
    }
}
