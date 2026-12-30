# 10-data-model: 内容、历史记录与协议数据

Status: stable v1 · Owner: clip-kit · Depends on: [00-prd.md](00-prd.md)

## 1. Purpose

锁定核心数据类型、不变量、边界和扩展↔app 协议形状；下游存储、UI、扩展和测试都依赖这些定义。

## 2. Content

```rust
pub const MAX_TEXT_BYTES: usize = 1_000_000;
pub const MAX_IMAGE_BYTES: usize = 30_000_000;
pub const MAX_IMAGE_PIXELS: u64 = 100_000_000; // 防解压炸弹
pub const MAX_ITEMS: usize = 500;
pub const MAX_THUMB_DIM: u32 = 320;

pub enum ImageMime { Png, Jpeg }

pub enum Content {
    Text(String),                         // 已 trim、非空、<= MAX_TEXT_BYTES
    Image { mime: ImageMime, bytes: Vec<u8> },
}
```

不变量：

- `Text`：合法 UTF-8 字符串；捕获边界调用 `.trim()`；空串拒绝；字节数 ≤ `MAX_TEXT_BYTES`。
- `Image`：`mime` 仅 `image/png` 或 `image/jpeg`；字节数 ≤ `MAX_IMAGE_BYTES`；构造时校验 header 尺寸可读、
  宽高均 > 0、`width * height <= MAX_IMAGE_PIXELS`；完整解码在 `Store::insert` 边界执行并限制内存，解码失败按
  `Suppressed` 丢弃（记录 kind/size 元信息）。
- `Content` 的 `Debug` 实现必须脱敏：只输出 `Text(len=...)` / `Image(mime=..., bytes=...)`，绝不输出原文或原始字节；
`Item`/`FilterState` 的 `Debug` 同样不得输出文本、查询词或图片路径。
- 哈希统一为 SHA-256，基于原始字节（文本为 UTF-8 字节，图片为文件字节）。

## 3. HistoryItem / InsertOutcome

| 字段 | 类型 | 说明 |
| ---- | ---- | ---- |
| `id` | `i64` | SQLite 主键自增 |
| `kind` | `Text` / `Image` | 由 Content 决定 |
| `hash` | `[u8; 32]` | SHA-256，UNIQUE |
| `text` | `String` | 文本条目存完整文本（用于搜索）；图片为空串 |
| `image_path` / `thumb_path` | `String` | 相对数据目录的路径；文本条目为空串 |
| `width` / `height` | `u32` | 图片像素尺寸；文本为 0 |
| `size` | `u64` | 原始字节数 |
| `created_at_ms` | `i64` | Unix 毫秒；重复内容被移到顶部时更新 |
| `pinned` | `bool` | 置顶标记 |

排序规则（列表唯一顺序）：`ORDER BY pinned DESC, created_at_ms DESC, id DESC`。
`created_at_ms` 在同进程及跨重启时钟回拨下保持单调（新值 ≥ 当前最大 `created_at_ms` + 1），保证新内容/重复内容置顶语义。

```rust
pub enum InsertOutcome {
    New,
    MovedTop,     // 重复内容更新时间，重排到顶部
    Suppressed,   // 重复内容已经在列表第一行，或超过大小/为空
}
```

摄入规则：

- 空内容、超限文本/图片、无法解码的图片（含直接构造 `Content` 的非法内容）：丢弃并返回 `Suppressed`（日志只记 kind/size）；
  文本在存储边界会再次 trim 规范化。
- 新内容：插入新行，必要时淘汰未置顶旧条目，返回 `New`。
- 已存在相同 hash：保留 `pinned`；把 `created_at_ms` 置为 now；若它原本就是排序第一行，返回 `Suppressed`，
  否则 `MovedTop`。返回 `MovedTop`/`New` 时通知 UI；`Suppressed` 不通知 UI。

## 4. 查询与选择状态

```rust
pub enum KindFilter { All, Text, Image }

pub struct FilterState {
    pub query: String,        // 面板每次打开重置为空
    pub kind: KindFilter,     // 默认 All
    pub selected: usize,      // 过滤结果中的选中索引
}
```

- 搜索：`query.trim()` 转小写后在内存中匹配；文本条目匹配 `item.text.to_lowercase().contains(q)`；
  图片条目额外匹配 `format!("{}×{}", width, height)`（UTF-8 乘号 U+00D7）。
- 过滤顺序：先按 `KindFilter` 再按 query；保持存储顺序。
- `selected` 越界时钳制到 `filtered.len().saturating_sub(1)`；空列表为 0。
- 过滤/查询变化或面板打开时 `selected = 0`。

## 5. 写回与自写回抑制数据

```rust
pub struct WriteGuardEntry {
    pub write_id: u64,          // app 写回单调递增，> 0；扩展接口接受 >= 0（0 表示不带写回提示）
    pub content_hash: [u8; 32], // 待写回内容的 SHA-256
    pub deadline: Instant,      // 写入时刻 + 3 s
}
```

