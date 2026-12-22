//! Compiles every function of a program into one block of native code that works wherever it is put.

use crate::translate::{Context, guest_signature, translate};
use crate::{Error, Host};
use cranelift_codegen::control::ControlPlane;
use cranelift_codegen::ir::{self, AbiParam, InstBuilder, MemFlagsData, Signature, UserFuncName, types::*};
use cranelift_codegen::isa::{CallConv, OwnedTargetIsa};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_codegen::{RelocTarget, binemit::Reloc};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use fod_container::image::Image;
use fod_ppu::analyze::{Analysis, Function};
use fod_ppu::cpu::Cpu;
use rayon::prelude::*;
use std::collections::HashMap;
use std::mem::offset_of;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// One image of a program, with what was found in it.
pub struct Part<'a> {
    pub image: &'a Image,
    pub analysis: &'a Analysis,
}

/// A program's native code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub code: Vec<u8>,
    /// Guest address and place in `code` of every function, in order of address.
    pub functions: Vec<(u32, u32)>,
    /// The guest addresses that have an entry in the table of functions.
    pub base: u32,
    pub size: u32,
    /// Places in `code`: how the host calls in, and what stands for "no function here".
    pub enter: u32,
    pub unknown: u32,
}

const ALIGN: usize = 16;

/// What every function of the game begins with: two instructions that do nothing. Everybody who calls the function, or
/// jumps to it, comes through here, so a jump written over them (`run::Loaded::hook`) misses nobody, and the function
/// itself is still whole behind them.
pub const ENTRY: [u8; 16] = [0x0F, 0x1F, 0x84, 0, 0, 0, 0, 0, 0x0F, 0x1F, 0x84, 0, 0, 0, 0, 0];

/// The processor we compile for: x86-64 with AVX2, FMA and BMI2, the same everywhere so the result is too.
fn processor() -> Result<OwnedTargetIsa, Error> {
    let fail = |e: String| Error::Compile(0, e);
    let mut flags = settings::builder();
    for (name, value) in [
        ("opt_level", "speed"),
        ("enable_verifier", if cfg!(debug_assertions) { "true" } else { "false" }),
        // Large frames touch every page: the system grows a stack one page at a time.
        ("enable_probestack", "true"),
        ("probestack_strategy", "inline"),
        ("unwind_info", "false"),
        // Cranelift's jumps from one function to another rely on them.
        ("preserve_frame_pointers", "true"),
        ("is_pic", "false"),
    ] {
        flags.set(name, value).map_err(|e| fail(e.to_string()))?;
    }
    let mut isa = cranelift_codegen::isa::lookup(target_lexicon::Triple::host()).map_err(|e| fail(e.to_string()))?;
    isa.enable("x86-64-v3").map_err(|e| fail(e.to_string()))?;
    isa.finish(settings::Flags::new(flags)).map_err(|e| fail(e.to_string()))
}

struct Piece {
    code: Vec<u8>,
    /// Where a call's distance goes, and to which function.
    calls: Vec<(u32, u32)>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// Writes back even what no compiled caller looks at, so that all registers can be compared.
    pub exact: bool,
}

