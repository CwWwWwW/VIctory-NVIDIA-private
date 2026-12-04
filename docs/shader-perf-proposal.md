# Shader / 图形管线性能：已尝试优化的完整提案报告（按潜力排序）

修订：HEAD e844e4f（分支 feat/pc-native-memory，owner fork，镜像 98c1a71）。范围：本目标（shader 翻译/管线）+ 之前 A–F 轮内存/帧管线审计中与性能相关的结论。所有数字标注来源轮次或测量方式。未测出的收益一律标 unverified，不与已验证的生成代码收益混写。

---

## 0. 一页结论（按潜力排序）

| 排名 | 方向 | 已观察到的量级 | 当前状态 | 预期可挖空间 | 风险 |
|---|---|---|---|---|---|
| P1 | 每帧 CPU 准备/提交路径（card term、setup/declarations、lists、heaps、refresh、copy back） | 单帧合计 60–100 ms 量级；card term 44–63 ms；declarations 15.8–18.6 ms 已证不可并行 | 常规招数已试完，多数为负或无效 | 20–30% 级帧率（若结构性改造成功） | 高：架构级、涉及正确性/同步 |
| P2 | 内存/复制路径的增量维护（脏页/失效跟踪、视图复用） | refresh copies 12–16 ms + copy back 7–8 ms + heaps 13–16 ms | 只做过粗粒度尝试（+18% 成本被拒） | 10% 级 | 中高：D3D12 内存语义 |
| P3 | GPU 真瓶颈时刻的 shader 控制流（wave64 重收敛/guard 物化） | 8 个程序 = 全部 emitted IR 的 11.55%，膨胀 8.98× | 已定位、未实现（高风险） | GPU-bound 时段局部 10%+，平均帧不确定 | 高：控制流重构、语义敏感 |
| P4 | Shader IR 清理（已实现） | legacy-mul −3.31%、HOIST −3.83%，合计约 −7% emitted IR | 已实现+测试，默认关闭/opt-in | 再加几个百分点静态减少 | 低（已有证据） |
| P5 | 启动期/首用卡顿、管线预热 | 首用等待已从 264–402 ms/帧降到约 0；98.5% PSO 工作在进世界前 | 基本完成；剩持久化冻结 C1 | 对平均 FPS 约 0，对体感/加载有值 | 低 |
| P6 | 测量基础设施 | 8+8 配对 MDE 约 15–20%，6+6 更弱；OOM/removal 类打断 | 已在用，仍有环境问题 | 不直接产生帧率，但决定能否证明 | — |

一句话：已完成的 shader IR 优化是“确定但小”（0–3% 预期，大概率测不出）；真正的大头在 P1/P2，P3 是唯一“大块 GPU 工作”线索但证据链未闭合。

---

## 1. 测量方法与可信度

- 帧时间：victory_gpu::frame_times 每秒一行（1 s 窗口，重场景 n=7–8；p95/p99 接近小样本最大值）。
- fps 行：host: X fps, Y ms/frame (… preparing: copies …, textures …; … on the GPU; … copying back …)，其中 5 s 行的数值块其实是 1 s 块；read-stat/send-census 行有约 5 倍除数陷阱（5 s 和 ÷ 1 s 帧数），relay 行没有。
- GPU 绑定指示：the card's clock per frame: nothing of ours queued X ms (the card about Y% busy)——实测卡 57–84% busy、idle-behind-us 10–20 ms/帧。on the GPU 是等待之和，不是 GPU-bound 证据。
- MDE：banded 120 s 约 2 倍；8+8 配对约 15–20% 可分辨；6+6 更弱。任何 <15% 的帧率结论都不可信，只能标 unverified。
- 设备移除类（0x887A0006，failure_lines=2）是 OPEN、窗口相关（约 16.5% 的保存运行），该臂作废、不得归因。
- shader 变体 A/B 需要：两变体独立缓存 + --preload 预热变体管线库 + 严格 warm gate（last cache line hits≥2000/misses=0、库已加载、early≈2051、本臂新增 shader 文件=0、world reached、failure_lines=0），然后 6+6 banded。协议与代码在 C:\work\victory-test\ab*-protocol.ps1、run-perf.ps1。
- 环境问题：标题进程峰值约 11.2 GB 私有内存（16 GB 机器），多次出现 memory allocation of 4194304 bytes failed 的 OOM 退出；多次 A/B 因此无效。owner 侧系统也曾崩溃/重启。

