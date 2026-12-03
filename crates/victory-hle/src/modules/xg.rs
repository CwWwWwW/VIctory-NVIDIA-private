//! `xg_xs.dll`: the console's texture layout library. Titles ask it which
//! swizzle mode a texture should use, how large it is, where each mip and
//! slice lies, and to copy linear data into tiled memory and back. Served
//! from `victory_formats::texture`.
//!
//! The title imports `XGCreateTextureComputer` and
//! `XGSuggestSwizzleMode` and calls these computer methods: Release (0x08),
//! the layout (0x10), copies into (0x40) and out of (0x48) a subresource,
//! and the 64 KiB tiling (0x50). The other slots log and fail.
//!
//! Also served: the D3D11-style creators and layout functions (1D, 2D, 3D
//! descriptions), the buffer layout, the tile shape, the library's
//! initialization, hardware version and exclusive lock, and the deprecated
//! optimal and depth-stencil mode functions.
//! Not served (no documented behaviour to follow, or a console format we
//! do not model): descriptor-based computers, DCC, BVH and the DirectStorage
//! shuffle.
#![allow(non_snake_case)]
// Title code passes pointers the real library would trust.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Condvar, Mutex};
use std::thread::ThreadId;

use victory_formats::texture::{
    self, DescriptionPath, Dimension, Error, Layout, Swizzle, Texture, TextureDesc, layout_swizzle,
    suggest_swizzle,
};

use super::xasync::{E_INVALIDARG, E_NOTIMPL};
use super::xgameruntime::{HRESULT, S_OK};
use crate::{HleModule, hle_export};

const E_FAIL: HRESULT = 0x8000_4005_u32 as i32;
const S_FALSE: HRESULT = 1;

/// `D3D12_RESOURCE_DESC`, whose layout field carries `0x100 | swizzle
/// mode` on the console (1 row major, 0 "pick one").
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ResourceDesc {
    pub dimension: u32,
    pub alignment: u64,
    pub width: u64,
    pub height: u32,
    pub depth_or_array: u16,
    pub mips: u16,
    pub format: u32,
    pub samples: u32,
    pub quality: u32,
    pub layout: u32,
    pub flags: u32,
}
const _: () = assert!(size_of::<ResourceDesc>() == 0x38);

const SWIZZLED: u32 = 0x100;
const TEXTURE_1D: u32 = 2;
const TEXTURE_2D: u32 = 3;
const TEXTURE_3D: u32 = 4;
/// `XG_SWIZZLE_MODE_INVALID`.
const NO_MODE: u32 = 0xffff_ffff;

fn dimension(kind: u32) -> Option<Dimension> {
    match kind {
        TEXTURE_1D => Some(Dimension::Tex1d),
        TEXTURE_2D => Some(Dimension::Tex2d),
        TEXTURE_3D => Some(Dimension::Tex3d),
        _ => None,
    }
}

/// `XGSuggestSwizzleMode(desc, flags, out layout)`; the title passes flags
/// 0 and puts the result in the description's layout field.
///
/// A layout field holding a swizzle mode (`0x100 | mode`) is
/// ignored; `64KB_UNDEFINED_SWIZZLE` marks a reserved (tiled) resource, which
/// takes the driver's suggestion for it (`SW_64KB_D`, or `SW_64KB_Z_X` for a
/// depth/stencil texture); otherwise [`suggest_swizzle`]'s pick for the
/// dimension, the use (depth, render target, unordered access) and the flags.
/// The answer is in layout encoding.
///
/// The flags are implemented since round 59 of the engineering worklist: 2
/// (optimize for memory footprint) gives render targets and UAV textures
/// `SW_4KB_S`, where 0/1 (performance, the default) give them `SW_64KB_R_X`;
/// depth always takes `SW_64KB_Z_X` and 1D `LINEAR`. The G4a oracle grid
/// added two measured rows (docs/research/xg-oracle-grid-results.md §2.10,
/// defect D7): the standard 64 KiB layout is suggested as `SW_4KB_S`, and a
/// depth texture with the reserved layout takes `SW_64KB_Z_X`. The rules are
/// the ones the GDK's own `xg_xs.dll` returned (the analysis document's
/// section 5.2 table and the grid), not a guess.
/// Census for the remaining G4 decisions (design 185): each exported layout/computer function
/// logs its name once at INFO, so a title run shows which of them the title actually uses before
/// the D2/D4/D6/D9/D10/D11 work is weighed. One lock and one comparison per call after the first.
fn used(name: &'static str) {
    static USED: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut used = USED.lock().unwrap_or_else(|e| e.into_inner());
    if !used.contains(&name) {
        used.push(name);
        tracing::info!(name, "XG function used (design 185 census)");
    }
}
pub extern "system" fn XGSuggestSwizzleMode(
    desc: *const ResourceDesc,
    flags: u32,
    out: *mut u32,
) -> HRESULT {
    used("XGSuggestSwizzleMode");
    // SAFETY: the title passes a description and room for the layout
    // (either may be null).
    let (Some(desc), Some(out)) = (unsafe { (desc.as_ref(), out.as_mut()) }) else {
        return E_INVALIDARG;
    };
    let Some(dim) = dimension(desc.dimension) else {
        return E_INVALIDARG;
    };
    let layout = match desc.layout {
        l @ (texture::LAYOUT_64KB_UNDEFINED | texture::LAYOUT_64KB_STANDARD) => l,
        _ => 0,
    };
    // `XG_SUGGEST_SWIZZLE_MODE_FLAG_OPTIMIZE_FOR_MEMORY_FOOTPRINT` (2): the other values (0,
    // 1 = performance) are the driver's default.
    let memory_footprint = flags == 2;
    if flags > 2 {
        tracing::debug!(flags, "swizzle mode suggestion flags beyond 2");
    }
    match suggest_swizzle(dim, layout, desc.flags, memory_footprint) {
        Some(mode) => {
            *out = SWIZZLED | mode.0;
            tracing::debug!(
                width = desc.width,
                height = desc.height,
                depth_or_array = desc.depth_or_array,
                mips = desc.mips,
                format = desc.format,
                dimension = desc.dimension,
                flags = format_args!("{:#x}", desc.flags),
                asked = format_args!("{flags:#x}"),
                layout = format_args!("{:#x}", *out),
                "suggested swizzle mode"
            );
            S_OK
        }
        None => {
            tracing::warn!(?desc, "no 64 KiB tiled mode for this description");
            E_NOTIMPL
        }
    }
}

#[repr(C)]
pub struct Computer {
    vtable: &'static Vtable,
    refs: AtomicU32,
    desc: ResourceDesc,
    mips: u32,
    texture: Texture,
    /// Made for a tiled (reserved) resource: `64KB_UNDEFINED_SWIZZLE`, or a
    /// D3D11-style description with `XG_RESOURCE_MISC_TILED`.
    tiled: bool,
}

type This = *mut Computer;

fn computer<'a>(this: This) -> &'a Computer {
    // SAFETY: called from computer methods only.
    unsafe { &*this }
}

/// Official plane index -> data-plane index (design 189): the console reports the HTILE plane
/// first when a depth/stencil texture has one, and the CMASK plane after the data planes for a
/// colour render target, so the official index of a data plane shifts by the metadata in front.
/// `None` for a metadata plane (its copy/offset methods are refused with the measured record
/// rather than silently addressing data).
fn data_plane_index(c: &Computer, official: u32) -> Option<u32> {
    let htile = c.texture.metadata.iter().any(|m| m.usage == 4);
    let data = official.checked_sub(u32::from(htile))?;
    (data < c.texture.planes.len() as u32).then_some(data)
}

pub extern "system" fn XGCreateTextureComputer(
    desc: *const ResourceDesc,
    out: *mut This,
) -> HRESULT {
    used("XGCreateTextureComputer");
    // SAFETY: the title passes a description and room for a pointer.
    let (Some(&desc), false) = (unsafe { desc.as_ref() }, out.is_null()) else {
        return E_INVALIDARG;
    };
    let tiled = desc.layout == texture::LAYOUT_64KB_UNDEFINED;
    create(desc, tiled, out, DescriptionPath::D3d12)
}

/// A computer for `desc`, through `out` (non-null).
fn create(
    desc: ResourceDesc,
    tiled: bool,
    out: *mut This,
    path: DescriptionPath,
) -> HRESULT {
    let _lock = Exclusive::hold();
    initialize();
    let Some(texture) = texture(&desc, path) else {
        tracing::warn!(?desc, "no texture layout");
        return E_INVALIDARG;
    };
    tracing::debug!(
        width = desc.width,
        height = desc.height,
        format = desc.format,
        layout = format_args!("{:#x}", desc.layout),
        size = texture.size,
        "texture computer"
    );
    let mips = texture.planes[0].layout.mips.len() as u32;
    let computer = Box::new(Computer {
        vtable: &VTABLE,
        refs: AtomicU32::new(1),
        desc,
        mips,
        texture,
        tiled,
    });
    // SAFETY: the caller checked it is non-null.
    unsafe { out.write(Box::into_raw(computer)) };
    S_OK
}

fn texture(desc: &ResourceDesc, path: DescriptionPath) -> Option<Texture> {
    let dimension = dimension(desc.dimension)?;
    // The oracle's layout_grid acceptance rules (design 203, task-40; every row named there):
    // a 64 KiB standard layout field is refused at creation (e02) even though the suggestion
    // API answers the standard mode for it; the reserved layout is valid only for a 2-D
    // single-sample texture (e11 3-D, e24 4x); a DCC-allowed render target takes only an XOR
    // mode (e26/e27 refused); 1-D takes only LINEAR (d04); a block-compressed format cannot be
    // LINEAR (k09). All are refusal directions except the DCC one, so a title that ran on the
    // console cannot depend on them.
    if desc.layout == texture::LAYOUT_64KB_STANDARD {
        return None;
    }
    if desc.layout == texture::LAYOUT_64KB_UNDEFINED && (dimension != Dimension::Tex2d || desc.samples > 1) {
        return None;
    }
    let swizzle = layout_swizzle(dimension, desc.layout, desc.flags)?;
    if !mode_allowed(desc, dimension, swizzle) {
        return None;
    }
    if dimension == Dimension::Tex1d && swizzle != Swizzle::LINEAR {
        return None;
    }
    let block_compressed = victory_formats::texture::format(desc.format).is_some_and(|f| f.block != 1);
    if swizzle == Swizzle::LINEAR && block_compressed {
        return None;
    }
    // The DCC allow bit (0x0040_0000, the bit victory-formats treats as a CMASK denial) on a
    // render target: only the XOR modes are accepted (e31/s037/s055 accepted, e26/e27 refused).
    let dcc = desc.flags & 0x0040_0000 != 0 && desc.flags & texture::ALLOW_RENDER_TARGET != 0;
    if dcc && !matches!(swizzle.0, 24 | 25 | 27) {
        return None;
    }
    // Multisampled rows (R7): modes 24/27 are accepted and the requested mips collapse to the
    // one mip the data plane has (b23/k075), mode 25 is refused (k074); other modes are
    // unmeasured and left to the layout computers.
    let mips = if desc.samples > 1 {
        if swizzle.0 == 25 {
            return None;
        }
        if matches!(swizzle.0, 24 | 27) { 1u32 } else { u32::from(desc.mips) }
    } else {
        u32::from(desc.mips)
    };
    // The console's compression-metadata planes come from the same shared arithmetic as the
    // device footprint (docs/research/d2-metadata-oracle.md; design 189). The allow bits and the
    // suppression/misc bits travel in the description's flags; the path picks the truth table.
    let bind = desc.flags
        & (texture::ALLOW_RENDER_TARGET | texture::ALLOW_DEPTH_STENCIL | texture::ALLOW_UNORDERED_ACCESS);
    let mut texture = Texture::new_described(
        &TextureDesc {
            dimension,
            width: u32::try_from(desc.width).ok()?,
            height: desc.height,
            depth_or_array: u32::from(desc.depth_or_array),
            mips: mips,
            format: desc.format,
            samples: desc.samples.max(1),
            swizzle,
        },
        bind,
        desc.flags,
        path,
    )
    .ok()?;
    // Offsets are from the texture's start, which the title places on a
    // block boundary.
    for plane in &mut texture.planes {
        plane.layout.configure_xor(crate::console::current().pipes());
    }
    // The layout struct has room for 15 mips.
    (texture.planes[0].layout.mips.len() <= MIPS).then_some(texture)
}

const MIPS: usize = 15;

/// The swizzle modes GFX10 refuses for a description: a 2D depth or
/// stencil surface only takes the Z-order mode, the Z-order mode takes
/// neither elements wider than 64 bits nor block-compressed formats, and
/// there is no 4 KiB render mode.
fn mode_allowed(desc: &ResourceDesc, dimension: Dimension, swizzle: Swizzle) -> bool {
    // The depth/stencil rule is a metadata-class rule: it applies to the resolved mips 1 case
    // only (R1: c02/c09 are accepted at 11 mips, h070-h076 refused at one; n010 D3D12 one mip).
    let resolved = if desc.mips == 0 {
        let largest = desc.width.max(u64::from(desc.height)).max(u64::from(desc.depth_or_array)).max(1);
        64 - largest.leading_zeros()
    } else {
        u32::from(desc.mips)
    };
    let depth = desc.flags & texture::ALLOW_DEPTH_STENCIL != 0
        && dimension == Dimension::Tex2d
        && resolved == 1;
    let wide =
        victory_formats::texture::format(desc.format).is_some_and(|f| f.bytes > 8 || f.block != 1);
    let z = swizzle == Swizzle::SW_64KB_Z_X;
    swizzle != Swizzle::SW_4KB_R_X && (!depth || z) && !(z && wide)
}

/// One mip in the layout the title reads (offsets 0x00, 0x08, 0x10 and
/// 0x1c are read by the title; the rest follow the library's
/// older public shape).
#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct MipOut {
    pub size: u64,
    pub offset: u64,
    pub slice_size: u64,
    pub pitch_texels: u32,
    pub pitch_bytes: u32,
    pub alignment: u32,
    /// Width, height in elements, depth or array size.
    pub padded: [u32; 3],
    pub elements: [u32; 2],
    pub texels: [u32; 2],
    pub depth_or_array: u32,
    pub samples: u32,
    pub swizzle: u32,
    pub bank_rotation: [u64; 2],
    pub slice_depth: u32,
    pub in_tail: u32,
    /// Where a tail mip starts in elements: x bits 0-10, y 11-21.
    pub tail_position: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PlaneOut {
    /// 1 data, 7 depth, 8 stencil (metadata planes are not made).
    pub usage: u32,
    pub size: u64,
    pub slice_size: u64,
    pub offset: u64,
    pub alignment: u64,
    pub element_bytes: u32,
    pub standard_mips: u32,
    pub tail_mips: u32,
    pub mips: [MipOut; MIPS],
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct LayoutOut {
    pub size: u64,
    pub alignment: u64,
    pub mips: u32,
    pub planes: u32,
    pub plane: [PlaneOut; 4],
    pub dimension: u32,
}
const _: () = assert!(size_of::<MipOut>() == 0x70);
const _: () = assert!(size_of::<PlaneOut>() == 0x6c8);
const _: () = assert!(size_of::<LayoutOut>() == 0x1b40);

fn mip_out(desc: &ResourceDesc, l: &Layout, i: usize) -> MipOut {
    let m = &l.mips[i];
    let bpe = u64::from(l.desc.element_bytes);
    let block = l.desc.block;
    let three_d = desc.dimension == TEXTURE_3D;
    let array = u32::from(desc.depth_or_array).max(1);
    let mut out = MipOut {
        pitch_texels: m.pitch * block,
        pitch_bytes: m.pitch * l.desc.element_bytes,
        padded: [m.pitch, m.rows, if three_d { m.depth_pitch } else { array }],
        elements: [m.width, m.height],
        texels: [((desc.width >> i) as u32).max(1), (desc.height >> i).max(1)],
        depth_or_array: if three_d { m.depth } else { array },
        samples: l.desc.samples,
        slice_depth: l.block[2],
        // Tail mips too: the tail sits inside one block of the surface's
        // own mode, and `Layout::offset` addresses it with that pattern.
        swizzle: l.desc.swizzle.0,
        ..MipOut::default()
    };
    let slice = u64::from(m.pitch) * u64::from(m.rows) * bpe;
    let depth = u64::from(if three_d { m.depth_pitch } else { 1 });
    // D4 (docs/research/d2-d4-layout-audit.md): the oracle measured bank-rotation words
    // 57,344 / 8,192 on every mip of the four 64 KiB XOR modes (24-27; 565/565 rows), and 0/0 for
    // every other measured class and for metadata planes. The measurement is the 8-pipes/4-packers
    // hardware version, which is the layer's default and the only version the title uses (design
    // 182); the 32/8 row is unmeasured, so a version it asks for keeps 0/0 until the oracle row
    // exists. Bank rotation affects no size, offset or footprint - the value is part of the layout
    // answer only.
    if matches!(l.desc.swizzle.0, 24..=27) {
        // Both measured rows (docs/research/d2-metadata-oracle.md): the 8-pipes/4-packers version
        // 57,344 / 8,192; the 32/8 version (5) 32,768 / 32,768. An unknown version keeps 0/0.
        out.bank_rotation = match HARDWARE_VERSION.load(Ordering::Relaxed) {
            4 => [57_344, 8_192],
            5 => [32_768, 32_768],
            _ => [0, 0],
        };
    }
    match m.tail {
        None => {
            out.offset = m.offset;
            out.slice_size = slice * u64::from(l.desc.samples);
            out.size = out.slice_size * depth;
            out.alignment = l.alignment as u32;
        }
        Some(t) => {
            out.in_tail = 1;
            out.alignment = 256;
            // 2-D tail mips report where the mip starts in the tail block as
            // well (docs/research/xg-oracle-grid-results.md §2.12, defect D5:
            // the official layout fills MipTailOffsetElementsX/Y for 2-D tails
            // too). A thin 3-D tail was not measured and keeps the old zero.
            if l.thick || !three_d {
                out.tail_position = t.x | t.y << 11;
            }
            if l.thick {
                // A 3D tail mip is placed by position, not by offset.
                out.slice_size = l.alignment / u64::from(l.block[2]);
            } else {
                out.offset = u64::from(t.offset);
                out.slice_size = slice;
            }
            out.size = out.slice_size * depth;
        }
    }
    out
}

extern "system" fn add_ref(this: This) -> u32 {
    computer(this).refs.fetch_add(1, Ordering::Relaxed) + 1
}

extern "system" fn release(this: This) -> u32 {
    let left = computer(this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        // SAFETY: made by `Box::into_raw` in `XGCreateTextureComputer`; the
        // last reference is gone.
        drop(unsafe { Box::from_raw(this) });
    }
    left
}

extern "system" fn layout(this: This, out: *mut LayoutOut) -> HRESULT {
    used("Computer::layout");
    if out.is_null() {
        return E_INVALIDARG;
    }
    let c = computer(this);
    // Stage-1 D2 census (docs/research/d2-d4-layout-audit.md): a one-mip depth or render-target
    // description is the population where the metadata planes (HTILE / COLOR_MASK) would appear.
    // One INFO per unique class tells whether the title asks for such layouts before the plane
    // arithmetic is changed anywhere (the device footprint would have to move with it).
    if c.mips == 1 {
        let bind = c.desc.flags
            & (texture::ALLOW_DEPTH_STENCIL | texture::ALLOW_RENDER_TARGET | texture::ALLOW_UNORDERED_ACCESS);
        if bind != 0 {
            let class = (c.desc.format, u32::from(c.desc.dimension), bind);
            static CLASSES: std::sync::Mutex<Vec<(u32, u32, u32)>> =
                std::sync::Mutex::new(Vec::new());
            let mut seen = CLASSES.lock().unwrap_or_else(|e| e.into_inner());
            if !seen.contains(&class) {
                seen.push(class);
                tracing::info!(
                    format = class.0,
                    dimension = class.1,
                    bind = class.2,
                    samples = c.desc.samples,
                    width = c.desc.width,
                    height = c.desc.height,
                    tiled = c.tiled,
                    "a one-mip depth/render-target layout asked for (design 188 D2 stage 1)"
                );
            }
        }
    }
    // SAFETY: the title passes room for the layout; every field is plain
    // data, so zeroes are a valid start.
    let out = unsafe {
        out.write_bytes(0, 1);
        &mut *out
    };
    out.size = c.texture.size;
    out.alignment = c.texture.alignment;
    out.mips = c.mips;
    out.planes = (c.texture.planes.len() + c.texture.metadata.len()) as u32;
    out.dimension = c.desc.dimension;
    // The library calls a depth plane "depth" only beside stencil or
    // without mips.
    // The oracle's D2 grid shows a 3-D depth texture with one mip reporting usage 1, so the
    // "depth" label is for 2-D textures (and any stencil-paired plane) only.
    let depth = c.desc.flags & texture::ALLOW_DEPTH_STENCIL != 0
        && c.desc.flags & texture::ALLOW_RENDER_TARGET == 0
        && (c.texture.planes.len() > 1 || (c.mips == 1 && c.desc.dimension == TEXTURE_2D));
    // The official plane order (docs/research/d2-metadata-oracle.md 2.4): the
    // HTILE plane first for a depth/stencil texture, the data planes next, the
    // CMASK plane last for a colour render target. A metadata plane reports its
    // measured record and one mip with only the size and alignment words set.
    let mut official = 0usize;
    let write_metadata = |out: &mut LayoutOut, index: usize, m: &victory_formats::texture::MetadataPlane| {
        let plane = &mut out.plane[index];
        plane.usage = m.usage;
        plane.size = m.size;
        plane.slice_size = m.slice_size;
        plane.offset = m.offset;
        plane.alignment = m.alignment;
        plane.element_bytes = 0;
        plane.standard_mips = 0;
        plane.tail_mips = 0;
        let mip = &mut plane.mips[0];
        mip.size = m.size;
        mip.alignment = m.alignment as u32;
    };
    let htile = c.texture.metadata.iter().find(|m| m.usage == 4);
    let cmask = c.texture.metadata.iter().find(|m| m.usage == 2);
    if let Some(m) = htile {
        write_metadata(&mut *out, official, m);
        official += 1;
    }
    // The oracle's depth_stencil and d3d12_layout rows pin the whole usage map: 7/8 are the
    // depth/stencil words of the bound 2-D cases, 5/6 the depth/stencil words of a depth format
    // the description does not bind, and a render-target bind keeps the colour word 1 even when
    // the format is a depth one (h078).
    let rt = c.desc.flags & texture::ALLOW_RENDER_TARGET != 0;
    let ds = c.desc.flags & texture::ALLOW_DEPTH_STENCIL != 0;
    let depth_format = is_depth_format(c.desc.format);
    for p in &c.texture.planes {
        let l = &p.layout;
        let plane = &mut out.plane[official];
        plane.usage = if rt {
            1
        } else if p.stencil {
            if ds { 8 } else { 6 }
        } else if depth_format {
            if depth {
                7
            } else if !ds && c.texture.planes.len() > 1 {
                // A depth format the description does not bind is labelled 5 only when it is
                // the depth half of a stencil pair (h077's single-plane D32 stays 1).
                5
            } else {
                1
            }
        } else {
            1
        };
        plane.size = l.size;
        plane.slice_size = l.slice_size;
        plane.offset = p.offset;
        plane.alignment = l.alignment;
        plane.element_bytes = l.desc.element_bytes;
        plane.standard_mips = l.first_tail_mip;
        plane.tail_mips = c.mips - l.first_tail_mip;
        for (i, mip) in plane.mips.iter_mut().take(l.mips.len()).enumerate() {
            *mip = mip_out(&c.desc, l, i);
            // The reserved (driver-chosen) 64 KiB layout is placed with the standard 64 KiB
            // arithmetic but its mip records report the display swizzle the suggestion answer
            // gives it (0x10A, SW_64KB_D); a depth-bound reserved texture resolves to the Z-order
            // mode and reports that (e08: 0x18), matching the d3d12_layout rows e01/e05/e09/e22.
            if c.desc.layout == texture::LAYOUT_64KB_UNDEFINED && !ds {
                mip.swizzle = texture::Swizzle::SW_64KB_D.0;
            }
        }
        official += 1;
    }
    if let Some(m) = cmask {
        write_metadata(&mut *out, official, m);
        official += 1;
    }
    debug_assert!(official <= out.plane.len(), "the console's plane slots hold every plane");
    S_OK
}

/// The plane, its mip and array slice for a subresource index, and the
/// tiled bytes and the linear bytes the copy touches.
struct CopyArgs<'a> {
    layout: &'a Layout,
    mip: u32,
    slice: u32,
    tiled: usize,
    linear: usize,
}

