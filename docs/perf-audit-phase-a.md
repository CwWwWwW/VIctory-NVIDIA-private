# Phase A — 当前基线与瓶颈清单（进行中，append-only）

本目标：对 VIctory-NVIDIA 做深度性能审计与证据驱动优化（CPU 关键路径 / shader 控制流 / 内存复制 / 测量基础设施）。
本文件按 Phase A 要求记录：仓库与分支审计、计时定义、历史发现到当前实现的映射、以及排序后的瓶颈清单。
每条结论标注：SOURCE-CONFIRMED（file:line）/ EXPERIMENTALLY-VERIFIED / DOCUMENT-SUPPORTED / INFERRED / UNKNOWN。

---

## A.1 仓库与分支审计（2026-12-04，round 7）

- 工作树：C:\work\victory，分支 feat/pc-native-memory，HEAD **d76c3b0**（干净）。已发布镜像 private/feat/pc-native-memory = acbb206。
- 与远端：main 829188e 是 HEAD 的祖先（ahead 758）；userfork/feat/gpu-memory-copy-bridges（56dd8d8）与 userfork/feat/pc-native-memory 也都是 HEAD 祖先，即 copy-bridge 那条工作线**已经并入当前历史**。
- 与 private refs：private/feat/copy-bridge-elimination（32b0748）、private/feat/gpu-memory-separation（4fb7197）与 HEAD **没有 merge base**（历史不同源，可能是不同 fork/重写历史）。因此不能按 git 祖先关系合并，只能按内容对比。它们相对 HEAD 的 diff 为 396 files changed, +13,466 / −189,786（差异巨大，方向相反：private refs 更“小”）。
- private refs 含当前树没有（或版本不同）的关键内容：crates/victory-gpu/src/memory.rs、docs/copy-bridges.md、docs/memory-separation.md、docs/memory-separation-window-budget.md、docs/windows-memory.md。内容审计由只读 subagent branch-bridge（task-92）进行，结论待回收。
- 当前树已含的文档（大小）：docs/copy-bridges.md 17KB、memory-separation.md 10KB、memory-separation-window-budget.md 6KB、windows-memory.md 8KB、unified-memory-audit.md 65KB、pc-native-memory.md 728KB、pc-native-memory-handoff.md 540KB、perf-goal.md 169KB、findings.md 25KB、research/heavy-world-pass.md、research/final-ab-plan.md、research/descriptor-heap-audit.md、research/direct-class-review.md 等。
- 代码规模（说明为何必须并行审计）：victory-gpu 单个 host.rs 915KB、shadow.rs 615KB、draw.rs 412KB、resource.rs 312KB、indirect.rs 250KB、list.rs 183KB、texture.rs 175KB、inplace.rs 175KB、queue.rs 93KB、memory.rs 78KB 等；victory-shader 3 万+ 行。

## A.2 计时定义（SOURCE-CONFIRMED，crates/victory-gpu/src/host.rs）

帧率报告行：**每 5 s 打印一次**（host.rs:15874-15875 的 5 s 门），但行内数值来自**最近约 1 s** 的窗口（1 s 门在 host.rs:15686-15689 计算并 swap 计数器；其余 4/5 样本被丢弃、不做平均）。`fps = frames/elapsed`，`ms = elapsed*1000/frames`，frames = 该 1 s 内 present 次数。**ms/frame 是 present-to-present 间隔（含我们提交线程的工作和卡空闲），不是 GPU 执行时间**。独立的 1 s 行是 `frame times:` 和 card clock 行。

| 报告字段 | 来源计数器 | 定义（源码） |
|---|---|---|
| `preparing: copies X ms Y MB` | PREPARING[0]/[1] | 标题内存拷贝的 CPU 微秒/字节（host.rs:1703-1708 定义，13156/13157、14084/14085 累加） |
| `textures X ms Y MB` | PREPARING[2]/[3] | 纹理 refresh 的 CPU 微秒/哈希字节（host.rs:13148/13149） |
| `X on the GPU` | SUBMISSION_US[1] | **等待 GPU 的微秒/帧**（不是 GPU 执行时间；host.rs:1590-1593 注释明确） |
| `X copying back Y MB` | COPY_BACK[0]/[1] | 提交之后：比较并拷回 shader 写过的 range 的微秒/差异字节（host.rs:1596-1599，9279/9957 等） |
| `cpu`（preparing 总数） | SUBMISSION_US[0] | 提交在 CPU 上准备的时间（标题内存拷贝、纹理 detiling 等），不含等待 GPU（host.rs:1590-1593、10415/10511/10598） |
| `the card's clock per frame` | CARD_CLOCK_US[0..2] | 卡“没有任何我们的任务排队”的空闲 ms（0）、“其中提交线程正在工作”的空闲 ms（1，card idle behind us）、提交线程等待卡的 ms（2）；busy% = 100*(1-idle/ms)（host.rs:1601-1609、1691-1701） |
| `frame times: N frames, median …, p95 …, p99 …` | Meter::intervals | 每 1 s 窗口的 present 间隔分布，N=该窗口 present 次数（重场景约 7–8），p95/p99 接近小样本最大值（host.rs:15479-15500） |
| 5 s 行其它数字块 | 各种计数器 | 若干 per-second/5-second 计数器除以 frames，注意 read-stat/send-census 的 ~5 倍除数陷阱（历史审计） |
| `waiting for pipelines`, `dropped`, `making`, `indirect` | pipeline/list 计数器 | “waiting for pipelines”仅诊断构建；发货构建没有该行（历史记录） |

**关键含义**：要判断 GPU 是否瓶颈，看 card clock 行（busy%）与“card idle behind us”，不要看 `on the GPU`（等待之和）。CPU 优化只可能回收“card idle behind us”那部分暴露（A-F 记录 10–20 ms/帧），不能超过 GPU 自己 60–70% 的占用上限。

## A.3 历史数字到当前实现的映射（DOCUMENT-SUPPORTED，待逐条源码验证）

历史（A–F 轮，commit 2605d7d 轮 47 等）：card term 44–63 ms（20–45 不可约，setup 16–29，declarations 15.8–18.6 已证不可并行）；lists 17–37 ms（最重样本 46.9 ms：20.2 ms 花在 44 次 flush、8,795 ranges，其中 8,161 已知不复制，4,130 在多线程上）；heaps 13–16 ms；refresh copies 12–16 ms；textures 1–7 ms；copy back 7–8 ms；卡 57–84% busy、idle-behind-us 10–20 ms/帧。

待验证（subagent B/D 正在进行）：这些阶段在 HEAD 的代码位置、是否仍按同样方式计时、range flush 是否每个 range 重新计算、declaration 是否有可缓存的稳定部分、copy-back 是否每帧重建视图/metadata。

## A.4 已启动的并行审计（任务板 task-92…task-96）

| 任务 | 主题 | 交付 |
|---|---|---|
| task-92 / branch-bridge | 分支、copy-bridge 与 gpu-memory-separation 内容审计 | 实现差异报告、已完成/剩余优化清单、测量数字映射 |
| task-93 / cpu-path | CPU 关键路径计时定义与重复工作 | 计时定义表、重复工作候选（ranges/declarations/heaps）、低开销诊断配方 |
| task-94 / shader-lowering | v_movreld/guard/select 与 wave64 | 最小原型候选表、正确性论证、GPU 热度测量方案 |
| task-95 / memory-copy | 内存/复制/refresh 路径 | copy 成本分解、可省工作的单资源类别原型、负结果清单 |
| task-96 / bench-audit | 测量基础设施 | 计时/计数器清单、无效跑判定、单次低开销诊断命令 |

## A.5 本机当前条件（UNKNOWN 风险）

- 2026-12-04 20:47：空闲物理内存仅约 1.7 GB（无标题进程时）；历史标题进程峰值约 11.2 GB 私有内存（16 GB 机器）。在内存余量不足时跑标题诊断有 OOM 风险（历史上多次出现 memory allocation of 4194304 bytes failed）。
- 因此 Phase A 的“低开销诊断”需要先确认可用内存（或重启/关闭占内存应用），再按 subagent E 的配方执行一次；任何 OOM/device-removal/未进世界的跑都列为 invalid。

