# Renderer backends for the status bar (2026-12-01)

Question: what can render egui 0.38 on our sctk layer surface besides egui_glow, and is Vulkan
worth it? Sources: four research tracks (raw-Vulkan egui crates, wgpu memory, own ash renderer,
OpenGL outlook) plus the earlier eframe baseline. Machine: RX 5700 XT (Navi 10), Mesa 26.3.1
(radeonsi + RADV), sway 1.12 / wlroots 0.20.

Labels used throughout: **measured** (run on this machine), **estimate** (reasoned, not run),
**unverified** (claimed but not checked).

## Recommendation

**Keep egui_glow (option a).** If you want to be on Vulkan, the next step is a ~400-line spike
of option (c), egui-ash-renderer plus our own ash swapchain, measured the same way as the
baseline. Only commit to it if the spike shows a real gain. Option (b), wgpu tuned, is the
measured fallback.

Why: the case for leaving GL is weak on this machine. radeonsi is actively developed and there
is no plan to retire it. If Mesa ever moves AMD to Zink (GL on top of Vulkan), the same EGL/GLES
calls keep working (track 4). The memory gap that made Vulkan look interesting turned out to be
wgpu's allocator defaults, not Vulkan. With 4 MiB blocks wgpu measures about 27 MB of GPU memory
against glow's 29 MB. A hand-rolled Vulkan path might reach 7–12 MiB, but that is an estimate and
the saving is about 15 MB out of 8 GB. All options need about the same number of crates, except
wgpu and vulkano, which need more. Writing our own renderer means 1,300+ lines of unsafe code
and 2–3 weeks of work for a gain no one would notice. Vulkan's real advantages are explicit
control and future HDR work, not survival. If you want those, (c) gets most of the benefit for
about a third of the work of (d).

## Comparison