- App 每次写回生成 `write_id` 并登记 `WriteGuardEntry`；同 hash 的捕获在 deadline 内被抑制（消费该记录）；写回失败/取消时
  通过 `CancelWrite` 移除记录。
- 扩展在 `SetClipboard` 中记录 `pending_write = { write_id, mime, size, deadline: now + 3 s }`；
  在 deadline 内的 `owner-changed` 捕获若 `mime` 与 `size` 匹配，则在发往 app 的 `Capture` 中带上
  `hint_write_id: Some(write_id)`；否则带 `0`。App 仅当 `hint_write_id` 匹配活动 guard 且内容 hash 一致时抑制；
  无 hint 时按 hash + deadline 抑制。
- 任何一方的过期记录在下次操作时清掉；队列上限 16。
- 自动粘贴（[31-auto-paste.md](31-auto-paste.md)）在扩展 `SetClipboard` 成功后、仍使用同一 `pending_write`/`write_id`
  的进程内链路执行：恢复并严格校验先前目标窗口焦点后注入粘贴快捷键；待粘贴期间首个匹配本次 `pending_write` 的
  `owner-changed` 继续作为自写回 hint，后续外部 `owner-changed` 取消 pending。写回时序与协议不变，不改变剪贴板 owner，
  不产生额外捕获或历史重排；App 侧 `WriteGuard` 语义保持。配置 GUI 通过协议 v2 的配置方法读写 schema（§6.2），
  不改变写回语义。

## 6. 扩展↔App D-Bus 协议（version 2）

所有方法均为同步返回（大负载通过 spool 文件交接，见 `12-gnome-integration.md`；D-Bus 调用本身有超时）。
D-Bus 签名使用 `s`(string), `t`(uint64), `b`(boolean), `u`(uint32)。

### 6.1 App 服务：`org.clipkit.ClipKit` @ `/org/clipkit/ClipKit`

| 方法 | 签名 | 调用方 | 语义 |
| ---- | ---- | ------ | ---- |
| `Toggle` | `() -> ()` | 扩展热键、CLI | 打开/关闭面板；打开时请求扩展激活/居中 |
| `Capture` | `(mime: s, size: t, spool_path: s, hint_write_id: t) -> (b)` | 扩展 | 校验参数/MIME/大小与 spool 元数据后返回 true 并投递 worker；worker 读取消费 spool、校验内容并入队（失败 warn 并删除 spool）；元数据非法返回 false |
| `GetProtocolVersion` | `() -> (u)` | 扩展/测试 | 返回 `PROTOCOL_VERSION` |
| `PauseCapture` / `ResumeCapture` | `() -> ()` | 供未来设置页 | M0 可仅实现内存标志（默认行为保持一致） |

`Capture` 校验失败（超限、MIME 不允许、路径不在 spool 目录、文件大小不符、解码失败）返回 false 且不崩溃；
spool 文件无论成功失败都在处理结束后删除。

### 6.2 Extension 服务：`org.clipkit.ClipKit.Extension` @ `/org/clipkit/ClipKit/Extension`

| 方法 | 签名 | 调用方 | 语义 |
| ---- | ---- | ------ | ---- |
| `SetClipboard` | `(mime: s, size: t, spool_path: s, write_id: t) -> (b)` | App | 异步读取 spool 文件并调用 `St.Clipboard.set_content`；成功返回 true |
| `ActivatePanel` | `(app_id: s, center_on_focus_monitor: b) -> (b)` | App | 按 `wm_class == app_id` 找 `Meta.Window`，调用 `activate(timestamp)`；需要时 `move_frame` 居中到焦点显示器 |
| `GetInfo` | `() -> (s)` | App | 返回 JSON 字符串：`{"protocol":2,"uuid":"clip-kit@local","shell":"51.2"}`；App 用于握手/排障 |
| `GetAutoPasteConfig` | `() -> (s)` | App | 返回 JSON `{"ok":true,"config":{"auto_paste":b,"default_paste_keybinding":s,"paste_keybindings":[s]}}`；读取失败 `{"ok":false,"error":"settings_read_failed"}` |
| `SetAutoPasteConfig` | `(auto_paste: b, default_paste_keybinding: s, paste_keybindings: as) -> (s)` | App | 校验后写入 schema 三键并返回 `{"ok":true,"error":""}`；错误枚举 `invalid_shortcut` / `invalid_bindings` / `settings_write_failed`（失败不修改 schema） |

- 双方均以 bus name 是否存在判断对端在线；App 监听 `NameOwnerChanged` 更新扩展在线状态。
- 协议不兼容（`GetInfo.protocol != 2`）时 App 将扩展视为不可用并记录 warn（不含内容）；旧扩展需重新安装并注销重登。
- 可选但推荐：App 与扩展都检查调用方 UID 与自身一致（session bus 同 UID；zbus/Gio 均支持）。

## 7. 跨引用

- 存储实现与权限：[11-runtime-core.md](11-runtime-core.md)
- spool 路径、扩展职责与安装：[12-gnome-integration.md](12-gnome-integration.md)
- 安全边界与脱敏：[70-security.md](70-security.md)
- 协议测试：[72-testing-strategy.md](72-testing-strategy.md)