## A.6 下一步

1. 回收 task-92…96 的报告，合并为 A.3 的逐条源码映射与排序后的瓶颈清单（含风险/验证成本）。
2. 按 bench-audit 的配方，在内存条件允许时跑一次低开销诊断，确认当前 card idle behind us、各 PREPARING/COPY_BACK 值的现状。
3. 从 CPU 低风险 reuse（ranges/declarations）中选 1 个做 Phase B 原型；shader 侧先用 per-pipeline card meter 确立热度（Phase C 前置）。
4. 按目标要求为每个原型保留 revert/开关，并单独 A/B。
## A.7 task-92 结论（branch/copy-bridge/memory-separation 审计；只读，已完成）

### A.7.1 ref 拓扑（EXPERIMENTALLY-VERIFIED，本地 git）
- private/feat/copy-bridge-elimination（32b0748）与 private/feat/gpu-memory-separation（4fb7197）**内容完全相同**（tree 都是 da958428…），只是历史不同（16-commit phase 历史 vs 3-commit squash）；两者与 HEAD 无 merge base（历史不同源）。
- 真正的“移植”发生在 userfork/main（63b902fe）→ 主线 829188e 之上的三个内容适配 commit：c9887c4、53094eb、56dd8d8（ps：56dd8d8 是 HEAD 的祖先）；**没有任何 private commit 进入 HEAD 历史**，HEAD 在此基础上另有 755 个后续 commit（2026-11-29→12-04）。
- 符号级核对：private 的机制在 HEAD 全部存活且被扩展（openability、SectionView、place_fallback、NoDirect、HeapClass、title_memory_freeing、defer_gpu_write、PLACED、VICTORY_INPLACE 等）；HEAD 另有 PRIVATE_REGIONS、section_heaps、in_place_let_go_now、release_placed 等后续新增。**没有 private 实现被移植丢失。**

### A.7.2 HEAD 当前默认与已完成工作（DOCUMENT-SUPPORTED，仓库运行记录；代码点 SOURCE-CONFIRMED）
- Direct class **默认开启**（VICTORY_INPLACE=3；inplace.rs:93-99，170d667 于 12-01 打开）。交错 A/B：on 44/48 windows、288/310 MB placed、失败 0；off 0 placed；曾因整 512MB run 尺寸导致 0x887A0005，已用 16MiB heap cap + admission min(2/3 free,15% budget) 修复。
- 稀疏 pre-state / 文件后备 arena **已发货**（shadow.rs:781-790；“shipping: sparse” 打印于 host.rs:16170）；no-mirror class 默认开（1,348 copies/518MB 无 CPU 侧，promoted 2,304/397MB，mirrors 351MB 文件分配，失败 0）。S4.2 删除了 eager dense mirror。
- 窗口网格：默认 4MiB→256KiB（windows 943/5,768MB → 6,179/2,650MB；PC 内 copies 4,750→2,518MB，+20s，失败 0），后续 §50 的 64KiB 已 opt-in。
- Send-cluster Tier-1 经 launcher 默认（play.rs:63）：calls −63…−77%，card part −4…−8ms。
- 负结果（全部 off，不得无新证据重试）：carded Direct 7,438 ms/帧；mapped class 505/515 ms/帧（控件 banded 161.2/408.6）；send-direct V1′ 291s 到世界；send spans take 不变（10.2/10.9→11.0/11.0ms）；heap-sync G1 +18% 且 removal 不降；due-index 降 waits 不降帧；slot-evict 无帧收益；S2 list writer、exact-word differential sends。
- **card term 已在底部**：44.3/54.8/62.9 ms/帧 = send take 29.2/30.1/45.2ms（18.3/21.7/19.8MB）+ recording；take 的 setup 16.4–22.8ms **全部是 declarations**（declare_pre_state 15.8–18.6ms，占 75–95%）；并行声明填充已测无效并回退；GPU busy 57–84%，idle-behind-us 10–20ms/帧。
- 设备移除类 0x887A0006 仍 OPEN；同控重复跑可差 ~2×（identical controls 5.84–10.83 fps），跨主机不能直接比较。

### A.7.3 剩余/未完成（与当前实现对照后）
1. **Composed placement**：整窗口无法 cover 有洞的 page-pool 窗口（1,335 次请求中 959 有洞、250 无 section view、63 分散、0 import/commit/host）；Direct 已放 288–310MB，下一步是多 part 组合放置（direct-class-review §4、design §44）。
2. **把 placement.rs 策略接进分配路径**（目前是 dead code，仅 residency.rs:815 打一行）：用 RTX 5050 Laptop 实测 bus 表（Direct 9.9/2.1 GB/s vs Device 340/108，34–51×）替代尺寸阈值与“永久拒绝”latch（shadow.rs:1875）。
3. **copy-back/landing 与 finer hashes**：landing 线程 20–23.6ms busy + 35ms waiting，copy-back 8.9–19ms，piece 64KiB；需要先做 read-watch class 诊断，再试 4KiB sub-hash（U0/U2/U6）。
4. **Declarations off the submitting thread**：15.8–29.5ms/帧，是最大可减 CPU 项；并行填充失败，需要先做 merge/pending/relay 的顺序证明，再做成可回退 switch。
5. U1 card-steps refusal 收口（未 256 对齐、texture reads、source-distance/step 限制）。
6. U3 单侧 mapped class（VICTORY_WC_BAR/VICTORY_WINDOWS_BAR_MB 存在、off、无 e2e 结果）。
7. 窗口 64KiB + tails 的安静机器测量与窗口身份正确性评审。
8. by-address one-buffer/device-local arena（VICTORY_ARENA_ONE 默认 off）。
9. **文档卫生**：copy-bridges.md / memory-separation.md / memory-separation-window-budget.md 自 56dd8d8（11-29）后未更新，已与 HEAD 相差 755 commit，其中 “switches off by default”、“VICTORY_INPLACE default 0”、“REGION_MOST 512MiB” 等已过时；unified-memory-audit.md 锚定的 tree 32ecacf 在本 clone 不存在。

### A.7.4 对后续 Phase 的影响
- 内存/复制方向的“大机制”大多已试过并多为负（见 A.7.2），剩余机会集中在 composed placement、placement policy 接线、declarations 调度、copy-back/finer hash、card-steps refusal 这 5 项；其中 **declarations** 与 **copy-back/landing** 属 P1/P3，需先有低开销诊断与正确性论证。
- 本机器同一控制臂可差 ~2×，因此任何单臂或短序列结果都不足为证；Phase B/C 的 A/B 必须沿用严格 gate 与 banded 统计，且优先选择“机制清楚、可开关、影响可计数”的改动。
## A.8 task-96（benchmark/measurement 审计）结论与 Phase A 诊断配方

### A.8.1 计时/计数器精确语义（SOURCE-CONFIRMED，host.rs；EXPERIMENTALLY-VERIFIED 用 ab8 日志复核）
- **fps 行：每 5 s 打印、数值是最近 1 s 的单样本**（5 s 门 host.rs:15874-15875；1 s 门 :15686-15689 计算/swap；:15719-15736）。此前“每秒打印”的注释/文档是错的。
- **frame times 行：真 1 s**（:15482-15501，:15692 打印）；N=该秒 present 次数，重场景 n≈7–8 → p95 与 p99 都等于最大值（n≤8 时 p99=max；n≤11 时 p95=max）。
- **card clock 行：1 s**（:1691-1699，:15766 打印）；idle=[0]、behind=[1]（card idle behind us，唯一可靠的 CPU 暴露指标）、stood=[2]；busy%=100*(1-idle/ms)。卡 meter 只计经 card_sent 的直接队列（copy queue/title compute 不计），idle 因唤醒延迟略被低估。
- **on the GPU = SUBMISSION_US[1] = 等待 GPU 的 CPU 时间**（含 relay/async settle），不是 GPU 执行时间；cardmeter 行才是 per-list GPU 时间（默认开、1 s、延迟 1000 ms 读回、ring 满丢对）。
- **preparing = SUBMISSION_US[0]**（started→prepared 减 settle 等待），**包含 copies+textures**（大多嵌套）；copies=PREPARING[0]/[1]，textures=PREPARING[2]/[3]（并行 refresh 时二者非严格不相交，见 host.rs:14216-14221/14306-14316）。copy-back=COPY_BACK[0]/[1]（relay 路径计整个 landing span，sync 路径只计 copy-back，定义不一致）。
- **5× 除数陷阱确认真实**：READ_STAT/READ_BUCKETS/SMALL_READERS/READ_SITES、send SPAN_CENSUS/SPAN_STATS 计数器只在 5 s 块里 drain（host.rs:16314-16361；send.rs:655-727），却除以最近 1 s 的 frames → 所有“每帧”绝对值约高 5×；比值（ns/call、MB/call）不受影响。
- **procmem 常开开销**：每 5 s 一次地址空间 VirtualQuery 全走（procmem.rs:194-215），实测 140–577 ms（中位 361 ms）/5 s ≈ 单核 7%，是默认跑里最大的 instrumentation。
- **always-on**：process memory + host ledger 5 s、card meter 1 s、present budget 1 s、memory, the same bytes in host copies ~10 s。diagnostics feature 才有 copystat/waiting-for-pipelines 等；**发布构建没有 waiting for pipelines**。