Dependency base: **sctk 0.21.1 + wayland-protocols 0.32 + egui 0.38 + libc**. Each count is
given as "crates built on Linux / packages in the lockfile" (track 1's `cargo tree`). See
"Reconciled" below for the other bases.

| | (a) egui_glow + EGL | (b) egui-wgpu, Vulkan, Manual 4 MiB, `WgpuSetup::Existing` | (c) egui-ash-renderer (patched/vendored) + own ash glue | (d) fully own ash renderer | (e) vulkano |
|---|---|---|---|---|---|
| GPU memory | **Measured** 17 MB VRAM + 12 MB GTT (eframe 0.37, 1200×28) | **Measured** 22.8 MB VRAM + 4 MB GTT (eframe 0.38, 1200×28) | **Estimate** 7–12 MiB VRAM + ~2 MiB GTT (default allocator uses exact-size allocations) | **Estimate** 7–12 MiB + ~2 MiB GTT | **Unmeasured.** The standard allocator works in blocks like wgpu does, so it needs tuning |
| CPU (idle, 60 s) | **Measured** 3 ticks | **Measured** 2–3 ticks | Unmeasured; expected the same (idle = no work) | Unmeasured; same | Unmeasured; same |
| Crates | 100 / 128 | 133 / 200 (default features; trimming them is unverified) | 96 / 118 | ~95 / ~117 (**estimate**) | 135 / 160 (vulkano-shaders also builds shaderc, which is C++) |
| New code we own | ~100 EGL glue + ~200 dma-buf (alloc + import) (**est.**) | ~150 setup + ~300 dma-buf through ash + wgpu-hal (**est.**) | 300–500 swapchain glue + 44-line patch + ~30 gamma fix + ~300 dma-buf; +1,900 if vendored | 900–1,000 core + 350 thumbnails ≈ 1,300 | 500–650 core + ~200 thumbnails |
| Effort (**est.**) | 2–4 days | 4–7 days | 6–10 days | 10–16 days (track 3) | 7–12 days, plus learning the API |
| dma-buf thumbnails | Allocate with gbm or `EGL_MESA_image_dma_buf_export` (present in eglinfo), import with `EGL_EXT_image_dma_buf_import_modifiers`, register as a native texture | wgpu has no dma-buf API. Create the VkImage with ash, wrap it with `create_texture_from_hal` (unsafe, tied to the wgpu version) | Native: VkImage with a modifier list → export fd → `add_user_texture(descriptor set)`. All RADV extensions **verified** present | Same as (c) | Supports modifier lists and import/export; fights a raw-WSI setup |
| Main risks | GL's long-term future (low). GTT 12 MB unexplained. Driver-chosen modifier when exporting through EGL | Default FIFO present **freezes the thread** while the bar is hidden (must set Mailbox). +33 crates. hal interop | Not built or run yet. `Primitive::Clear` untested. **Gamma bug**: SRGB textures + linearised colours give wrong-looking text | All of it is unsafe. Validation layers not installed. Present loop | API churn (master moving to "taskgraph"). Heaviest build |
| Maintenance | egui_glow ships with each egui release. glow 0.18 healthy. EGL frozen and stable | egui-wgpu ships with each egui release. wgpu majors come quarterly and break hal interop | Single maintainer, two egui versions behind (0.36). Re-patch on every egui bump | We track egui's renderer contract ourselves (e.g. 0.38 added `Primitive::Clear`) | Weak. egui_winit_vulkano is 7 egui versions behind |

All memory numbers come from a 1200×28 test window. The real bar is 5120×48, which is about
1.25 MiB per swapchain image, so add roughly 3–5 MiB to every option (**estimate**). Hovering a
thumbnail adds the full-size capture buffer on every path: 14 MiB for 2560×1440, 28 MiB for
5120×1440, freed on leave.

Rejected outright: egui_winit_vulkano, vk-graph-egui, egui-ash and the other winit-tied or dead
crates (track 1). The wgpu GL backend measured 37 MB VRAM + 6 MB GTT, 45 MB PSS, which is worse
than both.

## Reconciled contradictions

**ReBAR vs a 256 MiB heap.** Track 2 called the host-visible memory "resizable BAR". Track 3's
vulkaninfo shows there is no ReBAR. Instead there is a separate device-local host-visible heap
of 256 MiB (budget 181.5 MiB). I checked `memoryHeaps[2]` myself. The mechanism in track 2 still
holds: wgpu's 64 MiB host-visible block lands in VRAM, in that small heap, and GTT stays at
4 MB. That also means wgpu's default settings take a quarter of a scarce heap, which is one more
reason to use `Manual`. Track 2's arithmetic (184 MB = (128−4) + (64−4)) is consistent with this.

**Crate counts.** Three bases are in play:
- Track 1 (the base above): glow 100, ash 96, wgpu 133, vulkano 135.
- Track 3 (egui + wayland-client, Linux deps): glow 83, ash 80, vulkano 101. The gap is smaller
  there because vulkano-shaders is excluded.
- The spec's "113 vs 177" came from the eframe test apps, which include winit, so it is not
  comparable.

All bases agree on the ordering: ash ≈ glow − 4, and wgpu and vulkano add about 20–35 crates.

**Glow's 17 MB and the font atlas.** Confirmed in the source. epaint sizes the atlas width as
`max_texture_side.at_most(16384)` (`glyph_atlas.rs:221`). egui_glow reports `GL_MAX_TEXTURE_SIZE`
(`painter.rs:167`), which is 16384 on radeonsi (**inferred**, not printed). egui-wgpu asks for
8192. So under glow the atlas is 16384 px wide and grows in height: at least 2 MiB, more as
glyphs are added. That inflates glow's number by a few MiB, not all 17. Track 3's 7–12 MiB
estimate assumes 2048. In our own glue we set `RawInput.max_texture_side = 2048` with one line,
which levels the comparison on any backend. The 12 MB of GTT under glow is still unexplained,
probably radeonsi/EGL internals.

**The FIFO freeze on hidden surfaces.**
- **Vulkan (verified in Mesa source).** sway 1.12 has no `wp_fifo_v1`. Without it, Mesa's
  `wsi_common_wayland.c` throttles FIFO by requesting `wl_surface.frame` at present (~line 3106).
  The next present then loops on `wl_display_dispatch_queue` until that callback fires, with no
  timeout (~line 3011). sway sends no frame callbacks to a surface that isn't shown, for example
  the bar under a fullscreen window. Result: our only thread hangs.
- **wgpu (b).** The same applies. egui-wgpu's default `present_mode` is `AutoVsync`, which
  becomes FIFO on Wayland because FIFO_RELAXED isn't offered. So (b) must set
  `PresentMode::Mailbox`. Track 2 measured Mailbox at the same 22.8 MB.
- **(c), (d), (e).** These choose their own present mode, so use MAILBOX or IMMEDIATE (neither
  tears on Wayland) and throttle ourselves with frame callbacks.
- **EGL (a), unverified.** The scratchpad has only Mesa's Vulkan WSI. `egl/drivers/dri2/platform_wayland.c`
  is not there, so I could not check it. Mesa's EGL swap is known to wait for the throttle frame
  callback in the same way when the swap interval is greater than 0. The spec already sets
  `eglSwapInterval(0)`, which turns that wait off. Keep that call; it is required, not cosmetic.
- **Untested on every path.** A present can also block when every buffer or image is still held
  by the compositor. Nobody has run the "fullscreen window over the bar, then trigger a redraw"
  test. Do it first, whichever backend wins.

**egui-ash-renderer readiness.** Track 1 says it needs a 44-line patch (type-checked only).
Track 3 says it renders text wrong. Both are right. The patch makes it compile against 0.38, but
the shipped shaders use `R8G8B8A8_SRGB` textures and `SRGBtoLINEAR` on vertex colours
(`ear-038/src/shaders/`, `allocator/default.rs:84`). That means it blends in linear space, while
egui 0.38 expects gamma-space blending on UNORM targets. Fixing that means changing the texture
format and shaders and recompiling the SPIR-V, about 30 lines (**estimate**). The visual
difference has not been looked at.

## Spec corrections

These are not applied to
[the spec](/home/matt/widgets/statusbar/docs/superpowers/specs/2026-12-01-statusbar-design.md).

1. **The client allocates the capture buffer.** In ext-image-copy-capture-v1 the session
   advertises the buffer size, shm formats, a dma-buf device and format/modifier lists, and the
   client creates the `wl_buffer` and attaches it. The spec's "dma-buf path imported as a GL
   texture" leaves out the allocation step.
   - With glow: allocate through gbm (`gbm_bo_create_with_modifiers2` with the offered list
     intersected with what EGL can import), or export a GL texture through
     `EGL_MESA_image_dma_buf_export`. The export route lets the driver pick the modifier, so we
     must check it is in the offered list.
   - Then create the buffer with `zwp_linux_dmabuf_v1.create_immed`. This needs the linux-dmabuf
     bindings, which are in wayland-protocols.
   - Check that `dmabuf_device` matches our render node. It does here: 226:128 is sway's main
     device.
2. **Modifier choice.**
   - sway offers five ARGB8888 modifiers, and RADV handles all of them.
   - The DCC modifier `0x020000000096bb02` has 2 planes and a maximum of 2560×2560, so it fails
     for 5120-wide windows.
   - Prefer single-plane `0x0200000000801b02`, then LINEAR, and check the size limit per
     modifier.
   - On `stopped` (e.g. resize), reallocate.
3. **Capture sync is unverified.** It is not established that `ready` means the GPU write is
   complete from our context. Before sampling, wait on a sync file from
   `DMA_BUF_IOCTL_EXPORT_SYNC_FILE` (~30 lines). This matters most on Vulkan, where external
   memory gets no implicit sync. On GL, radeonsi's implicit sync probably covers it, but treat
   that as **unverified** too.
4. **The renderer rationale is out of date.** "214 MB vs 17 MB" was wgpu's default
   `MemoryHints::Performance`, which reserves a 128 MiB device block and a 64 MiB host block.
   Tuned, wgpu measures 22.8 MB. The choice of glow stands, but for the reasons above, not that
   one.
5. **"glow allows importing dma-bufs directly" is not a differentiator.** Every Vulkan option
   can do it too, natively. Only (b) is awkward.
6. **Crate counts** should read 100 (glow) vs 133 (wgpu) on the base above, not 113 vs 177.
7. **`eglSwapInterval(0)` stays mandatory.** Note why in the spec: hidden layer surfaces get no
   frame callbacks.

## Not done or not verified

- No Vulkan bar (c–e) was built or run, so every Vulkan memory and CPU figure except (b) is an
  estimate.
- Every configuration was run once, on a 1200×28 eframe window, not the real 5120×48 layer
  surface.
- Hidden-surface present behaviour is untested on all paths.
- The EGL swap-interval wait is from memory, not from source.
- Line counts and effort are estimates. Track 3's numbers are the most detailed.
- vulkano's default allocator footprint was not measured.
