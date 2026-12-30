# 11-runtime-core: 进程模型、核心 worker 与历史存储

Status: stable v1 · Owner: clip-kit · Depends on: [10-data-model.md](10-data-model.md)

## 1. Purpose

定义 `clip-kit` 单进程内部的运行时边界：GPUI 主线程、核心 worker 线程、D-Bus 桥线程、存储 schema 与资源生命周期。
保证 UI 线程不做阻塞 IO/DB/图片解码，且所有外部输入在边界校验。

## 2. 进程与线程模型

```text
┌──────────────────────────── clip-kit 进程 ────────────────────────────┐
│ GPUI 主线程（foreground executor）                                     │
│   - 面板窗口 Entity、UI 状态、IME/键盘/焦点；不碰 DB/文件/D-Bus 阻塞调用 │
│        ▲ UI 命令（LoadList, Pin, Delete, Clear, Activate, WriteBack）   │
│        │ 异步事件（HistoryChanged, ListLoaded, WriteResult, ExtStatus） │
│        ▼                                                               │
│ 核心 worker 线程（独占 Store + 图片解码/缩略图 + WriteGuard）           │
│        ▲ 捕获入队（CaptureJob）/ 查询                                           │
│        │                                                               │
│ D-Bus 桥线程（zbus 6 async 连接，专用线程内 block_on 驱动）              │
│   - 导出 org.clipkit.ClipKit；调用 org.clipkit.ClipKit.Extension       │
│   - 收 Capture/Toggle/CLI；维护扩展 bus name 在线状态                   │
└────────────────────────────────────────────────────────────────────────┘
```

约束：

- `Store`（`rusqlite::Connection`）只被核心 worker 线程拥有，不共享 `Mutex`；线程间用有界/无界 channel 通信。
- D-Bus 桥线程：zbus 6 async 连接由专用线程中的 `zbus::block_on`（default-rt/zruntime）驱动，对外保持同步桥接口；
  处理 `Capture` 时把 spool 文件路径解析为受限读取任务交给
  worker 前先完成路径/大小校验，spool 文件读取与 DB 写入都在 worker/后台执行；不在主线程。
- GPUI 主线程通过 `AsyncApp`/channel 接收事件：启动 D-Bus 线程时传入一个唤醒前景任务的 sender；UI 侧用
  `cx.spawn` 消费 channel 并更新 Entity/`cx.notify()`。
- 退出：SIGTERM/SIGINT 由 `signal-hook` 的 `Signals` 信号线程接收，经 UI 事件 `UiEvent::Shutdown` 触发 `cx.quit()`
  （无轮询定时器）→ 关闭扩展 watcher（关闭连接 + 2 s join 超时）→ 停止 D-Bus AppServer（2 s join 超时）→
  worker 停止并等待当前任务（2 s 超时）→ drain 线程退出；进程退出前不留下临时/半写文件。
- 禁止在 UI 线程或异步任务中做阻塞 IO / 长 CPU 任务（符合 AGENTS.md）；业务路径不用 `unwrap`/`expect`，
  错误用 `thiserror` 枚举并可在测试中匹配。

### 2.1 单实例与命令行

- 单实例通过 session D-Bus 名称 `org.clipkit.ClipKit` 保证：启动时若无法成为主 owner，说明已有实例，
  将参数视作命令转发（`toggle` → 调 `Toggle`）后退出 0。
- 支持：
  - `clip-kit` / `clip-kit --daemon`：启动常驻应用（无窗口）。
  - `clip-kit toggle`：向运行中的实例发送 `Toggle`；无实例时打印错误并退出非 0（安装脚本负责自启动）。
  - `clip-kit --version` / `--help`：标准输出后退出。
- 参数解析使用简单手写/`std::env` 或 `clap` 均可，但不得引入不必要依赖（优先手写 3 个分支）。

## 3. 存储布局与 schema

数据目录：`$XDG_DATA_HOME/clip-kit`（默认 `~/.local/share/clip-kit`）。

```text
clip-kit/
├── history.db           # SQLite（WAL），文件权限 0600
├── history.db-wal/-shm  # 运行时伴随文件
└── images/
    ├── <sha256hex>.png|jpg
    └── <sha256hex>.thumb.png
```

- 目录创建时 `0700`；新建文件 `0600`（`OpenOptionsExt::mode(0o600)` / `PermissionsExt`，并对已有目录纠正权限）。
- SQLite pragma：`journal_mode=WAL`、`synchronous=NORMAL`、`foreign_keys=ON`、`busy_timeout=2000ms`。
- schema（`user_version = 1`）：

```sql
CREATE TABLE IF NOT EXISTS items (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN ('text','image')),
    hash BLOB NOT NULL UNIQUE,
    text TEXT NOT NULL DEFAULT '',
    image_path TEXT NOT NULL DEFAULT '',
    thumb_path TEXT NOT NULL DEFAULT '',
    width INTEGER NOT NULL DEFAULT 0,
    height INTEGER NOT NULL DEFAULT 0,
    size INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0,1))
);
CREATE INDEX IF NOT EXISTS idx_items_order ON items(pinned DESC, created_at DESC, id DESC);
```