### A.8.2 harness 现状与缺陷（SOURCE-CONFIRMED）
- run-perf.ps1：支持 -Preload/-CacheDir/-WarmGate（阈值 MinHits/MaxMisses/MinLibraryBytes/MinEarlyPipelines/MinPipelinesLoaded）；-CacheDir **只做文件统计，不设置 VICTORY_CACHE_DIR**（调用方必须自己经 --set/env 传入）。
- world 检测：auto-enter 读标题栏 draws/frame，首次 ≥200 记 worldAt，之后还需 >30 s 才写 “world reached”；layer 自己的 `the world:` 行可兜底但 summary 的 world_reached 仍为 False。
- **无效跑判定不完整**：failure_lines 会统计但不 gate；只有字面 `device removed` 成为 failure_class，OOM（E_OUTOFMEMORY/out of memory）**不会**让 gate 失败；ms_median/ms_p95 是整轮（含加载/菜单/stall），不能当 A/B 指标；card_idle_ms/card_busy_pct 只取最后一条 1 s line。
- Summary 的 ^key= 解析与多字段一行（cache_lines=… cache_hits=…）冲突，导致 ab4/6/7/8 的 cache_hits=?；before/after shader 文件比较 O(n²) 约 +10–20 s wall。
- 窗口统计（perf-stats/arm-compare）：world=首个 draws≥500 的 5 s 行，窗口=world+30 s→日志末；frame_ms_weighted=Σ(med·n)/Σn；p95_median=各 1 s p95 的中位；split-stats/t1-stats 是整轮中位、不可用。
- **MDE（最重要）**：同配置重复块 CV 12–32%，n=6–8 时 MDE(80%) ≈24–59%；同控重复实测 2.6–3.3× 差（df-ctrl1..6 119.2–313.7 ms；dq-ctrl1..8 114.9–380.4 ms）。<15% 的帧率结论不可信，<2% 需 700–4,800 runs/arm。**Phase A 单跑只能描述现状，不能宣称改进。**
- 无效跑历史：939 个 summary 中 864 world-reached（92%）、166 有 failure_lines（17.7%）、75 no-world（8.0%）；当前 exe 的 14 个 summary 里 gate 4 PASS/10 FAIL。
- **现成预热控制缓存**：C:\work\victory-test\ab5-cache-ctl = 25,850 shader 文件 + host-pipelines.bin 20,542,212 B + early-pipelines 2,051 行（ab8 gate 曾 PASS，new files=0）。

### A.8.3 推荐的单跑诊断（本轮正在执行）
- 内容：复制 ab5-cache-ctl 到 C:\work\victory-test\diag-phaseA-cache（保留 A/B 缓存原样）→ run-perf.ps1 -Name phaseA-diag-1 -Fps 120 -GameplaySeconds 45 -MaxSeconds 700 -Route '5-10:W,10-12:L,12-18:W' -CacheDir <diag cache> -WarmGate -ExtraSet 'VICTORY_CACHE_DIR=<diag cache>,VICTORY_MEMORY_TRACE=1,VICTORY_PREP_WHO=1,VICTORY_LIBRARY_SAVE_BUSY_S=600'。
- 读：summary（world/failure/warm_gate/invalid_reasons/hits/misses/early/library）、perf-stats（frame_ms_weighted/p95/prep/gpu/draws/window）、card clock 行（busy%、idle、behind、stood）、preparing per frame 行、PREP_WHO 的 card term 拆分、frame_times 1 s、cardmeter by-kind/table、procmem + memory trace、cache/pipeline 行。
- 有效性过滤（全部满足才解释）：exe hash 02C7…；world_reached 或 layer_world_frame>0；failure_lines=0（OOM 要人工排除）；warm_gate=PASS（或仅 new_shader_files 小 N 且 misses=0/hits≥2000，则只用于 in-world）；window_secs≥40 且 ≥10 条 frame times；draws_median 在 3,000–5,000；内存压力过滤：PC free ≥1,000 MB 占 ≥80% 样本、commit <~17 GB；否则标 INVALID (OOM-risk)/pressure-degraded。
- 预期：历史 A–F（DOCUMENT-SUPPORTED，待本次复核）preparing 71.7–76.9ms = copies 12.2–14.1ms/34–38MB + textures 0.5–2.5ms；copy-back 8.9–11.4ms/1.1–1.2MB；card 57–84% busy、idle-behind-us 10–20ms；card term 44–63ms = setup 16–29（declarations 15.8–18.6）+ take + recording。

### A.8.4 值得加的计数器（按价值/成本排序，全部为加法 atomics，无语义改动）
1. **打印已存在但被丢弃的 CARD_STATS[0..6]**（shadow.rs:2001 定义；host.rs:8304-8305/8993/9131-9134/9449 递增；consumers 只用到 [7]/[8]）：每帧 ranges 发送/哈希/比较/取回/wait µs —— 免费得到“扫描 vs 变化 vs 字节”三个关键量。
2. procmem 增加 PageFaultCount 与系统空闲内存到 5 s 行 → 让“paging 导致 invalid”可自动判定。
3. shader cache hits/misses 每 5 s 打印（目前只在 2 的幂帧、≥256）→ 暖度不再靠稀疏样本。
4. 把 VICTORY_SPARSE_DECL_CHECK 的廉价计数（declaration passes、pieces already there 即 cache hits、GPU_RO_LEFT）提升为常开 atomics，进 5 s 报告。
5. refresh 的 copied vs skipped bytes 计数（copystat 有 SkippedBytes，但 diagnostics-only）→ “省了多少工作”的度量。
6. card_clock_line 增加分阶段 idle（preparing/copy-back/pipeline-wait/lock-wait），把单一 “idle behind us 10–20ms” 拆成各杠杆可认领的预算。
7. Phase C 才开 VICTORY_CARD_METER_PIPELINES=1 做逐 pipeline 热度；默认的 per-list name 表（256 帧）是免费粗代理。

### A.8.5 测量风险排序（最高优先）
1. 本机内存压力/OOM/removal（标题 commit 曾 16.6 GB、free 0.5–1.7 GB；gate 曾 OOM；removal 16.5% 保存运行）——paging 下帧时间与 card-idle 反映环境而非代码。
2. MDE 远大于目标收益（见 A.8.2）。
3. 5× 除数陷阱。
4. 5 s fps 行是单 1 s 样本；1 s p95/p99 接近最大值。
5. 缓存暖度漂移/gate 严格（treatment 臂常 1–27 个新 shader 文件）。
6. 场景/路线非确定性（同 exe draws 3,145–5,834；load-to-world 52–58 s）。
7. harness 指标缺陷（整轮 median、单样本 busy、failure 不 gate 等）。
8. instrumentation 自扰动（procmem 0.36 s/5 s、card meter per-list、read-stat 等）。
9. 定义重叠/时钟偏差（preparing ⊇ copies+textures；behind ⊂ idle；stood 与 on-GPU 重叠）。
10. 二进制/缓存不匹配（release 02C7 vs stale diag exe；按 exe SHA+缓存目录锚定）。
## A.9 Phase A 诊断结果（一次有效跑，2026-12-04 21:00 本地；EXPERIMENTALLY-VERIFIED）

