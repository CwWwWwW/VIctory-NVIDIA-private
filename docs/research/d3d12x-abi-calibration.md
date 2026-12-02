# D3D12.X ABI calibration (G1a): console command queue, graphics command list, and constants

Status: G1a of docs/research/gdkx-start-plan.md, done read-only. This file is the only write of the round: no code change, no build, no title run, no commit; E: and C:\work\victory-test were read but not written. The repository was read on branch feat/pc-native-memory at HEAD 144254709d5199b2e1e92269e37496c828b2876d (clean working tree at read time). All facts below are independently derived values and derived method names/order/counts; no header text, header comment or NDA document text is reproduced.

## 0. Result in one paragraph

The 2026.10 console command-queue and graphics-command-list function tables flatten to exactly 38 and 150 slots. Every slot the layer fills in its newer-layout tables sits where the header puts that method, by name and byte offset: all 18 queue method fills (23 answering slots in all), all 63 list method fills (70 answering slots; the layer's test names 67 of them) and all 48 named device fills were compared name-for-name with zero mismatches. The layer's two-layout inference is now explained exactly: the console adds InsertGpuMarker and InsertTimingMarker before Signal in the queue (new-layout 0x70/0x78, so old 0x70 Signal becomes new 0x80) and before ExecuteIndirect in the list (new 0x1d8/0x1e0, so old 0x1d8 ExecuteIndirect becomes new 0x1e8); the layer's older layouts are the newer ones with those two methods removed. The derived constants confirm device.rs CHECKED_VERSION = D3D12_SDK_VERSION = 0x0002_0004 and every console_slots count in object.rs (device 139, queue 38, list 150, command list 9, descriptor heap 12, root signature 9, fence1 13, resource2 20, heap1 11, pipeline state 14, command allocator 10, query heap 8, command signature 8).

One constant mismatch is established: the console render-target descriptor storage size is 112 bytes (7 x 16), while descriptor.rs returns 128 for the RTV heap type; the depth/stencil size (128) and the view (32) and sampler (16) sizes agree. Two candidate code mismatches follow from the same calibration: the Xbox sampler-unbounded heap type (index 4) is unsupported (D2), and the console ResourceBarrier returns a 64-bit barrier-action mask while the layer answers 32 bits (D8). Five further items are comment/record defects with no effect on dispatch (D3-D7).

## 1. Method

### 1.1 Sources read (read-only)

- Local official header (the ABI authority): `C:\work\gdkx-extract\gxdk\Microsoft GDK\261000\GXDK\gameKit\Include\Scarlett\d3d12_xs.h`; an identical second copy exists under the same GDK version at `...\toolKit\include\Scarlett\d3d12_xs.h` (both 2,048,248 bytes, SHA-256 48571F6A8E71386331C51C9AFB19FC25BD272C0FD902EDF47B9ECC01297F725A, file date 2026-11-04). The tree is GDK 10.0.26100.9661 (E: folder `2026.10-GDKX-10.0.26100.9661`), Scarlett / Xbox Series X|S variant.
- E: analysis documents (read-only): main doc TL;DR items 3, 6 and 7 (lines 27, 36-40, 41), section 3.1 (267-273), 4.A12 (379-383), 4.E5 (498); repo-surface 3.10 (604-625), 5 rows 1/4/5/6 (719-724), 6 rows for GPU device/queue/list/descriptor (768-771); prior-work 7.5 item 3 (689-691); public-gdk section 6 mode A (162-167) and 5.2 row for license 2.1(a)(b) (113-114).
- Repository tables: `crates/victory-gpu/src/{object,queue,list,device,descriptor,root,fence,resource,pipeline,query,signature}.rs` at HEAD 1442547.
- Saved title-run logs (read-only sample): all 667 `*.err.log` under `C:\work\victory-test` were searched for the layer's missing-slot report; zero records were found (see 1.4).

### 1.2 Derivation algorithm (the out-of-tree script, described here, not written)

The plan's parser is still to be created at `C:\work\gdkx-tools\abi\parse_function_tables.py` (outside the repository); this round's facts were produced by a one-shot in-memory implementation of the same algorithm, so no script or JSON was written anywhere. The algorithm:

1. Read the header as text; blank out comments while keeping offsets (the console tables contain no strings, so this is safe).
2. Find every `struct <name>_Function_Table { ... }` block, including the 90 declared tables; match braces to get each body. Record the preprocessor guard stack at the struct line.
3. For each table, flatten recursively: if the first member is a nested `_Function_Table` (the base interface) flatten that first; then take each function-pointer declarator `( D3DAPI* Name )(...)` in declaration order as one method slot. Slot index = order; byte offset = 8 x index (x64 vtable slot). Return type is the text before the declarator.
4. Validate: every expected table must flatten (no missing base, no cycle) and its count must equal the repository `console_slots` constant for that object; a count disagreement is a defect in one side. Print the guard so conditional variants are visible.
5. Emit JSON `{table, guard, slots:[{index, offset, name, return}]}` under `C:\work\gdkx-tools\abi\derived\` (not committed). Re-run after a GDK update and `diff` the JSON to prove the record reproduces.

All 90 function tables flattened without error. The tables used here sit outside conditional compilation (only the file's include guard); a full per-table guard report belongs in the proposed JSON, so a future GDK that introduces a conditional variant is noticed.

### 1.3 Cross-checks performed

- Count check: derived counts equal object.rs console_slots for all 12 D3D12 objects (section 2.2), including the exact 38/150/139 headline numbers.
- Name/offset check: the layer's own slot tests name 12 queue slots, 67 list slots and 48 device slots; comparing each name with the header name at the same byte offset gives 0 mismatches (the tests already encode the right names; the header supplies the authority).
- Base composition check: every D3D12 object table starts with IUnknown (3 slots) + ID3D12Object (4 slots, 0x18-0x30); the device-child GetDevice slot follows at 0x38 for every object that derives from ID3D12DeviceChild (the device itself has none, so its methods start at 0x38). This matches the layer's shared `object` helpers.
- Known-order sanity: the console tables keep the well-known public D3D12 base order (the object/device-child slots; queue UpdateTileMappings .. GetClockCalibration; list Close .. ClearUnorderedAccessViewFloat) and every extra method is an Xbox extension, with the two marker methods inserted as described. This agrees with the layer's newer offsets, which were inferred from the title's own calls, and with its older tables under the +2 rule.
- Log check: no saved run log (667 files) contains the layer's missing-slot warning, so the title has not called an unanswered slot in those runs; the named missing slots in section 2.8 are therefore named for diagnosis, not known title calls. This is a sample result, not proof for all future runs.

### 1.4 Limits of this round

- The persistent parser/JSON (plan G1a criterion 2) is described above but not written: this round was restricted to writing this document. The values here are reproducible by implementing the described algorithm.
- The header is GDK 10.0.26100.9661; the title's runtime stub is build 26100.7901 (device.rs NEWER_LAYOUT_BUILD). Every slot the layer fills and the header describe agree, but methods the 2026 header adds above the title's level cannot be assumed present in the title's runtime; the layer already leaves those unanswered (missing), which is the safe direction.
- The 2020-era older layouts cannot be derived from the 2026 header (section 2.6); only their difference from the newer layout is established by the title's own calls.
- No title capture, no GDK binary, no oracle call and no build was used.

### 1.5 NDA / GPL-3.0 boundary compliance

This record contains only independently derived facts: method names/order/counts, numeric constants, enum values and structure sizes with the derivation method stated. No header text or comment, no NDA document text, no PDB-derived name, no GDK binary, no container/ISA/-dumpbin output, and no parsed JSON is included. The header is cited by GDK version/path, not by content. The parser (when written) stays outside the tree and out of CI; tests carry literal values only.

## 2. Derived facts

### 2.1 Constants

| Fact | Derived value | Repository symbol | Status |
|---|---|---|---|
| Create-device interface version (`D3D12_SDK_VERSION`) | 0x0002_0004 (major 2, minor 4; the create-device parameter struct's first field `Version` expects it) | device.rs:115 `CHECKED_VERSION`; device.rs:155 reads the first u32 of the parameters | DOCUMENT-SUPPORTED (header) + SOURCE-CONFIRMED (equal) |
| CBV/SRV/UAV heap descriptor storage and increment | 32 bytes (2 x 16; individual CBV/VBV 16, SRV 32, UAV 32) | descriptor.rs:1189 index 0 returns 32 | DOCUMENT-SUPPORTED + SOURCE-CONFIRMED |
| Sampler heap descriptor storage and increment | 16 bytes (1 x 16) | descriptor.rs:1189 index 1 returns 16 | DOCUMENT-SUPPORTED + SOURCE-CONFIRMED |
| Render-target heap descriptor storage and increment | **112 bytes (7 x 16)** | descriptor.rs:1189 index 2 returns **128** | DOCUMENT-SUPPORTED + SOURCE-CONFIRMED (mismatch; defect D1) |
| Depth/stencil heap descriptor storage and increment | 128 bytes (8 x 16) | descriptor.rs:1189 index 3 returns 128 | DOCUMENT-SUPPORTED + SOURCE-CONFIRMED |
| Descriptor heap type count | 5 (0 CBV_SRV_UAV, 1 SAMPLER, 2 RTV, 3 DSV, 4 Xbox sampler-unbounded) | descriptor.rs:1189 covers 0-3 only (defect D2) | DOCUMENT-SUPPORTED |
| Xbox sampler-unbounded heap descriptor size | 16 bytes (1 x 16) | none | DOCUMENT-SUPPORTED |
| Root-signature console flag bits | bit 24 = 0x0100_0000 (also named RAYTRACING), bit 25 = 0x0200_0000; combined alias 0x0300_0000; bits 26-31 undefined by the header | root.rs:28 `CONSOLE_FLAGS = 0xff00_0000` (defect D3) | DOCUMENT-SUPPORTED |
| Base interface composition | IUnknown 3 slots (0x00/0x08/0x10), ID3D12Object 4 slots (0x18-0x30), then one device-child slot | object.rs `d3d12_object`, `missing_table` | DOCUMENT-SUPPORTED + SOURCE-CONFIRMED |

Descriptor storage evidence: the header declares one fixed-size descriptor struct per view kind with sizes 1, 2, 7 and 8 16-byte units (buffer view 16, texture view 32, UAV 32, sampler 16, RTV 112, DSV 128), and its inline helper maps heap type to descriptor size: CBV_SRV_UAV -> 32, SAMPLER and the Xbox sampler-unbounded type -> 16, RTV -> 112, DSV -> 128. Its inline CopyDescriptorsSimple path copies `count x descriptorSizeInOwords` 16-byte units, i.e. a heap's descriptors are contiguous with no padding. That handle increment equals the same byte size is INFERRED (strong: console handles are plain addresses of a single-type heap).

### 2.2 Console slot counts (all match object.rs)

| Object / interface level | Derived slots | object.rs console_slots | Answering slots in the layer today |
|---|---|---|---|
| ID3D12Device11 | 139 | 139 | 54 (49 explicit assignments + the five shared AddRef/Release/GetPrivateData/SetPrivateData/SetName slots) |
| ID3D12CommandQueue | 38 | 38 | 23 |
| ID3D12GraphicsCommandList8 | 150 | 150 | 70 |
| ID3D12CommandList (base of the list) | 9 | - | - |
| ID3D12DescriptorHeap | 12 | 12 | 10 |
| ID3D12RootSignature | 9 | 9 | 7 |
| ID3D12Fence1 | 13 | 13 | 12 |
| ID3D12Resource2 | 20 | 20 | 12 |
| ID3D12Heap1 | 11 | 11 | 8 |
| ID3D12PipelineState | 14 | 14 | 8 |
| ID3D12CommandAllocator | 10 | 10 | 9 |
| ID3D12QueryHeap | 8 | 8 | 7 |
| ID3D12CommandSignature | 8 | 8 | 7 |

### 2.3 ID3D12CommandQueue: 38 slots

8 base slots (IUnknown 3 + object 4 + device child 1; the console derives from ID3D12Pageable, which adds no method) then 30 queue methods. The layer's newer table (queue.rs `NEWER_FUNCTIONS`) answers the slots marked with a symbol; the older table differs only by the +2 shift of section 2.4.

| # | offset | console method | layer answer |
|---|---|---|---|
| 0 | 0x00 | QueryInterface | `query` |
| 1 | 0x08 | AddRef | `add_ref` |
| 2 | 0x10 | Release | `release` |
| 3 | 0x18 | GetPrivateData | `get_private_data` |
| 4 | 0x20 | SetPrivateData | `set_private_data` |
| 5 | 0x28 | SetPrivateDataInterface | missing |
| 6 | 0x30 | SetName | `set_name` |
| 7 | 0x38 | GetDevice | `object::parent_device` |
| 8 | 0x40 | UpdateTileMappings | missing |
| 9 | 0x48 | CopyTileMappings | missing |
| 10 | 0x50 | ExecuteCommandLists | `execute` |
| 11 | 0x58 | SetMarker | `marker` |
| 12 | 0x60 | BeginEvent | `marker` |
| 13 | 0x68 | EndEvent | `marker` |
| 14 | 0x70 | InsertGpuMarker | missing |
| 15 | 0x78 | InsertTimingMarker | missing |
| 16 | 0x80 | Signal | `signal` |
| 17 | 0x88 | Wait | `wait` |
| 18 | 0x90 | GetTimestampFrequency | `timestamp_frequency` |
| 19 | 0x98 | GetClockCalibration | `clock_calibration` |
| 20 | 0xa0 | PIXGpuCaptureNextFrame | missing |
| 21 | 0xa8 | PIXGpuBeginCapture | missing |
| 22 | 0xb0 | PIXGpuEndCapture | missing |
| 23 | 0xb8 | SuspendX | `suspend_x` |
| 24 | 0xc0 | ResumeX | `resume_x` |
| 25 | 0xc8 | SignalX | missing |
| 26 | 0xd0 | InvalidateGraphicsTLBX | missing |
| 27 | 0xd8 | KickoffX | missing |
| 28 | 0xe0 | GetDesc | `desc` |
| 29 | 0xe8 | CopyPageMappingsX | missing |
| 30 | 0xf0 | ClearPageMappingsX | missing |
| 31 | 0xf8 | CopyPageMappingsBatchX | `copy_page_mappings` |
| 32 | 0x100 | PresentX | `present` |
| 33 | 0x108 | SetHDRToneMapperX | missing |
| 34 | 0x110 | Signal2X | `signal2_x` |
| 35 | 0x118 | ExecuteCommandLists2X | `execute_x` |
| 36 | 0x120 | EnableLiveDebuggingX | missing |
| 37 | 0x128 | WaitX | `wait_x` |

### 2.4 Older queue layout (inferred, not header-derived)

The layer's older table (`queue.rs` `FUNCTIONS`) places every fill at the offset shown below; `newer_slot` maps each to the newer offset. All 18 fills agree with the header under the rule: older offset = newer offset for everything before the two GPU-marker methods, and every queue method from the insertion point on is two slots earlier. The two methods inserted at newer 0x70/0x78 are InsertGpuMarker and InsertTimingMarker, so older 0x70 is Signal and older 0x78 is Wait.

| old slot | old offset | new offset | console method at the new offset | layer symbol |
|---|---|---|---|---|
| 0 | 0x00 | 0x00 | QueryInterface | `query` |
| 2 | 0x10 | 0x10 | Release | `release` |
| 7 | 0x38 | 0x38 | GetDevice | `object::parent_device` |
| 10 | 0x50 | 0x50 | ExecuteCommandLists | `execute` |
| 11 | 0x58 | 0x58 | SetMarker | `marker` |
| 12 | 0x60 | 0x60 | BeginEvent | `marker` |
| 13 | 0x68 | 0x68 | EndEvent | `marker` |
| 14 | 0x70 | 0x80 | Signal | `signal` |
| 15 | 0x78 | 0x88 | Wait | `wait` |
| 16 | 0x80 | 0x90 | GetTimestampFrequency | `timestamp_frequency` |
| 17 | 0x88 | 0x98 | GetClockCalibration | `clock_calibration` |
| 21 | 0xa8 | 0xb8 | SuspendX | `suspend_x` |
| 22 | 0xb0 | 0xc0 | ResumeX | `resume_x` |
| 26 | 0xd0 | 0xe0 | GetDesc | `desc` |
| 29 | 0xe8 | 0xf8 | CopyPageMappingsBatchX | `copy_page_mappings` |
| 30 | 0xf0 | 0x100 | PresentX | `present` |
| 32 | 0x100 | 0x110 | Signal2X | `signal2_x` |
| 33 | 0x108 | 0x118 | ExecuteCommandLists2X | `execute_x` |

The older layout's total (queue.rs:1796-1798 says 26 queue methods, i.e. 34 slots) is not derivable from the 2026 header. Under the derived rule the 2026 queue has 36 slots (38 - the two markers); the repo's 34 is consistent only if the 2020-era runtime also lacks two tail methods (plausibly EnableLiveDebuggingX and WaitX, both introduced later). INFERRED; recorded as defect D6 (record text only).

### 2.5 ID3D12GraphicsCommandList8: 150 slots

Level additions: the base graphics list is 107 slots (9 base + 98 methods), then 6 (level 1), 1 (level 2), 1 (level 3), 11 (level 4), 3 (level 5), 17 (level 6), 1 (level 7) and 3 (level 8) = 150. First offsets: level 1 0x358, level 2 0x388, level 3 0x390, level 4 0x398, level 5 0x3f0, level 6 0x408, level 7 0x490, level 8 0x498. The layer's newer list table marks filled slots; missing means the layer leaves it unanswered (logs at call).

| # | offset | console method | layer answer |
|---|---|---|---|
| 0 | 0x000 | QueryInterface | `list_query` |
| 1 | 0x008 | AddRef | `add_ref` |
| 2 | 0x010 | Release | `list_release` |
| 3 | 0x018 | GetPrivateData | `get_private_data` |
| 4 | 0x020 | SetPrivateData | `set_private_data` |
| 5 | 0x028 | SetPrivateDataInterface | missing |
| 6 | 0x030 | SetName | `set_name` |
| 7 | 0x038 | GetDevice | `object::parent_device` |
| 8 | 0x040 | GetType | `list_type` |
| 9 | 0x048 | Close | `close` |
| 10 | 0x050 | Reset | `reset` |
| 11 | 0x058 | ClearState | missing |
| 12 | 0x060 | DrawInstanced | `state::draw` |
| 13 | 0x068 | DrawIndexedInstanced | `state::draw_indexed` |
| 14 | 0x070 | Dispatch | `state::dispatch` |
| 15 | 0x078 | CopyBufferRegion | `copy_buffer_region` |
| 16 | 0x080 | CopyTextureRegion | `copy_texture_region` |
| 17 | 0x088 | CopyResource | `copy_resource` |
| 18 | 0x090 | CopyTiles | missing |
| 19 | 0x098 | ResolveSubresource | `resolve` |
| 20 | 0x0a0 | IASetPrimitiveTopology | `state::topology` |
| 21 | 0x0a8 | RSSetViewports | `state::viewports` |
| 22 | 0x0b0 | RSSetScissorRects | `state::scissors` |
| 23 | 0x0b8 | OMSetBlendFactor | `state::blend_factor` |
| 24 | 0x0c0 | OMSetStencilRef | `state::stencil_ref` |
| 25 | 0x0c8 | SetPipelineState | `set_pipeline` |
| 26 | 0x0d0 | ResourceBarrier | `barrier` |
| 27 | 0x0d8 | ExecuteBundle | missing |
| 28 | 0x0e0 | BeginQuery | `query_mark` |
| 29 | 0x0e8 | EndQuery | `query_mark` |
| 30 | 0x0f0 | ResolveQueryData | `resolve_queries` |
| 31 | 0x0f8 | SetPredication | missing |
| 32 | 0x100 | SetDescriptorHeaps | `state::heaps` |
| 33 | 0x108 | SetComputeRootSignature | `ignored_state` |
| 34 | 0x110 | SetGraphicsRootSignature | `ignored_state` |
| 35 | 0x118 | SetComputeRootDescriptorTable | `state::compute_table` |
| 36 | 0x120 | SetGraphicsRootDescriptorTable | `state::graphics_table` |
| 37 | 0x128 | SetComputeRoot32BitConstant | `state::compute_constant` |
| 38 | 0x130 | SetGraphicsRoot32BitConstant | `state::graphics_constant` |
| 39 | 0x138 | SetComputeRoot32BitConstants | `state::compute_constants` |
| 40 | 0x140 | SetGraphicsRoot32BitConstants | `state::graphics_constants` |
| 41 | 0x148 | SetComputeRootConstantBufferView | `state::compute_view` |
| 42 | 0x150 | SetGraphicsRootConstantBufferView | `state::graphics_view` |
| 43 | 0x158 | SetComputeRootShaderResourceView | `state::compute_view` |
| 44 | 0x160 | SetGraphicsRootShaderResourceView | `state::graphics_view` |
| 45 | 0x168 | SetComputeRootUnorderedAccessView | `state::compute_view` |
| 46 | 0x170 | SetGraphicsRootUnorderedAccessView | `state::graphics_view` |
| 47 | 0x178 | IASetIndexBuffer | `state::index_buffer` |
| 48 | 0x180 | IASetVertexBuffers | `state::vertex_buffers` |
| 49 | 0x188 | SOSetTargets | missing |
| 50 | 0x190 | OMSetRenderTargets | `state::targets` |
| 51 | 0x198 | ClearDepthStencilView | `clear_dsv` |
| 52 | 0x1a0 | ClearRenderTargetView | `clear_rtv` |
| 53 | 0x1a8 | ClearUnorderedAccessViewUint | `clear_uav_uint` |
| 54 | 0x1b0 | ClearUnorderedAccessViewFloat | `clear_uav_float` |
| 55 | 0x1b8 | DiscardResource | missing |
| 56 | 0x1c0 | SetMarker | missing |
| 57 | 0x1c8 | BeginEvent | missing |
| 58 | 0x1d0 | EndEvent | missing |
| 59 | 0x1d8 | InsertGpuMarker | missing |
| 60 | 0x1e0 | InsertTimingMarker | missing |
| 61 | 0x1e8 | ExecuteIndirect | `execute_indirect` |
| 62 | 0x1f0 | CopyMemoryToMemoryX | `copy_memory` |
| 63 | 0x1f8 | FillMemoryWith32BitValueX | missing |
| 64 | 0x200 | FillMemoryWith64BitValueX | missing |
| 65 | 0x208 | FillMemoryWith128BitValueX | missing |
| 66 | 0x210 | SetOcclusionQueryControlX | missing |
| 67 | 0x218 | SetPerfectOcclusionQueriesX | missing |
| 68 | 0x220 | SetHiStencilControlX | missing |
| 69 | 0x228 | FlushPipelineX | missing |
| 70 | 0x230 | OMSetDepthBoundsX | `state::depth_bounds` |
| 71 | 0x238 | Write32BitValueBottomOfPipeX | `write32` |
| 72 | 0x240 | Write64BitValueBottomOfPipeX | `write64` |
| 73 | 0x248 | Wait32BitValueX | `wait_value` |
| 74 | 0x250 | Wait64BitValueX | `wait_value64` |
| 75 | 0x258 | SetPixelShaderDepthForceZOrderX | `depth_force_z_order_x` |
| 76 | 0x260 | ExecuteIndirectBundleX | missing |
| 77 | 0x268 | SetupOrderedAppendCounterX | missing |
| 78 | 0x270 | WriteGDSX | missing |
| 79 | 0x278 | ReadGDSX | missing |
| 80 | 0x280 | DispatchX | `dispatch_x` |
| 81 | 0x288 | SetHiStencilStateX | missing |
| 82 | 0x290 | RSSetMSAAParametersX | missing |
| 83 | 0x298 | DrawIndexedX | missing |
| 84 | 0x2a0 | NopX | missing |
| 85 | 0x2a8 | CopyTextureRegionX | `copy_texture_region_x` |
| 86 | 0x2b0 | CopyResourceX | `copy_resource_x` |
| 87 | 0x2b8 | Deprecated_SetPredicationBufferX | missing |
| 88 | 0x2c0 | Deprecated_AdvancePredicationX | missing |
| 89 | 0x2c8 | ExecuteCommandListsX | missing |
| 90 | 0x2d0 | Write32BitValueTopOfPipeX | missing |
| 91 | 0x2d8 | Write64BitValueTopOfPipeX | missing |
| 92 | 0x2e0 | Write32BitValueBottomOfShaderX | missing |
| 93 | 0x2e8 | GetExecutionCommandSizeX | missing |
| 94 | 0x2f0 | CloseBundleX | missing |
| 95 | 0x2f8 | KickoffX | missing |
| 96 | 0x300 | RSSetDepthBiasX | missing |
| 97 | 0x308 | SetGraphicsShaderLimitsX | missing |
| 98 | 0x310 | SetComputeShaderLimitsX | missing |
| 99 | 0x318 | SetResourceCompressionStateX | missing |
| 100 | 0x320 | DispatchMeshX | `state::dispatch_mesh_x` |
| 101 | 0x328 | DriverHintX | `driver_hint` |
| 102 | 0x330 | StartCountersX | missing |
| 103 | 0x338 | SampleCountersX | missing |
| 104 | 0x340 | StopCountersX | missing |
| 105 | 0x348 | SetDeferredPrimitiveBatchBinningX | missing |
| 106 | 0x350 | DeferredPrimitiveBreakBatchX | missing |
| 107 | 0x358 | AtomicCopyBufferUINT | missing |
| 108 | 0x360 | AtomicCopyBufferUINT64 | missing |
| 109 | 0x368 | OMSetDepthBounds | missing |
| 110 | 0x370 | SetSamplePositions | missing |
| 111 | 0x378 | ResolveSubresourceRegion | missing |
| 112 | 0x380 | SetViewInstanceMask | missing |
| 113 | 0x388 | WriteBufferImmediate | missing |
| 114 | 0x390 | SetProtectedResourceSession | missing |
| 115 | 0x398 | BeginRenderPass | missing |
| 116 | 0x3a0 | EndRenderPass | missing |
| 117 | 0x3a8 | InitializeMetaCommand | missing |
| 118 | 0x3b0 | ExecuteMetaCommand | missing |
| 119 | 0x3b8 | BuildRaytracingAccelerationStructure | missing |
| 120 | 0x3c0 | EmitRaytracingAccelerationStructurePostbuildInfo | missing |
| 121 | 0x3c8 | CopyRaytracingAccelerationStructure | missing |
| 122 | 0x3d0 | SetPipelineState1 | missing |
| 123 | 0x3d8 | DispatchRays | missing |
| 124 | 0x3e0 | CpuValidateResultX | missing |
| 125 | 0x3e8 | BuildRaytracingAccelerationStructureFromCanonicalBVH | missing |
| 126 | 0x3f0 | RSSetShadingRate | `shading_rate` |
| 127 | 0x3f8 | RSSetShadingRateImage | missing |
| 128 | 0x400 | RSSetShadingRateX | missing |
| 129 | 0x408 | DispatchMesh | `state::dispatch_mesh` |
| 130 | 0x410 | BuildRaytracingAccelerationStructureBatchedX | missing |
| 131 | 0x418 | SyncTopOfPipeX | `sync` |
| 132 | 0x420 | SyncBottomOfPipeX | `sync` |
| 133 | 0x428 | BuildRaytracingAccelerationStructureBatched2X | missing |
| 134 | 0x430 | DispatchRaysX | missing |
| 135 | 0x438 | PrefetchMemoryX | missing |
| 136 | 0x440 | PrefetchPipelineStateX | missing |
| 137 | 0x448 | Write32BitValueBottomOfPipe2X | missing |
| 138 | 0x450 | Write64BitValueBottomOfPipe2X | missing |
| 139 | 0x458 | ResetX | `reset_x` |
| 140 | 0x460 | ResourceBarrierX | missing |
| 141 | 0x468 | SetShaderScratchSpaceX | missing |
| 142 | 0x470 | OMSetSampleMaskX | `sample_mask_x` |
| 143 | 0x478 | WritePRTLODStatisticsX | missing |
| 144 | 0x480 | EnableLiveDebuggingX | missing |
| 145 | 0x488 | SetComputeShaderLaunchParametersX | missing |
| 146 | 0x490 | Barrier | `barrier_groups` |
| 147 | 0x498 | OMSetFrontAndBackStencilRef | missing |
| 148 | 0x4a0 | AllocateFromCommandAllocatorX | `allocate_upload` |
| 149 | 0x4a8 | RehydrateRaytracingAccelerationStructureBatchedX | missing |

### 2.6 Older list layout (inferred, not header-derived)

The layer's older list table uses the same rule with the insertion point at older/newer slot 59: older offset = newer offset before 0x1d8, and every method from ExecuteIndirect on is two slots earlier (newer = older + 2 for older slot >= 59). The two methods inserted at newer 0x1d8/0x1e0 are InsertGpuMarker and InsertTimingMarker; older 0x1d8 is ExecuteIndirect and older 0x1e0 is CopyMemoryToMemoryX. `NEWER_METHODS` (queue-side additions only newer titles have) sit at absolute newer offsets 0x470 OMSetSampleMaskX, 0x490 Barrier and 0x4a0 AllocateFromCommandAllocatorX, all confirmed by the header.

All 63 older-table fills (`METHODS` 54 + `MORE_METHODS` 9) plus the 3 `NEWER_METHODS` fills are consistent with the header under this rule; the newer-table name test (67 named slots) is the authority check. The older total (list.rs:3785-3788 says 140 slots, with level 6 adding 13) is not derivable from the 2026 header: 2026 level 6 adds 17, and 150 - 2 (markers) - 4 (level 7 and 8) = 144, so 140 requires the 2020-era level 6 to lack four further late additions. INFERRED; recorded as defect D5 (record text only).

### 2.7 ID3D12Device11: 139 slots

Base ID3D12Device is 83 slots: 7 base + 76 device methods (0x38-0x290). Levels add:

| level | added | first slot | first offset | total |
|---|---|---|---|---|
| ID3D12Device1 | 3 | 83 | 0x298 | 86 |
| ID3D12Device2 | 1 | 86 | 0x2b0 | 87 |
| ID3D12Device3 | 3 | 87 | 0x2b8 | 90 |
| ID3D12Device4 | 6 | 90 | 0x2d0 | 96 |
| ID3D12Device5 | 9 | 96 | 0x300 | 105 |
| ID3D12Device6 | 1 | 105 | 0x348 | 106 |
| ID3D12Device7 | 2 | 106 | 0x350 | 108 |
| ID3D12Device8 | 16 | 108 | 0x360 | 124 |
| ID3D12Device9 | 3 | 124 | 0x3e0 | 127 |
| ID3D12Device10 | 3 | 127 | 0x3f8 | 130 |
| ID3D12Device11 | 9 | 130 | 0x410 | 139 |

Derived: 83 + 3 + 1 + 3 + 6 + 9 + 1 + 2 + 16 + 3 + 3 + 9 = 139; the last offset is 0x450. The layer's 48 named fills (device.rs `device_slots_are_where_the_console_puts_them`) all match; two more slots (0x1c8, 0x218) are generic wrappers compared by calling. Filled slots:

| offset | console method | layer symbol |
|---|---|---|
| 0x000 | QueryInterface | `query_interface` |
| 0x008 | AddRef | `add_ref` |
| 0x038 | GetNodeCount | `node_count` |
| 0x040 | CreateCommandQueue | `queue::create` |
| 0x048 | CreateCommandAllocator | `list::create_allocator` |
| 0x050 | CreateGraphicsPipelineState | `pipeline::create_graphics` |
| 0x058 | CreateComputePipelineState | `pipeline::create_compute` |
| 0x060 | CreateCommandList | `list::create_list` |
| 0x068 | CheckFeatureSupport | `check_feature_support` |
| 0x070 | CreateDescriptorHeap | `descriptor::create_heap` |
| 0x078 | GetDescriptorHandleIncrementSize | `descriptor::increment_size` |
| 0x080 | CreateRootSignature | `root::create` |
| 0x088 | CreateConstantBufferView | `descriptor::create_cbv` |
| 0x090 | CreateShaderResourceView | `descriptor::create_srv` |
| 0x098 | CreateUnorderedAccessView | `descriptor::create_uav` |
| 0x0a0 | CreateRenderTargetView | `descriptor::create_rtv` |
| 0x0a8 | CreateDepthStencilView | `descriptor::create_dsv` |
| 0x0b0 | CreateSampler | `descriptor::create_sampler` |
| 0x0b8 | CopyDescriptors | `descriptor::copy` |
| 0x0c0 | CopyDescriptorsSimple | `descriptor::copy_simple` |
| 0x0c8 | GetResourceAllocationInfo | `resource::allocation_info` |
| 0x0d0 | GetCustomHeapProperties | `resource::custom_heap_properties` |
| 0x0d8 | CreateCommittedResource | `resource::create_committed` |
| 0x0e0 | CreateHeap | `resource::create_heap` |
| 0x0e8 | CreatePlacedResource | `resource::create_placed` |
| 0x120 | CreateFence | `fence::create` |
| 0x128 | GetDeviceRemovedReason | `removed_reason` |
| 0x130 | GetCopyableFootprints | `resource::copyable_footprints` |
| 0x138 | CreateQueryHeap | `query::create` |
| 0x148 | CreateCommandSignature | `signature::create` |
| 0x180 | CreateCommandQueueX | `queue::create_x` |
| 0x1e8 | CreateSamplerX | `descriptor::create_sampler_x` |
| 0x1f0 | CreateComputePipelineStateX | `pipeline::create_compute_x` |
| 0x228 | SetDebugErrorFilterX | `object::ignore` |
| 0x230 | CreatePlacedRawShaderResourceViewX | `descriptor::create_placed_srv` |
| 0x238 | CreatePlacedRawUnorderedAccessViewX | `descriptor::create_placed_uav` |
| 0x248 | CreateCommandListX | `list::create_list_x` |
| 0x250 | RegisterPagePoolX | `resource::register_page_pool` |
| 0x258 | UnregisterPagePoolX | `resource::unregister_page_pool` |
| 0x260 | CreateCommittedResourceX | `resource::create_committed` |
| 0x270 | SetFrameIntervalX | `frame::set_interval` |
| 0x278 | ScheduleFrameEventX | `frame::schedule` |
| 0x280 | WaitFrameEventX | `frame::wait` |
| 0x288 | GetFrameStatisticsX | `frame::statistics` |
| 0x2b0 | CreatePipelineState | `pipeline::create_stream` |
| 0x360 | GetResourceAllocationInfo2 | `resource::allocation_info2` |
| 0x3f8 | CreateCommittedResource3 | `resource::create_committed3` |
| 0x428 | CreatePlacedResourceX1 | `resource::create_at_address` |

### 2.8 Other objects: fills and unanswered slots

Base fills shared by every device-child D3D12 object: slot 0 QueryInterface, 1 AddRef, 2 Release, 3 GetPrivateData, 4 SetPrivateData, 6 SetName, 7 GetDevice (the device has no slot 7 GetDevice, its methods start there); slot 5 (SetPrivateDataInterface) is left unanswered everywhere by design (object.rs:293-300). Object tables at HEAD:

| Object | derived slots | filled | filled named methods (offsets) | unanswered named slots |
|---|---|---|---|---|
| ID3D12DescriptorHeap | 12 | 10 | 0x40 GetDesc, 0x48 GetCPUDescriptorHandleForHeapStart, 0x50 GetGPUDescriptorHandleForHeapStart | 0x58 GetSamplerBorderColorTableX (and shared 0x28) |
| ID3D12RootSignature | 9 | 7 | base only | 0x40 GetComputeDescriptorX (and shared 0x28) |
| ID3D12Fence1 | 13 | 12 | 0x40 GetCompletedValue, 0x48 SetEventOnCompletion, 0x50 Signal, 0x58 GetCreationFlags, 0x60 GetGpuAddressX | shared 0x28 only |
| ID3D12Resource2 | 20 | 12 | 0x40 Map, 0x48 Unmap, 0x50 GetDesc, 0x58 GetGPUVirtualAddress, 0x70 GetHeapProperties | 0x60 WriteToSubresource, 0x68 ReadFromSubresource, 0x78 GetPlacementDescX, 0x80 GetValidationFlagsX, 0x88 SetValidationFlagsX, 0x90 GetProtectedResourceSession, 0x98 GetDesc1 (and shared 0x28) |
| ID3D12Heap1 | 11 | 8 | 0x40 GetDesc | 0x48 GetProtectedResourceSession, 0x50 GetGpuAddressX (and shared 0x28) |
| ID3D12PipelineState | 14 | 8 | 0x58 GetInformationX | 0x40 GetCachedBlob, 0x48 GetGraphicsDesc, 0x50 GetComputeDesc, 0x60 SetOptionX, 0x68 PatchShadersX (and shared 0x28) |
| ID3D12CommandAllocator | 10 | 9 | 0x40 Reset, 0x48 SetAllocatorCallbackX | shared 0x28 only |
| ID3D12QueryHeap | 8 | 7 | base only | shared 0x28 only |
| ID3D12CommandSignature | 8 | 7 | base only | shared 0x28 only |

Queue slots left unanswered by the newer table (15; names derived, so a future log line can be read):

| offset | console method | return |
|---|---|---|
| 0x28 | SetPrivateDataInterface | HRESULT |
| 0x40 | UpdateTileMappings | void |
| 0x48 | CopyTileMappings | void |
| 0x70 | InsertGpuMarker | void |
| 0x78 | InsertTimingMarker | void |
| 0xa0 | PIXGpuCaptureNextFrame | HRESULT |
| 0xa8 | PIXGpuBeginCapture | HRESULT |
| 0xb0 | PIXGpuEndCapture | HRESULT |
| 0xc8 | SignalX | HRESULT |
| 0xd0 | InvalidateGraphicsTLBX | void |
| 0xd8 | KickoffX | void |
| 0xe8 | CopyPageMappingsX | HRESULT |
| 0xf0 | ClearPageMappingsX | HRESULT |
| 0x108 | SetHDRToneMapperX | HRESULT |
| 0x120 | EnableLiveDebuggingX | HRESULT |

The list has 80 unanswered slots; all are named in the 2.5 table's missing rows. Only two of them return something other than void/HRESULT, so a call would receive the layer's 32-bit E_NOTIMPL value (0x80004001) where a real number is expected: 0x2e8 GetExecutionCommandSizeX (UINT) and 0x2f0 CloseBundleX (UINT). This is the known generic risk of the missing stub (object.rs:380-402) and is recorded here so a future call site is recognised immediately; it is not a slot-layout defect.

### 2.9 Older-layout summary

- Newer queue = older queue + {InsertGpuMarker 0x70, InsertTimingMarker 0x78}, inserting before Signal; older queue = 36 slots under the derived rule (repo inference says 34, see D6).
- Newer list = older list + {InsertGpuMarker 0x1d8, InsertTimingMarker 0x1e0}, inserting before ExecuteIndirect; older list = 148 slots under the derived rule at the 2026 level, 144 at the 2026 level-6 boundary (repo inference says 140, see D5).
- What the older tables do with methods the 2026 header names but the 2020-era runtime may not have is INFERRED from the title's call offsets, not from the header. Do not change an older-table offset on header evidence alone (plan section 5 item 6, which cites main doc 8.8).

## 3. Comparison with the repository tables

| Repo table | Derived | Result |
|---|---|---|
| object.rs console_slots (12 D3D12 objects) | 139/38/150/12/9/13/20/11/14/10/8/8 | all equal; no change |
| queue.rs newer table | 38 slots; 18 fills + 5 base slots | every fill at the derived offset with the derived name; 0 mismatches |
| queue.rs older table | older = newer minus 2 markers | all 18 fills consistent with the transform; 0 mismatches |
| list.rs newer table | 150 slots; 63 METHODS/MORE_METHODS fills (3 of them base slots) + 3 newer-only + 4 shared base slots = 70 answers | every fill at the derived offset with the derived name; 0 mismatches |
| list.rs older table | older = newer minus 2 markers | all 66 fills consistent with the transform; 0 mismatches |
| device.rs FUNCTIONS (Table<160>) | 139 slots; 49 explicit assignments + 5 shared base slots = 54 answers | all 48 named fill checks correct; table headroom 160 vs 139 is deliberate (object.rs missing_table comment) |
| descriptor.rs increment / RTV record | 32/16/112/128 | RTV 128 vs 112: defect D1; RTV record 40 bytes fits both; `assert <= 112` already hints at the console size |
| root.rs CONSOLE_FLAGS | 0x0300_0000 defined bits | mask 0xff00_0000 wider than defined: record defect D3 (no behaviour change) |
| fence/resource/heap/pipeline/allocator/query/signature tables | counts above | all filled slots at derived offsets; only record-count comments are stale (D7) |
| list.rs ResourceBarrier | 64-bit enum return | u32 return: defect D8 |

Conclusion: **no dispatched slot is wrong**. G1a can land as a comments-and-tests change; the three candidate code changes (D1, D2, D8) are separate commits with a same-stage title run (plan G1a criteria 4 and 7).

## 4. Numbered defect candidates (no code change in G1a)

### D1 - RTV descriptor increment returns 128, console storage is 112 (MEDIUM)

- Derived: RTV descriptor storage and handle increment = 112 bytes (7 x 16); DSV = 128; CBV_SRV_UAV heap = 32; SAMPLER = 16. DOCUMENT-SUPPORTED for the storage sizes; INFERRED (strong) for increment == storage.
- Repo: `descriptor.rs:1188-1190 increment(kind)` = `[32, 16, 128, 128]`; returned by `increment_size` at device slot 0x78 (`descriptor.rs:1196-1198`, tested at 2839); the same array is the layer's own stride for copies/mirrors (`descriptor.rs:153,169,175,348,402,645,2374,2410,2548`) and for the heap size/placement heuristic (`descriptor.rs:2548-2559`); module comment `descriptor.rs:4-7` states 128; `RtvRecord` is asserted <= 112 at `descriptor.rs:1211`.
- Mismatch: `increment(2)` = 128 vs derived 112.
- Impact: the title is told 128 where the console says 112. A title that composes RTV handles with console arithmetic (112) instead of the returned value, or places an RTV heap whose placement size is `112 x count`, disagrees with the layer: the placement heuristic at `descriptor.rs:2555-2559` fails to recognise the placement, and copy/mirror strides are 128. Whether the title uses the returned value (self-consistent) or a baked console constant (then broken) is UNKNOWN; no saved log distinguishes it.
- Proposed minimal fix (separate commit, same-stage title run): RTV entry 112, DSV stays 128, view heap 32 and sampler 16 stay; update the module comment and tests `single_range_dispatch_preserves_complete_descriptor_bytes` (2713), `heaps_hold_count_descriptors_from_their_start` (2839-2844); add a two-descriptor RTV stride test through `create_rtv`/`rtv_record`.

### D2 - Xbox sampler-unbounded heap type (index 4) is unsupported (MEDIUM / UNKNOWN use)

- Derived: the console heap-type enum has 5 values; index 4 is the sampler-unbounded heap with 16-byte descriptors; `NUM_TYPES` = 5. DOCUMENT-SUPPORTED.
- Repo: `increment` has 4 entries so kind 4 -> None -> `increment_size` returns 0 (`descriptor.rs:1196-1197`); `create_heap` rejects kind >= 4 with E_INVALIDARG (`descriptor.rs:2544-2551`); test 2842 asserts only kind 9 -> 0.
- Impact: a title creating a sampler-unbounded heap or asking its increment gets E_INVALIDARG/0 instead of a usable 16-byte heap. No saved run log shows such a call and release logs do not carry heap-kind debug lines, so title usage is UNKNOWN.
- Proposed fix (separate commit): map kind 4 -> 16 and let the same heap paths accept it, with tests `increment_size(null, 4) == 16` and a create_heap(kind 4) test; same-stage run to confirm no regression.

### D3 - Root-signature console-flag record is wider than the defined bits (LOW; record only)

- Derived: only bits 24 (0x0100_0000) and 25 (0x0200_0000) are console root-signature flags; aliases: RAYTRACING = bit 24, INTERNAL_XDXR = bits 24|25 = 0x0300_0000. Bits 26-31 are not defined by the header. DOCUMENT-SUPPORTED.
- Repo: `root.rs:28 CONSOLE_FLAGS = 0xff00_0000`, used at `root.rs:86-97`, frozen by the test at `root.rs:314`.
- Impact: none for current behaviour (all defined bits are dropped); the record does not say which bits are defined, and narrowing the mask would forward undefined bits to the host (a behaviour change), so do not narrow in this commit.
- Proposed fix (comments/tests only): state bits 24/25 and the two aliases; keep the wide mask; open question O6 (shader-side meaning of FORCE_MEMORY_BASED_ABI/RAYTRACING).

### D4 - device.rs level decomposition comment is wrong after level 7 (LOW; record only)

- Derived: device methods are 76 slots at 0x38-0x290 (not 0x18-0x290); levels 1-8 add 3,1,3,6,9,1,2,**16** (not ...,9) and span 0x298-0x3d8 (not 0x298-0x3a0); levels 9,10,11 add 3,3,9 and end at 0x450; total 139. DOCUMENT-SUPPORTED.
- Repo: `device.rs:920-926` comment.
- Impact: none on dispatch (all 48 named fills verified correct); it misleads the follow-up device work (plan G1's device side, repo-surface 5 row 1).
- Proposed fix: correct the comment; add the level-boundary test T5.

### D5 - list.rs older-layout comment (140 slots, level 6 adds 13) is not header-derivable (LOW; record only)

- Derived: 2026 list = 150 slots; levels add 6,1,1,11,3,17,1,3; levels 1-6 give 146, and the older layout under the derived rule is 144 at that boundary. DOCUMENT-SUPPORTED.
- Repo: `list.rs:3785-3788` comment says 140 slots with level 6 adding 13.
- Impact: none on dispatch; all older fills are consistent with the transform. The 140 is only explainable as a 2020-era level-6 interface that lacks four methods the 2026 header adds late in level 6; that is INFERRED and must be verified from a 2020-era header or a title call capture.
- Proposed fix: relabel the comment as a 2020-era inference and put the derived 2026 counts beside it; no code change.

### D6 - queue.rs older-layout comment (26 queue methods, 12 as on PC) is inconsistent (LOW; record only)

- Derived: 2026 queue = 30 queue methods; minus the two markers = 28; the public PC queue has 10 methods (0x40-0x88), not 12. DOCUMENT-SUPPORTED / INFERRED.
- Repo: `queue.rs:1796-1798` comment.
- Impact: none on dispatch; all older fills consistent with the transform. 26 is plausible only if the 2020-era runtime also lacks two later tail methods (EnableLiveDebuggingX/WaitX).
- Proposed fix: relabel and record the derived value; add test T2.

### D7 - Small-object table comments undercount console methods (LOW; record only)

- `descriptor.rs:2621` says the heap level adds 3; derived 4 (0x40 GetDesc, 0x48/0x50 descriptor-handle starts, 0x58 GetSamplerBorderColorTableX).
- `resource.rs:5324` says the heap level adds 1; derived 3 (0x40 GetDesc, 0x48 GetProtectedResourceSession, 0x50 GetGpuAddressX).
- `resource.rs:5335-5336` says the resource level adds 10 (7 PC + 3 console); derived 12 (the same 7 + 3 Xbox at 0x78-0x88 + GetProtectedResourceSession 0x90 + GetDesc1 0x98).
- `pipeline.rs:1239` says the pipeline level adds 3; derived 6 (0x40 GetCachedBlob, 0x48 GetGraphicsDesc, 0x50 GetComputeDesc, 0x58 GetInformationX, 0x60 SetOptionX, 0x68 PatchShadersX).
- Impact: none; every console_slots count is right and every filled slot is at the derived offset.
- Proposed fix: correct the four comments; no test change needed.

### D8 - ResourceBarrier returns 32 bits, console returns a 64-bit action mask (MEDIUM / UNKNOWN use)

- Derived: on the console, list slot 0xd0 ResourceBarrier returns a barrier-action enum whose underlying type is 64 bits; its values use bits 0-47 (e.g. WAIT_FOR_DISPLAY = 0x1000_0000_0000, WAIT_FOR_RESOURCE = 0x2000_0000_0000, and decompress actions at 0x0000_0100_0000_0000..0x0020_0000_0000). DOCUMENT-SUPPORTED.
- Repo: `list.rs:1044-1045 barrier(...) -> u32`, returning 0 at `list.rs:1194`; `list/thin.rs:790` the same.
- Mismatch: a 32-bit return leaves the upper half of the return register undefined when the title reads the full 64-bit mask; garbage high bits can read as spurious decompress/wait actions. Whether the title reads the value is UNKNOWN (no saved log shows the related FlushPipelineX slot being called).
- Proposed minimal fix (separate commit, same-stage run): return u64 = 0 from both barrier functions (zero-extending is the strict fix); add a test that transmutes the slot as `extern "system" fn(This, u32, *const Barrier) -> u64` and asserts 0.

## 5. E: document support

| Claim | E: support |
|---|---|
| Headers are the ABI authority; every parameter/field/enum/size and D3D12.X method order can be settled by them | main doc 3.1 (lines 267-273), TL;DR item 3 (line 27) |
| D3D12.X header work is the highest-return item; calibrate tables/constants from d3d12_xs.h | main doc TL;DR item 6 (36-40), 4.A12 (379-383) |
| Interface version and Device9/10/11 layout differences to be calibrated | main doc 4.E5 (498); repo-surface 3.10 (604-622) |
| Which victory-gpu items are inferred/shortcut and what the header can settle (queue/list tables, descriptor heap, root flags, interface version) | repo-surface 3.10 rows (604-625), 5 rows 1/4/5/6 (719-724), 6 rows (768-771) |
| d3d12_xs.h is the authoritative declaration for D3D12.X ABI | prior-work 7.5 item 3 (689-691) |
| Header method order may differ from the title's older GDK under conditional compilation; a table change on header evidence alone needs a title capture | main doc 3.1 risk paragraph (273); plan 5.6; repo-surface 5 risk column |
| NDA boundary: only independently derived constants/layouts/test vectors in the repo, method noted | main doc TL;DR item 7 (line 41); public-gdk 6 mode A (162-167), 5.2 license row 2.1(a)(b) (113-114) |

## 6. Deterministic tests to lock the facts (GDK-free, literal values only)

T1 (queue newer): extend `queue.rs::queue_tables_cover_every_console_slot` (queue.rs:1897) to name all 18 filled newer slots (the current list names 12) and add the derived 38-name table as test-only data; assert each named slot name/offset; assert the 15 unanswered slots are the documented ones (a compile-time name table plus a call-through check that they return E_NOTIMPL, as the test already does for 0x120/0x128); assert Signal is 0x80, InsertGpuMarker 0x70 and InsertTimingMarker 0x78 are unanswered on the newer table.

T2 (queue older): new test `older_queue_layout_is_the_newer_layout_minus_two_gpu_markers`: for each of the 18 older fills assert `newer_slot(old)` equals the derived new slot, that the map is `+2 for old >= 14`, and that the older table answers Signal at 0x70 and Wait at 0x78 while the newer table does not.

T3 (list newer): extend `list.rs::newer_list_slots_are_where_the_console_puts_them` (list.rs:3929) — add the derived 150-name test-only table and compare every named slot; add the object methods at 0x18/0x20/0x30; assert ExecuteIndirect 0x1e8, CopyMemoryToMemoryX 0x1f0, Barrier 0x490, AllocateFromCommandAllocatorX 0x4a0 and the level boundaries from 2.5.

T4 (list older): new test `older_list_layout_is_the_newer_layout_minus_two_gpu_markers`: assert `+2 for old >= 59`, ExecuteIndirect 0x1d8 (older) -> 0x1e8 (newer), and that the three NEWER_METHODS offsets (0x470/0x490/0x4a0) are absolute newer offsets.

T5 (device levels): new test `device_levels_are_where_the_console_splits_them` with the table from 2.7 (first slot/offset, added count, total for levels 1-11), plus: console_slots::DEVICE == 139, base 0x38-0x290 (76 methods), last offset 0x450; this also makes D4's comment checkable.

T6 (descriptor constants): new test `descriptor_increment_is_the_console_descriptor_storage` asserting kinds 0-3 = 32/16/112/128 (kind 4 = 16 after D2; until then assert the current values and link D1/D2) and kind >= 5 -> 0; update `single_range_dispatch_preserves_complete_descriptor_bytes` and `heaps_hold_count_descriptors_from_their_start`; add a two-descriptor RTV heap test that a record written at handle and at handle+112 is found with the right resource (this is the test that fails if the increment and the record stride disagree).

T7 (root flags): replace the `root.rs:314` freeze with a derived-bits test: CONSOLE_FLAGS covers 0x0300_0000; serialize a desc with each of 0x0100_0000, 0x0200_0000, 0x0300_0000 and assert the host receives them cleared; serialize with public flag 0x800 and assert it survives.

T8 (device version): a test asserting `CHECKED_VERSION == (2 << 16) | 4` and naming the derivation (D3D12_SDK_VERSION from the GDK 2026.10 header, create-device parameter Version field).

All tests carry literal values (no GDK path, no header text) and run in CI on a bare runner, matching AGENTS.md and plan G1a criterion 3.

## 7. Open questions

O1. Write the persistent parser and derived JSON (plan G1a criterion 2) and record its path; this round's values are reproducible from 1.2 but the byte-identical JSON diff is still owed.
O2. Is the title's RTV stride the returned increment (self-consistent) or a baked 112 (D1 becomes a live defect)? Needs a call capture or a run with the RTV increment changed and a comparison; D1 is the first candidate for that experiment.
O3. Does the title use heap type 4 (D2) or the ResourceBarrier return value (D8)? No saved log evidence; add one-time logging or a call capture.
O4. The 2020-era older layout: obtain the 2020-era header (or a title call capture) to verify D5/D6's totals; do not change older offsets on 2026 evidence.
O5. Header/version drift: local header is 10.0.26100.9661, title runtime stub is 26100.7901 (device.rs NEWER_LAYOUT_BUILD). Filled slots agree; slots above the title's level are unverified for the title.
O6. Do FORCE_MEMORY_BASED_ABI / RAYTRACING (bit 24) imply shader/root-signature lowering that the translator currently ignores? Shader-side question; bit 25 (FORCE_COMPUTE_2_SPILL_AREA) likewise.
O7. The queue/list table headroom (46/160 vs 38/150) is deliberate and must stay; a future console level may fill it. The missing-slot stub returns a 32-bit E_NOTIMPL for methods that return UINT/pointer (0x2e8/0x2f0 today): widen or special-case only if a call is ever observed.

---

Round artefacts: this file only. Header read at the path/hash in 1.1; no E: writes, no C:\work\victory-test writes, no builds, no title runs, no commits.