- 迁移：M0 只支持 `user_version` 0→1；未知更高版本返回 `StoreError::UnsupportedSchema`，不破坏数据。
- 插入/去重/淘汰在单个 IMMEDIATE 事务内完成；淘汰规则：排序第 `MAX_ITEMS` 之后的未置顶条目删除，并删除对应
  图片与缩略图文件；孤儿图片清理只删除 `images/` 下不在 DB 引用的普通文件（文件名需匹配 sha256 格式，避免误删）。
- 图片写入：先写 `images/<hash>.<ext>.tmp-<pid>`（0600）再原子 rename；失败清理 tmp。
- 列表读取按排序规则最多 `MAX_ITEMS` 条；搜索/过滤在 UI 侧对列表内存过滤。
- 写回取内容：按 id 读取 `Content`（文本从 DB，图片读文件）；文件缺失返回 `StoreError::ContentMissing`。
- 写回成功后扩展可自行执行自动粘贴（[31-auto-paste.md](31-auto-paste.md)）；App worker/UI/bridge 的写回命令、
  `WriteGuard`、160 ms 关闭、取消/超时与 toast 均不因自动粘贴增加新命令或事件，App 无需感知其结果。

## 4. 图片处理与缩略图

- 解码/缩放/编码在核心 worker（或 worker 内派生的一次性受控任务，带并发上限 1–2）执行；不在 UI 线程。
- 用 `image` crate（仅启用 `png`、`jpeg` 特性）读取；设置尺寸/像素上限（`MAX_IMAGE_PIXELS`），超限拒绝。
- 缩略图：最长边 ≤ 320 px，按比例缩放，PNG 编码写入 `images/<hash>.thumb.png`；原图保留原始字节与 MIME。
- 图片搜索匹配尺寸字符串；损坏/不支持的图片在捕获阶段拒绝，已有损坏缩略图在 UI 显示占位。

## 5. 核心 worker 命令与事件

```rust
pub enum CoreCommand {
    Capture(CaptureJob),                 // 已通过边界校验的 Content + 可选 hint_write_id（单测/内部）
    CaptureFromSpool { mime, size, spool_path, hint_write_id, spool }, // worker 读取/校验/删除 spool 后入队
    LoadList { limit: usize },
    Pin { id: i64, pinned: bool },
    Delete { id: i64 },
    DeleteMany { ids: Vec<i64> },
    ClearUnpinned { kind: Option<ItemKind> }, // None=全部未置顶；Some=指定类型未置顶
    GetContent { id: i64, write_id: u64 },
    ArmWriteGuard { write_id: u64, content_hash: [u8; 32] }, // 派发/确认写回时刷新护盾期限
    CancelWrite { write_id: u64 },
    Shutdown,
}

pub enum CoreEvent {
    HistoryChanged,
    ListLoaded(Vec<ItemView>),
    ContentForWrite { id: i64, write_id: u64, content: Content },
    OperationFailed { op: &'static str, error: String }, // 仅元信息，不含内容
    ExtensionWriteResult { write_id: u64, ok: bool },
}
```

- `ItemView` 为发给 UI 的只读投影（id/kind/text/路径/尺寸/时间/pinned）。M0 列表加载完整 `Item`（含 text）到 UI，
  最多 500 条、单条文本 ≤ 1 MB；图片只提供缩略图/原图路径，不预读原图字节。若后续实测大文本列表内存超预算，
  按需全文加载优化记录到 `93-improvements-review.md`。
- `Capture` 流程：worker 校验/哈希/去重（WriteGuard）→ 图片解码与缩略图 → DB 事务 → 发送 `HistoryChanged`。
- `ClearUnpinned { kind }`：删除 `pinned = 0` 且匹配 `kind`（`None` 表示全部）的条目与关联图片/缩略图文件并清理孤儿。
- `DeleteMany { ids }`：去重后在单个事务中校验全部 id 存在并删除，任一缺失返回 `NotFound` 回滚；提交后删除对应文件并清理孤儿。
- UI 命令与 worker 之间通过 `std::sync::mpsc` / futures channel 传递；所有命令处理错误转成 `OperationFailed` 或
  对应结果事件，不 panic。

## 6. 日志与可观测性

- 使用 `tracing` + `tracing-subscriber`（`EnvFilter`，默认 `info`；`zbus`/`tracing` 内部模块压到 `warn`）；
  GPUI 的 `log` 记录通过 `tracing-log` 桥接（若所用版本默认已启用则无需额外配置）。
- 仅记录元数据：例如 `event="capture" kind="text" chars=... outcome="new|moved|suppressed"`、
  `event="writeback" write_id=... ok=true|false`、`event="extension_status" online=true|false`、
  `event="ui_filter" items=... matched=... duration_us=...`；绝不记录文本、查询词、图片字节或 spool 内容。
- 错误日志使用 `%error` 且确保错误类型不携带原文（`StoreError::InvalidContent` 不带内容）；`Debug` 脱敏。
- 扩展自动粘贴日志仅记 `event=auto_paste`/`write_id`/`ok`/`reason` 枚举，不记录剪贴板内容、窗口标题或异常明文。
- 关键路径计时（捕获入库耗时、写回耗时、列表加载耗时）用 debug/info 级别可选输出，用于 Demo 证据。

## 7. 跨引用

- 数据定义与协议：[10-data-model.md](10-data-model.md)
- 扩展与 spool 文件：[12-gnome-integration.md](12-gnome-integration.md)
- UI 交互与状态：[30-ui.md](30-ui.md)
- 安全与测试：[70-security.md](70-security.md)、[72-testing-strategy.md](72-testing-strategy.md)