**跑法**：复制 ab5-cache-ctl → diag-phaseA-cache（25,850 shaders / lib 20,542,212 B / early 2,051），`run-perf.ps1 -Name phaseA-diag-1 -Fps 120 -GameplaySeconds 45 -MaxSeconds 700 -Route '5-10:W,10-12:L,12-18:W' -CacheDir <diag> -WarmGate -ExtraSet 'VICTORY_CACHE_DIR=<diag>,VICTORY_MEMORY_TRACE=1,VICTORY_PREP_WHO=1,VICTORY_LIBRARY_SAVE_BUSY_S=600'`。

**有效性**：world_reached=True、layer_world_frame=3644、failure_lines=0、**warm_gate=PASS**（hits/misses 满足、new shader files=0、library loaded 20,542,212、early 2,051）、first frame 5,016ms、exe 02C71620。窗口（world+30s→日志末）50.6s / 348 frames / draws_median 3,791。**注意内存压力**：窗口内 PC free 中位 1,627MB、最小 650MB；进程 resident 中位 8.4GB、commit 中位 30.9GB（最大 32.9GB / 限额约 37GB）→ 该跑为 pressure-degraded，只能描述现状，不能当作干净基线做 A/B 归因。

**窗口内阶段值（中位）**：
| 指标 | 值 | 来源 |
|---|---|---|
| fps_weighted / frame_ms_weighted / p95_median | 6.88 / 120.4 ms / 323.3 ms | perf-stats |
| prep_median / gpu(wait)_median | 83.3 / 106.2 ms | perf-stats |
| card busy / idle / **idle behind us** / stood | 40% / 94.6 ms / **39.3 ms** / 134.9 ms | card clock 行 |
| preparing（提交线程总） | 92.9 ms | split 行 |
| — asking write watch | 3.5 ms | split |
| — lists' steps | 21.9 ms | split |
| — refreshes | 12.5 ms（约 16.2k ranges/frame、41 flushes、92–93% known to copy nothing、~8.1k 多线程） | split |
| — copies and fills | 3.5 ms | split |
| — **card term（for copies in card's memory）** | **46.4 ms** | split |
| — sending the lists | 1.5 ms | split |
| PREP_WHO: setup / take / record | 19.9 / 15.2 / 6.3 ms | PREP_WHO 行 |
| — of setup: **declarations** / hashes | **17.5** / 0 ms | PREP_WHO |
| descriptor sync | 273.8 changed pages、335,217 slots looked、15,047 mirrored、22.6 ms（1.1 ms waited） | descriptor 行 |
| relay | 17.3 flights、waited 26 ms、landing all 35.2 ms | relay 行 |

**与历史对照**：card term 46.4 vs 历史 44–63 ✓；declarations 17.5 vs 15.8–18.6 ✓（setup 的 88%）；lists 21.9 / refresh 12.5 vs 历史 17–37 / 12–16 ✓；copy back（relay landing 35.2 中的 frame-line 部分）+ textures 未单列（见日志）；**idle-behind-us 39.3 ms 明显高于历史的 10–20 ms**，与内存压力/paging 一致；卡 busy 40% 也低于历史稳态 57–84%。这给出 HEAD 当前的“描述性基线”，也印证了先前的风险：压力下 CPU/提交线程变慢会抬高 behind，不能把该跑的帧时间当性能证据。

## A.10 task-93（CPU 关键路径审计）要点

- **计时映射**：card term = `SPLIT[4]`（host.rs:10404）；setup = `PREP_WHO[1]`；declarations = `PREP_WHO[5]`（host.rs:8142-8149 → shadow.rs:9040 `declare_pre_state`）；lists = `SPLIT[2]`；refresh = `SPLIT[6]`（⊂ lists）；heaps = `SPLIT[14]`+`[15]`，与 descriptor 行的 `SYNCED[3]/[6]` 是不同计数器（本跑 22.6ms 在 sync 线程 / 1.1ms 提交线程等待）。历史“heaps 13–16”无法唯一映射，需按行名引用。
- **嵌套关系**（勿相加）：PREP_WHO 各段在 `SPLIT[4]` 内；`SPLIT[6]/[7]/[9]/[10]` 在 `SPLIT[2]` 内；PREPARING 的 copies/textures 与 split 的 steps 是同一工作在两个粒度上的重叠；card meter/relay/heap-sync 在别的线程或 GPU，与 submit split 重叠。
- **R1 declarations（15.8–18.6ms；本跑 17.5ms）**：`declare_pre_state`→`ensure_declared` 对每个 64KiB piece 做 BTreeMap 探测、**线性 `earlier.iter().any` 扫描**（shadow.rs:9132）、以及非 earlier piece 的 `copy_mapped` 填充（9184）。并行填充已证无效。建议顺序：(1) 给未用的 `PREP_WHO[7]` 加计时/计数（scan vs fill bytes），(2) 线性扫描改二分（结果等价、现有随机差分测试），(3) 用 title-epoch/merged 位跳过多余 refill（较大，需 watch marks + 生成号）。
- **R3 refresh 扫描**：每帧 ~12–16k ranges（本跑 16.2k/41 flushes），92–94% known-to-copy-nothing；检测已很便宜（~1.5–3ms 可回收上限，不是 20ms）；真正贵的是剩余 6–8% 的强制数据移动。可先 A/B 现有开关 `VICTORY_NEW_BATCH=1` / `VICTORY_FRONT_SIFT=1` / `VICTORY_FLUSH_SIFT=1`。
- **R4 heap sync**：descriptor sync 线程 22.6ms、提交线程仅 1.1ms 等待；把整 64KiB 块读出比较 32B records（~17–20MB 读、29–44 万 records，找 ~1.4 万变化）；消除路径 `VICTORY_HEAP_HOOKS=1`（精确 journal，需要 loader 钩子）已存在但默认关；可先 A/B `VICTORY_SYNC_IN_PLACE=1`。
- **R5 heap buffer pass**：~1 pass、10–16.7ms（本跑未单列），min/max span over-approx（R6/R7 见报告）；仅 diagnostics 构建可拆分。
- **未做**：allocator 计数（temp allocations UNKNOWN）；VICTORY_TABLE_CENSUS 不存在。

## A.11 task-95（内存/复制路径审计）要点

- **refresh 请求膨胀（最大确认浪费）**：diagnostics 跑 `run-tl-a` 显示每帧 **23,176 次 refresh 请求约 11,828.5 MB span**，checked 6,556.7 MB，**实际复制 42.9 MB（0.36%）**；askings 43.37ms、refresh CPU 8–21ms（坏窗口 330–413ms）。构成 UNKNOWN（heap pass 只占 1.3–1.5GB；root view/`refresh_tail` 的“rest of buffer”是主要嫌疑）。
- **copy-back 不重建视图/metadata**：持久 `before` snapshot / sparse pre-state / 128-bit hash before 都常驻；每帧重复的是 per-flight range 分组与 248 hash + 331 compare 次 dispatch 录制；by-address arenas 很小（6 pages/1 arena/80MB，0.02–0.035ms/frame）。
- **heap sync 有过度读取**：(a) 64KiB 块粒度读出 17–20MB/帧只为找 ~0.45MB 变化 records（精确 journal `VICTORY_HEAP_HOOKS` 已实现但 off）；(b) bindless heap pass 每帧请求 1.3–1.5GB min/max span，而 exact per-slot ranges 已在手（`HeapRanges.dense`），min/max join 过度覆盖。
- **dirty/version 覆盖**：Shadow 用唯一 `id`（地址重用安全）；HostHeap 用 id+generation；write-watch 用 4KiB parts/guard blocks/remap 通知；**但** `Deferred::refreshed`/`Batch.ahead` 以 Arc pointer+address 为键，任何 title write 会**全局清空**（host.rs:4764-4769、14097-14101），使已问过且仍有效的答案被丢弃、后续 flush 重新 ask/walk。
- **推荐的最小可逆原型**：`VICTORY_AHEAD_SCOPED`（默认 off）——对 `Step::Copy`/`Step::Fill` 等**精确目标范围**的写，只失效与写范围相交的 `ahead`/`refreshed` 条目，保留其余；未知范围写保持全清。预期把 11.8–12.4GB/帧的请求和 askings 显著降下来（INFERRED）。已有测试：`refreshed_ranges_hold_title_memory`、`unchanged_ranges_are_known`、`landings_title_writes_and_light_refreshes_at_once`、`only_what_the_title_wrote_goes_up` 及 watch/land 的相应测试；需加随机化差分（保守路径 vs scoped 路径逐字节比较）和 6+6 A/B（读 requested bytes/askings/SPLIT[6]/frames/p95/card clock）。
- **不要重复**：carded Direct（7438ms/7 frames，单位有歧义）、mapped（505/515ms）、V1′（291s load）、HEAP_SYNC_BUFFERS（+18%）、SUBMIT_FRAMES=2（−5.3%）、send span batching（take 不变）、并行声明（−2%）、present gate/queue lock/DUE_INDEX 当帧杠杆。
## A.12 task-94（shader lowering 审计）——P3 的历史前提被证伪（EXPERIMENTALLY-VERIFIED）