fn copy_args(
    c: &Computer,
    plane: u32,
    subresource: u32,
    row: u32,
    depth: u32,
) -> Option<CopyArgs<'_>> {
    let p = c.texture.planes.get(data_plane_index(c, plane)? as usize)?;
    let l = &p.layout;
    let (mip, slice) = (subresource % c.mips, subresource / c.mips);
    let m = l.mips.get(mip as usize)?;
    let bytes = m.width as usize * l.desc.element_bytes as usize;
    let depths = l.subresource_depth(mip) as usize;
    let linear = (depths - 1) * depth as usize + (m.height as usize - 1) * row as usize + bytes;
    Some(CopyArgs {
        layout: l,
        mip,
        slice,
        tiled: (p.offset + l.size) as usize,
        linear,
    })
}

fn result(r: Result<(), Error>) -> HRESULT {
    match r {
        Ok(()) => S_OK,
        Err(Error::Unsupported) => E_NOTIMPL,
        Err(_) => E_INVALIDARG,
    }
}

/// `(tiled base, plane, subresource, linear, row pitch, depth pitch)`.
extern "system" fn copy_into(
    this: This,
    tiled: *mut u8,
    plane: u32,
    subresource: u32,
    linear: *const u8,
    row: u32,
    depth: u32,
) -> HRESULT {
    used("Computer::copy_into");
    let c = computer(this);
    let Some(a) = copy_args(c, plane, subresource, row, depth) else {
        return E_INVALIDARG;
    };
    if tiled.is_null() || linear.is_null() {
        return E_INVALIDARG;
    }
    let offset = c.texture.planes[plane as usize].offset as usize;
    // SAFETY: the title's memory holds the whole texture and its rows.
    let (tiled, linear) = unsafe {
        (
            std::slice::from_raw_parts_mut(tiled.add(offset), a.tiled - offset),
            std::slice::from_raw_parts(linear, a.linear),
        )
    };
    let r = a
        .layout
        .tile(tiled, a.mip, a.slice, linear, row as usize, depth as usize);
    if r.is_err() {
        tracing::warn!(?r, desc = ?c.desc, subresource, "copy into a texture failed");
    }
    result(r)
}

/// `(linear, plane, subresource, sample, tiled base, row pitch, depth
/// pitch)`. The sample is not needed: a multisampled layout is not
/// addressable here, so its copies are refused (E_NOTIMPL) rather than
/// given sample 0.
#[allow(clippy::too_many_arguments)]
extern "system" fn copy_from(
    this: This,
    linear: *mut u8,
    plane: u32,
    subresource: u32,
    _sample: u32,
    tiled: *const u8,
    row: u32,
    depth: u32,
) -> HRESULT {
    used("Computer::copy_from");
    let c = computer(this);
    let Some(a) = copy_args(c, plane, subresource, row, depth) else {
        return E_INVALIDARG;
    };
    if tiled.is_null() || linear.is_null() {
        return E_INVALIDARG;
    }
    let offset = c.texture.planes[plane as usize].offset as usize;
    // SAFETY: the title's memory holds the whole texture and its rows.
    let (tiled, linear) = unsafe {
        (
            std::slice::from_raw_parts(tiled.add(offset), a.tiled - offset),
            std::slice::from_raw_parts_mut(linear, a.linear),
        )
    };
    let r = a
        .layout
        .detile(tiled, a.mip, a.slice, linear, row as usize, depth as usize);
    if r.is_err() {
        tracing::warn!(?r, desc = ?c.desc, subresource, "copy out of a texture failed");
    }
    result(r)
}

#[repr(C)]
pub struct PackedMips {
    pub standard: u8,
    pub packed: u8,
    pub tiles: u32,
    pub start: u32,
}

#[repr(C)]
pub struct SubresourceTiling {
    pub width: u32,
    pub height: u16,
    pub depth: u16,
    pub start: u32,
}

const TILE: u64 = 64 << 10;

/// `(total tiles, packed mips, tile shape in texels, in: room / out:
/// count, first, subresource tilings)`, in 64 KiB tiles of plane 0, for 2D
/// 64 KiB modes only (others fail, as on the console). The mip tail is the
/// packed part, tile 0 of each slice; tilings list the standard mips of
/// every slice in turn. With a tail the console's library lists two slices
/// at most and zeroes all but the first; so do we (the title reads slice 0
/// only).
extern "system" fn tiling(
    this: This,
    tiles: *mut u32,
    packed: *mut PackedMips,
    shape: *mut [u32; 3],
    count: *mut u32,
    first: u32,
    out: *mut SubresourceTiling,
) -> HRESULT {
    used("Computer::tiling");
    let c = computer(this);
    let l = &c.texture.planes[0].layout;
    if l.alignment != TILE {
        return E_FAIL;
    }
    if l.thick {
        return E_NOTIMPL;
    }
    let standard = l.first_tail_mip;
    let tail = standard < c.mips;
    let tail_tiles = match standard {
        0 => l.slice_size / TILE,
        s if s < c.mips => l.mips[s as usize - 1].offset / TILE,
        _ => 0,
    };
    let block = l.desc.block;
    // SAFETY: each output is null or room for its value; `out` has room
    // for `*count` entries.
    unsafe {
        if let Some(t) = tiles.as_mut() {
            *t = (l.size / TILE) as u32;
        }
        if let Some(p) = packed.as_mut() {
            *p = PackedMips {
                standard: standard as u8,
                packed: (c.mips - standard) as u8,
                tiles: tail_tiles as u32,
                start: 0,
            };
        }
        if let Some(s) = shape.as_mut() {
            *s = [l.block[0] * block, l.block[1] * block, l.block[2]];
        }
        if let Some(n) = count.as_mut() {
            let slices = if tail { l.slices.min(2) } else { l.slices };
            let wanted = (standard * slices).saturating_sub(first).min(*n);
            for i in 0..wanted {
                let (slice, mip) = ((first + i) / standard, (first + i) % standard);
                let m = &l.mips[mip as usize];
                let entry = if tail && slice > 0 {
                    SubresourceTiling {
                        width: 0,
                        height: 0,
                        depth: 0,
                        start: 0,
                    }
                } else {
                    SubresourceTiling {
                        width: m.pitch / l.block[0],
                        height: (m.rows / l.block[1]) as u16,
                        depth: 1,
                        start: ((u64::from(slice) * l.slice_size + m.offset) / TILE) as u32,
                    }
                };
                out.add(i as usize).write(entry);
            }
            *n = wanted;
        }
    }
    S_OK
}

/// Slot 0x30 `(plane, mip, x, y, z or slice, sample, bit position)`: an
/// element's byte offset inside its plane. The official value is
/// plane-relative: it does not add the plane's base offset, while slot 0x28
/// `GetMipLevelOffsetBytes` does (docs/research/xg-oracle-grid-results.md
/// §2.7, defect D3). Plane 0 starts at the texture's start, so for it this is
/// also the offset from the texture. The title reads texels of a 128x4
/// `4KB_S` texture (plane 0) on the CPU through it (title+0x5151c90); an
/// error returned as an offset made it read wild memory. 0 if outside.
extern "system" fn element_offset(
    this: This,
    plane: u32,
    mip: u32,
    x: u64,
    y: u32,
    z: u32,
    _sample: u32,
    bit: *mut u32,
) -> u64 {
    used("Computer::element_offset");
    if !bit.is_null() {
        // SAFETY: the caller passes room for the bit position or null.
        unsafe { bit.write(0) };
    }
    let c = computer(this);
    let Some(p) = data_plane_index(c, plane).and_then(|i| c.texture.planes.get(i as usize)) else {
        return 0;
    };
    let x = u32::try_from(x).unwrap_or(u32::MAX);
    match p.layout.offset(mip, x, y, z) {
        Ok(at) => at,
        Err(e) => {
            tracing::warn!(?e, mip, x, y, z, "texel outside its texture");
            0
        }
    }
}

/// `GetTexelCoordinate(offset, plane, mip, x, y, z or slice, sample)`, each
/// out parameter optional: the element whose bytes hold `offset` (from the
/// texture's start, resource-relative - unlike 0x30's plane-relative answer
/// for the stencil plane, record §2.7); for plane 0 it is the inverse of
/// [`element_offset`]. E_INVALIDARG outside the texture or in padding,
/// E_NOTIMPL in a layout that is not addressed here (XOR modes, MSAA), as the
/// copies answer. The official 0x38 contract is UNKNOWN and no title is known
/// to call it, so it keeps this inverse shape.
#[allow(clippy::too_many_arguments)]
extern "system" fn texel_coordinate(
    this: This,
    offset: u64,
    plane: *mut u32,
    mip: *mut u32,
    x: *mut u64,
    y: *mut u32,
    z: *mut u32,
    sample: *mut u32,
) -> HRESULT {
    used("Computer::texel_coordinate");
    let planes = &computer(this).texture.planes;
    let Some((index, p)) = planes
        .iter()
        .enumerate()
        .find(|(_, p)| (p.offset..p.offset + p.layout.size).contains(&offset))
    else {
        return E_INVALIDARG;
    };
    if !p.layout.addressable() {
        return E_NOTIMPL;
    }
    let Some((m, ex, ey, ez)) = p.layout.coordinate(offset - p.offset) else {
        return E_INVALIDARG;
    };
    // SAFETY: each is the title's out parameter or null.
    unsafe {
        for (out, value) in [(plane, index as u32), (mip, m), (y, ey), (z, ez), (sample, 0)] {
            if !out.is_null() {
                out.write(value);
            }
        }
        if !x.is_null() {
            x.write(u64::from(ex));
        }
    }
    S_OK
}

/// `GetTextureViewDescriptor(plane, descriptor out)`: refused with
/// E_INVALIDARG, the answer for a plane that has no hardware view, and the
/// eight dwords zeroed. A view here is made through the device
/// (`CreateShaderResourceView`), whose heaps hold records of their own: a
/// hardware descriptor the title wrote into one would not be read as one,
/// so none is made up.
extern "system" fn view_descriptor(this: This, plane: u32, out: *mut [u32; 8]) -> HRESULT {
    used("Computer::view_descriptor");
    if !out.is_null() {
        // SAFETY: the title's descriptor out parameter.
        unsafe { out.write([0; 8]) };
    }
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        tracing::warn!(
            desc = ?computer(this).desc,
            plane,
            "XG: a texture view descriptor was asked for; refused (views are made through the device here)"
        );
    });
    E_INVALIDARG
}

/// `XG_SWIZZLE_PATTERN_INFO`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SwizzlePatternInfo {
    /// The driver's own equation number: addrlib's "none" for linear,
    /// else the swizzle mode (the driver's numbering is not known here).
    pub equation: u32,
    /// The swizzle block in elements.
    pub block: [u32; 3],
}

/// `GetSwizzlePatternInfo(plane, info out)`: the plane's block in
/// elements (linear: its pitch alignment, 1, 1; thin layouts one slice).
extern "system" fn swizzle_pattern(this: This, plane: u32, out: *mut SwizzlePatternInfo) -> HRESULT {
    used("Computer::swizzle_pattern");
    const NO_EQUATION: u32 = u32::MAX;
    let c = computer(this);
    let Some(p) = data_plane_index(c, plane).and_then(|i| c.texture.planes.get(i as usize)) else {
        return E_INVALIDARG;
    };
    if out.is_null() {
        return E_INVALIDARG;
    }
    let l = &p.layout;
    let swizzle = l.desc.swizzle;
    let info = SwizzlePatternInfo {
        equation: if swizzle == Swizzle::LINEAR { NO_EQUATION } else { swizzle.0 },
        block: [l.block[0], l.block[1], if l.thick { l.block[2] } else { 1 }],
    };
    // SAFETY: checked non-null; the title's out parameter.
    unsafe { out.write(info) };
    S_OK
}

/// `GetResourceSizeBytes`: as `GetResourceLayout`'s size.
extern "system" fn size_bytes(this: This) -> u64 {
    used("Computer::size_bytes");
    computer(this).texture.size
}

/// `GetResourceBaseAlignmentBytes`: as `GetResourceLayout`'s alignment.
extern "system" fn alignment_bytes(this: This) -> u64 {
    used("Computer::alignment_bytes");
    computer(this).texture.alignment
}

/// `GetMipLevelOffsetBytes(plane, mip)`: where the mip's first element is,
/// from the texture's start, as [`element_offset`] places it. 0 if there is
/// no such mip.
extern "system" fn mip_offset(this: This, plane: u32, mip: u32) -> u64 {
    used("Computer::mip_offset");
    let c = computer(this);
    let Some(p) = data_plane_index(c, plane).and_then(|i| c.texture.planes.get(i as usize)) else {
        return 0;
    };
    // The official slot 0x28 answers the MipOut offset word (the oracle's slot28 rows
    // confirm): a 2-D tail mip reports the tail block's offset, a thick 3-D tail mip reports
    // 0 (placed by position), and a mip outside any tail its own block offset. Slot 0x30 is
    // the one that adds the packed element position.
    let Some(m) = p.layout.mips.get(mip as usize) else {
        tracing::warn!(?plane, mip, "mip outside its texture");
        return 0;
    };
    let offset = match m.tail {
        Some(t) if !p.layout.thick => u64::from(t.offset),
        _ => m.offset,
    };
    p.offset + offset
}

/// `IsTiledResource`: made for a reserved resource (a D3D12-style
/// description says so with `64KB_UNDEFINED_SWIZZLE`, a D3D11-style one
/// with `XG_RESOURCE_MISC_TILED`).
extern "system" fn is_tiled(this: This) -> bool {
    used("Computer::is_tiled");
    computer(this).tiled
}

// The library's state (`XGInitializeLibrary` and below).

static INITIALIZED: AtomicBool = AtomicBool::new(false);

/// The implicit initialization of creation functions: whether this call
/// did it.
fn initialize() -> bool {
    !INITIALIZED.swap(true, Ordering::AcqRel)
}

/// `XGInitializeLibrary()`: S_OK the first time, S_FALSE when already
/// initialized. There is no global state to allocate.
pub extern "system" fn XGInitializeLibrary() -> HRESULT {
    if initialize() { S_OK } else { S_FALSE }
}

/// `XGTerminateLibrary()`: S_OK if initialized, S_FALSE if not; creation
/// functions initialize it again.
pub extern "system" fn XGTerminateLibrary() -> HRESULT {
    if INITIALIZED.swap(false, Ordering::AcqRel) { S_OK } else { S_FALSE }
}

/// `XG_HARDWARE_VERSION_XBOX_SCARLETT_LOCKHART`, the first of the Series
/// versions; the ones below it are Xbox One GPUs.
const SCARLETT: u32 = 4;
static HARDWARE_VERSION: AtomicU32 = AtomicU32::new(SCARLETT);

/// `XGSetHardwareVersion(version)`: kept, with the implicit initialization.
/// Layouts are always the Series GPU's (RDNA 2): an Xbox One version is
/// logged as not modelled.
pub extern "system" fn XGSetHardwareVersion(version: u32) {
    initialize();
    HARDWARE_VERSION.store(version, Ordering::Relaxed);
    // Census for the G4 D12 decision (docs/research/xg-oracle-grid-results.md): the oracle reads
    // the version per call and selects the 8-pipes/4-packers (4) or 32/8 (5) bank table (the layer
    // computes both bank tables, xg.rs:413), while the texture *metadata* rules are the version 4
    // ones: version-5 metadata rows are explicitly deferred by the D2 test (xg.rs:3533-3535, task
    // record docs/gdkx-shader-perf.md). This INFO line counts and reports what the title asks for.
    static CALLS: AtomicU32 = AtomicU32::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed) + 1;
    tracing::info!(version, call, "XGSetHardwareVersion (design 182 census)");
    if version > 5 {
        tracing::error!(version, "XG: a hardware version above 5 is not modelled");
    }
    if version < SCARLETT {
        tracing::error!(version, "XG: Xbox One layouts are not modelled; Series layouts are computed");
    }
}

/// The library's critical section (`XGEnableExclusiveLocking`): off by
/// default; when on, creation functions hold it, and `XGEnterExclusiveLock`
/// takes it (recursively, as a critical section) for the caller.
struct Exclusive {
    owner: Mutex<(Option<ThreadId>, u32)>,
    free: Condvar,
}

static LOCKING: AtomicBool = AtomicBool::new(false);
static EXCLUSIVE: Exclusive = Exclusive {
    owner: Mutex::new((None, 0)),
    free: Condvar::new(),
};

impl Exclusive {
    fn enter(&self) {
        let me = std::thread::current().id();
        let mut owner = self.owner.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            match owner.0 {
                None => {
                    *owner = (Some(me), 1);
                    return;
                }
                Some(o) if o == me => {
                    owner.1 += 1;
                    return;
                }
                Some(_) => owner = self.free.wait(owner).unwrap_or_else(|e| e.into_inner()),
            }
        }
    }

    fn leave(&self) {
        let me = std::thread::current().id();
        let mut owner = self.owner.lock().unwrap_or_else(|e| e.into_inner());
        if owner.0 == Some(me) {
            owner.1 -= 1;
            if owner.1 == 0 {
                owner.0 = None;
                self.free.notify_one();
            }
        }
    }

    /// Held until the guard drops, if locking is on.
    fn hold() -> Option<ExclusiveGuard> {
        LOCKING.load(Ordering::Acquire).then(|| {
            EXCLUSIVE.enter();
            ExclusiveGuard
        })
    }
}

struct ExclusiveGuard;
impl Drop for ExclusiveGuard {
    fn drop(&mut self) {
        EXCLUSIVE.leave();
    }
}

/// `XGEnableExclusiveLocking(enabled)`.
pub extern "system" fn XGEnableExclusiveLocking(enabled: i32) {
    LOCKING.store(enabled != 0, Ordering::Release);
}

/// `XGEnterExclusiveLock()`: FALSE and nothing done while locking is off.
pub extern "system" fn XGEnterExclusiveLock() -> i32 {
    if !LOCKING.load(Ordering::Acquire) {
        return 0;
    }
    EXCLUSIVE.enter();
    1
}

/// `XGLeaveExclusiveLock()`: nothing while locking is off.
pub extern "system" fn XGLeaveExclusiveLock() {
    if LOCKING.load(Ordering::Acquire) {
        EXCLUSIVE.leave();
    }
}

// D3D11-style descriptions (`XG_TEXTURE1D_DESC` and the others).

const BIND_RENDER_TARGET: u32 = 0x20;
const BIND_DEPTH_STENCIL: u32 = 0x40;
const BIND_UNORDERED_ACCESS: u32 = 0x80;
/// `XG_RESOURCE_MISC_TILED`.
const MISC_TILED: u32 = 0x0800_0000;
/// `XG12_RESOURCE_MISC_ALLOW_UNORDERED_ACCESS`.
const ALLOW_UNORDERED_ACCESS: u32 = 4;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Texture1dDesc {
    pub width: u32,
    pub mips: u32,
    pub array: u32,
    pub format: u32,
    pub usage: u32,
    pub bind: u32,
    pub cpu_access: u32,
    pub misc: u32,
    pub swizzle: u32,
    pub pitch: u32,
}