---

## 2. P1 —— 每帧 CPU 准备/提交路径（潜力最大，20–30% 级）

### 2.1 已测到的构成（A–F 轮）
- card term 44–63 ms/帧：最大单块。其中 20–45 ms 判为不可约，setup 16–29 ms。
- declarations 15.8–18.6 ms/帧：已证明不可并行化（P1 并行声明填充实测 −2% 声明数，随后回退）。
- lists 步骤 17–37 ms/帧（约 10k ranges，其中约 90% 实际不复制但被廉价过滤；refresh 约 10–12 ms）。
- heaps 13–16 ms，refresh copies 12–16 ms，textures 1–7 ms，copy back 7–8 ms。
- 卡侧：大型 GPU 工作是标题翻译后的 shader（约 23–145 ms/帧，见 P3）。
- present gate 是生产者背压而不是可调的帧杠杆；queue lock 不是帧杠杆。

### 2.2 已尝试并排除的具体机制（负结果，带数字）

| 机制 | 观察 | 结论 |
|---|---|---|
| Direct VRAM-resident reads | 7,438 ms/帧 | 灾难，拒绝 |
| 平台映射内存（mapped） | 505–515 ms/帧 | 灾难，拒绝 |
| 混合 V1′ 方案 | 291 s 加载 | 拒绝 |
| send span batching | take 不变 | 无收益 |
| VICTORY_DUE_INDEX | waits −34…−77%，但帧不变好 | waits 不是帧瓶颈 |
| VICTORY_SEND_BARRIER | 未确认收益 | 未采纳 |
| VICTORY_SCRATCH_KEEP_IN_FLIGHT | 6/6 干净但窗口未观测到收益 | 未证明 |
| VICTORY_HEAP_SYNC_BUFFERS | 无移除收益，+18% 帧成本 | 拒绝 |
| VICTORY_SUBMIT_FRAMES=2 | present wait→0，但帧 −5.3% 混合 | 保持 1 |
| VICTORY_SLOT_EVICT | 已是 launcher 默认 1，效果可忽略 | 无杠杆 |
| present 门控 / queue lock | 背压/锁竞争不是瓶颈 | 非杠杆 |
| 并行声明填充 P1 | 声明数 −2% | 回退 |

### 2.3 还没试过的结构性路径（提案）
1. 增量式 ranges/清单维护：当前每帧扫描约 10k ranges；改成“上一帧提交内容 + 差异”增量更新，或按活跃集合懒更新。需先量化 10k 里真变化比例与扫描本身成本（lists 17–37 ms 中过滤占比）。
2. 声明（declarations）缓存/惰性化：15.8–18.6 ms 不可并行，但可能可以缓存已算好的声明、按 pipeline/描述符哈希复用，或把“只为签名而算”的部分挪到 pipeline 创建时（已大量前置，需找剩余每帧部分）。
3. card term 的批次/合并：把多个提交的“卡侧块”合并（之前 send span batching 只指 send 侧，无收益；需看 card term 内部到底是什么：命令填充？GPU 时间？）。
4. 更激进的 CPU/GPU 重叠：把准备路径拆成“必须同步”与“可延后一帧”，做双缓冲提交（注意 present 反压，不能加延迟）。
5. 减少每帧全量扫描的分配/内存写：heaps 13–16 ms 与 refresh copies 12–16 ms 可能来自大块 memset/copy，需用计数器确认。

### 2.4 需要的测量（先做）
一次当前 build 的诊断跑，逐秒读取 preparing/copies/textures/on the GPU/copy back 与 card clock 行，确认：①卡 idle 是否仍大；②card term 是否仍 44–63 ms；③declarations/ranges/heaps 的当前值。然后选 1 个 section 做 A/B 变体（例如增量 ranges）——每次只改一条路径，避免被其他噪声淹没。

---

## 3. P2 —— 内存/复制路径的增量维护（10% 级）