task-94 用同一个 release 二进制（02C71620）重新翻译并对照 2026-12-01 保存的 `.dxil` 工件，得到关键修正：

1. **历史“8 个 wave64 compute 程序 = 1,139,422 IR = 11.55%、膨胀 8.98×”是旧翻译产物的测量，不是 HEAD。** 那 8 个 `.dxil` 是 2026-12-01 由更早版本的翻译器保存的（文件 mtime 2026-12-01T05:57Z）；在 HEAD 上同样 8 个容器是 **289,142 IR = 3.70%、聚合 2.20×**。旧数字在旧文件上可精确复现（估计 1,130,727 = −0.8%，均值 8.97× vs 8.98×），所以三组历史数字彼此自洽、但属于旧工件。
2. **HEAD 上 wave64 没有整体膨胀**：1,498/1,970 个程序是 wave64，3,566,381 IR = 45.6%，膨胀 2.28×，反而略低于 wave32 的 2.32×；只有 16 个 wave64 CS 程序 ≥5×，合计 41,874 IR = **0.54%**。
3. **guard_select 只有 68,368 = 0.87% IR**；“guard IR 是 tag 的 3–10×”只对旧工件成立（旧 select 329,315 vs HEAD 51,675 = 6.37×）。
4. **v_movreld 是真的但很小**：`4edee813f2d43b22`（284 条 console、74 VGPR、wave64 CS）HEAD 为 1,929 IR、**959 selects（该程序 49.7%）**、guard_select=0；24 个 movreld site 各产生 O(vgprs−dreg) 个 select；语料里仅 6 个程序/60 个 site，`4edee813` 占 24 个。M0-bound 收窄（证明 M0≤B 时跳过 k>B 的 select）在该程序上可约 −34% 程序 IR，但语料总量 **<0.05%**，GPU 效果在 MDE 下不可测。
5. **wave64 折叠路径**：`v_movrel*` 明确不在 fold 支持列表（fold.rs:1218 “a call or a relative register move”），folded 优先、local waves 其次；`VICTORY_WAVE_WHY=1` 可对 16 个 outlier 做一次廉价分类。

**结论：P3 的“11.55% IR 可省”前提在 HEAD 不成立，不要据此开 wave64 IR 工作线。** shader 侧当前唯一可辩护的小原型是 `v_movreld` M0-bound 收窄，但必须先测其语料命中率且要证明程序热；其余（guard 物化等）都在 0.5–0.9% IR 尺度，低于帧 MDE 可测门槛。附带一个方法论警告：未来任何需要 emitted-code 统计的审计都必须**重新翻译**（或用 `census-base447.tsv` 家族），`shaders-r2\*.dxil` 是过期工件，会复现错误的 11.55%/8.98×。

## A.13 Phase A 完成清单与最终瓶颈排序（证据驱动）

**已完成的 Phase A 交付**：仓库/分支审计（A.1、A.7）；计时定义（A.2、A.8.1）；历史数字到当前实现的逐条映射（A.3、A.7、A.8.2、A.10、A.11）；一次有效诊断（A.9）；5 路只读审计（task-92/93/94/95/96 全部回收）。

**排序后的瓶颈清单**（按“可回收的每帧 CPU/GPU 时间 × 证据强度 ÷ 风险”）：

| 排名 | 瓶颈 | 实测（本机 HEAD 窗口/审计证据） | 可挖空间 | 风险/验证 |
|---|---|---|---|---|
| 1 | **declarations 填充**（card term setup 的主体） | 17.5 ms/帧（setup 19.9 的 88%）；per-64KiB-piece BTreeMap 探测 + 线性 `earlier.iter().any` + `copy_mapped` 填充；并行填充已证无效 | 线性扫描→二分（结果等价，几个 ms 级）；refill 跳过需 title-epoch/merge 位（较大） | 中：字节可见性；有现成 sparse 测试 + 随机差分 |
| 2 | **refresh 请求膨胀** | 每帧 23k 请求 / ~11.8 GB span，checked 6.3–7.8 GB，**实际只复制 30–43 MB（0.26–0.36%）**；refresh CPU 12.5 ms、askings 3.5 ms；16.2k ranges/41 flushes，92–93% 不复制 | 范围化失效（AHEAD_SCOPED）可减少重复 ask/walk；per-site 归因缺失（heap pass 只占 1.3–1.5GB；root view/tail 是主要嫌疑） | 中高：字节可见性；现有 refreshed/landing/watch 测试 + 随机差分 + 6+6 A/B |
| 3 | **descriptor heap record sync** | sync 线程 22.6 ms、提交线程只等 1.1 ms；273.8 changed pages、335k slots、15k mirrored；读 17–20MB 64KiB 块找 ~0.45MB 变化 | 精确 journal `VICTORY_HEAP_HOOKS=1`（已实现、默认 off、需 loader 钩子）；或 `VICTORY_SYNC_IN_PLACE=1` 先 A/B | 高（新 hook 面）/中（先 switch-only） |
| 4 | **bindless heap pass** | ~1 pass、10–16.7 ms；请求 1.3–1.5 GB/帧 min/max span，exact per-slot ranges 已在手 | 用 exact ranges 替代 min/max join | 低中 |
| 5 | **card recording/compare/hash** | 2.7–9.5 ms；248 hash + 331 compare passes/帧、~0.5–1MB changed | `VICTORY_CARD_REHASH_RUNS=1` switch A/B；相邻 CopyBufferRegion 合并原型 | 低（switch 先验证） |
| 6 | **v_movreld M0-bound** | 4edee813：959/1,929 selects；该程序可 −34% IR | 语料 <0.05%；GPU 效果需热度证明 | 中（新范围分析） |
| —（已排除） | wave64 重收敛/guard 物化 | HEAD 无 11.55% 膨胀（3.70%、2.20×），guard_select 0.87% | ~0 | 不立项（旧前提证伪） |

**负结果清单（不要重试，除非有新证据）**：carded Direct（单位有歧义的历史 7,438）、mapped（505/515 ms）、V1′（291 s load）、HEAP_SYNC_BUFFERS（+18%）、SUBMIT_FRAMES=2（−5.3%）、send span batching（take 不变）、并行声明（−2%）、present gate/queue lock/DUE_INDEX 当帧杠杆、wave64 IR-size 工作线（前提证伪）。

## A.14 Phase B 计划（下一步实现）