/// Compiles `parts` together. `progress` is told the number of functions done, now and then, from several threads.
pub fn compile(parts: &[Part], options: &Options, progress: &(dyn Fn(u64, u64) + Sync)) -> Result<Program, Error> {
    let isa = processor()?;
    let mut all: Vec<(usize, &Function)> =
        parts.iter().enumerate().flat_map(|(n, p)| p.analysis.functions.values().map(move |f| (n, f))).collect();
    all.sort_by_key(|(_, f)| f.start);
    let numbers: HashMap<u32, u32> = all.iter().enumerate().map(|(n, (_, f))| (f.start, n as u32)).collect();
    let lowest = all.first().map_or(4, |f| f.1.start);
    let highest = all.last().map_or(4, |f| f.1.start);
    // One more word below, so that the first entry of the table is never a function.
    let (base, size) = (lowest - 4, highest - lowest + 8);
    // Imports that another part answers: its code and TOC, from the descriptor.
    let word = |at: u32| parts.iter().find_map(|p| p.image.u32(at).ok()).unwrap_or(0);
    let links: HashMap<u32, (u32, u32)> = (0..)
        .zip(parts.iter().flat_map(|p| &p.image.imports))
        .filter(|(_, i)| !i.variable)
        .filter_map(|(n, i)| i.target.map(|t| (n, (word(t), word(t + 4)))))
        .collect();
    let contexts: Vec<Context> = parts
        .iter()
        .scan(0, |imports, p| {
            let first_import = *imports;
            *imports += p.image.imports.len() as u32;
            Some(Context {
                image: p.image,
                first_import,
                links: &links,
                functions: &numbers,
                base,
                size,
                host_call: isa.default_call_conv(),
                exact: options.exact,
                config: isa.frontend_config(),
            })
        })
        .collect();

    let done = AtomicU64::new(0);
    let pieces: Vec<Piece> = all
        .par_iter()
        .enumerate()
        .map_init(
            || (cranelift_codegen::Context::new(), FunctionBuilderContext::new()),
            |(ctx, scratch), (n, &(part, f))| {
                ctx.func = ir::Function::with_name_signature(UserFuncName::user(0, n as u32), guest_signature());
                if let Some(to) = translate(&contexts[part], f, &mut ctx.func, scratch).first() {
                    return Err(Error::Compile(f.start, format!("it goes to {to:#x}, where no function is")));
                }
                let piece = finish(ctx, &isa, f.start)?;
                let now = done.fetch_add(1, Relaxed) + 1;
                if now.is_multiple_of(64) {
                    progress(now, all.len() as u64);
                }
                Ok(piece)
            },
        )
        .collect::<Result<_, Error>>()?;

    let mut code: Vec<u8> = Vec::with_capacity(pieces.iter().map(|p| p.code.len() + ALIGN).sum());
    let mut add = |piece: &Piece, entry: &[u8]| {
        // Filled with breakpoints: nothing should ever run between functions.
        code.resize(code.len().next_multiple_of(ALIGN), 0xCC);
        let at = code.len() as u32;
        code.extend(entry);
        code.extend(&piece.code);
        at
    };
    let places: Vec<u32> = pieces.iter().map(|p| add(p, &ENTRY)).collect();
    let enter = add(&enter_piece(&isa)?, &[]);
    let unknown = add(&unknown_piece(&isa)?, &[]);
    for (piece, &at) in pieces.iter().zip(&places) {
        for &(offset, to) in &piece.calls {
            let from = at + ENTRY.len() as u32 + offset;
            let distance = places[to as usize].wrapping_sub(from + 4);
            code[from as usize..][..4].copy_from_slice(&distance.to_le_bytes());
        }
    }
    let functions = all.iter().zip(places).map(|((_, f), at)| (f.start, at)).collect();
    Ok(Program { code, functions, base, size, enter, unknown })
}

fn finish(ctx: &mut cranelift_codegen::Context, isa: &OwnedTargetIsa, at: u32) -> Result<Piece, Error> {
    let fail = |e: String| Error::Compile(at, e);
    let compiled = ctx.compile(&**isa, &mut ControlPlane::default()).map_err(|e| fail(format!("{:?}", e.inner)))?;
    let (code, relocations) = (compiled.code_buffer().to_vec(), compiled.buffer.relocs().to_vec());
    let names = ctx.func.params.user_named_funcs();
    let mut calls = Vec::new();
    for r in relocations {
        let to = match &r.target {
            RelocTarget::ExternalName(ir::ExternalName::User(name)) => names[*name].index,
            other => return Err(fail(format!("it needs {other:?}, which we do not have"))),
        };
        if r.kind != Reloc::X86CallPCRel4 || r.addend != -4 {
            return Err(fail(format!("a call of an unknown form ({:?})", r.kind)));
        }
        calls.push((r.offset, to));
    }
    ctx.clear();
    Ok(Piece { code, calls })
}

/// `extern "C" fn(cpu, memory, function)`: from the host's way of calling to the generated code's.
fn enter_piece(isa: &OwnedTargetIsa) -> Result<Piece, Error> {
    let mut s = Signature::new(isa.default_call_conv());
    s.params.extend([AbiParam::new(I64); 3]);
    small_piece(isa, s, |b, args| {
        let g = b.import_signature(guest_signature());
        b.ins().call_indirect(g, args[2], &args[..2]);
    })
}

/// A guest function that hands over to [`Host::unknown`].
fn unknown_piece(isa: &OwnedTargetIsa) -> Result<Piece, Error> {
    let host_call: CallConv = isa.default_call_conv();
    small_piece(isa, guest_signature(), |b, args| {
        let mut s = Signature::new(host_call);
        s.params.push(AbiParam::new(I64));
        let s = b.import_signature(s);
        let own = MemFlagsData::trusted();
        let host = b.ins().load(I64, own, args[0], offset_of!(Cpu, host) as i32);
        let to = b.ins().load(I64, own, host, offset_of!(Host, unknown) as i32);
        b.ins().call_indirect(s, to, &args[..1]);
    })
}

fn small_piece(
    isa: &OwnedTargetIsa,
    s: Signature,
    body: impl FnOnce(&mut FunctionBuilder, &[ir::Value]),
) -> Result<Piece, Error> {
    let (mut ctx, mut scratch) = (cranelift_codegen::Context::new(), FunctionBuilderContext::new());
    ctx.func = ir::Function::with_name_signature(UserFuncName::user(1, 0), s);
    let mut b = FunctionBuilder::new(&mut ctx.func, &mut scratch);
    let block = b.create_block();
    b.append_block_params_for_function_params(block);
    b.switch_to_block(block);
    let args = b.block_params(block).to_vec();
    body(&mut b, &args);
    b.ins().return_(&[]);
    b.seal_all_blocks();
    b.finalize(isa.frontend_config());
    finish(&mut ctx, isa, 0)
}