### 3.1 现状证据
- refresh copies 12–16 ms/帧 + copy back 7–8 ms + heaps 13–16 ms ≈ 30–40 ms/帧。
- 之前只做过“粗粒度”尝试：HEAP_SYNC_BUFFERS 增加成本被拒；SLOT_EVICT 已是默认；scratch 保留未证明。
- 关键观察：少做可能赢，多做一定输（+18% 成本证明）。

### 3.2 可挖方向
1. 脏页/失效跟踪：把每帧全量 refresh 改成“只复制上一帧被 GPU/标题写过的区域”。需要写入跟踪（D3D12 层的 hazard/屏障信息或页表/清单）。
2. 已映射视图复用：copy back 7–8 ms 可能源于每帧重建视图；复用持久视图可省。
3. heaps 的按需同步：只同步本帧会被 GPU 读的 heap 页。
4. copy back 的批处理/异步化：与 present 重叠（注意不能增加可见延迟）。

### 3.3 风险与测量
D3D12 内存语义（可见性/同步）出错会产生随机花屏/崩溃，必须小步+回退开关+长时间窗口；需要 GPU 侧一致性测试（已有 oracle/compat 测试可扩展）。

---

## 4. P3 —— GPU 真瓶颈时刻的 shader 控制流（wave64 重收敛，局部 10%+）

### 4.1 已定位的证据
- 1,970 个程序中，8 个 wave64 compute 程序 = 1,139,422 IR = 全部 emitted IR 的 11.55%，相对 console IR 膨胀 8.98×。
- 原因：逐 VGPR 的 guarded 写 = 每个写一个 select + 布尔物化；guard_select=68,368 只是 select 标签，实际 guard/condition IR 是其 3–10 倍（重度 CS 的 i1 物化占 28.9% emitted IR）。
- 之前审计还发现：v_movreld_b32 的程序（如 4edee813，284 条 console 指令）产生 959 个 select，约占该 shader emitted IR 的 50%（24 条 movreld × 每条约 40 select）。
- 并行审计结论：控制流重构（真重收敛/branchy 写）是唯一“大块”可省，但属高风险架构改动；任务规则要求先原型+证据。

### 4.2 为什么还没有做
- 未证明这些程序每帧热（需要 VICTORY_CARD_METER_PIPELINES=1 的 per-pipeline GPU 归属，或 GPU 端 timing）。
- 改动需要改 lowering 的控制流/掩码生成方式，超出“小改动”边界；错误会导致所有 shader 的语义风险。

### 4.3 最小原型路径（若要做）
1. 先用 per-pipeline meter + 一个重场景跑，找出每帧 GPU 时间 top-N pipeline，确认 wave64 CS / movreld 是否在列。
2. 选一个具体形态做原型：例如 movreld 的 select 链改为“仅在 live VGPR 范围生成”（需要 liveness 分析），或对已知全掩码的 guarded 写直接写（如果 mask 可静态证明）。
3. 原型必须带“生成码等价性测试 + 随机差分 + 全套件”，并用 banded A/B 与 card meter 双证据。

---

## 5. P4 —— Shader IR 清理（已实现，静态收益确定、帧率预期 0–3%）

### 5.1 legacy-multiply fast form（默认关，VICTORY_LEGACY_MUL_FAST=1）
- 代码：crates/victory-shader/src/emit/lower.rs，Lower::legacy_mul（约 L4266）、legacy_mul_fast_any()（约 L898）；v_mad_legacy_f32 也走这里（约 L9440）。
- 逻辑：console 的 legacy 乘法要处理 0 × (inf/NaN) → 0。PC 形式默认发 mul + 2×fcmp + or + select；fast form 在能证明不会出现“0×非有限”时（同一 SSA 值、两侧 bounded、或至少一侧为非零有限常量）直接返回 mul，其余 site 保持普通 PC 形式（RDNA 辅助函数不动）。
- 结果：emitted IR 7,818,296 → 7,559,276（−259,020 / −3.31%），select −142,330、arith −116,661；1,970/1,970 程序仍翻译。
- 正确性：NVIDIA 实机差分测试（6 类 legacy 程序 × 100 数值，开/关执行结果按“零符号可不同”等价）通过；全 shader 套件绿。
- 状态：默认关（无帧证据前不默认开）。