1. **测量增强先行（零风险，Phase B step 0）**：打印已被计数但丢弃的 `CARD_STATS`（ranges 发送/哈希/比较/取回/wait µs）；为 refresh 增加 per-site requested/checked/copied 计数与 ahead 失效/保留计数；为 declarations 增加 scan-vs-fill 计时（`PREP_WHO[7]` 未用）。这些是量化“请求 11.8GB 只复制 40MB”和 declarations 真实构成的前提。
2. **第一个低风险 CPU 优化（switch 保护、默认 off）**：优先 `VICTORY_AHEAD_SCOPED`——对 `Step::Copy`/`Step::Fill` 等精确目标范围的 title 写，只失效与写范围相交的 `Batch.ahead`/`Deferred.refreshed` 条目，其余保留；未知范围写保持全清。已有测试：`refreshed_ranges_hold_title_memory`、`unchanged_ranges_are_known`、`landings_title_writes_and_light_refreshes_at_once`、`only_what_the_title_wrote_goes_up`、watch/land 相关测试；需加“保守路径 vs scoped 路径逐字节比较”的随机差分测试，并跑全套件。
3. **独立 A/B**：6+6 交错、固定 route/120 cap、两变体各自预热缓存并过 warm gate（hits≥2000/misses=0、new files=0、world、failure=0、无 OOM/removal），读 requested bytes/askings/SPLIT[6]/frame_ms_weighted/p95/card clock；内存条件必须干净（本轮诊断窗口 free 中位仅 1.6GB，commit 30.9GB，属于压力降级，不能作 A/B 基线）。
4. 若 AHEAD_SCOPED 的收益被证伪（askings/requested 不降或字节可见性问题），回退 switch 并转向 declarations 线性扫描→二分（更小但更安全）。
## A.15 Phase B 第一个原型：`VICTORY_AHEAD_SCOPED`（范围化 refresh 失效，默认 off）

**动机（来自 A.11/A.13）**：每帧约 23k 次 refresh 请求、~11.8 GB span，实际只复制 30–43 MB（0.26–0.36%）；其中一部分来自“任何 title 写都全局清空已问过的答案”。`Deferred::refreshed`/`gpu_written`（HostList）与 `Batch.ahead` 在已知范围的 `Step::Copy`/`Step::Placed` 写时被整体清空（host.rs:4764-4770、14097-14101 及调用点 12256/13019/13069），导致后续 flush 重新 ask/page-stamp walk 未受影响的拷贝。

**实现**（crates/victory-gpu/src/host.rs；默认 off，行为与旧路径一致）：
- 新 switch `ahead_scoped()`（`VICTORY_AHEAD_SCOPED`，`crate::switch::on`，OnceLock 缓存）与纯函数 `title_write_touches(at,len,a,b)`（len=0 视为不重叠）、`drop_ahead_outside(...)`。
- `HostList::title_written_at(at,len)`：仅当 switch 开时，从 `refreshed`/`gpu_written`/`filled`/`constants` 中只移除与写范围相交的条目；`textures` 仍全清（staging 地址无 title range 可比较）。switch 关时调用原 `title_written()`（全清）。
- `Batch::title_written_at(at,len)`：switch 开时 `flush()` 后只 retain 不与写范围相交的 `ahead` 条目；`textures` 仍全清。
- 调用点：`HostList::defer_copy` 用 `(dst,len)`；`Batch` 处理 `Step::Copy` 用 `(dst,len)`、`Step::Placed`（free 分支）用 `(p.dst,p.len)`；`Step::Run`（未知范围）与其他路径保持全清。

**测试**：新增 `host::batch::a_title_write_touches_only_the_ranges_it_overlaps`（边界/覆盖/空写）与 `host::batch::a_scoped_write_keeps_the_refreshed_ahead_answers_beside_it`（相交删除、旁侧保留、二次写）；既有 `refreshed_ranges_hold_title_memory`、`unchanged_ranges_are_known`、`landings_title_writes_and_light_refreshes_at_once`、`only_what_the_title_wrote_goes_up` 全部通过。

**分类**：Correctness verified（单元/既有测试）；Generated-code/CPU 收益 **未验证**——需要 6+6 A/B（switch on/off 同二进制、同一预热缓存）读 requested bytes/askings/SPLIT[6]/整体 frame_ms_weighted/p95/card clock，并按目标要求做无效跑过滤。若 requested/askings 不降或出现字节可见性问题 → 回退 switch 并转向 declarations 线性扫描→二分。
## A.16 task-97 独立审查结论与 Phase B 原型的修正（Correctness: 待再验证；ON 路径暂仅供测量）

**审查结论：NEEDS CHANGES**（只读审查，HEAD 9560906）。审查确认 switch 关闭路径逐字节等价、地址空间一致、直接重叠判定正确；但发现：
- **F1（高，`VICTORY_JOIN_COPIES=1` 时）**：合并 copy 的早退分支在失效之前 return，scoped 保留的旧答案可能让合并写后缺少 refresh。开关默认 off，但真实缺陷。
- **F2（中，别名）**：title 物理页可在多个 VA 显示；写 A 可能改变 B 的字节而不与 B 范围相交，scoped 的“不相交即未变”前提不成立。需要 `shown_elsewhere_in` 扩展失效或保守回退；超过 `MANY_VIEWS` 的页也要回退。
- **F3（中，行为漂移）**：`Deferred::title_written_at` 增加了 `textures.clear()`，而旧的 `Deferred::title_written` 故意不清；这些 first-use key 决定后续 upload vs zeros 分支。
- **F4（低/未知）**：`gpu_written` 被 scoped 保留，旧代码每次全清，理由无记录；建议保守全清。
- **F5（方法）**：此前引用的“既有测试”并不走 scoped 分支；A.15 的“Correctness verified”应降级。

**已应用的修正（crates/victory-gpu/src/host.rs、inplace.rs）**：
1. **F1**：`defer_copy` 的 join 分支改为先做 `title_written_at(dst,len)`，再合并长度（先判定 joins，再在 `last_mut` 里加 `n`）；非 join 路径不变。
2. **F2**：新增 `inplace::shown_in_too_many_views_in`（> MANY_VIEWS 的页检测）与 host 的 `title_write_aliased(at,len)`；`Deferred/Batch::title_written_at_scoped` 在范围被别名或 >MANY_VIEWS 时**回退全清**，否则才 scoped。
3. **F3**：删除 `Deferred` scoped 路径里的 `textures.clear()`（保持旧语义）；`Batch` 仍清（旧行为）。
4. **F4**：`gpu_written` 在 scoped 路径仍**全清**；`refreshed/filled/constants` 才做范围保留。
5. **F5**：把 switch 作为参数传入的 `*_at_scoped(at,len,scoped)` 便于测试；新增 `a_scoped_title_write_drops_only_the_refresh_answers_it_touches`（相交删除/旁侧保留/gpu_written 全清/textures 不动）与 `the_off_path_still_clears_everything_but_first_use_keys`（off 路径全清、textures 保留）；连同既有两个 scoped helper 测试、`refreshed_ranges_hold_title_memory`、`unchanged_ranges_are_known` 全部通过。

**分类更新**：ON 路径仍为 **Correctness pending**（别名/join 已保守处理，但仍缺随机化差分与真正走 scoped 分支的端到端测试）；switch 默认 off，**ON 臂只能用于测量 CPU/请求量，不能作为“安全可默认开”的证据**。重跑 A/B 前必须用修正后的二进制；若 A/B 显示 requested/askings 不降，或任何字节可见性/渲染异常，则回退 switch 并转 declarations 优化。
## A.17 Phase B A/B 结果：机制成立但无 CPU/帧收益 → **REVISE（保持默认 off）**

**跑法**：修正后二进制 `B95F687E…`（含 task-97 修复），预热缓存 `diag-phaseA-cache`（25,850 shaders），`VICTORY_AHEAD_SCOPED=0/1` 经 `--set` 传入，逐臂 warm gate 检查；exe/缓存/route 固定。

**有效性**：6 对中 3 对两臂都有效（pair1、pair4、pair5）；pair2 off 有 4 个新 shader 文件、pair3 off 命中设备移除类（failure_lines=2）、pair6 on 有 1 个新 shader 文件 → 这些臂作废，不参与配对。所有 on 臂 header 均显示 `VICTORY_AHEAD_SCOPED=1`（开关确实生效）。

