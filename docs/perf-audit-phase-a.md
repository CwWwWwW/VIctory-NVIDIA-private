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

帧率报告行：当 present 后经过 ≥1 s 时打印（host.rs:15684-15705）。`fps = frames/elapsed`，`ms = elapsed*1000/frames`，其中 frames = 该窗口的 present 次数、elapsed 自上次报告起算。**ms/frame 是 present-to-present 间隔（含我们提交线程的工作和卡空闲），不是 GPU 执行时间**。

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