### 5.2 HOIST 跨块 CSE（opt-in VICTORY_SHADER_OPT=959）
- 代码：crates/victory-shader/src/emit/bitcode/opt.rs：HOIST=512（L86）、MODULE 掩码（L89）、DEFAULT（L95）、common_dominator（L160）、operands_ready_at（L1623）、try_hoist（L1641）、接入 merge（L1688）、can_hoist（L2395），以及生产调用 emit/shader.rs:626。
- 逻辑：REUSE 发现某个纯指令的 key 已在非支配块算过时，把先前指令移动到两者的最近公共支配块（Tree::idom），当前副本复用该值；限制为纯/非陷阱指令、操作数在支配块可用、不改变任何代数语义；def_block 含 phi；can_hoist(guaranteed=false) 走投机安全白名单/越界检查；浮点除法不算陷阱。
- 修掉的 bug：此前 pass 被 MODULE 掩码挡掉，生产翻译里从未运行（“0 次移动”是假象）；def_block 漏 phi；guaranteed=true 绕过投机白名单；浮点除被误当陷阱。
- 结果：确定性命中语料 7,818,108 → 7,519,017 emitted IR（−299,091 / −3.83%）；blocks 不变；arith −183,150、select −40,515、math_call −37,471、bitcast −32,333、cast −4,509、guard_select −1,248、gep −421、phi −478、extract −214；1,235/1,970 程序 emitted 码实际变化。
- 代价：翻译 CPU 54.5 s → 61.9 s（+13.6%，冷翻译一次代价，非帧成本）。
- 正确性：定向测试（菱形、循环头 phi、浮点除、整数除法负向、掩码回归）+ 随机差分 + 全套件 526/0/9。

### 5.3 浮点除法 LICM 修复（默认生效）
- 代码：opt.rs can_hoist（L2395）：只有整数除法会因除零陷阱，浮点除法/取余不陷阱。
- 结果：默认翻译中 190 个程序 emitted 码变化（把浮点倒数/除法提出循环）；语义安全，但帧效果未测。

### 5.4 已评估但排名低/拒绝的 IR 机会

| 机会 | 证据 | 结论 |
|---|---|---|
| WIDE loads（opt bit 64，默认关） | −91,870 IR（−0.93%，buffer_load −40%）；RX 7900 XTX 上实测无 GPU 收益 | 不默认开 |
| SDWA 零扩展折叠 | 语料只有 1,006 条 SDWA-dst、0 个目标模式 | 上限约 3k IR，不值得 |
| max/min 的精确 −0 修复 | 24,921+5,503 个无常量 site；更优形式只到 6→5 IR，且 min 不成立 | 上限约 25k IR，不值得 |
| BFE 有符号常量两移位形式 | 上限约 10–20k IR | 不值得 |
| 跨块 cache 的 i1 布尔物化 | 43k IR 程序里只有 12 个重复 i1 布尔 | 不是杠杆 |
| clean-up pass 增删 | 每个 pass 都改变输出；clean-up 本身已值 −40.9% IR | 无死 pass，不加 |

### 5.5 还能做的低风险余地
1. 两者合并的确定性测量（预计约 −7% emitted IR），以及合并后的套件/差分测试。
2. 若机器稳定，做 A/B 后再决定是否默认开任何一项（当前证据不支持默认开）。
3. 检查 v_movreld 之外的 select 大来源，找低风险窄化（例如常量 mask 的 cndmask 是否还能折叠）。

---

## 6. P5 —— 启动期/管线（平均帧率影响约 0，体感/加载有值）

- 管线创建：8 worker、单一 library::pipeline() 漏斗；约 98.5% 的 PSO 工作（1,992/2,021）在进世界前约 3 s 内完成，约 86 s 前；worker CPU 4–4.4 s，loads 约 1 ms、compiles 约 7 ms；prefetch describe 1.5 s；总线程时间约 10–13 s/运行。
- 首用等待：诊断跑中 17–19/20–22 个窗口为 0.0 ms/帧；最大 375 ms/帧（12 帧）来自压力门控的延迟编译（9 次 put-off），非编译吞吐。发货二进制无该行，稳态约 0 为推断。
- 缓存的真实损耗：库保存被 180 s/600 s 压力门控 + force-kill 跳过，每次运行重建 337–398 个 PSO（17–20%）；C1（持久化冻结）预期把 337–398 次编译移到加载期，对平均帧率约 0；库会长到约 143–148 MB、磁盘 +24–29 MB；属 opt-in 运营项。
- 其他：static sampler 管线故意不入库；C2 prefetch cap / C3 压力下保存 / C5 root-sig / C6 重复创建均无证据支持（拒绝）。