**局部计数（world+30s 窗口中位，逐臂）**：
| 臂 | scoped | refresh ranges/帧 | flushes/帧 | refresh ms | asking ms | 提交总 ms |
|---|---|---|---|---|---|---|
| off1 | 0 | 14,101 | 40 | 10.4 | 3.5 | 83.4 |
| off4 | 0 | 13,470 | 52 | 14.0 | 3.6 | 104.9 |
| off5 | 0 | 12,961 | 43 | 12.0 | 3.6 | 91.7 |
| off6 | 0 | 13,898 | 56 | 14.1 | 3.6 | 100.8 |
| on1 | 1 | 9,255 | 29 | 10.9 | 3.3 | 93.3 |
| on2 | 1 | 9,136 | 26 | 12.4 | 3.4 | 101.7 |
| on3 | 1 | 8,560 | 27 | 9.9 | 3.4 | 85.5 |
| on4 | 1 | 7,245 | 25 | 11.0 | 3.2 | 90.1 |
| on5 | 1 | 8,510 | 29 | 11.1 | 3.5 | 111.6 |

**机制结论（EXPERIMENTALLY-VERIFIED）**：scoped 臂的 refresh ranges/帧 **−37%**（off 平均 ~13.6k → on ~8.5k）、flushes/帧 **−43%**（~48 → ~27），asking 略降（3.5→3.4ms），refresh 时间略降（12.6→11.0ms，噪声内）——**“少重复问/扫”的机制确实成立**。

**但没有可测的 CPU/帧收益**：提交总时间 off 平均 95.2ms vs on 96.4ms（无改善）；card term 45.1 vs 48.6ms；帧数据因**工作量漂移**不可配对：有效臂的 draws_median 从 off 的 4,509–4,668 变为 on 的 2,403–2,848（banded 比较大多落在不同 draw band，且 on 臂更慢：fps 4.29–5.75 vs off 5.22–6.74）。**这更像“每个精确范围写都查一次 view 表（别名守卫）”的成本抵消了省下的 sift/ask**，但没有直接计数器证明（UNKNOWN）。

**决策：REVISE**（不是 accept）：
- 保持 `VICTORY_AHEAD_SCOPED` 默认 off；**不进默认、不作为性能收益**；分类：**机制局部验证 / CPU 与帧收益未验证**。
- 下一步（按成本排序）：(1) 给别名守卫加原子计数（每次 title_write 的 `shown_elsewhere_in` 调用/耗时）确认它是否吃掉收益；(2) 用更便宜的 gate：全局 `pages_twice==0` 时直接走 scoped（一次检查），否则全清；或把别名检查降到每提交一次而非每写一次；(3) 若仍无净收益，回退此原型，转 Phase B 备选 **declarations 线性扫描→二分**（更小但更安全，已有测试基础）。
- 之前 pair 2/3/6 的无效原因（新 shader 文件、设备移除）属于已知环境类，与开关无关；on 臂全绿说明开关本身不引发崩溃。
## A.18 别名守卫成本实测：假设被否定（0.05 ms/帧），scoped 收益上限本来就很低

**探针**：新 exe `3905AA30…`，一个 on 臂（20s gameplay，20–30s 窗口），读新加的 `scoped refresh invalidation per frame` 行。结果：
- **每帧只问 56–73 次** title 写（不是 1.3 万：`title_written_at` 只在记录 `Step::Copy` 时调用，一次/page 范围，不是每 step）；
- **0 次 cheap、全部 alias walk**（`any_page_shown_twice()` 为真，标题确实有别名页），但**总耗时只有 0.04–0.07 ms/帧**；
- **56–73 次全部走 scoped，0 次因别名回退**（被写的范围本身不在别名页上）。

**结论（EXPERIMENTALLY-VERIFIED）**：A.17 的“别名守卫成本抵消收益”假设**不成立**——守卫几乎免费。A/B 里没有 CPU/帧收益的真实原因更可能是：
1. 被省掉的 refresh 请求/扫描本来就便宜（cpu-path 审计的 ceiling 估计只有 ~1.5–3 ms，且 92–93% 的 range 是“known to copy nothing”的廉价 sift）；实测 refresh 时间只从 ~12.6 降到 ~11.0 ms（噪声内），提交总时间不变。
2. 帧层面被 draw 数漂移和 MDE 掩盖（A.17 已记录）。

**最终决定（Phase B 候选 1）：REVISE → 归档为“机制局部验证、收益低于可测门槛”，保持默认 off，不默认开、不计入性能收益。** 不再继续投入 scoped 方向；下一步转向 Phase B 备选（declarations 线性扫描→二分，或先做 Phase C 的 per-pipeline GPU 热度确认）以及 Phase D 的 memory/copy 机会（descriptor heap sync 过度读取、bindless heap pass span、copy-back/landing）。

**方法论收获**：本次完整走通了“实现→独立审查→修缺陷→重测→机制计数→否定假设→归档”的流程；这条流程和计数器（SCOPED_GATE、ANY_TWICE、scoped 行）都留在代码里作为后续测量基础设施。
## A.19 测量增强落地：CARD_STATS 新行给出“每帧扫描/比较/取回字节”，并发现 7–8 MB/帧的回读比较量

**实现**（crates/victory-gpu/src/host.rs）：`shadow::card_stats()` 本来每 1 s 已经 swap 了这些计数器，但只有 [7]/[8] 被使用；现在把 [0..6] 打印为每帧值：

`card refresh work per frame: {MB sent} MB sent in {ranges} ranges, {pieces hashed} pieces hashed, {pieces compared} pieces compared ({MB fetched} MB fetched in {fetches} fetches, {ms waiting} ms waiting); copies in the card's memory: {n} ({MB}, twins {MB})`

字段：CARD_STATS[0]=发往卡侧字节、[1]=ranges、[2]=哈希 pieces、[3]=比较 pieces、[4]=取回字节、[5]=取回次数、[6]=等待 µs；[7..9] 是常驻 gauges（卡内拷贝数/字节/twins）。只在有活动时打印，1 s 窗口、除以帧数，与其它 1 s 行一致。

**首测（一个有效臂：world reached、failure_lines=0、new shader files=0、warm_gate PASS；20 s gameplay 窗口）**：
- **每帧 16.6–18.7 MB 发往卡侧内存**（0.5–4k ranges/帧）
- **每帧 2.8–3.6k 个 64 KiB pieces 被哈希**
- **每帧只有 211–241 个 pieces 进入比较，但为此取回 7.1–7.8 MB，用 8–11 次 fetch，等待 2.4–3.0 ms**
- 卡内拷贝常驻约 2,246 份 / 1,092 MB，twins 0 MB

**新线索（Phase D/P3 候选）**：取回 7–8 MB/帧只为比较 200 多个 pieces，而帧行显示真正改写回标题内存的只有 ~0.8–1.3 MB/帧——**约 6–7 倍的回读放大 + 2.5–3 ms/帧等待**。下一步值得查：比较是否必须整 piece 取回（还是可以先取 16 B hash、只在 hash 变化时取 piece），以及比较/取回能否与提交重叠；需要读 host.rs 的 `card_back`/compare 路径（~8330–8720、9160–9180、9520–9540）并用 CARD_STATS 逐项验证。

**测量基础设施收益**：这条线补上了“扫描量/变化量/复制量”的算术依据（之前只有一个“copies X ms Y MB”的粗值），后续任何 CPU/卡侧优化都能用它判定是否真的减少了工作。
## A.20 declarations 拆分实测：线性扫描只值 0.1 ms（候选被否），真正成本在 fill；CARD 回读放大复现

**实现**：给 `PREP_WHO` 未用的第 7 槽加计时（`host::prep_who_add` 供 shadow 调用），在 `shadow::ensure_declared` 里只包住“找 earlier flight 持有范围”那段（`pending`/`flights` 收集 + `ranges_held_before`），并把它打印进 `card term's parts per frame`：`of which {:.1} ms finding the ranges an earlier flight holds`。

**首测（有效臂：world reached、failure 0、new shader files 0、warm gate PASS）**：
- declarations 每帧 **20.1–31.2 ms**（本窗口波动大，与场景/负载相关）
- 其中“找 earlier flight 范围”只有 **0.1 ms/帧**
- 同臂的 CARD_STATS：**6.7–8.7 MB fetched/帧**、206–250 pieces compared、9–10 fetches、**2.3–2.7 ms waiting**（与 A.19 一致复现）