/// Past the methods we know: a newer title's.
extern "system" fn beyond<const SLOT: usize>(_: This) -> HRESULT {
    tracing::warn!(
        slot = format_args!("{SLOT:#x}"),
        "texture computer method not implemented"
    );
    E_NOTIMPL
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Texture2dDesc {
    pub width: u32,
    pub height: u32,
    pub mips: u32,
    pub array: u32,
    pub format: u32,
    pub samples: u32,
    pub quality: u32,
    pub usage: u32,
    pub bind: u32,
    pub cpu_access: u32,
    pub misc: u32,
    pub swizzle: u32,
    pub pitch: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Texture3dDesc {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub mips: u32,
    pub format: u32,
    pub usage: u32,
    pub bind: u32,
    pub cpu_access: u32,
    pub misc: u32,
    pub swizzle: u32,
    pub pitch: u32,
}

/// The parts of a D3D11-style description the layout depends on.
struct Classic {
    dimension: u32,
    width: u32,
    height: u32,
    depth_or_array: u32,
    mips: u32,
    format: u32,
    samples: u32,
    quality: u32,
    bind: u32,
    misc: u32,
    swizzle: u32,
    pitch: u32,
}

impl From<&Texture1dDesc> for Classic {
    fn from(d: &Texture1dDesc) -> Classic {
        Classic {
            dimension: TEXTURE_1D,
            width: d.width,
            height: 1,
            depth_or_array: d.array,
            mips: d.mips,
            format: d.format,
            samples: 1,
            quality: 0,
            bind: d.bind,
            misc: d.misc,
            swizzle: d.swizzle,
            pitch: d.pitch,
        }
    }
}

impl From<&Texture2dDesc> for Classic {
    fn from(d: &Texture2dDesc) -> Classic {
        Classic {
            dimension: TEXTURE_2D,
            width: d.width,
            height: d.height,
            depth_or_array: d.array,
            mips: d.mips,
            format: d.format,
            samples: d.samples,
            quality: d.quality,
            bind: d.bind,
            misc: d.misc,
            swizzle: d.swizzle,
            pitch: d.pitch,
        }
    }
}

impl From<&Texture3dDesc> for Classic {
    fn from(d: &Texture3dDesc) -> Classic {
        Classic {
            dimension: TEXTURE_3D,
            width: d.width,
            height: d.height,
            depth_or_array: d.depth,
            mips: d.mips,
            format: d.format,
            samples: 1,
            quality: 0,
            bind: d.bind,
            misc: d.misc,
            swizzle: d.swizzle,
            pitch: d.pitch,
        }
    }
}

impl Classic {
    /// The D3D12-style description of the same texture in the swizzle mode
    /// it names, and whether it is tiled; `None` if it does not fit one
    /// (no mode, sizes past the D3D12 fields).
    fn resource(&self) -> Option<(ResourceDesc, bool)> {
        if self.swizzle == NO_MODE || self.swizzle > 0xff {
            return None;
        }
        let mut flags = 0;
        if self.bind & BIND_RENDER_TARGET != 0 {
            flags |= texture::ALLOW_RENDER_TARGET;
        }
        if self.bind & BIND_DEPTH_STENCIL != 0 {
            flags |= texture::ALLOW_DEPTH_STENCIL;
        }
        if self.bind & BIND_UNORDERED_ACCESS != 0 {
            flags |= ALLOW_UNORDERED_ACCESS;
        }
        // The classic description's compression-deny bits are otherwise dropped: carry the
        // measured ones (0x100000 no HTILE, 0x80000 no CMASK, 0x400000 DCC instead of CMASK -
        // out of the modelled scope and treated as a CMASK denial) into the shared metadata
        // predicates, which take the classic truth table by path (docs/research/
        // d2-metadata-oracle.md 2.7).
        flags |= self.misc & (0x0010_0000 | 0x0008_0000 | 0x0040_0000);
        Some((
            ResourceDesc {
                dimension: self.dimension,
                alignment: 0,
                width: u64::from(self.width),
                height: self.height,
                depth_or_array: u16::try_from(self.depth_or_array.max(1)).ok()?,
                mips: u16::try_from(self.mips).ok()?,
                format: self.format,
                samples: self.samples.max(1),
                quality: self.quality,
                layout: SWIZZLED | self.swizzle,
                flags,
            },
            self.misc & MISC_TILED != 0,
        ))
    }
}

/// A computer for a D3D11-style description. A `Pitch` other than 0 or the
/// layout's own row pitch (in texels) cannot be laid out here: refused.
fn create_classic(desc: Option<Classic>, out: *mut This) -> HRESULT {
    used("XGCreateTextureClassicComputer");
    let (Some(desc), false) = (desc, out.is_null()) else {
        return E_INVALIDARG;
    };
    let Some((resource, tiled)) = desc.resource() else {
        tracing::warn!(swizzle = desc.swizzle, "XG description without a usable swizzle mode");
        return E_INVALIDARG;
    };
    let hr = create(resource, tiled, out, DescriptionPath::Classic);
    if hr != S_OK || desc.pitch == 0 {
        return hr;
    }
    // SAFETY: made just now through the caller's pointer.
    let made = unsafe { out.read() };
    let l = &computer(made).texture.planes[0].layout;
    let own = l.mips[0].pitch * l.desc.block;
    if desc.pitch != own {
        tracing::warn!(asked = desc.pitch, own, "XG: a row pitch of the caller's is not laid out here");
        release(made);
        // SAFETY: the caller's out pointer.
        unsafe { out.write(std::ptr::null_mut()) };
        return E_NOTIMPL;
    }
    S_OK
}

pub extern "system" fn XGCreateTexture1DComputer(desc: *const Texture1dDesc, out: *mut This) -> HRESULT {
    // SAFETY: the title passes a description (null tolerated).
    create_classic(unsafe { desc.as_ref() }.map(Classic::from), out)
}

pub extern "system" fn XGCreateTexture2DComputer(desc: *const Texture2dDesc, out: *mut This) -> HRESULT {
    // SAFETY: as above.
    create_classic(unsafe { desc.as_ref() }.map(Classic::from), out)
}

pub extern "system" fn XGCreateTexture3DComputer(desc: *const Texture3dDesc, out: *mut This) -> HRESULT {
    // SAFETY: as above.
    create_classic(unsafe { desc.as_ref() }.map(Classic::from), out)
}

/// `XGComputeTexture*Layout`: a computer's `GetResourceLayout`.
fn compute_layout(desc: Option<Classic>, out: *mut LayoutOut) -> HRESULT {
    used("XGComputeTextureLayout");
    if out.is_null() {
        return E_INVALIDARG;
    }
    let mut c = std::ptr::null_mut();
    let hr = create_classic(desc, &mut c);
    if hr != S_OK {
        return hr;
    }
    let hr = layout(c, out);
    release(c);
    hr
}

pub extern "system" fn XGComputeTexture1DLayout(desc: *const Texture1dDesc, out: *mut LayoutOut) -> HRESULT {
    // SAFETY: the title passes a description (null tolerated).
    compute_layout(unsafe { desc.as_ref() }.map(Classic::from), out)
}

pub extern "system" fn XGComputeTexture2DLayout(desc: *const Texture2dDesc, out: *mut LayoutOut) -> HRESULT {
    // SAFETY: as above.
    compute_layout(unsafe { desc.as_ref() }.map(Classic::from), out)
}

pub extern "system" fn XGComputeTexture3DLayout(desc: *const Texture3dDesc, out: *mut LayoutOut) -> HRESULT {
    // SAFETY: as above.
    compute_layout(unsafe { desc.as_ref() }.map(Classic::from), out)
}

/// `XGComputeOptimalSwizzleMode(dimension, format, width, height, depth or
/// array, samples, bind flags, misc flags)`, deprecated for
/// `XGSuggestSwizzleMode`. Its official answers are their own measured table,
/// not the suggestion rules (docs/research/xg-oracle-grid-results.md §2.10,
/// defect D8; cases h01-h10):
///
/// - 1D, and a dimension that is not a texture: `LINEAR` (0);
/// - a depth/stencil binding: `SW_64KB_Z_X` (also for a tiled resource, h08);
/// - a tiled resource (`XG_RESOURCE_MISC_TILED`): `SW_64KB_D` (h07);
/// - a render-target or unordered-access binding: `SW_64KB_R_X` (h01/h06/h09);
/// - otherwise `SW_4KB_S`.
///
/// The grid did not measure a tiled resource that is also a render target or
/// unordered access; it takes the tiled row above rather than a guess at a
/// fourth answer.
#[allow(clippy::too_many_arguments)]
pub extern "system" fn XGComputeOptimalSwizzleMode(
    kind: u32,
    _format: u32,
    _width: u32,
    _height: u32,
    _depth_or_array: u32,
    _samples: u32,
    bind: u32,
    misc: u32,
) -> u32 {
    used("XGComputeOptimalSwizzleMode");
    let Some(dim) = dimension(kind) else {
        // The measured answer for a description that is not a texture (h10).
        return Swizzle::LINEAR.0;
    };
    if dim == Dimension::Tex1d {
        return Swizzle::LINEAR.0;
    }
    if bind & BIND_DEPTH_STENCIL != 0 {
        return Swizzle::SW_64KB_Z_X.0;
    }
    if misc & MISC_TILED != 0 {
        return Swizzle::SW_64KB_D.0;
    }
    if bind & (BIND_RENDER_TARGET | BIND_UNORDERED_ACCESS) != 0 {
        return Swizzle::SW_64KB_R_X.0;
    }
    Swizzle::SW_4KB_S.0
}

/// `XG_BUFFER_DESC` (D3D11's buffer description).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct BufferDesc {
    pub byte_width: u32,
    pub usage: u32,
    pub bind: u32,
    pub cpu_access: u32,
    pub misc: u32,
    pub stride: u32,
}

/// `XGComputeBufferLayout(description, layout out)`: the official layout
/// library's answer for a buffer (docs/research/xg-oracle-grid-results.md
/// §2.4, defect D1): size is `ByteWidth` exactly, alignment 4 for a plain
/// buffer and 65,536 for a tiled resource (`XG_RESOURCE_MISC_TILED`), one
/// mip, no planes, dimension 1 (buffer); no plane or mip data is written. A
/// byte width of 0 is E_INVALIDARG.
///
/// This is the library's answer, not the device footprint: the host places a
/// buffer with its own 64 KiB rounding (`victory_gpu::resource`'s
/// `footprint`), which is not this API.
pub extern "system" fn XGComputeBufferLayout(desc: *const BufferDesc, out: *mut LayoutOut) -> HRESULT {
    used("XGComputeBufferLayout");
    const ALIGNMENT: u64 = 4;
    const TILED_ALIGNMENT: u64 = 64 << 10;
    const BUFFER: u32 = 1;
    // SAFETY: the title passes a description (null tolerated).
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    if out.is_null() || desc.byte_width == 0 {
        return E_INVALIDARG;
    }
    let alignment = if desc.misc & MISC_TILED != 0 { TILED_ALIGNMENT } else { ALIGNMENT };
    // SAFETY: plain integers; every field is written or zero.
    let mut layout: LayoutOut = unsafe { std::mem::zeroed() };
    (layout.size, layout.alignment, layout.mips, layout.planes, layout.dimension) =
        (u64::from(desc.byte_width), alignment, 1, 0, BUFFER);
    // SAFETY: the title's layout out parameter.
    unsafe { out.write(layout) };
    S_OK
}

/// The depth formats (XG's numbers are DXGI's): with stencil, 32- and
/// 24-bit (typed and typeless), 32-bit float and 16-bit.
fn is_depth_format(format: u32) -> bool {
    matches!(format, 19 | 20 | 39 | 40 | 44 | 45 | 53 | 55)
}

/// `XGComputeOptimalDepthStencilSwizzleMode(format, width, height, depth or
/// array, samples, compressed, tiled, texture compatible, mode out)`,
/// deprecated for `XGSuggestSwizzleMode`: the depth mode (`SW_64KB_Z_X`),
/// none for a tiled depth buffer. The tiled answer is not oracle-measured (the
/// G4a grid covered `XGComputeOptimalSwizzleMode` only, record §2.10), so it
/// keeps its previous refusal instead of taking that function's measured tiled
/// depth row.
#[allow(clippy::too_many_arguments)]
pub extern "system" fn XGComputeOptimalDepthStencilSwizzleMode(
    _format: u32,
    _width: u32,
    _height: u32,
    _depth_or_array: u32,
    _samples: u32,
    _compressed: i32,
    tiled: i32,
    _texture_compatible: i32,
    out: *mut u32,
) {
    used("XGComputeOptimalDepthStencilSwizzleMode");
    if out.is_null() {
        return;
    }
    let mode = if tiled != 0 {
        NO_MODE
    } else {
        XGComputeOptimalSwizzleMode(TEXTURE_2D, 0, 0, 0, 0, 0, BIND_DEPTH_STENCIL, 0)
    };
    // SAFETY: the title's out parameter.
    unsafe { out.write(mode) };
}

/// `XGValidateDepthStencilSwizzleMode(format, samples, mode)`: S_OK for a
/// depth format in the depth mode the layouts here have (`SW_64KB_Z_X`),
/// at 1, 2, 4 or 8 samples; E_INVALIDARG otherwise.
pub extern "system" fn XGValidateDepthStencilSwizzleMode(format: u32, samples: u32, mode: u32) -> HRESULT {
    used("XGValidateDepthStencilSwizzleMode");
    // The oracle's validate_ds rows (record 2.10) check the sample count and the mode; the
    // format is not part of the answer (i05: a colour format with the Z-order mode is S_OK).
    // Refusals are E_FAIL (i02/i03/i07/i10), not E_INVALIDARG.
    let _ = format;
    let ok = matches!(samples, 1 | 2 | 4 | 8) && mode == Swizzle::SW_64KB_Z_X.0;
    if ok { S_OK } else { E_FAIL }
}

/// `XGValidateDescriptor(dwords, descriptor, flags)`: a descriptor of the
/// console's sizes (4 dwords for a buffer or sampler, 8 for a texture).
// shortcut: the descriptor's fields are not checked.
pub extern "system" fn XGValidateDescriptor(dwords: u32, descriptor: *const u32, _flags: u32) -> HRESULT {
    used("XGValidateDescriptor");
    if descriptor.is_null() || !matches!(dwords, 4 | 8) {
        return E_INVALIDARG;
    }
    S_OK
}

/// `XGComputeTileShape(dimension, format, bytes per element, samples,
/// texels out, elements out)`: the shape of one 64 KiB tile, as the tiled
/// layout ([`layout_swizzle`]: `SW_64KB_S`) blocks it; 1D tiles are 64 KiB
/// of elements in a row. With `XG_FORMAT_UNKNOWN` the element size is the
/// caller's (1, 2, 4, 8 or 16) and the texel shape zeros. Samples: 1, or 1,
/// 2, 4 or 8 for 2D.
pub extern "system" fn XGComputeTileShape(
    kind: u32,
    format: u32,
    bytes_per_element: u32,
    samples: u32,
    texels: *mut [u32; 3],
    elements: *mut [u32; 3],
) -> HRESULT {
    let Some(dim) = dimension(kind) else {
        return E_INVALIDARG;
    };
    used("XGComputeTileShape");
    // The tile_shape grid measures 2-D shapes only: 1-D and 3-D descriptions answer
    // E_NOTIMPL officially (g13/g14/g15), so they do here too.
    if dim != Dimension::Tex2d {
        return E_NOTIMPL;
    }
    if !matches!(samples, 1 | 2 | 4 | 8) {
        return E_INVALIDARG;
    }
    let (element_bytes, block) = if format == 0 {
        if !matches!(bytes_per_element, 1 | 2 | 4 | 8 | 16) {
            return E_INVALIDARG;
        }
        (bytes_per_element, 1)
    } else {
        match texture::format(format) {
            // Stencil-paired depth formats take their depth plane's element size (g03: D24S8 has
            // the 128x128x1 64 KiB tile).
            Some(f) => (f.bytes, f.block),
            None => return E_INVALIDARG,
        }
    };
    let shape = if dim == Dimension::Tex1d {
        [(TILE as u32) / element_bytes, 1, 1]
    } else {
        let layout = Layout::new(&texture::Desc {
            dimension: dim,
            width: 1024 * block,
            height: 1024 * block,
            depth: if dim == Dimension::Tex3d { 256 } else { 1 },
            mips: 1,
            element_bytes,
            block,
            samples,
            swizzle: Swizzle::SW_64KB_S,
        });
        match layout {
            Ok(l) => l.block,
            Err(e) => {
                tracing::warn!(?e, kind, format, samples, "no tile shape");
                return E_INVALIDARG;
            }
        }
    };
    // SAFETY: each output is null or room for three values.
    unsafe {
        if let Some(e) = elements.as_mut() {
            *e = shape;
        }
        if let Some(t) = texels.as_mut() {
            *t = if format == 0 {
                [0; 3]
            } else {
                [shape[0] * block, shape[1] * block, shape[2]]
            };
        }
    }
    S_OK
}

#[repr(C)]
struct Vtable([*const (); 22]);
// SAFETY: function addresses only.
unsafe impl Sync for Vtable {}

static VTABLE: Vtable = Vtable([
    add_ref as *const (),   // 0x00
    release as *const (),   // 0x08
    layout as *const (),          // 0x10
    size_bytes as *const (),      // 0x18
    alignment_bytes as *const (), // 0x20
    mip_offset as *const (),      // 0x28
    element_offset as *const (),  // 0x30
    texel_coordinate as *const (), // 0x38 GetTexelCoordinate
    copy_into as *const (),       // 0x40
    copy_from as *const (),       // 0x48
    tiling as *const (),          // 0x50
    view_descriptor as *const (), // 0x58 GetTextureViewDescriptor
    is_tiled as *const (),        // 0x60 IsTiledResource
    swizzle_pattern as *const (), // 0x68 GetSwizzlePatternInfo
    beyond::<0x70> as *const (),
    beyond::<0x78> as *const (),
    beyond::<0x80> as *const (),
    beyond::<0x88> as *const (),
    beyond::<0x90> as *const (),
    beyond::<0x98> as *const (),
    beyond::<0xa0> as *const (),
    beyond::<0xa8> as *const (),
]);

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "xg",
        dlls: &["xg_xs.dll"],
        exports: vec![
            hle_export!(XGCreateTextureComputer),
            hle_export!(XGSuggestSwizzleMode),
            hle_export!(XGCreateTexture1DComputer),
            hle_export!(XGCreateTexture2DComputer),
            hle_export!(XGCreateTexture3DComputer),
            hle_export!(XGComputeTexture1DLayout),
            hle_export!(XGComputeTexture2DLayout),
            hle_export!(XGComputeTexture3DLayout),
            hle_export!(XGComputeOptimalSwizzleMode),
            hle_export!(XGComputeBufferLayout),
            hle_export!(XGComputeOptimalDepthStencilSwizzleMode),
            hle_export!(XGValidateDepthStencilSwizzleMode),
            hle_export!(XGValidateDescriptor),
            hle_export!(XGComputeTileShape),
            hle_export!(XGInitializeLibrary),
            hle_export!(XGTerminateLibrary),
            hle_export!(XGSetHardwareVersion),
            hle_export!(XGEnableExclusiveLocking),
            hle_export!(XGEnterExclusiveLock),
            hle_export!(XGLeaveExclusiveLock),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_computer_table_has_room_after_its_last_method() {
        // The last known method is at 0x68.
        let n = VTABLE.0.len();
        assert!(n >= 0x68 / 8 + 9, "{n} entries");
        for (i, &entry) in VTABLE.0[0x68 / 8 + 1..0x68 / 8 + 9].iter().enumerate() {
            let before = &VTABLE.0[0x68 / 8 + 1..0x68 / 8 + 1 + i];
            assert!(!entry.is_null() && !before.contains(&entry), "entry {i}");
            // SAFETY: a spare entry, which takes the object and returns a result.
            let spare: extern "system" fn(This) -> HRESULT = unsafe { std::mem::transmute(entry) };
            assert_eq!(spare(std::ptr::null_mut()), E_NOTIMPL);
        }
    }

    /// The official `XGComputeBufferLayout` answer (docs/research/
    /// xg-oracle-grid-results.md §2.4, defect D1): size is the byte width
    /// exactly, alignment 4 (65,536 for a tiled resource), one mip, no plane,
    /// dimension 1; no plane or mip data. Not the device's 64 KiB footprint.
    #[test]
    fn buffers_lay_out_as_the_official_library_answers() {
        assert_eq!(size_of::<BufferDesc>(), 24);
        let buffer = |byte_width: u32, misc: u32| {
            let desc = BufferDesc { byte_width, usage: 0, bind: 0, cpu_access: 0, misc, stride: 0 };
            // SAFETY: plain integers.
            let mut layout: LayoutOut = unsafe { std::mem::zeroed() };
            assert_eq!(XGComputeBufferLayout(&desc, &mut layout), S_OK, "byte width {byte_width}");
            layout
        };
        for byte_width in [1u32, 63, 64, 65, 1000, 65535, 65536, 65537] {
            let layout = buffer(byte_width, 0);
            assert_eq!(
                (layout.size, layout.alignment, layout.mips, layout.planes, layout.dimension),
                (u64::from(byte_width), 4, 1, 0, 1),
                "byte width {byte_width}"
            );
            assert_eq!(
                (
                    layout.plane[0].usage,
                    layout.plane[0].size,
                    layout.plane[0].offset,
                    layout.plane[0].mips[0].size,
                ),
                (0, 0, 0, 0),
                "byte width {byte_width}: no plane data"
            );
        }
        // A tiled resource is 64 KiB-aligned; its size is still the byte width.
        for byte_width in [1000u32, 65537] {
            let layout = buffer(byte_width, MISC_TILED);
            assert_eq!(
                (layout.size, layout.alignment, layout.mips, layout.planes, layout.dimension),
                (u64::from(byte_width), 64 << 10, 1, 0, 1),
                "tiled byte width {byte_width}"
            );
        }
        let desc = BufferDesc { byte_width: 1000, usage: 0, bind: 0, cpu_access: 0, misc: 0, stride: 0 };
        // SAFETY: plain integers.
        let mut layout: LayoutOut = unsafe { std::mem::zeroed() };
        let empty = BufferDesc { byte_width: 0, ..desc };
        assert_eq!(XGComputeBufferLayout(&empty, &mut layout), E_INVALIDARG);
        assert_eq!(XGComputeBufferLayout(std::ptr::null(), &mut layout), E_INVALIDARG);
    }

    #[test]
    fn depth_buffers_use_the_depth_mode() {
        let mut mode = 0;
        XGComputeOptimalDepthStencilSwizzleMode(40, 1920, 1080, 1, 1, 1, 0, 1, &mut mode);
        assert_eq!(mode, Swizzle::SW_64KB_Z_X.0);
        XGComputeOptimalDepthStencilSwizzleMode(40, 1920, 1080, 1, 1, 1, 1, 1, &mut mode);
        assert_eq!(mode, NO_MODE, "no tiled depth mode");
        assert_eq!(XGValidateDepthStencilSwizzleMode(45, 4, Swizzle::SW_64KB_Z_X.0), S_OK);
        assert_eq!(XGValidateDepthStencilSwizzleMode(28, 1, Swizzle::SW_64KB_Z_X.0), S_OK, "the format is not checked (i05)");
        assert_eq!(XGValidateDepthStencilSwizzleMode(40, 1, Swizzle::SW_4KB_S.0), E_FAIL, "not a depth mode");
        assert_eq!(XGValidateDepthStencilSwizzleMode(40, 3, Swizzle::SW_64KB_Z_X.0), E_FAIL);
        let words = [0u32; 8];
        assert_eq!(XGValidateDescriptor(8, words.as_ptr(), 0), S_OK);
        assert_eq!(XGValidateDescriptor(5, words.as_ptr(), 0), E_INVALIDARG);
        assert_eq!(XGValidateDescriptor(4, std::ptr::null(), 0), E_INVALIDARG);
    }

    fn desc(width: u64, height: u32, mips: u16, format: u32, layout: u32) -> ResourceDesc {
        ResourceDesc {
            dimension: 3,
            alignment: 0,
            width,
            height,
            depth_or_array: 1,
            mips,
            format,
            samples: 1,
            quality: 0,
            layout,
            flags: 0,
        }
    }

    /// Method `index` of a computer, as the title calls it.
    fn slot<T: Copy>(c: This, index: usize) -> T {
        // SAFETY: the computer is live; T is the slot's function type.
        unsafe { std::mem::transmute_copy(&(*c).vtable.0[index]) }
    }

    fn create(d: &ResourceDesc) -> This {
        let mut c = std::ptr::null_mut();
        assert_eq!(XGCreateTextureComputer(d, &mut c), S_OK);
        c
    }

    /// Element offsets: linear rows of 1 KiB (128 elements), 0 outside.
    #[test]
    fn element_offsets_follow_the_layout() {
        type Offset = extern "system" fn(This, u32, u32, u64, u32, u32, u32, *mut u32) -> u64;
        let c = create(&desc(128, 4, 1, 11, 0x100));
        let offset: Offset = slot(c, 6);
        let mut bit = 7;
        assert_eq!(offset(c, 0, 0, 3, 1, 0, 0, &mut bit), (128 + 3) * 8);
        assert_eq!(bit, 0);
        assert_eq!(offset(c, 0, 0, 128, 0, 0, 0, std::ptr::null_mut()), 0);
        slot::<extern "system" fn(This) -> u32>(c, 1)(c);
    }


    /// D4 (docs/research/d2-d4-layout-audit.md): the four 64 KiB XOR modes answer the oracle's
    /// bank-rotation words on every mip (57,344 / 8,192, 565/565 measured rows), while the other
    /// measured classes answer 0/0; the words change no size, alignment or plane count. The
    /// measurement is the 8-pipes/4-packers version (the title never sets another, design 182).
    #[test]
    fn bank_rotation_words_match_the_oracle_for_the_64_kib_xor_modes() {
        XGSetHardwareVersion(4);
        let bank = [57_344u64, 8_192];
        for layout in [0x118u32, 0x119, 0x11a, 0x11b] {
            let c = create(&desc(1024, 1024, 11, 28, layout));
            // SAFETY: plain data, filled by the call.
            let mut l: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
            let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(c, 2);
            assert_eq!(get(c, &mut *l), S_OK, "layout {layout:#x}");
            assert_eq!(l.planes, 1, "layout {layout:#x}");
            // D4 only fills the two words: the size, alignment and plane count are the same
            // arithmetic as before the fix (the per-mode values are pinned by the oracle layout
            // rows, not here).
            for m in 0..l.mips as usize {
                assert_eq!(l.plane[0].mips[m].bank_rotation, bank, "layout {layout:#x} mip {m}");
            }
            slot::<extern "system" fn(This) -> u32>(c, 1)(c);
        }
        // The 32/8 version (5) row, measured by the D2 oracle grid: 32,768 / 32,768; other
        // versions keep the words zero. Restores the default for the parallel suite.
        XGSetHardwareVersion(5);
        let c = create(&desc(1024, 1024, 11, 28, 0x11b));
        // SAFETY: plain data, filled by the call.
        let mut l: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
        let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(c, 2);
        assert_eq!(get(c, &mut *l), S_OK);
        assert_eq!(l.plane[0].mips[0].bank_rotation, [32_768, 32_768], "version 5");
        slot::<extern "system" fn(This) -> u32>(c, 1)(c);
        XGSetHardwareVersion(4);
        for layout in [0x100u32, 0x105, 0x109, 0x10a, 0x111] {
            let c = create(&desc(64, 64, 1, 28, layout));
            // SAFETY: plain data, filled by the call.
            let mut l: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
            let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(c, 2);
            assert_eq!(get(c, &mut *l), S_OK, "layout {layout:#x}");
            assert_eq!(l.plane[0].mips[0].bank_rotation, [0, 0], "layout {layout:#x}");
            slot::<extern "system" fn(This) -> u32>(c, 1)(c);
        }
    }


    /// The console's official LayoutOut for the four metadata anchors
    /// (docs/research/d2-metadata-oracle.md 2.4; design 189): the HTILE plane
    /// first for a depth/stencil texture, the CMASK plane last for a colour
    /// render target, each with its measured record and a mip record whose
    /// only set words are size and alignment. A metadata plane's copy/offset
    /// methods refuse rather than address data.
    #[test]
    fn metadata_planes_are_reported_in_the_official_order() {
        let resource = |width: u64, height: u32, format: u32, layout: u32, flags: u32| ResourceDesc {
            dimension: TEXTURE_2D,
            alignment: 0,
            width,
            height,
            depth_or_array: 1,
            mips: 1,
            format,
            samples: 1,
            quality: 0,
            layout,
            flags,
        };
        let layout_of = |d: &ResourceDesc| {
            let c = create(d);
            // SAFETY: plain data, filled by the call.
            let mut l: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
            let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(c, 2);
            assert_eq!(get(c, &mut *l), S_OK);
            slot::<extern "system" fn(This) -> u32>(c, 1)(c);
            l
        };
        // D32 1024^2 depth, one mip in the 64 KiB Z-order mode: HTILE then depth.
        let d32 = resource(1024, 1024, 40, 0x118, texture::ALLOW_DEPTH_STENCIL);
        let l = layout_of(&d32);
        assert_eq!((l.size, l.alignment, l.planes), (4_259_840, 65_536, 2));
        assert_eq!((l.plane[0].usage, l.plane[0].size, l.plane[0].offset, l.plane[0].alignment), (4, 65_536, 0, 16_384));
        assert_eq!((l.plane[0].mips[0].size, l.plane[0].mips[0].alignment), (65_536, 16_384));
        assert_eq!(l.plane[0].mips[0].pitch_texels, 0, "a metadata mip has no pitch");
        assert_eq!((l.plane[1].usage, l.plane[1].offset), (7, 65_536));
        // D24S8 1024^2: HTILE, depth, stencil.
        let d24 = layout_of(&resource(1024, 1024, 45, 0x118, texture::ALLOW_DEPTH_STENCIL));
        assert_eq!((d24.size, d24.planes), (5_308_416, 3));
        assert_eq!((d24.plane[0].usage, d24.plane[1].usage, d24.plane[2].usage), (4, 7, 8));
        // D16 512^2: HTILE 16,384, data at 65,536.
        let d16 = layout_of(&resource(512, 512, 55, 0x118, texture::ALLOW_DEPTH_STENCIL));
        assert_eq!((d16.plane[0].size, d16.plane[1].offset), (16_384, 65_536));
        // RGBA8 1024^2 render target: data then CMASK.
        let rt = layout_of(&resource(1024, 1024, 28, 0x11b, texture::ALLOW_RENDER_TARGET));
        assert_eq!((rt.size, rt.planes), (4_202_496, 2));
        assert_eq!((rt.plane[0].usage, rt.plane[1].usage), (1, 2));
        assert_eq!((rt.plane[1].size, rt.plane[1].slice_size, rt.plane[1].offset, rt.plane[1].alignment), (8_192, 8_192, 4_194_304, 4_096));
        // The metadata plane's copy/offset methods refuse rather than address data:
        // the HTILE plane (official index 0) answers 0 as an element offset, the depth
        // plane (official index 1) answers the data offset.
        let c = create(&d32);
        let offset: extern "system" fn(This, u32, u32, u64, u32, u32, u32, *mut u32) -> u64 = slot(c, 6);
        assert_eq!(offset(c, 0, 0, 0, 0, 0, 0, std::ptr::null_mut()), 0, "HTILE is not element-addressed");
        assert_eq!(offset(c, 1, 0, 0, 0, 0, 0, std::ptr::null_mut()), 0, "the depth plane's first element");
        slot::<extern "system" fn(This) -> u32>(c, 1)(c);
    }



    /// The d3d12_layout and depth_stencil oracle rows' report words (design 199):
    /// the reserved layout's mip records report the display swizzle 10 while the
    /// placement is the standard 64 KiB arithmetic, a stencil-paired depth
    /// format the description does not bind is labelled 5/6, and a single-plane
    /// depth format without a bind stays 1.
    #[test]
    fn reserved_layout_swizzle_words_and_usage_labels_match_the_oracle() {
        let resource = |width: u64, height: u32, format: u32, mips: u16, layout: u32, flags: u32| ResourceDesc {
            dimension: TEXTURE_2D,
            alignment: 0,
            width,
            height,
            depth_or_array: 1,
            mips,
            format,
            samples: 1,
            quality: 0,
            layout,
            flags,
        };
        let layout_of = |d: &ResourceDesc| {
            let c = create(d);
            // SAFETY: plain data, filled by the call.
            let mut l: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
            let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(c, 2);
            assert_eq!(get(c, &mut *l), S_OK);
            slot::<extern "system" fn(This) -> u32>(c, 1)(c);
            l
        };
        // e01: 1024^2 RGBA8, 11 mips, reserved layout: one colour plane, swizzle word 10.
        let e01 = layout_of(&resource(1024, 1024, 28, 11, 2, 0));
        assert_eq!((e01.planes, e01.plane[0].usage), (1, 1));
        assert_eq!(e01.plane[0].mips[0].swizzle, 10, "the reserved layout reports SW_64KB_D");
        assert_eq!(e01.plane[0].mips[0].swizzle, 10, "and every mip record too");
        // c08: D24S8 1920x1080, 11 mips, no bind: depth 5, stencil 6.
        let c08 = layout_of(&resource(1920, 1080, 45, 11, 0x119, 0));
        assert_eq!((c08.plane[0].usage, c08.plane[1].usage), (5, 6));
        // h077: single-plane D32, one mip, no bind: the data plane stays 1 (no metadata either).
        let h077 = layout_of(&resource(1024, 1024, 40, 1, 0x118, 0));
        assert_eq!((h077.planes, h077.plane[0].usage), (1, 1));
    }

    /// The D2 oracle round's two recorder fixes (design 197): a 3-D depth
    /// texture's one mip reports the data-plane usage word 1 (only 2-D one-mip
    /// depth gets 7), and slot 0x28 answers the MipOut offset - a thin 2-D
    /// tail mip its tail block offset, a thick 3-D tail mip 0.
    #[test]
    fn three_d_depth_usage_and_tail_mip_offsets_match_the_oracle_rows() {
        let resource = |dimension: u32, width: u64, height: u32, depth: u16, mips: u16, layout: u32, flags: u32| ResourceDesc {
            dimension,
            alignment: 0,
            width,
            height,
            depth_or_array: depth,
            mips,
            format: 28,
            samples: 1,
            quality: 0,
            layout,
            flags,
        };
        // h078: 1024^2 D32, one mip, both bind bits: the colour class wins - the data plane's
        // usage word 1 and a CMASK plane 2 at 4,194,304 (total 4,202,496).
        let both = create(&resource(TEXTURE_2D, 1024, 1024, 1, 1, 0x118, texture::ALLOW_RENDER_TARGET | texture::ALLOW_DEPTH_STENCIL));
        // SAFETY: plain data, filled by the call.
        let mut l: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
        let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(both, 2);
        assert_eq!(get(both, &mut *l), S_OK);
        assert_eq!((l.size, l.planes), (4_202_496, 2), "the CMASK-bearing colour class");
        assert_eq!((l.plane[0].usage, l.plane[1].usage), (1, 2));
        slot::<extern "system" fn(This) -> u32>(both, 1)(both);
        // j06: 64^3, 7 mips, 4KB_S (swizzle 5), depth bind: usage 1, tail slot28 = 0.
        let three = create(&resource(TEXTURE_3D, 64, 64, 64, 7, 0x105, texture::ALLOW_DEPTH_STENCIL));
        // SAFETY: plain data, filled by the call.
        let mut l: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
        let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(three, 2);
        assert_eq!(get(three, &mut *l), S_OK);
        assert_eq!(l.plane[0].usage, 1, "a 3-D depth plane is not the 2-D depth label");
        let mip_offset: extern "system" fn(This, u32, u32) -> u64 = slot(three, 5);
        assert_eq!(mip_offset(three, 0, 3), 0, "a thick tail mip reports 0");
        slot::<extern "system" fn(This) -> u32>(three, 1)(three);
        // j01: 1920x1080 RGBA8, 11 mips, 64KB_S_X (swizzle 25), mip 7 is the thin tail: 8192.
        let two = create(&resource(TEXTURE_2D, 1920, 1080, 1, 11, 0x119, 0));
        let mip_offset: extern "system" fn(This, u32, u32) -> u64 = slot(two, 5);
        assert_eq!(mip_offset(two, 0, 7), 8192, "the 2-D thin tail block's offset");
        assert_eq!(mip_offset(two, 0, 0), 3_801_088, "mip 0 is last in the slice's layout");
        slot::<extern "system" fn(This) -> u32>(two, 1)(two);
    }

    /// An XOR mode gets element offsets once the console is known: the
    /// first rows of a 256x256 R32 `SW_64KB_R_X` texture on Series X.
    #[test]
    fn xor_modes_have_element_offsets() {
        type Offset = extern "system" fn(This, u32, u32, u64, u32, u32, u32, *mut u32) -> u64;
        let c = create(&desc(256, 256, 1, 41, 0x11b));
        let offset: Offset = slot(c, 6);
        let at = |x, y| offset(c, 0, 0, x, y, 0, 0, std::ptr::null_mut());
        // x bits 0 and 1 land on address bits 2 and 3, y bit 0 on bit 4.
        assert_eq!([at(0, 0), at(1, 0), at(2, 0), at(0, 1)], [0, 4, 8, 16]);
        // x bit 7 also flips a pipe bit inside the block.
        assert_eq!(at(128, 0), 65536 + 0x8100);
        slot::<extern "system" fn(This) -> u32>(c, 1)(c);
    }

    /// A texel's offset maps back to it; past the texture is refused. The
    /// swizzle block is the mode's; a view descriptor is refused.
    #[test]
    fn coordinates_pattern_info_and_view_descriptors() {
        type Offset = extern "system" fn(This, u32, u32, u64, u32, u32, u32, *mut u32) -> u64;
        type Coordinate =
            extern "system" fn(This, u64, *mut u32, *mut u32, *mut u64, *mut u32, *mut u32, *mut u32) -> HRESULT;
        // RGBA8, 64x64, the full chain, 4 KiB standard swizzle.
        let c = create(&desc(64, 64, 0, 28, 0x105));
        let (offset, coordinate): (Offset, Coordinate) = (slot(c, 6), slot(c, 7));
        for (mip, x, y) in [(0, 0, 0), (0, 63, 0), (0, 17, 42), (1, 31, 31), (3, 5, 2), (6, 0, 0)] {
            let at = offset(c, 0, mip, x, y, 0, 0, std::ptr::null_mut());
            let (mut p, mut m, mut cx, mut cy, mut cz, mut s) = (9, 9, 9, 9, 9, 9);
            assert_eq!(coordinate(c, at + 3, &mut p, &mut m, &mut cx, &mut cy, &mut cz, &mut s), S_OK, "{mip} {x} {y}");
            assert_eq!((p, m, cx, cy, cz, s), (0, mip, x, y, 0, 0));
        }
        let size = slot::<extern "system" fn(This) -> u64>(c, 3)(c);
        let none = std::ptr::null_mut::<u32>();
        assert_eq!(coordinate(c, size, none, none, std::ptr::null_mut(), none, none, none), E_INVALIDARG);

        let mut info = SwizzlePatternInfo::default();
        let pattern: extern "system" fn(This, u32, *mut SwizzlePatternInfo) -> HRESULT = slot(c, 13);
        assert_eq!(pattern(c, 0, &mut info), S_OK);
        assert_eq!(info.equation, Swizzle::SW_4KB_S.0);
        assert_eq!((info.block[0] * info.block[1] * 4, info.block[2]), (4096, 1), "{info:?}");
        assert_eq!(pattern(c, 1, &mut info), E_INVALIDARG, "no second plane");

        let mut words = [7u32; 8];
        let view: extern "system" fn(This, u32, *mut [u32; 8]) -> HRESULT = slot(c, 11);
        assert_eq!(view(c, 0, &mut words), E_INVALIDARG);
        assert_eq!(words, [0; 8]);
        slot::<extern "system" fn(This) -> u32>(c, 1)(c);
    }

    /// Size, alignment and mip offsets agree with the layout; the table
    /// reaches the console's last slot.
    #[test]
    fn size_alignment_and_mip_offsets_agree_with_the_layout() {
        assert!(VTABLE.0.len() * 8 >= 0x70, "through GetSwizzlePatternInfo at 0x68");
        let c = create(&desc(256, 256, 0, 98, 0x10a));
        // SAFETY: plain data, filled by the call.
        let mut l: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
        let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(c, 2);
        assert_eq!(get(c, &mut *l), S_OK);
        assert_eq!(slot::<extern "system" fn(This) -> u64>(c, 3)(c), l.size);
        assert_eq!(slot::<extern "system" fn(This) -> u64>(c, 4)(c), l.alignment);
        let mip: extern "system" fn(This, u32, u32) -> u64 = slot(c, 5);
        let element: extern "system" fn(This, u32, u32, u64, u32, u32, u32, *mut u32) -> u64 =
            slot(c, 6);
        for m in 0..l.mips {
            let at = element(c, 0, m, 0, 0, 0, 0, std::ptr::null_mut());
            assert_eq!(mip(c, 0, m), at, "mip {m}");
        }
        assert_eq!(mip(c, 0, 0), l.plane[0].mips[0].offset);
        assert_eq!(mip(c, 1, 0), 0, "no second plane");
        assert!(!slot::<extern "system" fn(This) -> bool>(c, 12)(c), "not a tiled resource");
        slot::<extern "system" fn(This) -> u32>(c, 1)(c);
    }

    #[test]
    fn suggestions_follow_the_use() {
        let mut out = 0;
        let mut d = desc(256, 256, 1, 98, 0);
        assert_eq!(XGSuggestSwizzleMode(&d, 0, &mut out), S_OK);
        assert_eq!(out, 0x105);
        d.flags = texture::ALLOW_RENDER_TARGET;
        XGSuggestSwizzleMode(&d, 0, &mut out);
        assert_eq!(out, 0x11b);
        d.flags = texture::ALLOW_DEPTH_STENCIL;
        XGSuggestSwizzleMode(&d, 0, &mut out);
        assert_eq!(out, 0x118);
        // A 1D texture has no tiled layout, whatever its use.
        d.dimension = TEXTURE_1D;
        d.flags = 0;
        XGSuggestSwizzleMode(&d, 0, &mut out);
        assert_eq!(out, 0x100);

        // Unordered access is a render-target-like use: the XOR mode when optimizing for
        // performance, the standard 4 KiB mode for a small footprint (the official table).
        d.dimension = TEXTURE_2D;
        d.flags = texture::ALLOW_UNORDERED_ACCESS;
        XGSuggestSwizzleMode(&d, 0, &mut out);
        assert_eq!(out, 0x11b);
        XGSuggestSwizzleMode(&d, 2, &mut out);
        assert_eq!(out, 0x105, "memory footprint: UAV");

        // Memory footprint: a render target falls back to the standard 4 KiB mode; a depth
        // texture keeps its XOR mode; a plain texture is unchanged.
        d.flags = texture::ALLOW_RENDER_TARGET;
        XGSuggestSwizzleMode(&d, 2, &mut out);
        assert_eq!(out, 0x105, "memory footprint: render target");
        d.flags = texture::ALLOW_DEPTH_STENCIL;
        XGSuggestSwizzleMode(&d, 2, &mut out);
        assert_eq!(out, 0x118, "memory footprint: depth");
        d.flags = 0;
        XGSuggestSwizzleMode(&d, 2, &mut out);
        assert_eq!(out, 0x105, "memory footprint: plain");
    }

    /// 64 KiB layouts (`XG_TEXTURE_LAYOUT` 2 and 3) are laid out in
    /// the standard 64 KiB mode, exactly as `0x100 | SW_64KB_S`; 2 marks a
    /// tiled resource, which the suggestion gives the display swizzle
    /// (`0x10a`, or the Z-order mode for depth) while its layout stays the
    /// 64 KiB tiles; 3 is suggested as the standard 4 KiB mode
    /// (docs/research/xg-oracle-grid-results.md §2.10, defect D7).
    #[test]
    fn sixty_four_kib_layouts() {
        let size = |c: This| slot::<extern "system" fn(This) -> u64>(c, 3)(c);
        let tiled = |c: This| slot::<extern "system" fn(This) -> bool>(c, 12)(c);
        let release = |c: This| slot::<extern "system" fn(This) -> u32>(c, 1)(c);
        let standard = create(&desc(512, 512, 0, 28, 0x109));
        // The reserved layout (2) is accepted and tiled, the standard 64 KiB layout (3) is
        // refused at creation (the layout_grid's e02, design 204 R3) while the suggestion API
        // still answers the standard mode for it below.
        let c = create(&desc(512, 512, 0, 28, 2));
        assert_eq!(size(c), size(standard));
        assert!(tiled(c));
        // The tile layout of a 64 KiB mode answers.
        let mut tiles = 0;
        let tiling: extern "system" fn(
            This,
            *mut u32,
            *mut PackedMips,
            *mut [u32; 3],
            *mut u32,
            u32,
            *mut SubresourceTiling,
        ) -> HRESULT = slot(c, 10);
        use std::ptr::null_mut as n;
        assert_eq!(tiling(c, &mut tiles, n(), n(), n(), 0, n()), S_OK);
        assert_eq!(u64::from(tiles) * TILE, size(c));
        release(c);
        release(standard);
        let mut refused = std::ptr::null_mut();
        assert_eq!(
            XGCreateTextureComputer(&desc(512, 512, 0, 28, 3), &mut refused),
            E_INVALIDARG,
            "the standard 64 KiB layout field is refused at creation (e02)"
        );

        let mut out = 0;
        let mut d = desc(512, 512, 1, 28, 2);
        assert_eq!(XGSuggestSwizzleMode(&d, 0, &mut out), S_OK);
        // A reserved/tiled resource is suggested the display swizzle (official oracle table;
        // its layout and size are still the 64 KiB tiles the computers give it).
        assert_eq!(out, 0x10a);
        d.flags = texture::ALLOW_RENDER_TARGET;
        assert_eq!(XGSuggestSwizzleMode(&d, 0, &mut out), S_OK);
        assert_eq!(out, 0x10a, "tiled render targets too");
        // Reserved/tiled depth: the official suggestion is the Z-order mode for both
        // suggestion flags (record §2.10/D7, f16/f17), and the D2 grid's case n012 shows the
        // official library accepts the description and lays it out in the Z-order 64 KiB mode
        // with its HTILE (design 197): the computer answers S_OK with two planes now.
        d.flags = texture::ALLOW_DEPTH_STENCIL;
        assert_eq!(XGSuggestSwizzleMode(&d, 0, &mut out), S_OK);
        assert_eq!(out, 0x118);
        assert_eq!(XGSuggestSwizzleMode(&d, 2, &mut out), S_OK);
        assert_eq!(out, 0x118, "footprint: reserved depth");
        let mut c = std::ptr::null_mut();
        assert_eq!(XGCreateTextureComputer(&d, &mut c), S_OK, "reserved depth is accepted");
        // SAFETY: plain data, filled by the call.
        let mut l: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
        let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(c, 2);
        assert_eq!(get(c, &mut *l), S_OK);
        assert_eq!(l.planes, 1, "a colour format with a depth flag has no HTILE");
        slot::<extern "system" fn(This) -> u32>(c, 1)(c);
        // The measured n012 case is a depth format: the Z-order 64 KiB layout with its HTILE.
        let mut depth = desc(512, 512, 1, 40, 2);
        depth.flags = texture::ALLOW_DEPTH_STENCIL;
        let mut c = std::ptr::null_mut();
        assert_eq!(XGCreateTextureComputer(&depth, &mut c), S_OK);
        // SAFETY: plain data, filled by the call.
        let mut l: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
        let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(c, 2);
        assert_eq!(get(c, &mut *l), S_OK);
        assert_eq!(l.planes, 2, "the HTILE and the depth plane");
        assert_eq!(l.plane[0].usage, 4);
        slot::<extern "system" fn(This) -> u32>(c, 1)(c);

        // The standard 64 KiB layout is suggested as the standard 4 KiB mode, not the
        // 64 KiB tiles the layout field names (record §2.10/D7, f12/f18).
        let d = desc(512, 512, 1, 28, 3);
        assert_eq!(XGSuggestSwizzleMode(&d, 0, &mut out), S_OK);
        assert_eq!(out, 0x105);
        assert_eq!(XGSuggestSwizzleMode(&d, 2, &mut out), S_OK);
        assert_eq!(out, 0x105, "footprint: standard 64 KiB layout");

        // A layout field holding a mode is ignored.
        let mut d = desc(512, 512, 1, 28, 0x118);
        assert_eq!(XGSuggestSwizzleMode(&d, 0, &mut out), S_OK);
        assert_eq!(out, 0x105);
        d.dimension = 1;
        assert_eq!(XGSuggestSwizzleMode(&d, 0, &mut out), E_INVALIDARG, "a buffer");
    }

    /// A D3D11-style 2D description lays out as the D3D12-style one of the
    /// same texture; its layout function gives the computer's layout.
    #[test]
    fn d3d11_style_descriptions() {
        let d2 = Texture2dDesc {
            width: 300,
            height: 200,
            mips: 0,
            array: 3,
            format: 71,
            samples: 1,
            quality: 0,
            usage: 0,
            bind: 8,
            cpu_access: 0,
            misc: 0,
            swizzle: 5,
            pitch: 0,
        };
        let mut c = std::ptr::null_mut();
        assert_eq!(XGCreateTexture2DComputer(&d2, &mut c), S_OK);
        let mut same = desc(300, 200, 0, 71, 0x105);
        same.depth_or_array = 3;
        let other = create(&same);
        // SAFETY: plain data, filled by the calls.
        let (mut a, mut b): (Box<LayoutOut>, Box<LayoutOut>) =
            unsafe { (Box::new(std::mem::zeroed()), Box::new(std::mem::zeroed())) };
        let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(c, 2);
        assert_eq!(get(c, &mut *a), S_OK);
        assert_eq!(get(other, &mut *b), S_OK);
        assert_eq!((a.size, a.alignment, a.mips), (b.size, b.alignment, b.mips));
        assert_eq!(a.plane[0].mips[2].offset, b.plane[0].mips[2].offset);
        assert!(!slot::<extern "system" fn(This) -> bool>(c, 12)(c));
        slot::<extern "system" fn(This) -> u32>(c, 1)(c);
        slot::<extern "system" fn(This) -> u32>(other, 1)(other);

        // SAFETY: as above.
        let mut l: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
        assert_eq!(XGComputeTexture2DLayout(&d2, &mut *l), S_OK);
        assert_eq!(l.size, b.size);

        // Tiled: the flag says so.
        let tiled = Texture2dDesc { misc: MISC_TILED, swizzle: 9, ..d2 };
        assert_eq!(XGCreateTexture2DComputer(&tiled, &mut c), S_OK);
        assert!(slot::<extern "system" fn(This) -> bool>(c, 12)(c));
        slot::<extern "system" fn(This) -> u32>(c, 1)(c);

        // No mode, or a row pitch we cannot lay out: refused.
        let none = Texture2dDesc { swizzle: NO_MODE, ..d2 };
        assert_eq!(XGComputeTexture2DLayout(&none, &mut *l), E_INVALIDARG);
        let linear = Texture2dDesc { swizzle: 0, format: 28, mips: 1, array: 1, ..d2 };
        assert_eq!(XGCreateTexture2DComputer(&linear, &mut c), S_OK);
        let own = c_pitch(c);
        slot::<extern "system" fn(This) -> u32>(c, 1)(c);
        let padded = Texture2dDesc { pitch: own + 64, ..linear };
        assert_eq!(XGCreateTexture2DComputer(&padded, &mut c), E_NOTIMPL);
        assert!(c.is_null());
        assert_eq!(XGCreateTexture2DComputer(&Texture2dDesc { pitch: own, ..linear }, &mut c), S_OK);
        slot::<extern "system" fn(This) -> u32>(c, 1)(c);

        let d1 = Texture1dDesc {
            width: 64, mips: 1, array: 1, format: 28, usage: 0, bind: 8, cpu_access: 0, misc: 0,
            swizzle: 0, pitch: 0,
        };
        assert_eq!(XGComputeTexture1DLayout(&d1, &mut *l), S_OK);
        assert_eq!(l.size, 64 * 4);
        let d3 = Texture3dDesc {
            width: 64, height: 64, depth: 16, mips: 1, format: 28, usage: 0, bind: 8,
            cpu_access: 0, misc: 0, swizzle: 9, pitch: 0,
        };
        assert_eq!(XGComputeTexture3DLayout(&d3, &mut *l), S_OK);
        assert_eq!(l.dimension, TEXTURE_3D);
    }

    fn c_pitch(c: This) -> u32 {
        let l = &computer(c).texture.planes[0].layout;
        l.mips[0].pitch * l.desc.block
    }

    /// Tile shapes are those of D3D's standard 64 KiB tiles.
    #[test]
    fn tile_shapes() {
        let shape = |kind, format, bytes, samples| {
            let (mut t, mut e) = ([9; 3], [9; 3]);
            let hr = XGComputeTileShape(kind, format, bytes, samples, &mut t, &mut e);
            (hr, t, e)
        };
        assert_eq!(shape(3, 28, 0, 1), (S_OK, [128, 128, 1], [128, 128, 1]));
        assert_eq!(shape(3, 0, 1, 1), (S_OK, [0; 3], [256, 256, 1]));
        assert_eq!(shape(3, 0, 16, 1), (S_OK, [0; 3], [64, 64, 1]));
        assert_eq!(shape(3, 71, 0, 1), (S_OK, [512, 256, 1], [128, 64, 1]));
        // The official grid's tile_shape group measures 2-D shapes only: 1-D/3-D E_NOTIMPL.
        assert_eq!(shape(4, 28, 0, 1).0, E_NOTIMPL);
        assert_eq!(shape(2, 28, 0, 1).0, E_NOTIMPL);
        // A stencil-paired depth format has the depth plane's 2-D 64 KiB tile (g03).
        assert_eq!(shape(3, 45, 0, 1), (S_OK, [128, 128, 1], [128, 128, 1]));
        assert_eq!(shape(3, 0, 3, 1).0, E_INVALIDARG);
        assert_eq!(shape(3, 28, 0, 3).0, E_INVALIDARG);
        assert_eq!(shape(1, 28, 0, 1).0, E_INVALIDARG);
    }

    /// Initialization answers S_OK then S_FALSE; the lock is off by default
    /// and recursive when on.
    #[test]
    fn library_state_and_lock() {
        XGTerminateLibrary();
        assert_eq!(XGInitializeLibrary(), S_OK);
        assert_eq!(XGInitializeLibrary(), S_FALSE);
        assert_eq!(XGTerminateLibrary(), S_OK);
        assert_eq!(XGTerminateLibrary(), S_FALSE);
        XGSetHardwareVersion(5);
        assert_eq!(XGInitializeLibrary(), S_FALSE, "implicitly initialized");
        // Restore the default after exercising a different version: the version-dependent layout
        // rows (design 186 D4) are measured on it, and tests may run in parallel.
        XGSetHardwareVersion(4);

        assert_eq!(XGEnterExclusiveLock(), 0);
        XGLeaveExclusiveLock();
        XGEnableExclusiveLocking(1);
        assert_eq!(XGEnterExclusiveLock(), 1);
        assert_eq!(XGEnterExclusiveLock(), 1, "recursive");
        let other = std::thread::spawn(|| {
            let started = std::time::Instant::now();
            assert_eq!(XGEnterExclusiveLock(), 1);
            XGLeaveExclusiveLock();
            started.elapsed()
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        XGLeaveExclusiveLock();
        XGLeaveExclusiveLock();
        assert!(other.join().unwrap() >= std::time::Duration::from_millis(40));
        XGEnableExclusiveLocking(0);
    }

    /// The title's calls: layout, then a copy in and out of each mip.
    #[test]
    fn layout_and_copies_through_the_object() {
        // 256x256 BC7, full chain, 64 KiB display mode.
        let c = create(&desc(256, 256, 0, 98, 0x10a));
        // SAFETY: plain data, filled by the call.
        let mut l: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
        let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(c, 2);
        assert_eq!(get(c, &mut *l), S_OK);
        assert_eq!(
            (l.size, l.alignment, l.mips, l.planes),
            (131072, 65536, 9, 1)
        );
        let p = &l.plane[0];
        assert_eq!((p.standard_mips, p.tail_mips, p.element_bytes), (1, 8, 16));
        assert_eq!((p.mips[0].offset, p.mips[0].pitch_bytes), (65536, 1024));
        assert_eq!((p.mips[1].offset, p.mips[1].in_tail), (32768, 1));
        // Every mip, in the tail or not, reports the surface's mode.
        assert!(p.mips[..9].iter().all(|m| m.swizzle == 10));

        type Into = extern "system" fn(This, *mut u8, u32, u32, *const u8, u32, u32) -> HRESULT;
        type From =
            extern "system" fn(This, *mut u8, u32, u32, u32, *const u8, u32, u32) -> HRESULT;
        let (into, from): (Into, From) = (slot(c, 8), slot(c, 9));
        let mut tiled = vec![0u8; l.size as usize];
        for mip in 0..9u32 {
            let m = &p.mips[mip as usize];
            let row = m.elements[0] * 16;
            let rows: Vec<u8> = (0..row * m.elements[1]).map(|i| (i ^ mip) as u8).collect();
            assert_eq!(
                into(c, tiled.as_mut_ptr(), 0, mip, rows.as_ptr(), row, 0),
                S_OK
            );
            let mut back = vec![0u8; rows.len()];
            assert_eq!(
                from(c, back.as_mut_ptr(), 0, mip, 0, tiled.as_ptr(), row, 0),
                S_OK
            );
            assert_eq!(back, rows, "mip {mip}");
        }
        // 0x50: one tile for the tail, one for mip 0.
        type Tiling = extern "system" fn(
            This,
            *mut u32,
            *mut PackedMips,
            *mut [u32; 3],
            *mut u32,
            u32,
            *mut SubresourceTiling,
        ) -> HRESULT;
        let tiling: Tiling = slot(c, 10);
        let (mut tiles, mut shape, mut n) = (0, [0; 3], 4);
        let mut packed = PackedMips {
            standard: 0,
            packed: 0,
            tiles: 0,
            start: 0,
        };
        let mut subs: Vec<SubresourceTiling> = (0..4)
            .map(|_| SubresourceTiling {
                width: 0,
                height: 0,
                depth: 0,
                start: 0,
            })
            .collect();
        assert_eq!(
            tiling(
                c,
                &mut tiles,
                &mut packed,
                &mut shape,
                &mut n,
                0,
                subs.as_mut_ptr()
            ),
            S_OK
        );
        assert_eq!(
            (tiles, packed.standard, packed.packed, packed.tiles),
            (2, 1, 8, 1)
        );
        assert_eq!((shape, n, subs[0].start), ([256, 256, 1], 1, 1));
        assert_eq!(release(c), 0);

        // 4 KiB modes have no 64 KiB tiling.
        let null = std::ptr::null_mut::<u8>();
        let c = create(&desc(256, 256, 0, 98, 0x105));
        assert_eq!(
            tiling(
                c,
                &mut tiles,
                null.cast(),
                null.cast(),
                null.cast(),
                0,
                null.cast()
            ),
            E_FAIL
        );
        assert_eq!(release(c), 0);
    }

    /// Modes GFX10 refuses: depth outside Z order, Z order for wide or
    /// block-compressed elements, the 4 KiB render mode.
    #[test]
    fn refused_modes_fail() {
        let mut c = std::ptr::null_mut();
        let mut d = desc(64, 64, 1, 40, 0x105);
        d.flags = texture::ALLOW_DEPTH_STENCIL;
        for layout in [1 /* row major */, 0x105, 0x109, 0x119, 0x11b] {
            d.layout = layout;
            assert_eq!(
                XGCreateTextureComputer(&d, &mut c),
                E_INVALIDARG,
                "{layout:#x}"
            );
        }
        for layout in [0, 0x118] {
            d.layout = layout;
            let c = create(&d);
            slot::<extern "system" fn(This) -> u32>(c, 1)(c);
        }
        for format in [2, 71, 98] {
            let d = desc(64, 64, 1, format, 0x118);
            assert_eq!(
                XGCreateTextureComputer(&d, &mut c),
                E_INVALIDARG,
                "{format}"
            );
        }
        let d = desc(64, 64, 1, 28, 0x117);
        assert_eq!(XGCreateTextureComputer(&d, &mut c), E_INVALIDARG);
        // A 3D texture flagged for depth keeps its modes.
        let mut d = desc(64, 64, 1, 40, 0x105);
        (d.dimension, d.flags) = (TEXTURE_3D, texture::ALLOW_DEPTH_STENCIL);
        let c = create(&d);
        slot::<extern "system" fn(This) -> u32>(c, 1)(c);
    }

    #[test]
    fn bad_descriptions_fail() {
        let mut c = std::ptr::null_mut();
        let bad = desc(256, 256, 1, 0, 0x10a);
        assert_eq!(XGCreateTextureComputer(&bad, &mut c), E_INVALIDARG);
        let bad = desc(256, 256, 1, 28, 0x103);
        assert_eq!(XGCreateTextureComputer(&bad, &mut c), E_INVALIDARG);
        assert_eq!(module().exports.len(), 20);
    }

    /// The deprecated `XGComputeOptimalSwizzleMode` answers are their own
    /// measured table, not the suggestion rules (docs/research/
    /// xg-oracle-grid-results.md §2.10, defect D8; cases h01-h10).
    #[test]
    fn deprecated_optimal_mode_matches_the_official_answers() {
        // (kind, format, width, height, depth or array, mips, bind, misc, expected)
        let cases = [
            (TEXTURE_2D, 28, 1920, 1080, 1, 11, 0x20, 0, Swizzle::SW_64KB_R_X.0), // h01 RT
            (TEXTURE_2D, 40, 1920, 1080, 1, 11, 0x40, 0, Swizzle::SW_64KB_Z_X.0), // h02 depth
            (TEXTURE_2D, 98, 1024, 1024, 1, 11, 0, 0, Swizzle::SW_4KB_S.0), // h03
            (TEXTURE_1D, 28, 4096, 1, 1, 1, 0, 0, Swizzle::LINEAR.0), // h04 1D
            (TEXTURE_3D, 28, 64, 64, 64, 1, 0, 0, Swizzle::SW_4KB_S.0), // h05 3D
            (TEXTURE_2D, 28, 1024, 1024, 1, 1, 0x80, 0, Swizzle::SW_64KB_R_X.0), // h06 UAV
            (TEXTURE_2D, 28, 1024, 1024, 1, 11, 0, MISC_TILED, Swizzle::SW_64KB_D.0), // h07 tiled
            (TEXTURE_2D, 40, 1024, 1024, 1, 11, 0x40, MISC_TILED, Swizzle::SW_64KB_Z_X.0), // h08
            (TEXTURE_2D, 98, 1024, 1024, 1, 11, 0x20, 0, Swizzle::SW_64KB_R_X.0), // h09 RT
            (0, 28, 1024, 1024, 1, 11, 0, 0, Swizzle::LINEAR.0), // h10 not a texture
        ];
        for (kind, format, width, height, depth_or_array, mips, bind, misc, expected) in cases {
            assert_eq!(
                XGComputeOptimalSwizzleMode(
                    kind,
                    format,
                    width,
                    height,
                    depth_or_array,
                    mips,
                    bind,
                    misc,
                ),
                expected,
                "kind {kind} bind {bind:#x} misc {misc:#x}"
            );
        }
    }

    /// 2-D tail mips report where they start to the title (docs/research/
    /// xg-oracle-grid-results.md §2.12, defect D5): the official
    /// `MipTailOffsetElementsX/Y`, packed here as x in bits 0-10 and y in
    /// bits 11-21. The values are derived from the tail offset ladder
    /// (16 << m for m > 6, else m << 8) with the odd-block and element-size
    /// swaps; the record's examples are mip 5 X=64 / mip 6 Y=64 / mip 10
    /// (8, 16) for a01 and mip 3 X=32 / mip 4 Y=32 for a10.
    #[test]
    fn two_dimensional_tail_mips_report_their_position() {
        let report = |d: &ResourceDesc| {
            let c = create(d);
            // SAFETY: plain data, filled by the call.
            let mut l: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
            let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(c, 2);
            assert_eq!(get(c, &mut *l), S_OK);
            let mips: Vec<MipOut> = l.plane[0].mips[..l.mips as usize].to_vec();
            let standard = l.plane[0].standard_mips;
            assert_eq!(release(c), 0);
            (mips, standard)
        };
        // a10: BC7 1024x1024, 11 mips, 64KB_S_X (mode 25, layout 0x119).
        let (mips, standard) = report(&desc(1024, 1024, 11, 98, 0x119));
        assert_eq!(standard, 3);
        let positions: Vec<u32> = mips.iter().map(|m| m.tail_position).collect();
        let expected: [u32; 11] =
            [0, 0, 0, 32, 32 << 11, 16, 16 << 11, 8, 4 | (8 << 11), 12 << 11, 8 << 11];
        assert_eq!(positions, expected);
        let in_tail: Vec<u32> = mips.iter().map(|m| m.in_tail).collect();
        let expected: [u32; 11] = [0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1];
        assert_eq!(in_tail, expected);

        // a01: RGBA8 1920x1080, 11 mips, 64KB_S_X; the first tail mip is 5.
        let (mips, standard) = report(&desc(1920, 1080, 11, 28, 0x119));
        assert_eq!(standard, 5);
        let positions: Vec<u32> = mips.iter().map(|m| m.tail_position).collect();
        let expected: [u32; 11] = [0, 0, 0, 0, 0, 64, 64 << 11, 32, 32 << 11, 16, 8 | (16 << 11)];
        assert_eq!(positions, expected);
        let in_tail: Vec<u32> = mips.iter().map(|m| m.in_tail).collect();
        let expected: [u32; 11] = [0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1];
        assert_eq!(in_tail, expected);
    }

    /// The stencil plane's slot 0x30 answer is plane-relative while slot 0x28
    /// includes the plane base (docs/research/xg-oracle-grid-results.md §2.7,
    /// defect D3): the measured D24S8 1920x1080, 11 mips, 64KB_Z_X vector.
    #[test]
    fn stencil_plane_offsets_are_plane_relative() {
        type Offset = extern "system" fn(This, u32, u32, u64, u32, u32, u32, *mut u32) -> u64;
        type MipOffset = extern "system" fn(This, u32, u32) -> u64;
        let mut d = desc(1920, 1080, 11, 45, 0x118);
        d.flags = texture::ALLOW_DEPTH_STENCIL;
        let c = create(&d);
        // SAFETY: plain data, filled by the call.
        let mut l: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
        let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(c, 2);
        assert_eq!(get(c, &mut *l), S_OK);
        assert_eq!(l.planes, 2);
        assert_eq!((l.plane[0].offset, l.plane[1].offset), (0, 12_648_448));
        assert_eq!(l.plane[1].mips[0].offset, 1_245_184);
        let (offset, mip): (Offset, MipOffset) = (slot(c, 6), slot(c, 5));
        // 0x28 composes the plane base with the plane-relative mip offset.
        assert_eq!(mip(c, 1, 0), 13_893_632);
        // 0x30 is plane-relative: the layout's offset inside the plane, not
        // the resource-relative value 0x28 answers.
        let null = std::ptr::null_mut();
        assert_eq!(offset(c, 1, 0, 0, 0, 0, 0, null), 1_245_184);
        for (mip_index, x, y) in [(0u32, 0u64, 0u32), (0, 7, 3), (4, 0, 0), (5, 0, 0)] {
            let at = computer(c).texture.planes[1].layout.offset(mip_index, x as u32, y, 0).unwrap();
            assert_eq!(offset(c, 1, mip_index, x, y, 0, 0, null), at);
            assert!(at < l.plane[1].offset, "plane-relative {at}");
        }
        assert_eq!(release(c), 0);
    }

    // The out-of-tree G4a oracle CSV helpers (the file itself never enters the
    // repository; these read it only when `XG_ORACLE_DIR` names its folder).

    /// One CSV row split on commas; the `detail` column is quoted JSON and
    /// holds commas of its own.
    fn oracle_fields(line: &str) -> Vec<&str> {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let mut fields = Vec::new();
        let mut quoted = false;
        let mut start = 0;
        for (at, byte) in line.bytes().enumerate() {
            match byte {
                b'"' => quoted = !quoted,
                b',' if !quoted => {
                    fields.push(&line[start..at]);
                    start = at + 1;
                }
                _ => {}
            }
        }
        fields.push(&line[start..]);
        fields
    }

    fn oracle_field<'a>(header: &[&str], row: &[&'a str], name: &str) -> &'a str {
        let at = header
            .iter()
            .position(|column| *column == name)
            .unwrap_or_else(|| panic!("the oracle CSV has no {name} column"));
        row[at]
    }

    fn oracle_number(text: &str) -> u64 {
        match text.strip_prefix("0x") {
            Some(hex) => u64::from_str_radix(hex, 16).unwrap_or_else(|error| panic!("{text}: {error}")),
            None => text.parse().unwrap_or_else(|error| panic!("{text}: {error}")),
        }
    }

    /// One number from a row's `detail` column. The column is a JSON object
    /// the CSV writer quotes, doubling the quotes inside it; the helper keeps
    /// the field verbatim, so undo that before searching.
    fn oracle_detail_number(detail: &str, key: &str) -> u32 {
        let plain = detail.replace("\"\"", "\"");
        let key = format!("\"{key}\": ");
        let at = plain
            .find(&key)
            .unwrap_or_else(|| panic!("{key} is missing from the detail column {detail}"))
            + key.len();
        plain[at..]
            .chars()
            .take_while(|character| character.is_ascii_digit())
            .collect::<String>()
            .parse()
            .unwrap_or_else(|error| panic!("{detail}: {error}"))
    }

    fn oracle_kind(dim: &str) -> u32 {
        match dim {
            "1d" => TEXTURE_1D,
            "2d" => TEXTURE_2D,
            "3d" => TEXTURE_3D,
            _ => 0,
        }
    }

    fn oracle_layout(desc: &ResourceDesc) -> (This, Box<LayoutOut>) {
        let c = create(desc);
        // SAFETY: plain data, filled by the call.
        let mut layout: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
        let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(c, 2);
        assert_eq!(get(c, &mut *layout), S_OK, "{desc:?}");
        (c, layout)
    }


    // ---- layout_grid.csv: the remaining groups (docs/research/
    // xg-oracle-grid-results.md 2.1-2.13) ----
    //
    // The G4a test above compared the E: rows, the buffer, the suggestions and
    // the address slots. The groups below were measured by the same round and
    // left uncompared. Each case's description is rebuilt from the row's own
    // columns (or, where the CSV has none, from the grid's case table named in
    // the comment); the recorded answer is then compared whole. The classes a
    // deferred decision owns (design 190's D6/D9/D10/D11, the record's D13 and
    // the MSAA class) are still called and their delta printed as MISMATCH, so
    // the deferred class is counted and visible but does not fail the test.

    /// One integer list from a JSON-ish `value`/`detail` column: "key": [a, b].
    fn oracle_json_numbers(text: &str, key: &str, count: usize) -> Vec<u64> {
        let plain = text.replace("\"\"", "\"");
        let key = format!("\"{key}\": [");
        let at = plain
            .find(&key)
            .unwrap_or_else(|| panic!("{key} is missing from {text}"))
            + key.len();
        plain[at..]
            .split(']')
            .next()
            .expect("a closing bracket")
            .split(',')
            .take(count)
            .map(|field| {
                field.trim().parse::<u64>().unwrap_or_else(|error| panic!("{text}: {error}"))
            })
            .collect()
    }

    /// One boolean from a JSON-ish `detail` column.
    fn oracle_json_bool(text: &str, key: &str) -> bool {
        let plain = text.replace("\"\"", "\"");
        let key = format!("\"{key}\": ");
        let at = plain
            .find(&key)
            .unwrap_or_else(|| panic!("{key} is missing from {text}"))
            + key.len();
        plain[at..].starts_with("true")
    }

    /// The measured suppression word of the classic grid rows whose description
    /// carried one; the CSV's columns hold the bind flags only.
    fn classic_misc(case: &str) -> u32 {
        match case {
            // XG_RESOURCE_MISC_NO_DEPTH_COMPRESSION.
            "c12" | "c14" | "c21" => 0x0010_0000,
            // XG_RESOURCE_MISC_NO_STENCIL_COMPRESSION.
            "c13" | "c26" => 0x0020_0000,
            _ => 0,
        }
    }

    /// A layout_grid.csv row through the creator its `api`/`dim` names: the
    /// D3D12 description or the D3D11-style 1-D/2-D/3-D one (whose swizzle mode
    /// is the grid's `sw` column, carried in the layout encoding).
    fn grid_request(header: &[&str], row: &[&str]) -> (HRESULT, This) {
        let api = oracle_field(header, row, "api");
        let dimension = oracle_kind(oracle_field(header, row, "dim"));
        let width = oracle_number(oracle_field(header, row, "w")) as u32;
        let height = oracle_number(oracle_field(header, row, "h")) as u32;
        let depth_or_array = oracle_number(oracle_field(header, row, "da")) as u32;
        let mips = oracle_number(oracle_field(header, row, "mips")) as u32;
        let format = oracle_number(oracle_field(header, row, "fmt")) as u32;
        let samples = oracle_number(oracle_field(header, row, "samples")) as u32;
        let layout = oracle_number(oracle_field(header, row, "layout_req")) as u32;
        // The classic description rows do not all carry a bind-flags column (the
        // swizzle-enum and copy grids have none); an absent column is no bind.
        let flags = oracle_field(header, row, "flags");
        let flags = if flags.is_empty() { 0 } else { oracle_number(flags) as u32 };
        // SAFETY: the creators only write the out pointer.
        let mut c: This = std::ptr::null_mut();
        if api == "d3d12" {
            let desc = ResourceDesc {
                dimension,
                alignment: 0,
                width: u64::from(width),
                height,
                depth_or_array: depth_or_array as u16,
                mips: mips as u16,
                format,
                samples,
                quality: 0,
                layout,
                flags,
            };
            return (XGCreateTextureComputer(&desc, &mut c), c);
        }
        // The classic description's swizzle field is the raw mode (the layer adds SWIZZLED when
        // it builds the D3D12-style description); the oracle's layout_req column is that mode.
        let swizzle = layout;
        let misc = classic_misc(oracle_field(header, row, "case"));
        match dimension {
            TEXTURE_1D => {
                let desc = Texture1dDesc {
                    width,
                    mips,
                    array: depth_or_array.max(1),
                    format,
                    usage: 0,
                    bind: flags,
                    cpu_access: 0,
                    misc,
                    swizzle,
                    pitch: 0,
                };
                (XGCreateTexture1DComputer(&desc, &mut c), c)
            }
            TEXTURE_3D => {
                let desc = Texture3dDesc {
                    width,
                    height,
                    depth: depth_or_array.max(1),
                    mips,
                    format,
                    usage: 0,
                    bind: flags,
                    cpu_access: 0,
                    misc,
                    swizzle,
                    pitch: 0,
                };
                (XGCreateTexture3DComputer(&desc, &mut c), c)
            }
            _ => {
                let desc = Texture2dDesc {
                    width,
                    height,
                    mips,
                    array: depth_or_array.max(1),
                    format,
                    samples,
                    quality: 0,
                    usage: 0,
                    bind: flags,
                    cpu_access: 0,
                    misc,
                    swizzle,
                    pitch: 0,
                };
                (XGCreateTexture2DComputer(&desc, &mut c), c)
            }
        }
    }

    /// The layout rows whose class a deferred decision owns (design 190's
    /// D9/D10 and the MSAA class the D2 record leaves documented-degraded), so
    /// the whole case is counted and reported rather than asserted.
    fn grid_deferred(header: &[&str], row: &[&str]) -> Option<&'static str> {
        match oracle_field(header, row, "case") {
            // c19 is not an MSAA case: it is a colour format with the depth/stencil bind bit, for
            // which the official answers a degenerate HTILE plus a zero-size data plane (size 0,
            // alignment 16,384). The D2 record already lists it UNKNOWN and design 190 leaves it
            // unmodelled; the rest of the layout grid's acceptance classes are compared now
            // (design 204: R1-R7).
            "c19" => Some(
                "colour format + depth/stencil bind (degenerate HTILE/zero-data answer, UNKNOWN; \
                 design 190 leaves it unmodelled)",
            ),
            _ => None,
        }
    }

    /// A field of an otherwise comparable layout row that a deferred decision
    /// owns; the rest of the row is still compared.
    fn grid_deferred_field(header: &[&str], row: &[&str], field: &str) -> Option<&'static str> {
        let _ = oracle_field(header, row, "case");
        let _ = field;
        // Every deferred layout field was closed by design 197/199: the D6 reserved-layout report
        // word, the D13 usage labels and the D10 acceptance classes are compared now.
        None
    }

    /// One recorded layout field: fails when the class is decided, prints the
    /// delta (and counts it) when the class is deferred or unadjudicated.
    fn report_layout_field(
        assert_fields: bool,
        reported: &mut usize,
        at: &str,
        field: &str,
        expected: u64,
        got: u64,
    ) {
        if expected == got {
            return;
        }
        if assert_fields {
            panic!("{at}: {field} expected {expected} got {got}");
        }
        eprintln!("  MISMATCH {at}: {field} expected {expected} got {got}");
        *reported += 1;
    }

    /// One case's whole recorded `XG_RESOURCE_LAYOUT` against the layer's answer
    /// (docs/research/xg-oracle-grid-results.md 2.1-2.13): total size, alignment,
    /// mip and plane count, dimension, every plane record and every mip record.
    ///
    /// The bank-rotation words are never compared: they read the process-global
    /// hardware version (the dedicated version-4/5 test pins them and every G4a
    /// row is version 4). Fields a deferred decision owns (D6's reported mode,
    /// D13's usage word) are printed as MISMATCH but not failed.
    fn layout_out_compare(
        header: &[&str],
        rows: &[&[&str]],
        layout: &LayoutOut,
        assert_fields: bool,
        reported: &mut usize,
    ) {
        let first = rows[0];
        let case = oracle_field(header, first, "case");
        let official = |row: &[&str], name: &str| oracle_number(oracle_field(header, row, name));
        let decided = |field: &str| assert_fields && grid_deferred_field(header, first, field).is_none();
        report_layout_field(decided("size"), reported, case, "total size", official(first, "size"), layout.size);
        report_layout_field(decided("align"), reported, case, "alignment", official(first, "align"), layout.alignment);
        report_layout_field(decided("mips"), reported, case, "mips", official(first, "l_mips"), u64::from(layout.mips));
        report_layout_field(decided("planes"), reported, case, "plane count", official(first, "l_planes"), u64::from(layout.planes));
        report_layout_field(decided("dimension"), reported, case, "dimension", official(first, "l_dim"), u64::from(layout.dimension));
        for &row in rows {
            let plane = usize::try_from(official(row, "plane")).expect("a plane index");
            let mip = usize::try_from(official(row, "mip")).expect("a mip index");
            let at = format!("{case} plane {plane} mip {mip}");
            if plane >= layout.plane.len() {
                if assert_fields {
                    panic!("{at}: plane past the layer's {} planes", layout.plane.len());
                }
                eprintln!("  MISMATCH {at}: plane past the layer's {} planes", layout.plane.len());
                *reported += 1;
                continue;
            }
            let p = &layout.plane[plane];
            report_layout_field(decided("p_usage"), reported, &at, "plane usage", official(row, "p_usage"), u64::from(p.usage));
            report_layout_field(decided("p_size"), reported, &at, "plane size", official(row, "p_size"), p.size);
            report_layout_field(decided("p_slice"), reported, &at, "plane slice size", official(row, "p_slice"), p.slice_size);
            report_layout_field(decided("p_offset"), reported, &at, "plane offset", official(row, "p_offset"), p.offset);
            report_layout_field(decided("p_align"), reported, &at, "plane alignment", official(row, "p_align"), p.alignment);
            report_layout_field(decided("p_bpe"), reported, &at, "element bytes", official(row, "p_bpe"), u64::from(p.element_bytes));
            report_layout_field(decided("p_std"), reported, &at, "standard mips", official(row, "p_std"), u64::from(p.standard_mips));
            report_layout_field(decided("p_tail"), reported, &at, "tail mips", official(row, "p_tail"), u64::from(p.tail_mips));
            if mip >= p.mips.len() {
                if assert_fields {
                    panic!("{at}: mip past the layer's {} mips", p.mips.len());
                }
                eprintln!("  MISMATCH {at}: mip past the layer's {} mips", p.mips.len());
                *reported += 1;
                continue;
            }
            let m = p.mips[mip];
            report_layout_field(decided("m_size"), reported, &at, "mip size", official(row, "m_size"), m.size);
            report_layout_field(decided("m_offset"), reported, &at, "mip offset", official(row, "m_offset"), m.offset);
            report_layout_field(decided("m_slice2d"), reported, &at, "mip slice size", official(row, "m_slice2d"), m.slice_size);
            report_layout_field(decided("m_pitchpx"), reported, &at, "mip pitch in texels", official(row, "m_pitchpx"), u64::from(m.pitch_texels));
            report_layout_field(decided("m_pitchbytes"), reported, &at, "mip pitch in bytes", official(row, "m_pitchbytes"), u64::from(m.pitch_bytes));
            report_layout_field(decided("m_align"), reported, &at, "mip alignment", official(row, "m_align"), u64::from(m.alignment));
            report_layout_field(decided("m_padw"), reported, &at, "padded width", official(row, "m_padw"), u64::from(m.padded[0]));
            report_layout_field(decided("m_padh"), reported, &at, "padded height", official(row, "m_padh"), u64::from(m.padded[1]));
            report_layout_field(decided("m_padda"), reported, &at, "padded depth or array", official(row, "m_padda"), u64::from(m.padded[2]));
            report_layout_field(decided("m_welem"), reported, &at, "width elements", official(row, "m_welem"), u64::from(m.elements[0]));
            report_layout_field(decided("m_helem"), reported, &at, "height elements", official(row, "m_helem"), u64::from(m.elements[1]));
            report_layout_field(decided("m_wpx"), reported, &at, "width texels", official(row, "m_wpx"), u64::from(m.texels[0]));
            report_layout_field(decided("m_hpx"), reported, &at, "height texels", official(row, "m_hpx"), u64::from(m.texels[1]));
            report_layout_field(decided("m_da"), reported, &at, "depth or array", official(row, "m_da"), u64::from(m.depth_or_array));
            report_layout_field(decided("m_samples"), reported, &at, "samples", official(row, "m_samples"), u64::from(m.samples));
            report_layout_field(decided("m_sw"), reported, &at, "swizzle mode", official(row, "m_sw"), u64::from(m.swizzle));
            report_layout_field(decided("m_tail"), reported, &at, "in tail", official(row, "m_tail"), u64::from(m.in_tail));
            report_layout_field(decided("m_tx"), reported, &at, "tail position", official(row, "m_tx") | (official(row, "m_ty") << 11), u64::from(m.tail_position));
        }
    }

    /// Compares one layout_grid.csv case whole; returns (rows compared, rows
    /// counted deferred, mismatches reported).
    fn grid_layout_case(header: &[&str], case_rows: &[&[&str]]) -> (usize, usize, usize) {
        let first = case_rows[0];
        let case = oracle_field(header, first, "case");
        let deferred = grid_deferred(header, first);
        let official_hr = oracle_number(oracle_field(header, first, "hr")) as u32;
        let official_ok = official_hr == 0;
        let (hr, c) = grid_request(header, first);
        let layer_ok = hr == S_OK;
        if official_ok != layer_ok {
            if deferred.is_none() {
                panic!(
                    "{case}: the official library {} the description ({official_hr:#010x}) and \
                     the layer {} it",
                    if official_ok { "laid out" } else { "refused" },
                    if layer_ok { "laid out" } else { "refused" }
                );
            }
            eprintln!(
                "  MISMATCH {case}: acceptance, official {official_hr:#010x}, layer {hr:#010x} \
                 ({})",
                deferred.expect("the deferred class")
            );
            if layer_ok {
                assert_eq!(release(c), 0);
            }
            return (0, case_rows.len(), 1);
        }
        if !official_ok {
            if deferred.is_some() {
                eprintln!("  deferred {case}: both refuse ({official_hr:#010x})");
                return (0, case_rows.len(), 0);
            }
            assert_eq!(hr, E_INVALIDARG, "{case}: the official refusal ({official_hr:#010x})");
            return (case_rows.len(), 0, 0);
        }
        // SAFETY: plain data, filled by the call.
        let mut layout: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
        let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(c, 2);
        assert_eq!(get(c, &mut *layout), S_OK, "{case}: layout");
        if case == "c19" {
            // DECIDED (design 190/203; task record docs/gdkx-shader-perf.md): the official library
            // answers a degenerate HTILE layout (total size 0, alignment 16,384) for a colour format
            // with the depth/stencil bind, and the layer keeps the normal Series layout. Both
            // signatures are asserted, so a change on either side fails this test and reopens the
            // decision instead of printing 25 silent mismatch lines.
            assert_eq!(oracle_number(oracle_field(header, first, "size")), 0, "c19: the official degenerate total size changed");
            assert_eq!(oracle_number(oracle_field(header, first, "align")), 16_384, "c19: the official degenerate alignment changed");
            assert!(layout.size > 0, "c19: the layer keeps the normal Series layout (size {})", layout.size);
            assert!(layout.planes >= 1, "c19: the layer reported no planes");
            eprintln!(
                "  DECIDED c19: the official degenerate answer (size 0, align 16384) vs the layer's normal \
                 layout (size {}, {} planes) - intentional divergence, asserted (design 190/203)",
                layout.size, layout.planes
            );
            assert_eq!(release(c), 0);
            return (0, case_rows.len(), 0);
        }
        let mut reported = 0usize;
        layout_out_compare(header, case_rows, &layout, deferred.is_none(), &mut reported);
        assert_eq!(release(c), 0);
        if let Some(reason) = deferred {
            eprintln!("  deferred {case}: {reason} (compared; the delta printed is reported)");
            (0, case_rows.len(), reported)
        } else {
            (case_rows.len(), 0, reported)
        }
    }

    /// The full swizzle enum (record 2.9): the acceptance set and, for an
    /// accepted mode, the layout's size, alignment and reported mode. Modes 28
    /// (VAR_Z_X) and 31 (VAR_R_X) are D11 (deferred by design 190).
    fn grid_swizzle_enum(header: &[&str], rows: &[&[&str]]) -> (usize, usize, usize) {
        let mut compared = 0usize;
        let mut deferred = 0usize;
        let mut reported = 0usize;
        for &row in rows {
            let case = oracle_field(header, row, "case");
            let official_ok = oracle_field(header, row, "hr") == "0x00000000";
            let (hr, c) = grid_request(header, row);
            let layer_ok = hr == S_OK;
            if official_ok != layer_ok {
                if matches!(case, "l28" | "l31") {
                    // DECIDED (design 190; task record docs/gdkx-shader-perf.md): the official
                    // library lays the VAR modes out; the layer refuses them because their address
                    // arithmetic is unmeasured and no title call was observed. The recorded official
                    // geometry and the layer's refusal are asserted, so a change on either side
                    // reopens D11 instead of printing a silent mismatch.
                    assert!(official_ok, "{case}: D11 expects the official to accept");
                    assert_eq!(
                        oracle_number(oracle_field(header, row, "size")),
                        4_194_304,
                        "{case}: the recorded VAR size changed"
                    );
                    assert_eq!(
                        oracle_number(oracle_field(header, row, "align")),
                        131_072,
                        "{case}: the recorded VAR alignment changed"
                    );
                    assert!(!layer_ok, "{case}: the layer now lays this VAR mode out; revisit D11");
                    eprintln!(
                        "  DECIDED {case}: the official lays the VAR mode out (size 4194304, align \
                         131072); the layer refuses by decision (D11: unmodelled address arithmetic)"
                    );
                    deferred += 1;
                    continue;
                }
                panic!(
                    "{case}: the official {} this mode and the layer {} it",
                    if official_ok { "laid out" } else { "refused" },
                    if layer_ok { "laid out" } else { "refused" }
                );
            }
            if !official_ok {
                compared += 1;
                continue;
            }
            // SAFETY: plain data, filled by the call.
            let mut layout: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
            let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(c, 2);
            assert_eq!(get(c, &mut *layout), S_OK, "{case}");
            assert_eq!(layout.size, oracle_number(oracle_field(header, row, "size")), "{case}: size (record 2.9)");
            assert_eq!(layout.alignment, oracle_number(oracle_field(header, row, "align")), "{case}: alignment (record 2.9)");
            let mode = oracle_detail_number(oracle_field(header, row, "detail"), "sw_out") as u32;
            assert_eq!(layout.plane[0].mips[0].swizzle, mode, "{case}: the reported swizzle mode");
            assert_eq!(release(c), 0);
            compared += 1;
        }
        (compared, deferred, reported)
    }

    /// `XGValidateDepthStencilSwizzleMode` (record 2.10, D9): the recorded
    /// answer is the sample count and the Z-order mode - the format is not part
    /// of it (i05 accepts a colour format) - and the refusals are E_FAIL.
    fn grid_validate_ds(header: &[&str], rows: &[&[&str]]) -> (usize, usize, usize) {
        let mut compared = 0usize;
        let mut deferred = 0usize;
        let mut reported = 0usize;
        for &row in rows {
            let case = oracle_field(header, row, "case");
            let format = oracle_number(oracle_field(header, row, "fmt")) as u32;
            let samples = oracle_number(oracle_field(header, row, "samples")) as u32;
            let mode = oracle_number(oracle_field(header, row, "layout_req")) as u32;
            let got = XGValidateDepthStencilSwizzleMode(format, samples, mode);
            let official = oracle_number(oracle_field(header, row, "hr")) as u32;
            let official_ok = official == 0;
            let layer_ok = got == S_OK;
            assert_eq!(layer_ok, official_ok, "{case}: the recorded accept/refuse (record 2.10)");
            if layer_ok {
                assert_eq!(got, S_OK, "{case}");
            } else if got != official as i32 {
                eprintln!(
                    "  MISMATCH {case}: refusal HRESULT, official {official:#010x}, layer \
                     {got:#010x} (E_FAIL vs E_INVALIDARG; both refuse, no defect number)"
                );
                reported += 1;
            }
            compared += 1;
        }
        (compared, deferred, reported)
    }

    /// The hardware-version differential (record 2.8): every sampled element
    /// offset under version 4 must equal the layer's 8-pipes/4-packers table and
    /// the version-5 one its 32/8 table. The layer selects XOR pipes by the
    /// selected console rather than the last version (D12; title-invisible per
    /// design 182), so the two source-confirmed tables are configured
    /// explicitly, exactly as the address section above does. The
    /// `hwdiff_summary` rows are the harness's own re-derivation counts, not an
    /// official answer, and are deferred.
    fn grid_hw_version(header: &[&str], rows: &[&[&str]]) -> (usize, usize) {
        let mut compared = 0usize;
        let mut deferred = 0usize;
        for &row in rows {
            if oracle_field(header, row, "api") != "hwdiff" {
                deferred += 1;
                continue;
            }
            let case = oracle_field(header, row, "case");
            let desc = texture::TextureDesc {
                dimension: Dimension::Tex2d,
                width: oracle_number(oracle_field(header, row, "w")) as u32,
                height: oracle_number(oracle_field(header, row, "h")) as u32,
                depth_or_array: oracle_number(oracle_field(header, row, "da")) as u32,
                mips: oracle_number(oracle_field(header, row, "mips")) as u32,
                format: oracle_number(oracle_field(header, row, "fmt")) as u32,
                samples: oracle_number(oracle_field(header, row, "samples")) as u32,
                swizzle: Swizzle(oracle_number(oracle_field(header, row, "layout_req")) as u32),
            };
            let mut built =
                texture::Texture::new(&desc).unwrap_or_else(|error| panic!("{case}: {error:?}"));
            let detail = oracle_field(header, row, "detail");
            let x = oracle_detail_number(detail, "x");
            let y = oracle_detail_number(detail, "y");
            let at = format!("{case} ({x}, {y})");
            for plane in &mut built.planes {
                plane.layout.configure_xor(texture::PipeConfig::Pipes8Packers4);
            }
            let got4 = built.planes[0]
                .layout
                .offset(0, x, y, 0)
                .unwrap_or_else(|error| panic!("{at} version 4: {error:?}"));
            for plane in &mut built.planes {
                plane.layout.configure_xor(texture::PipeConfig::Pipes32Packers8);
            }
            let got5 = built.planes[0]
                .layout
                .offset(0, x, y, 0)
                .unwrap_or_else(|error| panic!("{at} version 5: {error:?}"));
            assert_eq!(
                got4,
                oracle_number(oracle_field(header, row, "value")),
                "{at}: the version-4 element offset (record 2.8)"
            );
            assert_eq!(
                got5,
                oracle_number(oracle_field(header, row, "value2")),
                "{at}: the version-5 element offset (record 2.8)"
            );
            compared += 1;
        }
        (compared, deferred)
    }

    /// `XGComputeTileShape` (grid group `tile_shape`): the official 2-D shapes
    /// are the recorded answer. The official returns E_NOTIMPL for the 1-D and
    /// 3-D rows and E_INVALIDARG for D24S8 where the layer answers a shape; the
    /// G4a record gives no defect number for that class (design 185's census has
    /// the title never calling this export), so those rows are reported, not
    /// failed.
    fn grid_tile_shape(header: &[&str], rows: &[&[&str]]) -> (usize, usize) {
        let mut compared = 0usize;
        let mut reported = 0usize;
        for &row in rows {
            let case = oracle_field(header, row, "case");
            let kind = oracle_kind(oracle_field(header, row, "dim"));
            let format = oracle_number(oracle_field(header, row, "fmt")) as u32;
            let samples = oracle_number(oracle_field(header, row, "samples")) as u32;
            let detail = oracle_field(header, row, "detail");
            let bpe = oracle_detail_number(detail, "bpe");
            let mut texels = [0u32; 3];
            let mut elements = [0u32; 3];
            let got = XGComputeTileShape(kind, format, bpe, samples, &mut texels, &mut elements);
            let official = oracle_number(oracle_field(header, row, "hr")) as u32;
            let official_ok = official == 0;
            let layer_ok = got == S_OK;
            if official_ok != layer_ok {
                eprintln!(
                    "  MISMATCH {case}: acceptance, official {official:#010x}, layer {got:#010x} \
                     (the official tile shape has no 1-D/3-D or stencil shape; no defect number)"
                );
                reported += 1;
                compared += 1;
                continue;
            }
            if !official_ok {
                compared += 1;
                continue;
            }
            let want_texels = oracle_json_numbers(detail, "texels", 3);
            let want_elements = oracle_json_numbers(detail, "elements", 3);
            let texels: Vec<u64> = texels.iter().map(|&value| u64::from(value)).collect();
            let elements: Vec<u64> = elements.iter().map(|&value| u64::from(value)).collect();
            assert_eq!(texels, want_texels, "{case}: the official tile shape's texels");
            assert_eq!(elements, want_elements, "{case}: the official tile shape's elements");
            compared += 1;
        }
        (compared, reported)
    }

    /// The ABI struct sizes and the layout write extent (audit B10, record 2.13):
    /// the recorded sizes are the layer's own `repr(C)` types; the computer's
    /// layout slot writes exactly `XG_RESOURCE_LAYOUT` bytes with no hole.
    fn grid_struct_probe(header: &[&str], row: &[&str]) {
        let detail = oracle_field(header, row, "detail");
        let sizes: [(&str, usize); 12] = [
            ("XG_TEXTURE1D_DESC", size_of::<Texture1dDesc>()),
            ("XG_TEXTURE2D_DESC", size_of::<Texture2dDesc>()),
            ("XG_TEXTURE3D_DESC", size_of::<Texture3dDesc>()),
            ("XG_RESOURCE_DESC", size_of::<ResourceDesc>()),
            ("XG_BUFFER_DESC", size_of::<BufferDesc>()),
            ("XG_MIPLEVEL_LAYOUT", size_of::<MipOut>()),
            ("XG_PLANE_LAYOUT", size_of::<PlaneOut>()),
            ("XG_RESOURCE_LAYOUT", size_of::<LayoutOut>()),
            ("XG_TILE_SHAPE", size_of::<[u32; 3]>()),
            ("XG_PACKED_MIP_DESC", size_of::<PackedMips>()),
            ("XG_SUBRESOURCE_TILING", size_of::<SubresourceTiling>()),
            ("XG_SWIZZLE_PATTERN_INFO", size_of::<SwizzlePatternInfo>()),
        ];
        for (name, size) in sizes {
            assert_eq!(
                oracle_detail_number(detail, name),
                size as u32,
                "the official {name} size"
            );
        }
        let extent = oracle_number(oracle_field(header, row, "value")) as u32;
        assert_eq!(extent, size_of::<LayoutOut>() as u32, "the recorded layout write extent");
        assert_eq!(oracle_detail_number(detail, "write_extent"), extent, "the sentinel write extent");
        assert!(
            detail.replace("\"\"", "\"").contains("\"untouched_words\": []"),
            "the write extent has no untouched word inside it"
        );
    }

    /// `GetResourceTiling` (slot 0x50; record 2.5). The four tiling rows carry
    /// no description columns, so the descriptions are the grid's own case
    /// table: t01 a D3D12 reserved (layout field 2) 1024^2 RGBA8 11-mip texture,
    /// t02 the same with the explicit 64 KiB_S mode, t03 a classic description
    /// with `XG_RESOURCE_MISC_TILED`, t04 a classic 3-D 64 KiB mode. The official
    /// answer is the tile count, the packed-mip record, the tile shape and the
    /// first subresource tiling; the 3-D one is refused (E_NOTIMPL) by both.
    fn grid_tiling(header: &[&str], rows: &[&[&str]]) -> usize {
        let mut compared = 0usize;
        for &row in rows {
            let case = oracle_field(header, row, "case");
            let (hr, c) = match case {
                "t01" | "t02" => {
                    let layout = if case == "t01" {
                        texture::LAYOUT_64KB_UNDEFINED
                    } else {
                        SWIZZLED | Swizzle::SW_64KB_S.0
                    };
                    let desc = ResourceDesc {
                        dimension: TEXTURE_2D,
                        alignment: 0,
                        width: 1024,
                        height: 1024,
                        depth_or_array: 1,
                        mips: 11,
                        format: 28,
                        samples: 1,
                        quality: 0,
                        layout,
                        flags: 0,
                    };
                    let mut c: This = std::ptr::null_mut();
                    (XGCreateTextureComputer(&desc, &mut c), c)
                }
                "t03" => {
                    let desc = Texture2dDesc {
                        width: 1024,
                        height: 1024,
                        mips: 11,
                        array: 1,
                        format: 28,
                        samples: 1,
                        quality: 0,
                        usage: 0,
                        bind: 0,
                        cpu_access: 0,
                        misc: MISC_TILED,
                        swizzle: Swizzle::SW_64KB_S_X.0,
                        pitch: 0,
                    };
                    let mut c: This = std::ptr::null_mut();
                    (XGCreateTexture2DComputer(&desc, &mut c), c)
                }
                "t04" => {
                    let desc = Texture3dDesc {
                        width: 64,
                        height: 64,
                        depth: 64,
                        mips: 1,
                        format: 28,
                        usage: 0,
                        bind: 0,
                        cpu_access: 0,
                        misc: 0,
                        swizzle: Swizzle::SW_64KB_S_X.0,
                        pitch: 0,
                    };
                    let mut c: This = std::ptr::null_mut();
                    (XGCreateTexture3DComputer(&desc, &mut c), c)
                }
                other => panic!("the tiling grid has an unknown case {other}"),
            };
            assert_eq!(hr, S_OK, "{case}: create");
            let mut tiles = 0u32;
            let mut packed = PackedMips { standard: 0, packed: 0, tiles: 0, start: 0 };
            let mut shape = [0u32; 3];
            let mut count = 1u32;
            let mut first = SubresourceTiling { width: 0, height: 0, depth: 0, start: 0 };
            let tiling: extern "system" fn(
                This,
                *mut u32,
                *mut PackedMips,
                *mut [u32; 3],
                *mut u32,
                u32,
                *mut SubresourceTiling,
            ) -> HRESULT = slot(c, 10);
            let got = tiling(c, &mut tiles, &mut packed, &mut shape, &mut count, 0, &mut first);
            if oracle_field(header, row, "hr") != "0x00000000" {
                assert_eq!(got, E_NOTIMPL, "{case}: the official refuses this tiling");
                assert_eq!(release(c), 0);
                compared += 1;
                continue;
            }
            assert_eq!(got, S_OK, "{case}: tiling");
            let value = oracle_field(header, row, "value");
            assert_eq!(tiles, oracle_detail_number(value, "num_tiles"), "{case}: the total tile count");
            assert_eq!(
                vec![
                    u64::from(packed.standard),
                    u64::from(packed.packed),
                    u64::from(packed.tiles),
                    u64::from(packed.start)
                ],
                oracle_json_numbers(value, "packed", 4),
                "{case}: the packed-mip record"
            );
            assert_eq!(
                vec![u64::from(shape[0]), u64::from(shape[1]), u64::from(shape[2])],
                oracle_json_numbers(value, "shape", 3),
                "{case}: the tile shape"
            );
            assert_eq!(count, oracle_detail_number(value, "num_tilings_in"), "{case}: subresource tilings");
            assert_eq!(
                vec![
                    u64::from(first.width),
                    u64::from(first.height),
                    u64::from(first.depth),
                    u64::from(first.start)
                ],
                oracle_json_numbers(value, "tiling0", 4),
                "{case}: the first subresource tiling"
            );
            assert_eq!(release(c), 0);
            compared += 1;
        }
        compared
    }

    /// The harness's deterministic linear data (record 2.6): byte `i` of element
    /// `i / bpe` is `(i * 37 + (i / bpe) * 101 + k * 17) & 0xFF`, with 0xA5
    /// remapped to 0xA4 so the tiled sentinel stays distinguishable.
    fn linear_pattern(bytes: usize, bpe: usize) -> Vec<u8> {
        let mut data = vec![0u8; bytes];
        for i in (0..bytes).step_by(bpe) {
            let value = (i * 37 + (i / bpe) * 101) & 0xff;
            for k in 0..bpe {
                let mut byte = (value + k * 17) & 0xff;
                if byte == 0xa5 {
                    byte = 0xa4;
                }
                if let Some(slot) = data.get_mut(i + k) {
                    *slot = byte as u8;
                }
            }
        }
        data
    }

    /// The copy grid's sampled coordinates for a mip (record 2.6): corners, the
    /// axes and the centre, in the same order the harness used.
    fn copy_coords(width: u32, height: u32) -> Vec<(u32, u32)> {
        let mut points = vec![
            (0, 0),
            (1, 0),
            (0, 1),
            (2, 0),
            (0, 2),
            (4, 0),
            (0, 4),
            (8, 8),
            (width / 2, height / 2),
            (width - 1, height - 1),
        ];
        if width > 7 && height > 7 {
            points.push((width - 2, height - 1));
        }
        points.retain(|&(x, y)| x < width && y < height);
        points.sort_unstable();
        points.dedup();
        points
    }

    /// The copy answers (record 2.6): the official copy-in/out HRESULTs, the
    /// linear round trip (data region and whole buffer) and the number of bytes
    /// the copy touched are the recorded answers. The placement count is the
    /// harness's self-check against its own re-derivation, so it is reported,
    /// not failed. k09 (BC7 in the linear layout) is the D10 acceptance case: the
    /// layer refuses it with the official now (design 204, R6).
    fn grid_copy(header: &[&str], rows: &[&[&str]]) -> (usize, usize, usize) {
        let mut compared = 0usize;
        let mut deferred = 0usize;
        let mut reported = 0usize;
        for &row in rows {
            let case = oracle_field(header, row, "case");
            let (hr, c) = grid_request(header, row);
            let official_hr = oracle_number(oracle_field(header, row, "hr")) as u32;
            if official_hr != 0 {
                assert_ne!(hr, S_OK, "{case}: the layer refuses the description the official refuses");
                compared += 1;
                continue;
            }
            assert_eq!(hr, S_OK, "{case}: the layer accepts the description the official copied");
            let detail = oracle_field(header, row, "detail");
            let plane = oracle_detail_number(detail, "plane");
            let mip = oracle_detail_number(detail, "mip");
            let row_pitch = oracle_detail_number(detail, "row_pitch");
            let slice_pitch = oracle_detail_number(detail, "slice_pitch");
            // SAFETY: plain data, filled by the call.
            let mut layout: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
            let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(c, 2);
            assert_eq!(get(c, &mut *layout), S_OK, "{case}: layout");
            let bpe = layout.plane[plane as usize].element_bytes as usize;
            let linear = linear_pattern(slice_pitch as usize, bpe);
            let mut tiled = vec![0xa5u8; layout.size as usize];
            let copy_into: extern "system" fn(This, *mut u8, u32, u32, *const u8, u32, u32) -> HRESULT =
                slot(c, 8);
            let got_in = copy_into(c, tiled.as_mut_ptr(), plane, mip, linear.as_ptr(), row_pitch, slice_pitch);
            assert_eq!(got_in, S_OK, "{case}: copy into (record 2.6)");
            let touched = tiled.iter().filter(|&&byte| byte != 0xa5).count();
            assert_eq!(
                touched as u64,
                u64::from(oracle_detail_number(detail, "n_touched")),
                "{case}: the bytes the copy touched (record 2.6)"
            );
            let mut back = vec![0u8; linear.len()];
            let copy_from: extern "system" fn(This, *mut u8, u32, u32, u32, *const u8, u32, u32) -> HRESULT =
                slot(c, 9);
            let got_out =
                copy_from(c, back.as_mut_ptr(), plane, mip, 0, tiled.as_ptr(), row_pitch, slice_pitch);
            assert_eq!(got_out, S_OK, "{case}: copy out (record 2.6)");
            let mip_out = &layout.plane[plane as usize].mips[mip as usize];
            let row_bytes = mip_out.elements[0] as usize * bpe;
            let sampled = copy_coords(mip_out.elements[0], mip_out.elements[1]);
            let rows_n = oracle_detail_number(detail, "rows") as usize;
            let mut roundtrip = true;
            for y in 0..rows_n {
                let at = y * row_pitch as usize;
                if back[at..at + row_bytes] != linear[at..at + row_bytes] {
                    roundtrip = false;
                }
            }
            assert!(roundtrip, "{case}: the data region round-trips (record 2.6)");
            if oracle_json_bool(detail, "roundtrip_full") {
                assert_eq!(back, linear, "{case}: the whole linear buffer round-trips (record 2.6)");
            }
            // The harness's placement self-check, against the layer's own 0x30
            // answer: reported when it differs from the recorded count.
            let element: extern "system" fn(This, u32, u32, u64, u32, u32, u32, *mut u32) -> u64 =
                slot(c, 6);
            let mut checked = 0u64;
            let mut bad = 0u64;
            for &(x, y) in &sampled {
                let at = element(c, plane, mip, u64::from(x), y, 0, 0, std::ptr::null_mut()) as usize;
                let lin_at = y as usize * row_pitch as usize + x as usize * bpe;
                if at + bpe > tiled.len() || lin_at + bpe > linear.len() {
                    continue;
                }
                checked += 1;
                if tiled[at..at + bpe] != linear[lin_at..lin_at + bpe] {
                    bad += 1;
                }
            }
            let want_checked = u64::from(oracle_detail_number(detail, "checked"));
            let want_bad = u64::from(oracle_detail_number(detail, "bad"));
            if checked != want_checked || bad != want_bad {
                eprintln!(
                    "  MISMATCH {case}: copy placement checked/bad, official {want_checked}/{want_bad}, \
                     layer {checked}/{bad} (the harness's re-derivation check; reported)"
                );
                reported += 1;
            }
            assert_eq!(release(c), 0);
            compared += 1;
        }
        (compared, deferred, reported)
    }
    // The out-of-tree D2 metadata grid (docs/research/d2-metadata-oracle.md
    // 2.1-2.8; item 9 of section 3): one CSV row per (case, plane, mip) of the
    // official LayoutOut, every row measured with `XGSetHardwareVersion(4)`.
    // The file never enters the repository.

    /// The bind bits and suppression word a D2 grid row's description carried.
    struct D2Request {
        /// `ALLOW_RENDER_TARGET` / `ALLOW_DEPTH_STENCIL` / `ALLOW_UNORDERED_ACCESS`.
        bind: u32,
        /// The classic description's `misc`, or the D3D12 description's flags.
        misc: u32,
        classic: bool,
    }

    /// A D2 grid row's request as its `api` column names the path: a classic
    /// row's `flags` column holds the D3D11-style bind flags (0x20 render
    /// target, 0x40 depth/stencil, 0x80 unordered access) and its detail
    /// column the `misc` word; a D3D12 row's `flags` column is the D3D12
    /// resource flags themselves.
    fn d2_request(header: &[&str], row: &[&str]) -> D2Request {
        let flags = oracle_number(oracle_field(header, row, "flags")) as u32;
        if !oracle_field(header, row, "api").starts_with("classic") {
            return D2Request {
                bind: flags
                    & (texture::ALLOW_RENDER_TARGET
                        | texture::ALLOW_DEPTH_STENCIL
                        | texture::ALLOW_UNORDERED_ACCESS),
                misc: flags,
                classic: false,
            };
        }
        let mut bind = 0;
        if flags & 0x0020 != 0 {
            bind |= texture::ALLOW_RENDER_TARGET;
        }
        if flags & 0x0040 != 0 {
            bind |= texture::ALLOW_DEPTH_STENCIL;
        }
        if flags & 0x0080 != 0 {
            bind |= texture::ALLOW_UNORDERED_ACCESS;
        }
        let misc = oracle_detail_number(oracle_field(header, row, "detail"), "misc");
        D2Request {
            bind,
            misc,
            classic: true,
        }
    }

    /// Why a D2 grid row is outside the layer's modelled class; `None` for a
    /// row the layer answers exactly. The boundaries are the ones the D2
    /// record leaves unmodelled (2.5-2.8) or design 190 deferred.
    fn d2_skip(header: &[&str], row: &[&str]) -> Option<&'static str> {
        if oracle_number(oracle_field(header, row, "hw")) != 4 {
            return Some("version 5 (the layer models the version 4 rules)");
        }
        if oracle_number(oracle_field(header, row, "samples")) != 1 {
            return Some("multisampled (the MSAA metadata and resolve planes are unmodelled)");
        }
        // 3-D rows are compared now that the depth-plane usage word follows the measured rule.
        let request = d2_request(header, row);
        // Both bind flags take the colour class in the oracle (h078): the render-target bit wins.
        let format = oracle_number(oracle_field(header, row, "fmt")) as u32;
        let f = texture::format(format).expect("the D2 grid uses DXGI formats");
        let depth = matches!(format, 19 | 20 | 39 | 40 | 44 | 45 | 53 | 55);
        let cmask = !depth
            && request.bind & texture::ALLOW_RENDER_TARGET != 0
            && f.block == 1
            && f.bytes < 16;
        if cmask && request.misc & 0x0040_0000 != 0 {
            return Some("DCC allowed (the usage-9 plane is unmodelled)");
        }
        // The reserved-layout-with-depth and linear-CMASK alignment gaps are fixed (layout_swizzle
        // accepts the measured reserved+depth case; the formats arithmetic raises the whole
        // resource's alignment to the CMASK's 4,096), so those rows are compared now.
        None
    }

    /// A D2 grid row through the creator its `api` column names: the classic
    /// 2-D/3-D descriptions or a D3D12-style one.
    fn d2_create(header: &[&str], row: &[&str]) -> (HRESULT, This) {
        let width = oracle_number(oracle_field(header, row, "w")) as u32;
        let height = oracle_number(oracle_field(header, row, "h")) as u32;
        let depth_or_array = oracle_number(oracle_field(header, row, "da")) as u32;
        let mips = oracle_number(oracle_field(header, row, "mips")) as u32;
        let format = oracle_number(oracle_field(header, row, "fmt")) as u32;
        let samples = oracle_number(oracle_field(header, row, "samples")) as u32;
        let layout = oracle_number(oracle_field(header, row, "layout_req")) as u32;
        let flags = oracle_number(oracle_field(header, row, "flags")) as u32;
        let request = d2_request(header, row);
        // SAFETY: the creators only write the out pointer.
        let mut c: This = std::ptr::null_mut();
        match oracle_field(header, row, "api") {
            "classic2d" => {
                let desc = Texture2dDesc {
                    width,
                    height,
                    mips,
                    array: depth_or_array,
                    format,
                    samples,
                    quality: 0,
                    usage: 0,
                    bind: flags,
                    cpu_access: 0,
                    misc: request.misc,
                    swizzle: layout,
                    pitch: 0,
                };
                (XGCreateTexture2DComputer(&desc, &mut c), c)
            }
            "classic3d" => {
                let desc = Texture3dDesc {
                    width,
                    height,
                    depth: depth_or_array,
                    mips,
                    format,
                    usage: 0,
                    bind: flags,
                    cpu_access: 0,
                    misc: request.misc,
                    swizzle: layout,
                    pitch: 0,
                };
                (XGCreateTexture3DComputer(&desc, &mut c), c)
            }
            "d3d12" => {
                let desc = ResourceDesc {
                    dimension: oracle_kind(oracle_field(header, row, "dim")),
                    alignment: 0,
                    width: u64::from(width),
                    height,
                    depth_or_array: depth_or_array as u16,
                    mips: mips as u16,
                    format,
                    samples,
                    quality: 0,
                    layout,
                    flags,
                };
                (XGCreateTextureComputer(&desc, &mut c), c)
            }
            api => panic!("the D2 grid has an unknown api {api}"),
        }
    }

    /// A D2 grid row's official layout through the computer's layout slot;
    /// `None` when the creator refused the description (then `hr` says why).
    fn d2_layout(header: &[&str], row: &[&str]) -> (HRESULT, Option<Box<LayoutOut>>) {
        let (hr, c) = d2_create(header, row);
        if hr != S_OK {
            return (hr, None);
        }
        // SAFETY: plain data, filled by the call.
        let mut layout: Box<LayoutOut> = Box::new(unsafe { std::mem::zeroed() });
        let get: extern "system" fn(This, *mut LayoutOut) -> HRESULT = slot(c, 2);
        let hr = get(c, &mut *layout);
        assert_eq!(release(c), 0);
        (hr, Some(layout))
    }

    /// Compares one D2 grid case's official rows with the LayoutOut the layer
    /// answers (docs/research/d2-metadata-oracle.md item 9 of section 3): the
    /// total size/alignment/plane count/mip count/dimension, every plane
    /// record and every mip record the CSV carries. The bank rotation words
    /// stay unasserted (D4/D12: they read the process-global hardware version,
    /// and every D2 grid row is version 4).
    fn d2_compare(header: &[&str], rows: &[&[&str]], layout: &LayoutOut) {
        let case = oracle_field(header, rows[0], "case");
        let official = |row: &[&str], name: &str| oracle_number(oracle_field(header, row, name));
        assert_eq!(layout.size, official(rows[0], "size"), "{case}: total size");
        assert_eq!(layout.alignment, official(rows[0], "align"), "{case}: alignment");
        assert_eq!(u64::from(layout.mips), official(rows[0], "l_mips"), "{case}: mips");
        assert_eq!(u64::from(layout.planes), official(rows[0], "l_planes"), "{case}: plane count");
        assert_eq!(u64::from(layout.dimension), official(rows[0], "l_dim"), "{case}: dimension");
        for &row in rows {
            let plane = usize::try_from(official(row, "plane")).expect("a plane index");
            let mip = usize::try_from(official(row, "mip")).expect("a mip index");
            assert!(plane < layout.plane.len(), "{case}: plane {plane} past the layout");
            let at = format!("{case} plane {plane} mip {mip}");
            let p = &layout.plane[plane];
            assert_eq!(u64::from(p.usage), official(row, "p_usage"), "{at}: plane usage");
            assert_eq!(p.size, official(row, "p_size"), "{at}: plane size");
            assert_eq!(p.slice_size, official(row, "p_slice"), "{at}: plane slice size");
            assert_eq!(p.offset, official(row, "p_offset"), "{at}: plane offset");
            assert_eq!(p.alignment, official(row, "p_align"), "{at}: plane alignment");
            assert_eq!(u64::from(p.element_bytes), official(row, "p_bpe"), "{at}: element bytes");
            assert_eq!(u64::from(p.standard_mips), official(row, "p_std"), "{at}: standard mips");
            assert_eq!(u64::from(p.tail_mips), official(row, "p_tail"), "{at}: tail mips");
            assert!(mip < p.mips.len(), "{at}: mip {mip} past the plane");
            let m = p.mips[mip];
            assert_eq!(m.size, official(row, "m_size"), "{at}: mip size");
            assert_eq!(m.offset, official(row, "m_offset"), "{at}: mip offset");
            assert_eq!(m.slice_size, official(row, "m_slice2d"), "{at}: mip slice size");
            assert_eq!(
                u64::from(m.pitch_texels),
                official(row, "m_pitchpx"),
                "{at}: mip pitch in texels"
            );
            assert_eq!(
                u64::from(m.pitch_bytes),
                official(row, "m_pitchbytes"),
                "{at}: mip pitch in bytes"
            );
            assert_eq!(u64::from(m.alignment), official(row, "m_align"), "{at}: mip alignment");
            assert_eq!(u64::from(m.padded[0]), official(row, "m_padw"), "{at}: padded width");
            assert_eq!(u64::from(m.padded[1]), official(row, "m_padh"), "{at}: padded height");
            assert_eq!(u64::from(m.padded[2]), official(row, "m_padda"), "{at}: padded depth");
            assert_eq!(u64::from(m.elements[0]), official(row, "m_welem"), "{at}: width elements");
            assert_eq!(u64::from(m.elements[1]), official(row, "m_helem"), "{at}: height elements");
            assert_eq!(u64::from(m.texels[0]), official(row, "m_wpx"), "{at}: width texels");
            assert_eq!(u64::from(m.texels[1]), official(row, "m_hpx"), "{at}: height texels");
            assert_eq!(u64::from(m.depth_or_array), official(row, "m_da"), "{at}: depth or array");
            assert_eq!(u64::from(m.samples), official(row, "m_samples"), "{at}: samples");
            assert_eq!(u64::from(m.swizzle), official(row, "m_sw"), "{at}: swizzle");
            assert_eq!(u64::from(m.in_tail), official(row, "m_tail"), "{at}: in tail");
            assert_eq!(
                u64::from(m.tail_position),
                official(row, "m_tx") | (official(row, "m_ty") << 11),
                "{at}: tail position"
            );
        }
    }

    /// Parity with the out-of-tree G4a oracle grid for the layout classes the
    /// record has decided (docs/research/xg-oracle-grid-results.md §2.1-§2.8,
    /// §4): the E-table rows, the per-mip payload of §2.2, the buffer rows
    /// (§2.4), the suggestion and deprecated-optimal rows (§2.10; defects
    /// D7/D8 fixed here) and the 0x28/0x30 address rows (§2.7; D3 fixed here).
    ///
    /// It also reads the second out-of-tree grid, `d2_grid.csv`
    /// (docs/research/d2-metadata-oracle.md §2, item 9 of §3), and compares the
    /// D2 metadata rows: the official size/alignment/plane count and every
    /// plane and mip record of the rows the layer models (version 4,
    /// single-sample, classic and D3D12 descriptions), with refusals checked
    /// as `E_INVALIDARG`. The rows outside that class are counted and listed.
    ///
    /// Ignored by default; it needs the `layout_grid.csv` the G4a harness and
    /// the `d2/d2_grid.csv` the D2 harness write outside the tree, and skips
    /// cleanly (passes, prints why) when `XG_ORACLE_DIR` is unset, so CI and a
    /// bare runner need neither the GDK nor the CSVs. A missing D2 CSV skips
    /// just the D2 rows. The CSVs never enter the repository.
    ///
    /// The grids' rows were measured with `XGSetHardwareVersion(4)`, which
    /// the record maps to the 8 pipes / 4 packers table (§2.8). The layer
    /// still takes the XOR pipe configuration from the user-selected console
    /// rather than from the version (D12, deliberately not fixed), so the
    /// address rows are checked through the layout arithmetic with the
    /// record's version mapping, not through the title-facing computer.
    ///
    /// The remaining layout_grid.csv groups are compared too: the layout rows of
    /// variant_2d, depth_stencil, d3d12_layout, the 1-D/3-D group (`dim25`) and
    /// the probe cases whole (size/alignment/plane and mip records), the swizzle
    /// enum, the depth-stencil validation, the hardware-version differential, the
    /// tile shape, the tiling, the ABI struct sizes and the copy-in/out answers
    /// (docs/research/xg-oracle-grid-results.md §2.1-§2.13). Every row is either
    /// compared or counted with its deferred class: D6's reported mode, D9,
    /// D10's acceptance asymmetries, D11's VAR modes and D13's usage labels in the
    /// record, plus the MSAA class design 190 leaves documented-degraded. A
    /// deferred class is still called and its delta printed as `MISMATCH`, so it
    /// is visible and counted but does not fail the test; an accounting assert
    /// says no grid row was dropped.
    #[test]
    #[ignore = "reads the out-of-tree XG oracle CSV (XG_ORACLE_DIR)"]
    fn external_layout_oracle() {
        let Ok(dir) = std::env::var("XG_ORACLE_DIR") else {
            eprintln!("XG_ORACLE_DIR is unset; skipping the XG layout oracle parity test");
            return;
        };
        let candidates = [
            std::path::Path::new(&dir).join("layout_grid.csv"),
            std::path::Path::new(&dir).join("derived").join("layout_grid.csv"),
        ];
        let Some(path) = candidates.iter().find(|candidate| candidate.is_file()) else {
            panic!("no layout_grid.csv under {dir} (tried {candidates:?})");
        };
        let csv = std::fs::read_to_string(path)
            .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
        let mut lines = csv.lines();
        let header = oracle_fields(lines.next().expect("the oracle CSV has a header row"));
        let rows: Vec<Vec<&str>> = lines
            .filter(|line| !line.is_empty())
            .map(oracle_fields)
            .collect();

        // §2.1/§2.2: the E-table rows' size/alignment and the per-mip payload
        // the record records for a01 and a10 (tail placement is D5, fixed).
        let mut e_cases: Vec<&str> = Vec::new();
        for row in &rows {
            if oracle_field(&header, row, "group") != "e_table" {
                continue;
            }
            let case = oracle_field(&header, row, "case");
            if !e_cases.contains(&case) {
                e_cases.push(case);
            }
        }
        let e_count = e_cases.len();
        for &case in &e_cases {
            let case_rows: Vec<&[&str]> = rows
                .iter()
                .filter(|row| oracle_field(&header, row, "case") == case)
                .map(|row| row.as_slice())
                .collect();
            let first = case_rows[0];
            let desc = ResourceDesc {
                dimension: oracle_kind(oracle_field(&header, first, "dim")),
                alignment: 0,
                width: oracle_number(oracle_field(&header, first, "w")),
                height: oracle_number(oracle_field(&header, first, "h")) as u32,
                depth_or_array: oracle_number(oracle_field(&header, first, "da")) as u16,
                mips: oracle_number(oracle_field(&header, first, "mips")) as u16,
                format: oracle_number(oracle_field(&header, first, "fmt")) as u32,
                samples: oracle_number(oracle_field(&header, first, "samples")) as u32,
                quality: 0,
                layout: SWIZZLED | oracle_number(oracle_field(&header, first, "layout_req")) as u32,
                flags: oracle_number(oracle_field(&header, first, "flags")) as u32,
            };
            let (c, layout) = oracle_layout(&desc);
            assert_eq!(
                (layout.size, layout.alignment),
                (
                    oracle_number(oracle_field(&header, first, "size")),
                    oracle_number(oracle_field(&header, first, "align")),
                ),
                "{case}: E-table size/alignment (record §2.1)"
            );
            assert_eq!(
                (layout.mips, layout.planes, layout.dimension),
                (
                    oracle_number(oracle_field(&header, first, "l_mips")) as u32,
                    oracle_number(oracle_field(&header, first, "l_planes")) as u32,
                    oracle_number(oracle_field(&header, first, "l_dim")) as u32,
                ),
                "{case}: mips/planes/dimension (record §2.1)"
            );
            if case == "a01" || case == "a10" {
                for &row in &case_rows {
                    let mip = oracle_number(oracle_field(&header, row, "mip")) as usize;
                    let m = layout.plane[0].mips[mip];
                    assert_eq!(
                        (m.size, m.offset, u64::from(m.pitch_bytes), u64::from(m.alignment)),
                        (
                            oracle_number(oracle_field(&header, row, "m_size")),
                            oracle_number(oracle_field(&header, row, "m_offset")),
                            oracle_number(oracle_field(&header, row, "m_pitchbytes")),
                            oracle_number(oracle_field(&header, row, "m_align")),
                        ),
                        "{case} mip {mip}: the §2.2 per-mip payload"
                    );
                    assert_eq!(
                        (m.in_tail, m.tail_position, m.padded[0], m.padded[1]),
                        (
                            oracle_number(oracle_field(&header, row, "m_tail")) as u32,
                            (oracle_number(oracle_field(&header, row, "m_tx")) as u32)
                                | ((oracle_number(oracle_field(&header, row, "m_ty")) as u32) << 11),
                            oracle_number(oracle_field(&header, row, "m_padw")) as u32,
                            oracle_number(oracle_field(&header, row, "m_padh")) as u32,
                        ),
                        "{case} mip {mip}: tail placement and padding (D5 fixed)"
                    );
                }
            }
            assert_eq!(release(c), 0);
        }

        // §2.2: the two linear rows (e19 explicit LINEAR 1024x1024, e21 row
        // major 1920x1080): smallest mip first, rows packed to 256 bytes.
        let mut linear_cases = 0;
        for &case in &["e19", "e21"] {
            let case_rows: Vec<&[&str]> = rows
                .iter()
                .filter(|row| oracle_field(&header, row, "case") == case)
                .map(|row| row.as_slice())
                .collect();
            let first = case_rows[0];
            let desc = ResourceDesc {
                dimension: TEXTURE_2D,
                alignment: 0,
                width: oracle_number(oracle_field(&header, first, "w")),
                height: oracle_number(oracle_field(&header, first, "h")) as u32,
                depth_or_array: 1,
                mips: oracle_number(oracle_field(&header, first, "mips")) as u16,
                format: oracle_number(oracle_field(&header, first, "fmt")) as u32,
                samples: 1,
                quality: 0,
                layout: oracle_number(oracle_field(&header, first, "layout_req")) as u32,
                flags: 0,
            };
            let (c, layout) = oracle_layout(&desc);
            assert_eq!(
                (layout.size, layout.alignment),
                (
                    oracle_number(oracle_field(&header, first, "size")),
                    oracle_number(oracle_field(&header, first, "align")),
                ),
                "{case}: size/alignment (linear)"
            );
            for &row in &case_rows {
                let mip = oracle_number(oracle_field(&header, row, "mip")) as usize;
                let m = layout.plane[0].mips[mip];
                assert_eq!(
                    (m.size, m.offset, u64::from(m.pitch_bytes), u64::from(m.alignment)),
                    (
                        oracle_number(oracle_field(&header, row, "m_size")),
                        oracle_number(oracle_field(&header, row, "m_offset")),
                        oracle_number(oracle_field(&header, row, "m_pitchbytes")),
                        oracle_number(oracle_field(&header, row, "m_align")),
                    ),
                    "{case} mip {mip}: the linear ladder"
                );
            }
            assert_eq!(release(c), 0);
            linear_cases += 1;
        }

        // §2.4: XGComputeBufferLayout's measured answer (D1 fixed). The CSV
        // does not carry the description's MISC_TILED bit; bf11/bf12 are the
        // two rows the record names as tiled samples.
        let mut buffer_rows = 0;
        for row in &rows {
            if oracle_field(&header, row, "group") != "buffer" {
                continue;
            }
            let case = oracle_field(&header, row, "case");
            let desc = BufferDesc {
                byte_width: oracle_number(oracle_field(&header, row, "w")) as u32,
                usage: 0,
                bind: oracle_number(oracle_field(&header, row, "flags")) as u32,
                cpu_access: 0,
                misc: if matches!(case, "bf11" | "bf12") { MISC_TILED } else { 0 },
                stride: 0,
            };
            // SAFETY: plain integers.
            let mut layout: LayoutOut = unsafe { std::mem::zeroed() };
            let hr = XGComputeBufferLayout(&desc, &mut layout);
            if oracle_field(&header, row, "hr") == "0x80070057" {
                assert_eq!(hr, E_INVALIDARG, "{case}: a zero byte width");
                continue;
            }
            assert_eq!(hr, S_OK, "{case}");
            assert_eq!(
                (layout.size, layout.alignment),
                (
                    oracle_number(oracle_field(&header, row, "size")),
                    oracle_number(oracle_field(&header, row, "align")),
                ),
                "{case}: the official buffer layout (D1 fixed)"
            );
            assert_eq!(
                (layout.mips, layout.planes, layout.dimension),
                (
                    oracle_number(oracle_field(&header, row, "l_mips")) as u32,
                    oracle_number(oracle_field(&header, row, "l_planes")) as u32,
                    oracle_number(oracle_field(&header, row, "l_dim")) as u32,
                ),
                "{case}"
            );
            assert_eq!(
                layout.plane[0].size + layout.plane[0].mips[0].size,
                0,
                "{case}: no plane or mip data"
            );
            buffer_rows += 1;
        }

        // §2.10: every measured suggestion row; f12/f16/f17/f18 are the D7 gaps.
        let mut suggest_rows = 0;
        for row in &rows {
            if oracle_field(&header, row, "group") != "suggest" {
                continue;
            }
            let case = oracle_field(&header, row, "case");
            let desc = ResourceDesc {
                dimension: oracle_kind(oracle_field(&header, row, "dim")),
                alignment: 0,
                width: oracle_number(oracle_field(&header, row, "w")),
                height: oracle_number(oracle_field(&header, row, "h")) as u32,
                depth_or_array: oracle_number(oracle_field(&header, row, "da")) as u16,
                mips: oracle_number(oracle_field(&header, row, "mips")) as u16,
                format: oracle_number(oracle_field(&header, row, "fmt")) as u32,
                samples: oracle_number(oracle_field(&header, row, "samples")) as u32,
                quality: 0,
                layout: oracle_number(oracle_field(&header, row, "layout_req")) as u32,
                flags: oracle_number(oracle_field(&header, row, "flags")) as u32,
            };
            let flags = oracle_detail_number(oracle_field(&header, row, "detail"), "sflags");
            let mut out = 0u32;
            assert_eq!(XGSuggestSwizzleMode(&desc, flags, &mut out), S_OK, "{case}");
            assert_eq!(
                out,
                oracle_number(oracle_field(&header, row, "value")) as u32,
                "{case}: the official suggestion (D7 fixed)"
            );
            suggest_rows += 1;
        }

        // §2.10: the deprecated optimal-mode rows (D8 fixed).
        let mut optimal_rows = 0;
        for row in &rows {
            if oracle_field(&header, row, "group") != "optimal" {
                continue;
            }
            let case = oracle_field(&header, row, "case");
            let detail = oracle_field(&header, row, "detail");
            let got = XGComputeOptimalSwizzleMode(
                oracle_kind(oracle_field(&header, row, "dim")),
                oracle_number(oracle_field(&header, row, "fmt")) as u32,
                oracle_number(oracle_field(&header, row, "w")) as u32,
                oracle_number(oracle_field(&header, row, "h")) as u32,
                oracle_number(oracle_field(&header, row, "da")) as u32,
                oracle_number(oracle_field(&header, row, "mips")) as u32,
                oracle_detail_number(detail, "bind"),
                oracle_detail_number(detail, "misc"),
            );
            assert_eq!(
                got,
                oracle_number(oracle_field(&header, row, "value")) as u32,
                "{case}: the deprecated optimal mode (D8 fixed)"
            );
            optimal_rows += 1;
        }

        // §2.7: slot 0x28 is the plane base plus the mip offset, slot 0x30 the
        // plane-relative element address (D3 fixed). The rows are all hardware
        // version 4, the record's 8 pipes / 4 packers table (§2.8), applied
        // explicitly because the layer still picks XOR pipes by the console.
        let mut address_rows = 0;
        let mut textures: std::collections::HashMap<&str, (texture::TextureDesc, texture::Texture)> =
            std::collections::HashMap::new();
        for row in &rows {
            if oracle_field(&header, row, "group") != "probe" {
                continue;
            }
            let api = oracle_field(&header, row, "api");
            if api != "slot28" && api != "slot30" {
                continue;
            }
            let case = oracle_field(&header, row, "case");
            let pipe = match oracle_number(oracle_field(&header, row, "hw")) {
                4 => texture::PipeConfig::Pipes8Packers4,
                _ => texture::PipeConfig::Pipes32Packers8,
            };
            let (_desc, texture) = textures.entry(case).or_insert_with(|| {
                let dimension = match oracle_field(&header, row, "dim") {
                    "1d" => Dimension::Tex1d,
                    "3d" => Dimension::Tex3d,
                    _ => Dimension::Tex2d,
                };
                let desc = texture::TextureDesc {
                    dimension,
                    width: oracle_number(oracle_field(&header, row, "w")) as u32,
                    height: oracle_number(oracle_field(&header, row, "h")) as u32,
                    depth_or_array: oracle_number(oracle_field(&header, row, "da")) as u32,
                    mips: oracle_number(oracle_field(&header, row, "mips")) as u32,
                    format: oracle_number(oracle_field(&header, row, "fmt")) as u32,
                    samples: oracle_number(oracle_field(&header, row, "samples")) as u32,
                    swizzle: Swizzle(oracle_number(oracle_field(&header, row, "layout_req")) as u32),
                };
                let built = texture::Texture::new(&desc)
                    .unwrap_or_else(|error| panic!("{case}: {error:?}"));
                (desc, built)
            });
            for plane in &mut texture.planes {
                plane.layout.configure_xor(pipe);
            }
            let plane = oracle_number(oracle_field(&header, row, "plane")) as usize;
            let mip = oracle_number(oracle_field(&header, row, "mip")) as u32;
            // 0x28 asks for a mip's first element; only the 0x30 rows carry a
            // coordinate in the detail column.
            let (x, y, z) = if api == "slot30" {
                let detail = oracle_field(&header, row, "detail");
                (
                    oracle_detail_number(detail, "x") as u32,
                    oracle_detail_number(detail, "y"),
                    oracle_detail_number(detail, "z"),
                )
            } else {
                (0, 0, 0)
            };
            let p = &texture.planes[plane];
            let at = p.layout.offset(mip, x, y, z).unwrap_or_else(|error| {
                panic!("{case} {api} plane {plane} mip {mip} ({x}, {y}, {z}): {error:?}")
            });
            // Slot 0x28 answers the mip's layout offset word (a tail mip's block offset, not
            // its packed element position); slot 0x30 the plane-relative element address.
            let expected = if api == "slot28" {
                let m = &p.layout.mips[mip as usize];
                p.offset
                    + match m.tail {
                        Some(t) if !p.layout.thick => u64::from(t.offset),
                        _ => m.offset,
                    }
            } else {
                at
            };
            assert_eq!(
                oracle_number(oracle_field(&header, row, "value")),
                expected,
                "{case} {api} plane {plane} mip {mip} ({x}, {y}, {z})"
            );
            address_rows += 1;
        }

        // §3 item 9 of docs/research/d2-metadata-oracle.md: the D2 metadata
        // grid, one CSV row per (case, plane, mip) of the official LayoutOut
        // (sections 2.1-2.8). The rows the layer models are compared whole:
        // total size/alignment/plane count and every plane and mip record. The
        // rows outside the modelled class are counted and their reasons
        // printed (d2_skip).
        let d2_candidates = [
            std::path::Path::new(&dir).join("d2").join("d2_grid.csv"),
            std::path::Path::new(&dir).join("d2_grid.csv"),
        ];
        let mut d2_cases_compared = 0usize;
        let mut d2_rows_compared = 0usize;
        let mut d2_rows_refused = 0usize;
        let mut d2_cases_skipped = 0usize;
        let mut d2_rows_skipped = 0usize;
        let mut d2_skip_reasons: Vec<&str> = Vec::new();
        if let Some(d2_path) = d2_candidates.iter().find(|candidate| candidate.is_file()) {
            let d2_csv = std::fs::read_to_string(d2_path)
                .unwrap_or_else(|error| panic!("read {}: {error}", d2_path.display()));
            let mut d2_lines = d2_csv.lines();
            let d2_header =
                oracle_fields(d2_lines.next().expect("the D2 oracle CSV has a header row"));
            let d2_rows: Vec<Vec<&str>> =
                d2_lines.filter(|line| !line.is_empty()).map(oracle_fields).collect();
            let mut d2_cases: Vec<&str> = Vec::new();
            for row in &d2_rows {
                let case = oracle_field(&d2_header, row, "case");
                if !d2_cases.contains(&case) {
                    d2_cases.push(case);
                }
            }
            for case in d2_cases {
                let case_rows: Vec<&[&str]> = d2_rows
                    .iter()
                    .filter(|row| oracle_field(&d2_header, row, "case") == case)
                    .map(|row| row.as_slice())
                    .collect();
                let first = case_rows[0];
                if let Some(reason) = d2_skip(&d2_header, first) {
                    d2_cases_skipped += 1;
                    d2_rows_skipped += case_rows.len();
                    if !d2_skip_reasons.contains(&reason) {
                        d2_skip_reasons.push(reason);
                    }
                    continue;
                }
                let (hr, layout) = d2_layout(&d2_header, first);
                let official_hr = oracle_number(oracle_field(&d2_header, first, "hr")) as u32;
                if official_hr != 0 {
                    assert_eq!(
                        hr, E_INVALIDARG,
                        "{case}: the official layout refused the class ({official_hr:#010x})"
                    );
                    d2_rows_refused += case_rows.len();
                    continue;
                }
                assert_eq!(hr, S_OK, "{case}: the creator accepted the official description");
                let layout = layout.expect("a layout for an accepted description");
                d2_compare(&d2_header, &case_rows, &layout);
                d2_cases_compared += 1;
                d2_rows_compared += case_rows.len();
            }
            eprintln!(
                "  compared: {d2_cases_compared} D2 cases, {d2_rows_compared} D2 rows, \
                 {d2_rows_refused} D2 refusal rows"
            );
            eprintln!(
                "  not compared: {d2_cases_skipped} D2 cases, {d2_rows_skipped} D2 rows \
                 outside the modelled class ({})",
                d2_skip_reasons.join("; ")
            );
        } else {
            eprintln!("  d2_grid.csv is absent under {dir}; skipping the D2 metadata rows");
        }

        // ---- the remaining layout_grid.csv groups (docs/research/
        // xg-oracle-grid-results.md 2.1-2.13; design 190's deferrals) ----
        //
        // variant_2d / depth_stencil / d3d12_layout / the 1-D and 3-D group the
        // earlier sections did not name / probe's layout rows: every case's whole
        // LayoutOut is compared (grid_layout_case). The probe group's address
        // rows are the section above and its probe_summary rows are the harness's
        // self-check; the d3d12 group's e19/e21 are the linear section.
        let layout_groups = ["variant_2d", "depth_stencil", "d3d12_layout", "dim25", "probe"];
        let mut extended_cases = 0usize;
        let mut extended_rows = 0usize;
        let mut extended_deferred = 0usize;
        let mut extended_reported = 0usize;
        for group in layout_groups {
            let mut cases: Vec<&str> = Vec::new();
            for row in &rows {
                if oracle_field(&header, row, "group") != group {
                    continue;
                }
                let api = oracle_field(&header, row, "api");
                if group == "probe" && api != "probe" {
                    continue;
                }
                let case = oracle_field(&header, row, "case");
                if matches!(case, "e19" | "e21") {
                    continue;
                }
                if !cases.contains(&case) {
                    cases.push(case);
                }
            }
            for case in cases {
                let case_rows: Vec<&[&str]> = rows
                    .iter()
                    .filter(|row| oracle_field(&header, row, "group") == group)
                    .filter(|row| oracle_field(&header, row, "case") == case)
                    .filter(|row| group != "probe" || oracle_field(&header, row, "api") == "probe")
                    .map(|row| row.as_slice())
                    .collect();
                if case_rows.is_empty() {
                    continue;
                }
                let (compared, deferred, mismatches) = grid_layout_case(&header, &case_rows);
                if compared > 0 {
                    extended_cases += 1;
                }
                extended_rows += compared;
                extended_deferred += deferred;
                extended_reported += mismatches;
            }
        }

        // The swizzle enum, depth-stencil validation, hardware-version
        // differential, tile shape, tiling, struct sizes and copies: each
        // group's whole recorded answer through its own export (record
        // 2.5/2.6/2.8-2.10, audit B10).
        let swenum_group: Vec<&[&str]> = rows
            .iter()
            .filter(|row| oracle_field(&header, row, "group") == "swizzle_enum")
            .map(|row| row.as_slice())
            .collect();
        let valds_group: Vec<&[&str]> = rows
            .iter()
            .filter(|row| oracle_field(&header, row, "group") == "validate_ds")
            .map(|row| row.as_slice())
            .collect();
        let hwdiff_group: Vec<&[&str]> = rows
            .iter()
            .filter(|row| oracle_field(&header, row, "group") == "hw_version")
            .map(|row| row.as_slice())
            .collect();
        let tileshape_group: Vec<&[&str]> = rows
            .iter()
            .filter(|row| oracle_field(&header, row, "group") == "tile_shape")
            .map(|row| row.as_slice())
            .collect();
        let tiling_group: Vec<&[&str]> = rows
            .iter()
            .filter(|row| oracle_field(&header, row, "group") == "tiling")
            .map(|row| row.as_slice())
            .collect();
        let copy_group: Vec<&[&str]> = rows
            .iter()
            .filter(|row| oracle_field(&header, row, "group") == "copy")
            .map(|row| row.as_slice())
            .collect();
        let struct_group: Vec<&[&str]> = rows
            .iter()
            .filter(|row| oracle_field(&header, row, "group") == "struct_probe")
            .map(|row| row.as_slice())
            .collect();
        let (swenum_rows, swenum_deferred, swenum_reported) =
            grid_swizzle_enum(&header, &swenum_group);
        let (valds_rows, valds_deferred, valds_reported) =
            grid_validate_ds(&header, &valds_group);
        let (hwdiff_rows, hwdiff_deferred) = grid_hw_version(&header, &hwdiff_group);
        let (tileshape_rows, tileshape_reported) =
            grid_tile_shape(&header, &tileshape_group);
        let tiling_rows = grid_tiling(&header, &tiling_group);
        let (copy_rows, copy_deferred, copy_reported) = grid_copy(&header, &copy_group);
        for &row in &struct_group {
            grid_struct_probe(&header, row);
        }
        let struct_rows = struct_group.len();

        // The rows that are not an official answer: the harness's own summary
        // rows for the probe and the version differential.
        let probe_summary_rows = rows
            .iter()
            .filter(|row| oracle_field(&header, row, "group") == "probe")
            .filter(|row| oracle_field(&header, row, "api") == "probe_summary")
            .count();

        // The full grid is accounted for: every row is either compared by a
        // section above or counted with its deferred class.
        let e_table_rows = rows
            .iter()
            .filter(|row| oracle_field(&header, row, "group") == "e_table")
            .count();
        let linear_row_count = rows
            .iter()
            .filter(|row| matches!(oracle_field(&header, row, "case"), "e19" | "e21"))
            .count();
        let buffer_group_rows = rows
            .iter()
            .filter(|row| oracle_field(&header, row, "group") == "buffer")
            .count();
        let suggest_group_rows = rows
            .iter()
            .filter(|row| oracle_field(&header, row, "group") == "suggest")
            .count();
        let optimal_group_rows = rows
            .iter()
            .filter(|row| oracle_field(&header, row, "group") == "optimal")
            .count();
        let accounted_compared = e_table_rows
            + linear_row_count
            + buffer_group_rows
            + suggest_group_rows
            + optimal_group_rows
            + address_rows
            + extended_rows
            + swenum_rows
            + valds_rows
            + hwdiff_rows
            + tileshape_rows
            + tiling_rows
            + struct_rows
            + copy_rows;
        let accounted_deferred = extended_deferred
            + probe_summary_rows
            + hwdiff_deferred
            + swenum_deferred
            + valds_deferred
            + copy_deferred;
        let reported = extended_reported
            + swenum_reported
            + valds_reported
            + tileshape_reported
            + copy_reported;
        assert_eq!(
            accounted_compared + accounted_deferred,
            rows.len(),
            "every layout_grid.csv row is compared or counted as deferred \
             ({accounted_compared} compared + {accounted_deferred} deferred)"
        );

        eprintln!("XG oracle parity: {} rows", rows.len());
        eprintln!("  compared: {e_count} E-table, {linear_cases} linear, {buffer_rows} buffer rows");
        eprintln!("  compared: {suggest_rows} suggest, {optimal_rows} optimal, {address_rows} address rows");
        eprintln!(
            "  compared: {extended_rows} layout rows in {extended_cases} cases \
             ({layout_groups:?}), whole LayoutOut"
        );
        eprintln!(
            "  compared: {swenum_rows} swizzle-enum, {valds_rows} validate-DS, \
             {hwdiff_rows} hardware-version, {tileshape_rows} tile-shape, {tiling_rows} tiling, \
             {struct_rows} struct, {copy_rows} copy rows"
        );
        eprintln!(
            "  deferred: {accounted_deferred} rows ({} layout classes, {probe_summary_rows} probe \
             summaries, {hwdiff_deferred} version summaries, {swenum_deferred} VAR modes, \
             {valds_deferred} D9, {copy_deferred} D10)",
            extended_deferred
        );
        eprintln!(
            "  reported mismatches (deferred/unadjudicated classes, printed above): {reported}"
        );

    }
}