---

## 7. P6 —— 测量基础设施（决定能否证明）

已做：run-perf.ps1 扩展（-Preload/-CacheDir/-WarmGate，记录 cache hits/misses、库加载/保存字节、early 数、made/loaded、card busy/idle、world 标记、per-arm shader 文件增量、warm_gate 与 invalid_reasons）；协议：seed 只复制翻译无关的 known/early/slow 文件（绝不复制 host-pipelines.bin）；每变体一次 victory play --preload 用 play 的完整 KEYED 环境保存变体库；严格 gate 后才 6+6；banded 统计用 perf-stats.ps1/arm-compare.ps1，不用 run-perf 的整轮 median。已修：world 观察者漏判时用 layer 的 world 行兜底；pipelines-loaded 阈值 900（used-only preload 合法值约 995）。仍缺：机器在标题峰值的内存余量（OOM 类打断）；理想情况是 quiet machine + 更长窗口 + 每臂独立 gate 记录。

---

## 8. 建议的下一步（给 owner 决策）

1. 若目标是“较大帧率提升”：先做一次当前 build 的帧内分解诊断（1 次跑），确认 P1 的 card term/setup/declarations/lists/heaps 现值；然后选一条路径做小原型（推荐增量 ranges 或声明缓存），用 banded A/B 验证。这是唯一有 20%+ 潜力的方向，但属于新的架构级工作线，应单独立项（当前任务边界禁止重开内存/管线架构）。
2. 若目标是“把已做的 shader 优化落地”：在机器稳定时先跑 6+6（legacy 或 HOIST），拿到有/无结论；按当前 MDE，预期最可能是“无显著差异”，那就把它们作为 opt-in 保留，不默认开。
3. 若目标是“shader 侧的大收益”：需要先证明 8 个 wave64 程序每帧热，再做控制流原型（P3），否则只是静态数字。
4. 不建议：继续在 IR 清理里找百分点级静态收益（P4 天花板约 7% IR，帧率预期 0–3%）；也不建议重复已判负的内存机制（Direct/Mapped/SUBMIT_FRAMES/HEAP_SYNC 等）。

---

## 9. 证据索引

- 实现记录（含每轮分类与失败证据）：docs/shader-perf-optimization.md §1–§6
- 上一目标的两份报告：docs/gdkx-completion-report.md、docs/shader-pipeline-perf-report.md
- shader 语料锚与 census：C:\work\victory-test\stage0-*.txt、census-*.tsv、hoist2-*.txt
- A/B 协议脚本：C:\work\victory-test\ab5-protocol.ps1、ab7-protocol.ps1、ab8-protocol.ps1、run-perf.ps1、perf-stats.ps1、arm-compare.ps1
- 关键测量口径与 cache/key 详情：docs/gdkx-shader-perf.md §2/§11/§12
---

## 10. 修正（2026-12-04，Phase A 审计）：P3 的 11.55% / 8.98× 是过期工件

本报告 §0/§4 的“8 个 wave64 compute 程序 = 11.55% emitted IR、8.98× 膨胀”来自 2026-12-01 保存的旧翻译 `.dxil` 工件，不是当前 HEAD 的翻译器。Phase A 的 shader-lowering 审计用同一 release 二进制重新翻译后得到：同样 8 个程序在 HEAD 是 289,142 IR = 3.70%、聚合 2.20×；HEAD 的 wave64 程序整体 2.28×（低于 wave32 的 2.32×），guard_select 仅 0.87% IR；v_movreld 的 `4edee813` 仍然真实（959/1,929 selects，单程序可约 −34% IR），但语料总量 <0.05%。因此 P3 不应按“11.55% 可省”开工作线；任何 emitted-code 统计必须重新翻译或使用 `census-base447.tsv` 家族，不要引用 `shaders-r2\*.dxil` 旧工件。详见 `docs/perf-audit-phase-a.md` A.12。