**结论 1（EXPERIMENTALLY-VERIFIED）**：A.13/A.10 里“declarations 的线性 `earlier.iter().any` 扫描→二分”这个 Phase B 备选**基本没有价值**——扫描本身 0.1 ms，省不出东西。declarations 的真实成本在 **per-piece 的 BTreeMap 探测 + 非 earlier piece 的 `copy_mapped` 填充（refill）**。若要继续做，方向是“避免重复 refill”（需要 title-epoch/merge 代际标记，改动更大、正确性风险更高），或先给 fill 加字节/次数计时算账（下一步）。

**结论 2**：CARD 回读放大在多个场景下稳定存在（6.7–8.7 MB/帧取回，~2.3–2.7 ms 等待），是当前最具体的 P3/D 目标；等 card-readback 审计（task-98）给出“取回的是什么、能否 hash-first/减少 piece 大小/重叠等待”的结论后再决定原型。
## A.21 task-98 审查：7–8 MB/帧到底是什么（A.19 的假设被修正）与下一步路线

**修正 A.19**：7–8 MB/帧**不是**可以把“先取 16B hash”消掉的回读。hash 比较已经在**卡上**完成（compare shader 对每 64KiB piece 做 128-bit hash 比较），CPU 只从映射的 write-back `differs` buffer 读 **每 piece 一个 dword 的 flag**（无 PCIe 拷贝）；7–8 MB 是**hash 确实变化的 ~210–240 个 piece 的字节内容**，为 3-way merge 取回。因 piece 被 declared range 裁剪，平均 ~32–34 KB/piece（不是 16B）。

**两个计数器标签原先写反了（已修正）**：CARD_STATS[2] = **pieces compared on the card**（每个 declared piece 都参与，无采样；每帧 2.8–3.6k），[3] = **pieces fetched for merging**（实际变化的那 ~210–240 个，每帧 6.7–8.7 MB）。打印行已改为“pieces compared on the card, X of them fetched for merging”。

**2.4–3.0 ms 等待**：是 relay 线程每 landing 一次 copy-queue list + signal + event 的 8–11 次往返（~0.24–0.30 ms/次），不是拷贝时间（0.7MB ≈ 0.05ms）；它在提交线程之外，不占提交锁。

**真正的杠杆：子 piece 粒度 hash（U6）**。已有 land 计数实测：按 4 KiB 粒度只会有 678–735 个 4KiB 页变化（2.6–2.9 MB/帧，**−63%**）；1 KiB 预计 ~1.2–2.0 MB（−73–83%，需先补一个计数器确认）。代价是 hash 存储从 16B/piece 涨到 256B/piece（+4.5MB @4KiB）/1KB（+17MB @1KiB），differs 从 1 dword 变 2 dwords，merge/fetch 的 key 变为子范围。不改变提交顺序/fence/合并顺序，无 API 或同步语义变化；开关 `VICTORY_CARD_SUBHASH_KB=4` 默认 off，关闭即回旧布局。

**已排除/不重复**：先取 hash（已是设计）、twin 字节（399MB，run 75 已移除）、fetch 去重（实测 0.0MB）、更大/batch fetch（已是每 landing 一个 list、~0.7–0.8MB/fetch）、默认 RELAY_COPY=1（launcher 已默认）。

**下一步（按任务建议排序）**：
## A.23 P1 原型落地：4 KiB 子 hash（默认 off）——fetch 从 ~7 MB 降到 2.4–3.0 MB/帧，并修掉两个 device-removal bug

**实现**（全部在 `VICTORY_CARD_SUBHASH_KB=4` 开关后，默认 off；关闭即完全走旧路径）：
- `CARD_COMPARE_SUB`（host.rs）：每个 64 KiB piece 按 **title 4 KiB 页**再哈希 16 个子块（4 线程/页，各 1 KiB，16B 对齐交织遍历），每 piece 写一个 16-bit mask 到 `differs` 第二半区（`SUB_MASKS = 1<<19` 字节起）；mode 0 存、1 比、2 比+存，与 coarse 语义一致。
- before buffer：`card_hash_bytes` 在 coarse 16B/piece 之后追加 256B/piece 的子 hash 区（`card_hash_coarse_bytes` 给出 `sub_base`），accounting 一并包含。
- 录制：sync list（before buffer 创建后的整拷贝初始 store，mode 0）与 check list（按 range mode 1/2）都在粗 compare 之后追加子 compare dispatch；新增 `CardShared::sub`（root+PSO，仅开关时创建）。
- relay fetch：读到 coarse flag 的 piece 后按 mask 把它拆成 4 KiB 子范围（与 `card_piece` 的 buffer 偏移/`skew` 对齐），只 fetch 有变化的子块；mask 为 0/未比较/超出半区容量时回退整 piece；merge/dedupe/Had/leave 的 key 改为子范围。
- WARP 测试：`warp_card_compare_sub_flags_the_pages_that_changed`（mode 0/1/2、页位、skew 映射；软件适配器）。

**bring-up 中发现并修掉的两个真实 bug**：
1. **misaligned `ByteAddressBuffer.Load4`**：第一版子 hash 遍历的 4 线程分段步长不是 16 的倍数，GPU 上非法访问 → 0x887A0006 device removal（B9/B10 两臂复现）。改为 16B 对齐的交织遍历（每线程走 16B、步长 64），WARP 测试保持通过。
2. **sync list 里的 PSO/root signature 缓存失效**：sync list 是 `for (shadow, ranges) in &dirty` 循环处理多个拷贝，`bound_batch` 缓存跨迭代；子 compare 切换了 root/PSO 后，下一次迭代的 coarse compare 以为还绑着粗 pipeline，用错误状态 dispatch → 数秒后 device removal。**只跑 sync pass 的 bisect 臂 2/2 稳定复现**；修复是在子 compare 之后 `bound_batch = None` 强制重绑（仅开关时）。修后完整开关臂 B19 有效通过。

**首个有效臂结果**（exe `BF68873E…`；world reached、failure_lines=0、new shader files=0、warm gate PASS；20 s gameplay 窗口）：
- relay 处子 mask：每帧 218–279 个 pieces 被问，**3.0–4.0 bits/piece**，**0 个整 piece 回退**（说明初始 store 覆盖到位、mask 有意义）
- CARD 行 fetch：**2.4–3.0 MB/帧**（基线开关关时 6.9–8.7 MB/帧）→ **约 −58%…−65%**，与 M0 预测（4 KiB 粒度 2.5–2.6 MB）一致
- copy-queue 等待：1.67–2.38 ms/帧（基线 2.3–3.1 ms），fetches 7–12 次/帧基本不变
- 卡内拷贝 2476 份 / 1046 MB（与基线同量级）

**正确性状态**：正确性未完全验证（没有做游戏 A/B，也没有视觉/长时间一致性验证），默认 off；已记录的**前置不变量**：子 hash 必须在首次 compare 前初始化（sync list 的整拷贝 mode 0 store 承担这个职责；`VICTORY_SUBHASH_BISECT=nosync` 会跳过初始化、mask 可能无意义，只能用于诊断，不能当正确配置）。B19 之后 `cargo test -p victory-gpu --lib` = **1026 passed / 0 failed / 62 ignored**。

**诊断开关**：`VICTORY_SUBHASH_BISECT=none|nosync|nocheck|nofetch|noalloc|nopipe`（默认不设），保留用于将来定位；子 mask 统计行走 CARD 行之后（仅开关时打印）。

**下一步**：同一协议做 3–6 对 on/off A/B（warm cache、per-arm gate），用 counter（fetch MB、wait ms、land pages、copy-back 不变）而不是 fps 下结论；检查 GPU compare 成本（子 compare 对每个 declared piece 再哈希一遍，可能明显增加 GPU 时间，需 `victory replay --skip-hash-passes` 或 CARD 行对比确认）；确认无渲染异常/device removal 后再决定 retain/revise/revert。
